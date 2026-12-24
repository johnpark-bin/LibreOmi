//! 관리 화면. 상태를 갖지 않고 관리 소켓에서 받은 스냅샷을 그린다.

use std::{
    io,
    path::Path,
    time::{Duration, Instant},
};

use ratatui::{
    Frame,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::Line,
    widgets::{Block, Clear, List, ListState, Paragraph, Tabs, Wrap},
};

use crate::{
    admin::{Command, Reply, Snapshot, request},
    infer::RoleStatus,
    models::{Role, gb},
    queue::Status,
};

const TABS: [&str; 5] = ["상태", "모델", "토큰", "대기열", "로그"];
const REFRESH: Duration = Duration::from_millis(700);

enum Popup {
    Input {
        title: &'static str,
        text: String,
        submit: fn(&str) -> Result<Command, String>,
    },
    /// `None`은 화면을 끝낸다.
    Confirm(String, Option<Command>),
    /// 다시 볼 수 없는 토큰. 다른 키로 실수로 닫히지 않게 Enter만 받는다.
    Token(String),
}

struct App {
    /// 이 프로세스가 서버도 돌린다.
    embedded: bool,
    snapshot: Option<Snapshot>,
    connected: bool,
    message: String,
    tab: usize,
    selected: usize,
    popup: Option<Popup>,
    quit: bool,
}

pub fn run(dir: &Path, embedded: bool) -> io::Result<()> {
    let mut app = App::new(embedded);
    let mut terminal = ratatui::try_init()?;
    let result = (|| {
        let mut refreshed: Option<Instant> = None;
        while !app.quit {
            if refreshed.is_none_or(|at| at.elapsed() >= REFRESH) {
                app.receive(request(dir, &Command::Status));
                refreshed = Some(Instant::now());
            }
            terminal.draw(|frame| app.draw(frame))?;
            if event::poll(Duration::from_millis(200))?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
                && let Some(command) = app.key(key)
            {
                app.message.clear();
                app.receive(request(dir, &command));
            }
        }
        Ok(())
    })();
    ratatui::restore();
    result
}

impl App {
    fn new(embedded: bool) -> Self {
        Self {
            embedded,
            snapshot: None,
            connected: true,
            message: String::new(),
            tab: 0,
            selected: 0,
            popup: None,
            quit: false,
        }
    }

    fn receive(&mut self, reply: io::Result<Reply>) {
        self.connected = reply.is_ok();
        let Ok(reply) = reply else { return };
        if let Some(error) = reply.error {
            self.message = error;
        }
        if let Some(token) = reply.token {
            self.popup = Some(Popup::Token(token));
        }
        if reply.snapshot.is_some() {
            self.snapshot = reply.snapshot;
        }
        self.selected = self.selected.min(self.rows().saturating_sub(1));
    }

    fn rows(&self) -> usize {
        let Some(s) = &self.snapshot else { return 0 };
        [0, s.models.len(), s.config.tokens.len(), s.jobs.len(), 0][self.tab]
    }

    // --- 키 -------------------------------------------------------------------

    fn key(&mut self, key: KeyEvent) -> Option<Command> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if key.code == KeyCode::Char('c') {
                self.quit = true;
            }
            return None;
        }
        match self.popup.take() {
            Some(popup) => self.popup_key(popup, key.code),
            None => self.screen_key(key.code),
        }
    }

    fn popup_key(&mut self, popup: Popup, code: KeyCode) -> Option<Command> {
        match (popup, code) {
            (Popup::Token(_), KeyCode::Enter) => {}
            (popup @ Popup::Token(_), _) => self.popup = Some(popup),
            (Popup::Confirm(_, None), KeyCode::Char('y')) => self.quit = true,
            (Popup::Confirm(_, command), KeyCode::Char('y')) => return command,
            (Popup::Confirm(..), _) | (Popup::Input { .. }, KeyCode::Esc) => {}
            (
                Popup::Input {
                    title,
                    mut text,
                    submit,
                },
                code,
            ) => {
                match code {
                    KeyCode::Enter => match submit(text.trim()) {
                        Ok(command) => return Some(command),
                        Err(error) => self.message = error,
                    },
                    KeyCode::Backspace => {
                        text.pop();
                    }
                    KeyCode::Char(c) => text.push(c),
                    _ => {}
                }
                self.popup = Some(Popup::Input {
                    title,
                    text,
                    submit,
                });
            }
        }
        None
    }

    fn screen_key(&mut self, code: KeyCode) -> Option<Command> {
        let last = self.rows().saturating_sub(1);
        match code {
            KeyCode::Char('q') if self.embedded => {
                let text = "화면을 닫으면 서버도 끝난다. 닫을까?".into();
                self.popup = Some(Popup::Confirm(text, None));
            }
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Tab | KeyCode::Right => self.open_tab((self.tab + 1) % TABS.len()),
            KeyCode::BackTab | KeyCode::Left => {
                self.open_tab((self.tab + TABS.len() - 1) % TABS.len());
            }
            KeyCode::Char(c @ '1'..='5') => self.open_tab(c as usize - '1' as usize),
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => self.selected = (self.selected + 1).min(last),
            code => return self.tab_key(code),
        }
        None
    }

    fn open_tab(&mut self, tab: usize) {
        self.tab = tab;
        self.selected = 0;
        self.message.clear();
    }

    fn tab_key(&mut self, code: KeyCode) -> Option<Command> {
        let s = self.snapshot.as_ref()?;
        match (self.tab, code) {
            (0, KeyCode::Char('a')) => {
                self.popup = Some(Popup::Input {
                    title: "여는 주소 (이 Mac만: 127.0.0.1:7443, 모든 망: 0.0.0.0:7443)",
                    text: s.config.listen.to_string(),
                    submit: |text| {
                        text.parse()
                            .map(Command::Listen)
                            .map_err(|_| "IP:포트 형식으로 적는다".into())
                    },
                });
            }
            (0, KeyCode::Char('u')) => {
                self.popup = Some(Popup::Input {
                    title: "받아 줄 Tailscale 로그인 (쉼표로 나눔, 비우면 토큰만 확인)",
                    text: s.config.users.join(", "),
                    submit: |text| {
                        let users = text.split(',').map(str::trim).filter(|u| !u.is_empty());
                        Ok(Command::Users(users.map(str::to_owned).collect()))
                    },
                });
            }
            (0, KeyCode::Char('w')) => return Some(Command::Web(!s.config.web)),
            (1, KeyCode::Enter) => {
                let model = s.models.get(self.selected)?;
                return Some(if !model.installed {
                    Command::Download(model.id.clone())
                } else {
                    Command::ToggleModel(model.id.clone())
                });
            }
            (1, KeyCode::Char('c')) => return Some(Command::CancelDownload),
            (2, KeyCode::Char('n')) => {
                self.popup = Some(Popup::Input {
                    title: "새 토큰의 이름 (예: 내 폰)",
                    text: String::new(),
                    submit: |text| match text {
                        "" => Err("이름을 적는다".into()),
                        name => Ok(Command::IssueToken(name.into())),
                    },
                });
            }
            (2, KeyCode::Char('d')) => {
                let token = s.config.tokens.get(self.selected)?;
                self.popup = Some(Popup::Confirm(
                    format!(
                        "'{}' 토큰을 폐기할까? 이 토큰을 쓰는 폰은 끊긴다.",
                        token.name
                    ),
                    Some(Command::RevokeToken(token.hash.clone())),
                ));
            }
            (3, KeyCode::Char('d')) => {
                let job = s.jobs.get(self.selected)?;
                self.popup = Some(Popup::Confirm(
                    "이 작업의 오디오와 결과를 지울까?".into(),
                    Some(Command::RemoveJob(job.id.clone())),
                ));
            }
            _ => {}
        }
        None
    }

    // --- 그리기 ---------------------------------------------------------------

    fn draw(&self, frame: &mut Frame) {
        let [head, body, note, foot] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        let titles = TABS
            .iter()
            .enumerate()
            .map(|(i, t)| format!("{} {t}", i + 1));
        let tabs = Tabs::new(titles)
            .select(self.tab)
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_widget(tabs, head);

        match &self.snapshot {
            None => frame.render_widget("서비스에 연결하는 중", body),
            Some(s) => match self.tab {
                0 => frame.render_widget(
                    Paragraph::new(status_lines(s)).wrap(Wrap { trim: false }),
                    body,
                ),
                1 => self.list(frame, body, model_lines(s), "모델이 없다"),
                2 => self.list(frame, body, token_lines(s), "토큰이 없다. n을 눌러 만든다"),
                3 => self.list(frame, body, job_lines(s), "대기 중인 작업이 없다"),
                _ => {
                    // 줄을 접지 않고 최근 것만 보여 준다.
                    let from = s.logs.len().saturating_sub(body.height as usize);
                    let lines: Vec<Line> =
                        s.logs[from..].iter().map(|l| l.as_str().into()).collect();
                    frame.render_widget(Paragraph::new(lines), body);
                }
            },
        }

        let warning = if self.connected {
            &self.message
        } else {
            "서비스와 연결이 끊겼다. 다시 시도하는 중"
        };
        frame.render_widget(Line::styled(warning, Color::Yellow), note);
        let keys = [
            "a 주소 바꾸기  u Tailscale 사용자  w 웹 관리 화면 켜기·끄기",
            "↑↓ 고르기  Enter 받기·쓰기·끄기  c 받기 취소",
            "↑↓ 고르기  n 새 토큰  d 폐기",
            "↑↓ 고르기  d 지우기",
            "",
        ][self.tab];
        frame.render_widget(
            Line::styled(format!("{keys}  Tab 다음 화면  q 닫기"), Color::DarkGray),
            foot,
        );
        if let Some(popup) = &self.popup {
            draw_popup(frame, popup);
        }
    }

    fn list(&self, frame: &mut Frame, area: Rect, lines: Vec<String>, empty: &str) {
        if lines.is_empty() {
            return frame.render_widget(empty, area);
        }
        let list = List::new(lines)
            .highlight_symbol("> ")
            .highlight_style(Style::new().add_modifier(Modifier::BOLD));
        let mut state = ListState::default().with_selected(Some(self.selected));
        frame.render_stateful_widget(list, area, &mut state);
    }
}

fn draw_popup(frame: &mut Frame, popup: &Popup) {
    let (title, text, keys) = match popup {
        Popup::Input { title, text, .. } => (*title, format!("{text}_"), "Enter 확인  Esc 취소"),
        Popup::Confirm(text, _) => ("확인", text.clone(), "y 예  다른 키 아니오"),
        Popup::Token(token) => (
            "새 토큰. 지금만 볼 수 있으니 폰에 옮긴다",
            token.clone(),
            "Enter 닫기",
        ),
    };
    let area = frame.area();
    let width = area.width.min(76);
    let height = area.height.min(6);
    let area = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    let block = Block::bordered().title(title).title_bottom(keys);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(text).wrap(Wrap { trim: false }).block(block),
        area,
    );
}

fn status_lines(s: &Snapshot) -> Vec<Line<'static>> {
    let role = |name: &str, status: &RoleStatus| {
        let model = status.model.as_deref().unwrap_or("-");
        let color = if status.ready {
            Color::Green
        } else {
            Color::Yellow
        };
        Line::styled(format!("{name}  {model}  {}", status.detail), color)
    };
    let listen = s.config.listen;
    let mut lines = vec![
        Line::from(format!("libreomi-server {}", s.version)),
        match &s.listen_error {
            None => Line::from(format!("주소  http://{listen}")),
            Some(e) => Line::styled(format!("주소  {listen} 열지 못함: {e}"), Color::Red),
        },
    ];
    if !listen.ip().is_loopback() {
        lines.push(Line::styled(
            "      다른 기기에 열려 있다. 암호화하지 않으므로 VPN 같은 사설망에서만 쓴다",
            Color::Yellow,
        ));
    }
    if !s.config.users.is_empty() {
        lines.push(Line::from(format!(
            "      Tailscale 사용자만: {}",
            s.config.users.join(", ")
        )));
        let web = if s.config.web {
            "켜짐. tailscale serve 주소 뒤에 /admin"
        } else {
            "꺼짐"
        };
        lines.push(Line::from(format!("웹 관리 화면  {web}")));
    }
    let count = |status| s.jobs.iter().filter(|j| j.status == status).count();
    let seen = s.last_seen.iter().flatten().max();
    lines.extend([
        role("전사", &s.stt),
        role("요약", &s.llm),
        Line::from(format!(
            "런타임  {}",
            s.runtime.as_deref().unwrap_or("없음. 모델 화면에서 받는다")
        )),
        Line::from(format!(
            "실시간 연결 {}  대기 {}  전사 중 {}  실패 {}",
            s.live,
            count(Status::Queued),
            count(Status::Running),
            count(Status::Failed)
        )),
        Line::from(format!(
            "토큰 {}개  마지막 요청 {}",
            s.config.tokens.len(),
            seen.map_or("없음".into(), |at| time(*at))
        )),
    ]);
    lines
}

fn model_lines(s: &Snapshot) -> Vec<String> {
    s.models
        .iter()
        .map(|m| {
            let chosen = match m.role {
                Some(Role::Stt) => &s.config.stt_model,
                Some(Role::Llm) => &s.config.llm_model,
                None => &None,
            };
            let state = match &s.download {
                Some(p) if p.id == m.id && (p.active || !m.installed) => format!(
                    "{} {}% ({} / {})",
                    p.detail,
                    p.done * 100 / p.total.max(1),
                    gb(p.done),
                    gb(p.total)
                ),
                _ if chosen.as_ref() == Some(&m.id) => "쓰는 중".into(),
                _ if m.size == 0 && m.installed => "쓸 수 있음".into(),
                _ if m.size == 0 => "설치 필요".into(),
                _ if m.installed => "받음".into(),
                _ => "받지 않음".into(),
            };
            if m.size == 0 {
                return format!("{}  {state}", m.name);
            }
            format!("{}  {}  {state}", m.name, gb(m.size))
        })
        .collect()
}

fn token_lines(s: &Snapshot) -> Vec<String> {
    s.config
        .tokens
        .iter()
        .zip(&s.last_seen)
        .map(|(t, seen)| {
            format!(
                "{}  만든 때 {}  마지막 요청 {}",
                t.name,
                time(t.created_at),
                seen.map_or("없음".into(), time)
            )
        })
        .collect()
}

fn job_lines(s: &Snapshot) -> Vec<String> {
    s.jobs
        .iter()
        .map(|j| {
            let state = match j.status {
                Status::Queued => "대기".into(),
                Status::Running => format!("전사 중 {:.0}%", j.progress * 100.0),
                Status::Done => "끝남. 폰이 가져가기를 기다림".into(),
                Status::Failed => format!("실패 {}", j.error.as_deref().unwrap_or_default()),
            };
            format!(
                "{}  {}  {state}",
                time(j.created_at),
                &j.id[..j.id.len().min(8)]
            )
        })
        .collect()
}

fn time(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|t| {
            t.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::{
        admin::{JobRow, ModelRow},
        config::{Config, Token},
        models::Progress,
    };

    fn snapshot() -> Snapshot {
        let model = |id: &str, role, installed| ModelRow {
            id: id.into(),
            name: format!("모델 {id}"),
            size: 2_000_000_000,
            role,
            installed,
        };
        Snapshot {
            version: "0".into(),
            config: Config {
                stt_model: Some("stt".into()),
                tokens: vec![Token {
                    name: "내 폰".into(),
                    hash: "h1".into(),
                    created_at: 0,
                }],
                ..Config::default()
            },
            listen_error: None,
            runtime: None,
            stt: RoleStatus {
                model: Some("stt".into()),
                ready: true,
                detail: "준비됨".into(),
            },
            llm: RoleStatus::default(),
            live: 1,
            models: vec![
                model("stt", Some(Role::Stt), true),
                model("llm", Some(Role::Llm), false),
            ],
            download: Some(Progress {
                id: "llm".into(),
                done: 500_000_000,
                total: 2_000_000_000,
                active: true,
                detail: "받는 중".into(),
            }),
            last_seen: vec![None],
            jobs: vec![JobRow {
                id: "11111111-2222".into(),
                status: Status::Running,
                progress: 0.5,
                created_at: 0,
                error: None,
            }],
            logs: (0..100).map(|i| format!("줄 {i}")).collect(),
        }
    }

    fn app(embedded: bool) -> App {
        let mut app = App::new(embedded);
        app.receive(Ok(Reply {
            snapshot: Some(snapshot()),
            ..Reply::default()
        }));
        app
    }

    /// 전각 문자 뒤의 빈칸 때문에 공백을 모두 뺀 글자로 비교한다.
    fn screen(app: &App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
        let cells = terminal.backend().buffer().content();
        cells.iter().map(|c| c.symbol().trim()).collect()
    }

    fn press(app: &mut App, codes: &[KeyCode]) -> Option<Command> {
        codes.iter().fold(None, |_, c| app.key((*c).into()))
    }

    fn typed(text: &str) -> Vec<KeyCode> {
        text.chars().map(KeyCode::Char).collect()
    }

    #[test]
    fn every_tab_shows_its_state() {
        let mut app = app(false);
        for (tab, want) in [
            ("1", "http://127.0.0.1:7443"),
            ("2", "받는중25%"),
            ("3", "내폰"),
            ("4", "전사중50%"),
            ("5", "줄99"),
        ] {
            press(&mut app, &typed(tab));
            assert!(screen(&app).contains(want), "{tab}: {}", screen(&app));
        }
        app.receive(Err(io::ErrorKind::ConnectionRefused.into()));
        assert!(screen(&app).contains("연결이끊겼다"));
    }

    #[test]
    fn token_is_named_shown_once_and_revoked_after_confirming() {
        let mut app = app(false);
        press(&mut app, &typed("3n"));
        assert_eq!(press(&mut app, &[KeyCode::Enter]), None, "이름이 없다");
        press(&mut app, &typed("q폰"));
        let issue = press(&mut app, &[KeyCode::Enter]);
        assert_eq!(issue, Some(Command::IssueToken("q폰".into())));
        app.receive(Ok(Reply {
            token: Some("SECRET".into()),
            ..Reply::default()
        }));
        press(&mut app, &typed("qy"));
        assert!(screen(&app).contains("SECRET"));
        press(&mut app, &[KeyCode::Enter]);
        assert!(!screen(&app).contains("SECRET"));

        assert_eq!(press(&mut app, &typed("dn")), None);
        let revoke = press(&mut app, &typed("dy"));
        assert_eq!(revoke, Some(Command::RevokeToken("h1".into())));
        assert!(!app.quit);
    }

    #[test]
    fn models_jobs_and_address() {
        let mut app = app(false);
        press(&mut app, &typed("2"));
        let toggle = press(&mut app, &[KeyCode::Enter]);
        assert_eq!(toggle, Some(Command::ToggleModel("stt".into())));
        let download = press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
        assert_eq!(download, Some(Command::Download("llm".into())));
        let cancel = press(&mut app, &typed("c"));
        assert_eq!(cancel, Some(Command::CancelDownload));
        let remove = press(&mut app, &typed("4dy"));
        assert_eq!(remove, Some(Command::RemoveJob("11111111-2222".into())));

        press(&mut app, &typed("1a"));
        press(&mut app, &[KeyCode::Backspace; 14]);
        press(&mut app, &typed("0.0.0.0"));
        assert_eq!(press(&mut app, &[KeyCode::Enter]), None);
        assert!(screen(&app).contains("IP:포트형식"));
        press(&mut app, &typed(":80"));
        let listen = press(&mut app, &[KeyCode::Enter]);
        assert_eq!(listen, Some(Command::Listen("0.0.0.0:80".parse().unwrap())));

        press(&mut app, &typed("ua@x.com, b@x.com,"));
        let users = press(&mut app, &[KeyCode::Enter]);
        let want = vec!["a@x.com".into(), "b@x.com".into()];
        assert_eq!(users, Some(Command::Users(want)));
        assert_eq!(press(&mut app, &typed("w")), Some(Command::Web(true)));
    }

    #[test]
    fn closing_asks_first_only_when_the_server_would_stop() {
        let mut attached = app(false);
        press(&mut attached, &typed("q"));
        assert!(attached.quit);
        let mut embedded = app(true);
        press(&mut embedded, &typed("qn"));
        assert!(!embedded.quit);
        press(&mut embedded, &typed("qy"));
        assert!(embedded.quit);
    }
}
