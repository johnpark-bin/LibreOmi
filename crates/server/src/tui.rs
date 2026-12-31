//! 관리 화면. 상태를 갖지 않고 관리 소켓에서 받은 스냅샷을 그린다. 기준: docs/14-server-ui-guide.md.

use std::{
    io,
    path::Path,
    time::{Duration, Instant},
};

use ratatui::{
    Frame,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    layout::{Constraint, Flex, Layout, Margin, Position, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Cell, Clear, Paragraph, Row, Table, TableState, Tabs, Wrap},
};

use crate::{
    BUILD, VERSION,
    admin::{Command, Health, JobRow, Level, ModelRow, Reply, Snapshot, request},
    infer::RoleStatus,
    models::{Role, gb},
    queue::Status,
};

const TABS: [&str; 5] = ["상태", "모델", "토큰", "대기열", "로그"];
const REFRESH: Duration = Duration::from_millis(700);
const LOGS: usize = 4;
const PAGE: usize = 10;
const ACCENT: Color = Color::Magenta;
/// 이보다 작으면 줄이 깨진다.
const SMALLEST: (u16, u16) = (60, 16);

enum Popup {
    Input {
        title: &'static str,
        hint: &'static str,
        text: String,
        submit: fn(&str) -> Result<Command, String>,
    },
    /// `None`은 화면을 끝낸다.
    Confirm(String, Option<Command>),
    /// 다시 볼 수 없는 토큰. 다른 키로 실수로 닫히지 않게 Enter만 받는다.
    Token(String),
    /// 떠 있는 서버의 버전과 빌드.
    About { version: String, build: String },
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
        // 맨 아래를 보고 있으면 새 로그를 따라간다.
        let follow = self.tab == LOGS && self.selected + 1 >= self.rows();
        if reply.snapshot.is_some() {
            self.snapshot = reply.snapshot;
        }
        if follow {
            self.selected = usize::MAX;
        }
        self.selected = self.selected.min(self.rows().saturating_sub(1));
    }

    fn rows(&self) -> usize {
        let Some(s) = &self.snapshot else { return 0 };
        [
            0,
            s.models.len(),
            s.config.tokens.len(),
            s.jobs.len(),
            s.logs.len(),
        ][self.tab]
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
            (Popup::Confirm(..) | Popup::About { .. }, _) | (Popup::Input { .. }, KeyCode::Esc) => {
            }
            (
                Popup::Input {
                    title,
                    hint,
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
                    _ if self.edit(&mut text, code) => self.message.clear(),
                    _ => {}
                }
                self.popup = Some(Popup::Input {
                    title,
                    hint,
                    text,
                    submit,
                });
            }
        }
        None
    }

    fn edit(&self, text: &mut String, code: KeyCode) -> bool {
        match code {
            KeyCode::Backspace => text.pop().is_some(),
            KeyCode::Char(c) => {
                text.push(c);
                true
            }
            _ => false,
        }
    }

    fn screen_key(&mut self, code: KeyCode) -> Option<Command> {
        let last = self.rows().saturating_sub(1);
        match code {
            KeyCode::Char('q') if self.embedded => {
                let text = "화면을 닫으면 서버도 끝나고 폰이 쓸 수 없습니다. 닫을까요?".into();
                self.popup = Some(Popup::Confirm(text, None));
            }
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Tab | KeyCode::Right => self.open_tab((self.tab + 1) % TABS.len()),
            KeyCode::BackTab | KeyCode::Left => {
                self.open_tab((self.tab + TABS.len() - 1) % TABS.len());
            }
            KeyCode::Char(c @ '1'..='5') => self.open_tab(c as usize - '1' as usize),
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.selected = (self.selected + 1).min(last),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(PAGE),
            KeyCode::PageDown => self.selected = (self.selected + PAGE).min(last),
            code => return self.tab_key(code),
        }
        None
    }

    fn open_tab(&mut self, tab: usize) {
        self.tab = tab;
        // 로그는 가장 새 줄에서 시작한다.
        self.selected = if tab == LOGS {
            self.rows().saturating_sub(1)
        } else {
            0
        };
        self.message.clear();
    }

    fn tab_key(&mut self, code: KeyCode) -> Option<Command> {
        let s = self.snapshot.as_ref()?;
        match (self.tab, code) {
            (0, KeyCode::Char('i')) => {
                self.popup = Some(Popup::About {
                    version: s.version.clone(),
                    build: s.build.clone(),
                });
            }
            (0, KeyCode::Char('a')) => {
                self.popup = Some(Popup::Input {
                    title: "여는 주소",
                    hint: "이 컴퓨터만 127.0.0.1:7443, 모든 망 0.0.0.0:7443",
                    text: s.config.listen.to_string(),
                    submit: |text| {
                        text.parse()
                            .map(Command::Listen)
                            .map_err(|_| "IP:포트 형식으로 적으세요".into())
                    },
                });
            }
            (0, KeyCode::Char('u')) => {
                self.popup = Some(Popup::Input {
                    title: "받아 줄 Tailscale 로그인",
                    hint: "쉼표로 나눕니다. 비우면 토큰만 확인합니다",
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
                    title: "새 토큰의 이름",
                    hint: "어느 폰의 것인지 알아볼 이름. 예: 내 폰",
                    text: String::new(),
                    submit: |text| match text {
                        "" => Err("이름을 적으세요".into()),
                        name => Ok(Command::IssueToken(name.into())),
                    },
                });
            }
            (2, KeyCode::Char('d')) => {
                let token = s.config.tokens.get(self.selected)?;
                self.popup = Some(Popup::Confirm(
                    format!(
                        "'{}' 토큰을 폐기할까요? 이 토큰을 쓰는 폰은 더 연결하지 못합니다.",
                        token.name
                    ),
                    Some(Command::RevokeToken(token.hash.clone())),
                ));
            }
            (3, KeyCode::Char('d')) => {
                let job = s.jobs.get(self.selected)?;
                self.popup = Some(Popup::Confirm(
                    "이 작업의 오디오와 결과를 지울까요? 폰이 아직 가져가지 않았으면 처음부터 다시 보냅니다.".into(),
                    Some(Command::RemoveJob(job.id.clone())),
                ));
            }
            _ => {}
        }
        None
    }

    // --- 그리기 ---------------------------------------------------------------

    fn draw(&self, frame: &mut Frame) {
        let area = frame.area();
        if area.width < SMALLEST.0 || area.height < SMALLEST.1 {
            let text = format!("창을 {}×{}보다 크게 넓히세요", SMALLEST.0, SMALLEST.1);
            frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), area);
        } else {
            self.draw_screen(frame, area);
        }
        if let Some(popup) = &self.popup {
            draw_popup(frame, popup, &self.message);
        }
    }

    fn draw_screen(&self, frame: &mut Frame, area: Rect) {
        let [head, tabs, body, note, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);

        let lost = Health {
            level: Level::Error,
            text: "서버와 끊겼습니다. 다시 연결하는 중".into(),
        };
        let waiting = Health {
            level: Level::Busy,
            text: "서버에 연결하는 중".into(),
        };
        let health = match &self.snapshot {
            _ if !self.connected => &lost,
            Some(s) => &s.health,
            None => &waiting,
        };
        let title = Line::from(vec![
            " LibreOmi 서버  ".fg(ACCENT).bold(),
            mark(health.level),
            Span::styled(health.text.as_str(), color(health.level)),
        ]);
        frame.render_widget(title, head);

        let titles = TABS
            .iter()
            .enumerate()
            .map(|(i, t)| format!(" {} {t} ", i + 1));
        let widget = Tabs::new(titles)
            .select(self.tab)
            .divider("")
            .padding("", "")
            .highlight_style(Style::new().reversed().bold());
        frame.render_widget(widget, tabs);

        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().dim());
        let inner = block.inner(body).inner(Margin::new(1, 0));
        frame.render_widget(block, body);
        if let Some(s) = &self.snapshot {
            match self.tab {
                0 => draw_status(frame, inner, s),
                1 => self.draw_models(frame, inner, s),
                2 => self.draw_tokens(frame, inner, s),
                3 => self.draw_jobs(frame, inner, s),
                _ => self.draw_logs(frame, inner, s),
            }
        }

        // 입력 중이면 틀린 까닭을 입력란 옆에 적는다.
        if !self.message.is_empty() && !matches!(self.popup, Some(Popup::Input { .. })) {
            let line = Line::from(vec![
                " ".into(),
                mark(Level::Warn),
                Span::styled(self.message.as_str(), color(Level::Warn)),
            ]);
            frame.render_widget(line, note);
        }
        if self.popup.is_none() {
            frame.render_widget(hints(&self.keys()), keys);
        }
    }

    /// 지금 누를 수 있는 키만.
    fn keys(&self) -> Vec<(&'static str, &'static str)> {
        let mut keys = Vec::new();
        if let Some(s) = &self.snapshot {
            if self.tab != 0 && self.rows() > 1 {
                keys.push((
                    "↑↓",
                    if self.tab == LOGS {
                        "넘기기"
                    } else {
                        "고르기"
                    },
                ));
            }
            match self.tab {
                0 => {
                    keys.extend([("a", "주소"), ("u", "사용자")]);
                    if !s.config.users.is_empty() {
                        keys.push((
                            "w",
                            if s.config.web {
                                "웹 끄기"
                            } else {
                                "웹 켜기"
                            },
                        ));
                    }
                    keys.push(("i", "정보"));
                }
                1 => {
                    if let Some(model) = s.models.get(self.selected)
                        && let Some(label) = model_action(s, model)
                    {
                        keys.push(("Enter", label));
                    }
                    if s.download.as_ref().is_some_and(|d| d.active) {
                        keys.push(("c", "받기 취소"));
                    }
                }
                2 => {
                    keys.push(("n", "만들기"));
                    if self.rows() > 0 {
                        keys.push(("d", "폐기"));
                    }
                }
                3 if self.rows() > 0 => keys.push(("d", "지우기")),
                _ => {}
            }
        }
        keys.extend([("Tab", "다음 화면"), ("q", "닫기")]);
        keys
    }

    fn table(
        &self,
        frame: &mut Frame,
        area: Rect,
        header: &[&'static str],
        rows: Vec<Row>,
        widths: &[Constraint],
        empty: &str,
    ) {
        if rows.is_empty() {
            return draw_empty(frame, area, empty);
        }
        let table = Table::new(rows, widths)
            .header(Row::new(header.iter().copied()).dim())
            .column_spacing(2)
            .row_highlight_style(Style::new().reversed());
        let mut state = TableState::new().with_selected(self.selected);
        frame.render_stateful_widget(table, area, &mut state);
    }

    fn draw_models(&self, frame: &mut Frame, area: Rect, s: &Snapshot) {
        let [list, note] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(3)]).areas(area);
        let rows = s.models.iter().map(|m| {
            let role = match m.role {
                Some(Role::Stt) => "전사",
                Some(Role::Llm) => "요약",
                None => "실행",
            };
            let size = if m.size == 0 { "-".into() } else { gb(m.size) };
            let (level, state) = model_state(s, m);
            Row::new([
                Cell::from(role),
                Cell::from(m.name.as_str()),
                Cell::from(Line::from(size).right_aligned()),
                Cell::from(Line::from(vec![mark(level), state.into()])),
            ])
        });
        let widths = [
            Constraint::Length(4),
            Constraint::Fill(1),
            Constraint::Length(8),
            Constraint::Length(26),
        ];
        let header = ["용도", "모델", "크기", "상태"];
        self.table(
            frame,
            list,
            &header,
            rows.collect(),
            &widths,
            "모델이 없습니다",
        );
        if let Some(model) = s.models.get(self.selected) {
            let block = Block::new()
                .borders(ratatui::widgets::Borders::TOP)
                .border_style(Style::new().dim());
            let stopped = s
                .download
                .as_ref()
                .filter(|p| p.id == model.id && !p.active && !model.installed);
            let text = stopped.map_or(&model.note, |p| &p.detail);
            let text = Paragraph::new(text.as_str())
                .wrap(Wrap { trim: true })
                .block(block);
            frame.render_widget(text, note);
        }
    }

    fn draw_tokens(&self, frame: &mut Frame, area: Rect, s: &Snapshot) {
        let rows = s.config.tokens.iter().zip(&s.last_seen).map(|(t, seen)| {
            Row::new([
                t.name.clone(),
                ago(t.created_at),
                seen.map_or("없음".into(), ago),
            ])
        });
        let widths = [
            Constraint::Fill(1),
            Constraint::Length(12),
            Constraint::Length(12),
        ];
        let empty = "아직 토큰이 없습니다. n을 눌러 폰에 넣을 토큰을 만드세요";
        let header = ["이름", "만든 때", "마지막 요청"];
        self.table(frame, area, &header, rows.collect(), &widths, empty);
    }

    fn draw_jobs(&self, frame: &mut Frame, area: Rect, s: &Snapshot) {
        let rows = s.jobs.iter().map(|j| {
            let (level, state) = job_state(j);
            Row::new([
                Cell::from(ago(j.created_at)),
                Cell::from(j.id[..j.id.len().min(8)].to_owned()).dim(),
                Cell::from(Line::from(vec![mark(level), state.into()])),
            ])
        });
        let widths = [
            Constraint::Length(12),
            Constraint::Length(8),
            Constraint::Fill(1),
        ];
        let empty = "처리할 녹음이 없습니다. 폰이 보내면 여기에 나옵니다";
        let header = ["올라온 때", "작업", "상태"];
        self.table(frame, area, &header, rows.collect(), &widths, empty);
    }

    /// 고른 줄이 맨 아래에 온다. 접지 않는다.
    fn draw_logs(&self, frame: &mut Frame, area: Rect, s: &Snapshot) {
        if s.logs.is_empty() {
            return draw_empty(frame, area, "아직 로그가 없습니다");
        }
        let height = usize::from(area.height);
        let end = (self.selected + 1).max(height).min(s.logs.len());
        let lines = s.logs[end.saturating_sub(height)..end].iter().map(|l| {
            let style = match l.split(' ').nth(2) {
                Some("ERROR") => color(Level::Error),
                Some("WARN") => color(Level::Warn),
                _ => Style::new(),
            };
            Line::styled(l.as_str(), style)
        });
        frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), area);
    }
}

fn color(level: Level) -> Style {
    match level {
        Level::Ok => Style::new().fg(Color::Green),
        Level::Busy => Style::new().fg(ACCENT),
        Level::Warn => Style::new().fg(Color::Yellow),
        Level::Error => Style::new().fg(Color::Red),
        Level::Off => Style::new().dim(),
    }
}

fn mark(level: Level) -> Span<'static> {
    let symbol = match level {
        Level::Ok => "● ",
        Level::Busy => "◆ ",
        Level::Warn => "▲ ",
        Level::Error => "✕ ",
        Level::Off => "○ ",
    };
    Span::styled(symbol, color(level))
}

fn hints(keys: &[(&'static str, &'static str)]) -> Line<'static> {
    let spans = keys.iter().flat_map(|(key, label)| {
        [
            format!(" {key} ").fg(ACCENT).bold(),
            format!("{label} ").dim(),
        ]
    });
    spans.collect::<Vec<_>>().into()
}

fn bar(done: f64, width: usize) -> String {
    let full = (done.clamp(0.0, 1.0) * width as f64).round() as usize;
    format!("{}{}", "█".repeat(full), "░".repeat(width - full))
}

fn draw_empty(frame: &mut Frame, area: Rect, text: &str) {
    let [area] = Layout::vertical([Constraint::Length(2)])
        .flex(Flex::Center)
        .areas(area);
    let text = Paragraph::new(text)
        .wrap(Wrap { trim: true })
        .centered()
        .dim();
    frame.render_widget(text, area);
}

fn draw_popup(frame: &mut Frame, popup: &Popup, error: &str) {
    let hint_line = |hint: &str| {
        if error.is_empty() {
            Line::from(hint.to_owned()).dim()
        } else {
            Line::from(vec![
                mark(Level::Warn),
                Span::styled(error.to_owned(), color(Level::Warn)),
            ])
        }
    };
    let area = frame.area();
    let width = area.width.min(72);
    let inside = width.saturating_sub(4);
    let (title, lines, keys, tone, cursor) = match popup {
        Popup::Input {
            title, hint, text, ..
        } => {
            // 길면 커서가 있는 끝쪽을 보인다.
            let mut shown = text.as_str();
            while Span::raw(shown).width() >= usize::from(inside) {
                shown = &shown[shown.chars().next().map_or(0, char::len_utf8)..];
            }
            let cursor = Span::raw(shown).width() as u16;
            let lines = vec![
                Line::from(shown.to_owned()).underlined(),
                Line::default(),
                hint_line(hint),
            ];
            let keys = vec![("Enter", "확인"), ("Esc", "취소")];
            (*title, lines, keys, Style::new().fg(ACCENT), Some(cursor))
        }
        Popup::Confirm(text, _) => {
            let keys = vec![("y", "예"), ("Esc", "아니요")];
            let lines = vec![text.clone().into()];
            ("확인", lines, keys, color(Level::Error), None)
        }
        Popup::Token(token) => {
            let lines = vec![
                token.clone().bold().into(),
                Line::default(),
                "지금만 볼 수 있습니다. 폰의 처리 구성에 옮긴 뒤 닫으세요".into(),
            ];
            let keys = vec![("Enter", "옮겼습니다. 닫기")];
            ("새 토큰", lines, keys, Style::new().fg(ACCENT), None)
        }
        Popup::About { version, build } => {
            let known = |build: &str| match build {
                "" => "알 수 없음".to_owned(),
                build => build.to_owned(),
            };
            let mut lines = vec![
                "LibreOmi 서버".bold().into(),
                Line::from("녹음을 이 컴퓨터에서 전사하고 요약합니다").dim(),
                Line::default(),
                pair("버전", vec![version.clone().fg(ACCENT)]),
                pair("빌드", vec![known(build).fg(ACCENT)]),
            ];
            // 새 파일로 바꾸고 서비스를 다시 띄우지 않으면 옛 서버에 붙는다.
            if (version.as_str(), build.as_str()) != (VERSION, BUILD) {
                lines.push(pair(
                    "이 화면",
                    vec![format!("{VERSION}, {}", known(BUILD)).into()],
                ));
                lines.push(Line::from(vec![
                    mark(Level::Warn),
                    Span::styled(
                        "서버와 화면의 빌드가 다릅니다. 서비스를 다시 시작하세요",
                        color(Level::Warn),
                    ),
                ]));
            }
            (
                "정보",
                lines,
                vec![("Esc", "닫기")],
                Style::new().fg(ACCENT),
                None,
            )
        }
    };
    // 줄 수는 전각 낱말의 줄바꿈 때문에 넉넉히 잡는다.
    let height = match popup {
        Popup::Input { .. } => 5,
        Popup::About { .. } => lines.len() as u16 + 2,
        _ => 7,
    };
    let height = area.height.min(height);
    let text = Paragraph::new(lines).wrap(Wrap { trim: false });
    let [area] = Layout::horizontal([Constraint::Length(width)])
        .flex(Flex::Center)
        .areas(area);
    let [area] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(area);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(tone)
        .title(format!(" {title} ").bold())
        .title_bottom(hints(&keys));
    let inner = block.inner(area).inner(Margin::new(1, 0));
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    frame.render_widget(text, inner);
    if let Some(x) = cursor {
        frame.set_cursor_position(Position::new(inner.x + x, inner.y));
    }
}

fn draw_status(frame: &mut Frame, area: Rect, s: &Snapshot) {
    let wide = area.width >= 96;
    // 낮은 창에서는 제목과 빈 줄을 빼고 한 줄씩만 쓴다.
    let short = area.height < 18;
    let role = |name: &'static str, level, status: &RoleStatus| {
        let model = status.model.as_deref();
        let name_of = |id: &str| s.models.iter().find(|m| m.id == id).map(|m| m.name.clone());
        let shown = model.map(|id| name_of(id).unwrap_or(id.into()));
        let shown = vec![mark(level), shown.unwrap_or("고르지 않음".into()).into()];
        if short {
            let detail = status.detail.clone().dim();
            return vec![pair(name, shown), pair("", vec![detail])];
        }
        vec![
            heading(name),
            Line::from(shown),
            Line::from(format!("  {}", status.detail)).dim(),
            Line::default(),
        ]
    };
    let stt = role("전사", s.stt_level, &s.stt);
    let llm = role("요약", s.llm_level, &s.llm);
    let mut rest = Vec::new();
    let (roles, below) = if wide && !short {
        let [top, below] =
            Layout::vertical([Constraint::Length(5), Constraint::Fill(1)]).areas(area);
        (
            Layout::horizontal([Constraint::Fill(1); 2])
                .spacing(2)
                .split(top)
                .to_vec(),
            below,
        )
    } else {
        (Vec::new(), area)
    };
    if let [left, right] = roles[..] {
        let paragraph = |lines| Paragraph::new(lines).wrap(Wrap { trim: false });
        frame.render_widget(paragraph(stt), left);
        frame.render_widget(paragraph(llm), right);
    } else {
        rest.extend(stt);
        rest.extend(llm);
    }

    let listen = s.config.listen;
    if !short {
        rest.push(heading("접속"));
    }
    let mut address = vec![format!("http://{listen}").into()];
    if s.listen_error.is_some() {
        address = vec![
            mark(Level::Error),
            Span::styled(format!("{listen}을 열지 못함"), color(Level::Error)),
        ];
    }
    rest.push(pair("주소", address));
    if !listen.ip().is_loopback() {
        let warning = "다른 기기에 열려 있고 암호화하지 않습니다. 사설망에서만 쓰세요";
        rest.push(pair(
            "",
            vec![mark(Level::Warn), Span::styled(warning, color(Level::Warn))],
        ));
    }
    let users = if s.config.users.is_empty() {
        "확인하지 않음 (토큰만)".into()
    } else {
        s.config.users.join(", ")
    };
    rest.push(pair("사용자", vec![users.into()]));
    let (level, web) = if s.config.web {
        (Level::Ok, "켜짐. tailscale serve 주소 뒤에 /admin")
    } else {
        (Level::Off, "꺼짐")
    };
    rest.push(pair("웹 관리", vec![mark(level), web.into()]));
    let seen = s.last_seen.iter().flatten().max();
    let count = |status| s.jobs.iter().filter(|j| j.status == status).count();
    let failed = count(Status::Failed);
    let failed = Span::styled(
        format!("실패 {failed}"),
        if failed > 0 {
            color(Level::Error)
        } else {
            Style::new()
        },
    );
    if !short {
        rest.extend([Line::default(), heading("지금")]);
    }
    rest.extend([
        pair(
            "대기열",
            vec![
                format!(
                    "대기 {}, 전사 중 {}, ",
                    count(Status::Queued),
                    count(Status::Running)
                )
                .into(),
                failed,
            ],
        ),
        pair("실시간", vec![format!("{}대 연결", s.live).into()]),
        pair(
            "폰",
            vec![
                format!(
                    "토큰 {}개, 마지막 요청 {}",
                    s.config.tokens.len(),
                    seen.map_or("없음".into(), |at| ago(*at))
                )
                .into(),
            ],
        ),
        pair("버전", vec![s.version.clone().into()]),
    ]);
    frame.render_widget(Paragraph::new(rest), below);
}

fn heading(text: &'static str) -> Line<'static> {
    text.fg(ACCENT).bold().into()
}

/// 이름을 전각 너비로 맞춘 한 줄.
fn pair(name: &'static str, value: Vec<Span<'static>>) -> Line<'static> {
    let pad = 10usize.saturating_sub(Span::raw(name).width());
    let mut line = Line::from(format!("{name}{}", " ".repeat(pad)).dim());
    line.extend(value);
    line
}

fn chosen(s: &Snapshot, model: &ModelRow) -> bool {
    let id = Some(&model.id);
    match model.role {
        None => s.active_runtime.as_ref() == id,
        Some(_) => s.config.stt_model.as_ref() == id || s.config.llm_model.as_ref() == id,
    }
}

fn model_action(s: &Snapshot, model: &ModelRow) -> Option<&'static str> {
    let busy = s.download.as_ref().is_some_and(|d| d.active);
    match model {
        m if !m.installed && m.size == 0 => Some("설치 방법"),
        m if !m.installed => (!busy).then_some("받기"),
        m if m.role.is_none() => (!chosen(s, m)).then_some("쓰기"),
        m if chosen(s, m) => Some("끄기"),
        _ => Some("쓰기"),
    }
}

fn model_state(s: &Snapshot, m: &ModelRow) -> (Level, String) {
    match &s.download {
        Some(p) if p.id == m.id && p.active => {
            let done = p.done as f64 / p.total.max(1) as f64;
            let text = format!("{} {} {:.0}%", p.detail, bar(done, 8), done * 100.0);
            (Level::Busy, text)
        }
        Some(p) if p.id == m.id && !m.installed => (Level::Warn, "받다 멈춤".into()),
        _ if chosen(s, m) => (Level::Ok, "쓰는 중".into()),
        _ if m.installed => (Level::Off, "쓸 수 있음".into()),
        _ if m.size == 0 => (Level::Off, "설치 필요".into()),
        _ => (Level::Off, "받지 않음".into()),
    }
}

fn job_state(job: &JobRow) -> (Level, String) {
    match job.status {
        Status::Queued => (Level::Off, "대기".into()),
        Status::Running => {
            let done = f64::from(job.progress);
            let text = format!("전사 중 {} {:.0}%", bar(done, 12), done * 100.0);
            (Level::Busy, text)
        }
        Status::Done => (Level::Ok, "끝남. 폰이 가져가기를 기다림".into()),
        Status::Failed => {
            let error = job.error.as_deref().unwrap_or_default();
            (Level::Error, format!("실패 {error}"))
        }
    }
}

/// 하루 안이면 얼마나 지났는지, 넘으면 날짜.
fn ago(ms: i64) -> String {
    let now = jiff::Timestamp::now().as_millisecond();
    match (now - ms) / 60_000 {
        ..1 => "방금".into(),
        minutes @ 1..60 => format!("{minutes}분 전"),
        minutes @ 60..1440 => format!("{}시간 전", minutes / 60),
        _ => jiff::Timestamp::from_millisecond(ms)
            .map(|t| {
                t.to_zoned_datetime(jiff::tz::TimeZone::system())
                    .strftime("%y-%m-%d")
                    .to_string()
            })
            .unwrap_or_default(),
    }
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
            note: "설명".into(),
            size: 2_000_000_000,
            role,
            installed,
        };
        Snapshot {
            version: VERSION.into(),
            build: BUILD.into(),
            health: Health {
                level: Level::Ok,
                text: "폰에서 쓸 수 있습니다".into(),
            },
            stt_level: Level::Ok,
            llm_level: Level::Off,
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
            active_runtime: None,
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
            secrets: Default::default(),
            queue: Default::default(),
            cloud_enabled: false,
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
        sized(app, 100, 24)
    }

    fn sized(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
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
            ("2", "받는중██░░░░░░25%"),
            ("3", "내폰"),
            ("4", "전사중██████░░░░░░50%"),
            ("5", "줄99"),
        ] {
            press(&mut app, &typed(tab));
            assert!(screen(&app).contains(want), "{tab}: {}", screen(&app));
        }
        app.receive(Err(io::ErrorKind::ConnectionRefused.into()));
        assert!(screen(&app).contains("서버와끊겼습니다"));
    }

    #[test]
    fn every_size_keeps_the_state_and_the_keys() {
        let mut app = app(false);
        for (width, height) in [(60, 16), (80, 24), (120, 40)] {
            for (tab, state, key) in [
                ("1", "모델stt", "a주소"),
                ("2", "쓰는중", "Enter끄기"),
                ("3", "마지막요청", "d폐기"),
                ("4", "50%", "d지우기"),
                ("5", "줄99", "↑↓넘기기"),
            ] {
                press(&mut app, &typed(tab));
                let screen = sized(&app, width, height);
                for want in ["폰에서쓸수있습니다", state, key, "q닫기"] {
                    assert!(
                        screen.contains(want),
                        "{width}×{height} {tab} {want}: {screen}"
                    );
                }
            }
        }
        press(&mut app, &typed("1"));
        let small = sized(&app, 60, 16);
        for want in ["http://127.0.0.1:7443", "전사중1", "토큰1개"] {
            assert!(small.contains(want), "{want}: {small}");
        }
        assert!(sized(&app, 40, 10).contains("넓히세요"));
    }

    #[test]
    fn keys_that_do_nothing_are_hidden() {
        let mut app = app(false);
        press(&mut app, &typed("2"));
        // 다른 것을 받는 동안에는 받기를 권하지 않는다.
        press(&mut app, &[KeyCode::Down]);
        let shown = screen(&app);
        assert!(shown.contains("c받기취소") && !shown.contains("Enter"));
        app.snapshot.as_mut().unwrap().config.tokens.clear();
        press(&mut app, &typed("3"));
        let shown = screen(&app);
        assert!(shown.contains("n만들기") && !shown.contains("d폐기"));
    }

    #[test]
    fn logs_scroll_and_follow_the_newest() {
        let mut app = app(false);
        press(&mut app, &typed("5"));
        press(&mut app, &[KeyCode::PageUp; 3]);
        assert!(screen(&app).contains("줄69") && !screen(&app).contains("줄70"));
        press(&mut app, &[KeyCode::PageDown; 4]);
        let mut next = snapshot();
        next.logs.push("새 줄".into());
        app.receive(Ok(Reply {
            snapshot: Some(next),
            ..Reply::default()
        }));
        assert!(screen(&app).contains("새줄"));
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
    fn about_names_the_build_and_warns_when_the_service_is_another() {
        let mut app = app(false);
        press(&mut app, &typed("i"));
        let shown = sized(&app, 60, 16);
        assert!(shown.contains(VERSION) && shown.contains(&BUILD.replace(' ', "")));
        assert!(!shown.contains("다릅니다"), "{shown}");
        press(&mut app, &[KeyCode::Esc]);

        app.snapshot.as_mut().unwrap().build = "0ld0ld00, 2026-01-01".into();
        press(&mut app, &typed("i"));
        let shown = sized(&app, 60, 16);
        assert!(
            shown.contains("0ld0ld00,2026-01-01") && shown.contains("다시시작하세요"),
            "{shown}"
        );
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

    #[test]
    fn runtimes_show_active_and_can_switch() {
        let mut app = app(false);
        let snap = app.snapshot.as_mut().unwrap();
        snap.download = None;
        snap.active_runtime = Some("llama.cpp-b13678-cuda-13.5".into());
        snap.models = vec![
            ModelRow {
                id: "llama.cpp-b13678-cuda-13.5".into(),
                name: "llama.cpp b13678 (CUDA 13.5)".into(),
                note: "NVIDIA GPU용".into(),
                size: 683_160_908,
                role: None,
                installed: true,
            },
            ModelRow {
                id: "llama.cpp-b13678-vulkan".into(),
                name: "llama.cpp b13678 (Vulkan)".into(),
                note: "Vulkan GPU용".into(),
                size: 29_505_234,
                role: None,
                installed: true,
            },
            ModelRow {
                id: "llama.cpp-b13678-cpu".into(),
                name: "llama.cpp b13678 (CPU)".into(),
                note: "CPU 전용".into(),
                size: 24_821_060,
                role: None,
                installed: false,
            },
        ];
        press(&mut app, &typed("2"));
        // 이미 쓰고 있는 런타임은 끄기 없이 상태만 "쓰는 중"으로 보인다.
        let shown = sized(&app, 80, 24);
        assert!(shown.contains("llama.cppb13678(CUDA13.5)"));
        assert!(
            shown.contains("쓰는중")
                && !shown.contains("Enter쓰기")
                && !shown.contains("Enter끄기")
        );
        // 다른 설치된 런타임으로 옮기면 Enter 쓰기로 전환할 수 있다.
        press(&mut app, &[KeyCode::Down]);
        let shown = sized(&app, 80, 24);
        assert!(shown.contains("Enter쓰기"));
        assert_eq!(
            press(&mut app, &[KeyCode::Enter]),
            Some(Command::ToggleModel("llama.cpp-b13678-vulkan".into()))
        );
        // 설치되지 않은 런타임은 Enter 받기다.
        press(&mut app, &[KeyCode::Down]);
        assert!(sized(&app, 80, 24).contains("Enter받기"));
    }
}
