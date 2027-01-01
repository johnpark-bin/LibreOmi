//! 관리 화면. 상태를 갖지 않고 관리 소켓에서 받은 스냅샷을 그린다. 기준: docs/14-server-ui-guide.md.

use std::{
    borrow::Cow,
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

use weft_core::settings::{
    CustomHeader, DIARIZATION_EMBEDDING_CAMPPLUS, DIARIZATION_EMBEDDING_TITANET,
    OPENCODE_GO_BASE_URL, OPENCODE_GO_SESSION_HEADER, OPENCODE_GO_SESSION_VALUE,
    OnDeviceModelOptions, clamp_llm_context_size, clamp_qwen_chunk_seconds,
    normalize_diarization_embedding, opencode_go_header, validate_custom_header,
};

use crate::{
    BUILD, VERSION, acp,
    admin::{Command, CustomHeaderView, Health, JobRow, Level, ModelRow, Reply, Snapshot, request},
    config::{
        Config, LlmProvider, SecretKey, SecretsStatus, SttProvider, custom_header_error_message,
    },
    infer::RoleStatus,
    models::{self, ModelGroup, RuntimeKind, gb},
    queue::Status,
};

const TABS: [&str; 6] = ["상태", "모델", "토큰", "대기열", "로그", "경로"];
const REFRESH: Duration = Duration::from_millis(700);
const LOGS: usize = 4;
const ROUTING: usize = 5;
const PAGE: usize = 10;
/// Catppuccin Mauve 보라 강조에 대응하는 터미널 16색(사용자 터미널 테마·NO_COLOR 존중).
const ACCENT: Color = Color::Magenta;
/// 이보다 작으면 줄이 깨진다.
const SMALLEST: (u16, u16) = (60, 16);

type SubmitFn = Box<dyn Fn(&str, &Snapshot) -> Result<Option<Command>, String>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoutingRow {
    SttPrimary,
    SttFallbacks,
    GeminiSttModel,
    DeepgramModel,
    LlmPrimary,
    LlmFallbacks,
    OpenaiModel,
    GeminiLlmModel,
    AnthropicModel,
    CustomLlmUrl,
    CustomLlmModel,
    CustomPresetOpenCodeGo,
    CustomHeader(usize),
    CustomHeaderAdd,
    AcpModel,
    MaxQueuedJobs,
    MaxPendingAudioMinutes,
    Secret(SecretKey),
}

enum Popup {
    Input {
        title: &'static str,
        hint: Cow<'static, str>,
        text: String,
        masked: bool,
        trim_input: bool,
        submit: SubmitFn,
    },
    /// `None`은 화면을 끝낸다.
    Confirm(String, Option<Command>),
    /// 다시 볼 수 없는 토큰. 다른 키로 실수로 닫히지 않게 Enter만 받는다.
    Token(String),
    /// 떠 있는 서버의 버전과 빌드.
    About { version: String, build: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelFilter {
    All,
    Stt,
    Llm,
    Diarization,
}

impl ModelFilter {
    fn next(self) -> Self {
        match self {
            Self::All => Self::Stt,
            Self::Stt => Self::Llm,
            Self::Llm => Self::Diarization,
            Self::Diarization => Self::All,
        }
    }

    fn matches(self, group: ModelGroup) -> bool {
        match self {
            Self::All => true,
            Self::Stt => group == ModelGroup::Stt,
            Self::Llm => group == ModelGroup::Llm,
            Self::Diarization => group == ModelGroup::Diarization,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelOptField {
    Language(&'static str),
    Threads(&'static str),
    UsePunct,
    UseItn(&'static str),
    ChunkSeconds,
    Hotwords,
    LatencyMs,
    DisableThinking,
    UseGpu,
    ContextSize,
    DiarEnabled,
    DiarEmbedding,
    DiarThreshold,
    DiarMaxSpeakers,
    DiarThreads,
}

struct App {
    /// 이 프로세스가 서버도 돌린다.
    embedded: bool,
    snapshot: Option<Snapshot>,
    connected: bool,
    message: String,
    tab: usize,
    selected: usize,
    model_filter: ModelFilter,
    model_options_open: bool,
    model_option_selected: usize,
    popup: Option<Popup>,
    /// `NO_COLOR` 환경 변수가 설정됐을 때 색을 끈다(속성과 기호는 유지).
    no_color: bool,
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
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        Self {
            embedded,
            snapshot: None,
            connected: true,
            message: String::new(),
            tab: 0,
            selected: 0,
            model_filter: ModelFilter::All,
            model_options_open: false,
            model_option_selected: 0,
            popup: None,
            no_color,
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
        if self.tab == 1 && self.model_options_open {
            return selected_model(s, self.model_filter, self.selected)
                .and_then(|m| m.option_key.as_deref())
                .map_or(0, |k| model_option_fields(k).len());
        }
        [
            0,
            filtered_models(s, self.model_filter).len(),
            s.config.tokens.len(),
            s.jobs.len(),
            s.logs.len(),
            routing_rows(s).len(),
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
                    masked,
                    trim_input,
                    submit,
                },
                code,
            ) => {
                match code {
                    KeyCode::Enter => {
                        let submitted = if trim_input {
                            text.trim()
                        } else {
                            text.as_str()
                        };
                        let result = match self.snapshot.as_ref() {
                            Some(s) => submit(submitted, s),
                            None => Err("서버 상태를 아직 받지 못했습니다".into()),
                        };
                        match result {
                            Ok(Some(command)) => return Some(command),
                            Ok(None) => return None,
                            Err(error) => self.message = error,
                        }
                    }
                    _ if self.edit(&mut text, code) => self.message.clear(),
                    _ => {}
                }
                self.popup = Some(Popup::Input {
                    title,
                    hint,
                    text,
                    masked,
                    trim_input,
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
            KeyCode::Char(c @ '1'..='6') => self.open_tab(c as usize - '1' as usize),
            KeyCode::Up | KeyCode::Char('k') => {
                if self.tab == 1 && self.model_options_open {
                    self.model_option_selected = self.model_option_selected.saturating_sub(1);
                } else {
                    self.selected = self.selected.saturating_sub(1);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.tab == 1 && self.model_options_open {
                    self.model_option_selected = (self.model_option_selected + 1).min(last);
                } else {
                    self.selected = (self.selected + 1).min(last);
                }
            }
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(PAGE),
            KeyCode::PageDown => self.selected = (self.selected + PAGE).min(last),
            code => return self.tab_key(code),
        }
        None
    }

    fn open_tab(&mut self, tab: usize) {
        self.tab = tab;
        self.model_options_open = false;
        self.model_option_selected = 0;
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
                    hint: Cow::Borrowed("이 컴퓨터만 127.0.0.1:7443, 모든 망 0.0.0.0:7443"),
                    text: s.config.listen.to_string(),
                    masked: false,
                    trim_input: true,
                    submit: Box::new(|text, _| {
                        text.parse()
                            .map(|addr| Some(Command::Listen(addr)))
                            .map_err(|_| "IP:포트 형식으로 적으세요".into())
                    }),
                });
            }
            (0, KeyCode::Char('u')) => {
                self.popup = Some(Popup::Input {
                    title: "받아 줄 Tailscale 로그인",
                    hint: Cow::Borrowed("쉼표로 나눕니다. 비우면 토큰만 확인합니다"),
                    text: s.config.users.join(", "),
                    masked: false,
                    trim_input: true,
                    submit: Box::new(|text, _| {
                        let users = text.split(',').map(str::trim).filter(|u| !u.is_empty());
                        Ok(Some(Command::Users(users.map(str::to_owned).collect())))
                    }),
                });
            }
            (0, KeyCode::Char('w')) => return Some(Command::Web(!s.config.web)),
            (1, KeyCode::Esc) if self.model_options_open => {
                self.model_options_open = false;
                self.model_option_selected = 0;
                self.message.clear();
            }
            (1, KeyCode::Char('f')) if !self.model_options_open => {
                self.model_filter = self.model_filter.next();
                self.selected = 0;
                self.model_option_selected = 0;
            }
            (1, KeyCode::Char('o')) if !self.model_options_open => {
                if selected_model(s, self.model_filter, self.selected)
                    .is_some_and(|m| m.option_key.is_some())
                {
                    self.model_options_open = true;
                    self.model_option_selected = 0;
                }
            }
            (1, KeyCode::Enter) if self.model_options_open => match self.model_option_enter(s) {
                Some(Ok(popup)) => self.popup = Some(popup),
                Some(Err(command)) => return Some(command),
                None => {}
            },
            (1, KeyCode::Enter) => {
                let model = selected_model(s, self.model_filter, self.selected)?;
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
                    hint: Cow::Borrowed("어느 폰의 것인지 알아볼 이름. 예: 내 폰"),
                    text: String::new(),
                    masked: false,
                    trim_input: true,
                    submit: Box::new(|text, _| match text {
                        "" => Err("이름을 적으세요".into()),
                        name => Ok(Some(Command::IssueToken(name.into()))),
                    }),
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
            (ROUTING, KeyCode::Enter) => match self.routing_enter(s) {
                Some(Ok(popup)) => self.popup = Some(popup),
                Some(Err(command)) => return Some(command),
                None => {}
            },
            (ROUTING, KeyCode::Char('d')) => match routing_rows(s).get(self.selected).copied() {
                Some(RoutingRow::CustomHeader(index)) => {
                    if let Some(header) = s.custom_llm_header_views.get(index) {
                        let mut next = draft_headers(s);
                        next.remove(index);
                        let cmd = llm_command(&s.config, s.config.llm_primary, None, |cmd, _| {
                            if let Command::SetLlmRouting { custom_headers, .. } = cmd {
                                *custom_headers = Some(next);
                            }
                        });
                        self.popup = Some(Popup::Confirm(
                            format!("'{}' 커스텀 헤더를 삭제할까요?", header.name),
                            Some(cmd),
                        ));
                    }
                }
                Some(RoutingRow::Secret(key)) if secret_configured(s.secrets, key) => {
                    self.popup = Some(Popup::Confirm(
                        format!(
                            "'{}' API 키를 삭제할까요? 이 키를 쓰는 클라우드 경로는 동작하지 않습니다.",
                            key.as_str()
                        ),
                        Some(Command::SetSecret { key, value: None }),
                    ));
                }
                _ => {}
            },
            _ => {}
        }
        None
    }

    fn routing_enter(&self, s: &Snapshot) -> Option<Result<Popup, Command>> {
        let cfg = &s.config;
        let input = |title, hint: Cow<'static, str>, text, masked, trim_input, submit: SubmitFn| {
            Popup::Input {
                title,
                hint,
                text,
                masked,
                trim_input,
                submit,
            }
        };
        let list = |items: &[String]| items.join(", ");
        let stt_fb: Vec<String> = cfg
            .stt_fallbacks
            .iter()
            .map(|p| p.as_str().into())
            .collect();
        let llm_fb: Vec<String> = cfg
            .llm_fallbacks
            .iter()
            .map(|p| p.as_str().into())
            .collect();
        let row = routing_rows(s).get(self.selected).copied()?;
        Some(Ok(match row {
            RoutingRow::SttPrimary => {
                return Some(Err(stt_command(
                    cfg,
                    next_stt(cfg.stt_primary),
                    None,
                    None,
                    None,
                )));
            }
            RoutingRow::SttFallbacks => input(
                "전사 Fallback (순서대로)",
                Cow::Borrowed("쉼표 구분: local, gemini, deepgram (비우면 없음)"),
                list(&stt_fb),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    let fallbacks = parse_stt_list(text)?;
                    Ok(Some(stt_command(
                        c,
                        c.stt_primary,
                        Some(fallbacks),
                        None,
                        None,
                    )))
                }),
            ),
            RoutingRow::GeminiSttModel => input(
                "Gemini 전사 모델",
                Cow::Borrowed("비우면 기본값 (gemini-transcribe-1)"),
                cfg.gemini_stt_model.clone().unwrap_or_default(),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    Ok(Some(stt_command(
                        c,
                        c.stt_primary,
                        None,
                        Some(opt(text)),
                        None,
                    )))
                }),
            ),
            RoutingRow::DeepgramModel => input(
                "Deepgram 모델",
                Cow::Borrowed("비우면 기본값 (nova-3)"),
                cfg.deepgram_model.clone().unwrap_or_default(),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    Ok(Some(stt_command(
                        c,
                        c.stt_primary,
                        None,
                        None,
                        Some(opt(text)),
                    )))
                }),
            ),
            RoutingRow::LlmPrimary => {
                return Some(Err(llm_command(
                    cfg,
                    next_llm(cfg.llm_primary),
                    None,
                    |_, _| {},
                )));
            }
            RoutingRow::LlmFallbacks => input(
                "요약 Fallback (순서대로)",
                Cow::Borrowed("local, acp, openai, gemini, anthropic, custom (비우면 없음)"),
                list(&llm_fb),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    let fallbacks = parse_llm_list(text)?;
                    Ok(Some(llm_command(
                        c,
                        c.llm_primary,
                        Some(fallbacks),
                        |_, _| {},
                    )))
                }),
            ),
            RoutingRow::OpenaiModel => input(
                "OpenAI 모델",
                Cow::Borrowed("비우면 기본값 (gpt-6-luna)"),
                cfg.openai_model.clone().unwrap_or_default(),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    Ok(Some(llm_command(c, c.llm_primary, None, |cmd, _| {
                        if let Command::SetLlmRouting { openai_model, .. } = cmd {
                            *openai_model = opt(text);
                        }
                    })))
                }),
            ),
            RoutingRow::GeminiLlmModel => input(
                "Gemini 요약 모델",
                Cow::Borrowed("비우면 기본값 (gemini-3.5-flash-lite)"),
                cfg.gemini_llm_model.clone().unwrap_or_default(),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    Ok(Some(llm_command(c, c.llm_primary, None, |cmd, _| {
                        if let Command::SetLlmRouting { gemini_model, .. } = cmd {
                            *gemini_model = opt(text);
                        }
                    })))
                }),
            ),
            RoutingRow::AnthropicModel => input(
                "Anthropic 모델",
                Cow::Borrowed("비우면 기본값 (claude-haiku-5-5)"),
                cfg.anthropic_model.clone().unwrap_or_default(),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    Ok(Some(llm_command(c, c.llm_primary, None, |cmd, _| {
                        if let Command::SetLlmRouting {
                            anthropic_model, ..
                        } = cmd
                        {
                            *anthropic_model = opt(text);
                        }
                    })))
                }),
            ),
            RoutingRow::CustomLlmUrl => input(
                "Custom LLM 주소",
                Cow::Borrowed("http:// 또는 https://로 시작 (비우면 해제)"),
                cfg.custom_llm_url.clone().unwrap_or_default(),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    let value = opt(text);
                    if let Some(url) = &value
                        && !(url.starts_with("http://") || url.starts_with("https://"))
                    {
                        return Err("http:// 또는 https://로 시작해야 합니다".into());
                    }
                    Ok(Some(llm_command(c, c.llm_primary, None, |cmd, _| {
                        if let Command::SetLlmRouting { custom_url, .. } = cmd {
                            *custom_url = value.clone();
                        }
                    })))
                }),
            ),
            RoutingRow::CustomLlmModel => input(
                "Custom LLM 모델",
                Cow::Borrowed("OpenAI 호환 엔드포인트 모델명 (비우면 해제)"),
                cfg.custom_llm_model.clone().unwrap_or_default(),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    Ok(Some(llm_command(c, c.llm_primary, None, |cmd, _| {
                        if let Command::SetLlmRouting { custom_model, .. } = cmd {
                            *custom_model = opt(text);
                        }
                    })))
                }),
            ),
            RoutingRow::CustomPresetOpenCodeGo => {
                let next_headers = opencode_go_headers(&draft_headers(s));
                return Some(Err(llm_command(cfg, cfg.llm_primary, None, |cmd, _| {
                    if let Command::SetLlmRouting {
                        custom_url,
                        custom_headers,
                        ..
                    } = cmd
                    {
                        *custom_url = Some(OPENCODE_GO_BASE_URL.to_owned());
                        *custom_headers = Some(next_headers);
                    }
                })));
            }
            RoutingRow::CustomHeader(index) => {
                let existing = s.custom_llm_header_views.get(index)?;
                if existing.public_value == OPENCODE_GO_SESSION_VALUE {
                    input(
                        "커스텀 헤더 편집",
                        Cow::Borrowed("이름: 값 형식. {{session_id}} 치환 지원 (삭제는 d)"),
                        format!("{}: {}", existing.name, existing.public_value),
                        false,
                        false,
                        Box::new(move |text, snap| {
                            let header = parse_header_entry(text)?;
                            let mut next = draft_headers(snap);
                            if index < next.len() {
                                next[index] = header;
                            } else {
                                next.push(header);
                            }
                            Ok(Some(llm_command(
                                &snap.config,
                                snap.config.llm_primary,
                                None,
                                |cmd, _| {
                                    if let Command::SetLlmRouting { custom_headers, .. } = cmd {
                                        *custom_headers = Some(next);
                                    }
                                },
                            )))
                        }),
                    )
                } else {
                    let header_name = existing.name.clone();
                    let hint = format!("{header_name} 새 값 (비우면 유지·취소, 삭제는 d)");
                    input(
                        "커스텀 헤더 값 교체",
                        Cow::Owned(hint),
                        String::new(),
                        true,
                        false,
                        Box::new(move |text, snap| {
                            if text.is_empty() {
                                return Ok(None);
                            }
                            validate_custom_header(&header_name, text)
                                .map_err(|reason| custom_header_error_message(reason).to_owned())?;
                            let mut next = draft_headers(snap);
                            if index < next.len() {
                                next[index].value = text.to_owned();
                            } else {
                                next.push(CustomHeader {
                                    name: header_name.clone(),
                                    value: text.to_owned(),
                                });
                            }
                            Ok(Some(llm_command(
                                &snap.config,
                                snap.config.llm_primary,
                                None,
                                |cmd, _| {
                                    if let Command::SetLlmRouting { custom_headers, .. } = cmd {
                                        *custom_headers = Some(next);
                                    }
                                },
                            )))
                        }),
                    )
                }
            }
            RoutingRow::CustomHeaderAdd => input(
                "커스텀 헤더 추가",
                Cow::Borrowed("이름: 값 형식. {{session_id}} 치환 지원 (예약 헤더 금지)"),
                String::new(),
                false,
                false,
                Box::new(|text, snap| {
                    let header = parse_header_entry(text)?;
                    let mut next = draft_headers(snap);
                    next.push(header);
                    Ok(Some(llm_command(
                        &snap.config,
                        snap.config.llm_primary,
                        None,
                        |cmd, _| {
                            if let Command::SetLlmRouting { custom_headers, .. } = cmd {
                                *custom_headers = Some(next);
                            }
                        },
                    )))
                }),
            ),
            RoutingRow::AcpModel => input(
                "ACP 에이전트",
                Cow::Borrowed("claude-haiku, claude-sonnet, codex, antigravity (비우면 기본)"),
                cfg.acp_model.clone().unwrap_or_default(),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    let value = opt(text);
                    if let Some(id) = &value
                        && acp::find(id).is_none()
                    {
                        return Err(
                            "claude-haiku, claude-sonnet, codex, antigravity 중 하나를 적으세요"
                                .into(),
                        );
                    }
                    Ok(Some(llm_command(c, c.llm_primary, None, |cmd, _| {
                        if let Command::SetLlmRouting { acp_model, .. } = cmd {
                            *acp_model = value.clone();
                        }
                    })))
                }),
            ),
            RoutingRow::MaxQueuedJobs => input(
                "최대 대기 건수",
                Cow::Borrowed("초과 시 503 overloaded. 0 또는 빈 값은 무제한"),
                cfg.max_queued_jobs
                    .map_or_else(String::new, |n| n.to_string()),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    let max_queued_jobs = parse_limit(text)?;
                    Ok(Some(Command::SetOverloadLimits {
                        max_queued_jobs,
                        max_pending_audio_minutes: c.max_pending_audio_minutes,
                    }))
                }),
            ),
            RoutingRow::MaxPendingAudioMinutes => input(
                "최대 대기 오디오(분)",
                Cow::Borrowed("초과 시 503 overloaded. 0 또는 빈 값은 무제한"),
                cfg.max_pending_audio_minutes
                    .map_or_else(String::new, |n| n.to_string()),
                false,
                true,
                Box::new(|text, snap| {
                    let c = &snap.config;
                    let max_pending_audio_minutes = parse_limit(text)?;
                    Ok(Some(Command::SetOverloadLimits {
                        max_queued_jobs: c.max_queued_jobs,
                        max_pending_audio_minutes,
                    }))
                }),
            ),
            RoutingRow::Secret(key) => secret_input(key),
        }))
    }

    fn model_option_enter(&self, s: &Snapshot) -> Option<Result<Popup, Command>> {
        let model = selected_model(s, self.model_filter, self.selected)?;
        let key = model.option_key.as_deref()?;
        let field = *model_option_fields(key).get(self.model_option_selected)?;
        let cfg = &s.config;
        let opts = &cfg.model_options;
        let input = |title, hint: Cow<'static, str>, text, submit: SubmitFn| Popup::Input {
            title,
            hint,
            text,
            masked: false,
            trim_input: true,
            submit,
        };
        Some(match field {
            ModelOptField::Language(section) => {
                let current = match section {
                    "tinyasr" => &opts.tinyasr.language,
                    "sense_voice" => &opts.sense_voice.language,
                    "cohere" => &opts.cohere.language,
                    "qwen_asr" => &opts.qwen_asr.language,
                    _ => &opts.whisper.language,
                };
                Ok(input(
                    "언어 코드",
                    Cow::Borrowed("예: ko, en, ja, zh, auto (비우면 자동)"),
                    current.clone(),
                    Box::new(move |text, snap| {
                        let mut next = snap.config.model_options.clone();
                        match section {
                            "tinyasr" => next.tinyasr.language = text.to_owned(),
                            "sense_voice" => next.sense_voice.language = text.to_owned(),
                            "cohere" => next.cohere.language = text.to_owned(),
                            "qwen_asr" => next.qwen_asr.language = text.to_owned(),
                            _ => next.whisper.language = text.to_owned(),
                        }
                        Ok(Some(Command::SetModelOptions {
                            options: next.normalized(),
                        }))
                    }),
                ))
            }
            ModelOptField::Threads(section) => {
                let current = model_threads(opts, section);
                Ok(input(
                    "스레드 수",
                    Cow::Borrowed("0은 자동, 1~8 사이 정수"),
                    current.to_string(),
                    Box::new(move |text, snap| {
                        let val = parse_u8_range(text, 0, 8, "0~8 사이 정수를 입력하세요")?;
                        let mut next = snap.config.model_options.clone();
                        set_model_threads(&mut next, section, val);
                        Ok(Some(Command::SetModelOptions {
                            options: next.normalized(),
                        }))
                    }),
                ))
            }
            ModelOptField::UsePunct => {
                let mut next = opts.clone();
                next.cohere.use_punct = !next.cohere.use_punct;
                Err(Command::SetModelOptions { options: next })
            }
            ModelOptField::UseItn(section) => {
                let mut next = opts.clone();
                if section == "cohere" {
                    next.cohere.use_itn = !next.cohere.use_itn;
                } else {
                    next.sense_voice.use_itn = !next.sense_voice.use_itn;
                }
                Err(Command::SetModelOptions { options: next })
            }
            ModelOptField::ChunkSeconds => Ok(input(
                "VAD 청크 길이(초)",
                Cow::Borrowed("5~30초 (기본 25초)"),
                opts.qwen_asr.chunk_seconds.to_string(),
                Box::new(|text, snap| {
                    let val = parse_u8_range(text, 5, 30, "5~30 사이 정수를 입력하세요")?;
                    let mut next = snap.config.model_options.clone();
                    next.qwen_asr.chunk_seconds = clamp_qwen_chunk_seconds(val);
                    Ok(Some(Command::SetModelOptions {
                        options: next.normalized(),
                    }))
                }),
            )),
            ModelOptField::Hotwords => Ok(input(
                "용어 힌트 (hotwords)",
                Cow::Borrowed("쉼표로 구분해 입력 (비우면 없음)"),
                opts.qwen_asr.hotwords.clone(),
                Box::new(|text, snap| {
                    let mut next = snap.config.model_options.clone();
                    next.qwen_asr.hotwords = text.to_owned();
                    Ok(Some(Command::SetModelOptions {
                        options: next.normalized(),
                    }))
                }),
            )),
            ModelOptField::LatencyMs => {
                let mut next = opts.clone();
                next.nemotron.latency_ms = match next.nemotron.latency_ms {
                    160 => 320,
                    320 => 560,
                    560 => 1120,
                    _ => 160,
                };
                Err(Command::SetModelOptions { options: next })
            }
            ModelOptField::DisableThinking => {
                let mut next = opts.clone();
                next.llm.disable_thinking = !next.llm.disable_thinking;
                Err(Command::SetModelOptions { options: next })
            }
            ModelOptField::UseGpu => {
                let mut next = opts.clone();
                next.llm.use_gpu = !next.llm.use_gpu;
                Err(Command::SetModelOptions { options: next })
            }
            ModelOptField::ContextSize => Ok(input(
                "컨텍스트 크기",
                Cow::Borrowed("1024~32768 토큰 (기본 8192)"),
                opts.llm.context_size.to_string(),
                Box::new(|text, snap| {
                    let val: u32 = text
                        .parse()
                        .map_err(|_| "1024~32768 사이 정수를 입력하세요".to_owned())?;
                    if !(1_024..=32_768).contains(&val) {
                        return Err("1024~32768 사이 정수를 입력하세요".into());
                    }
                    let mut next = snap.config.model_options.clone();
                    next.llm.context_size = clamp_llm_context_size(val);
                    Ok(Some(Command::SetModelOptions {
                        options: next.normalized(),
                    }))
                }),
            )),
            ModelOptField::DiarEnabled => Err(Command::SetDiarizationConfig {
                enabled: !cfg.diarization_enabled,
                embedding_model: cfg.diarization_embedding_model.clone(),
                threshold: cfg.diarization_threshold,
                max_speakers: cfg.diarization_max_speakers,
                threads: cfg.diarization_threads,
            }),
            ModelOptField::DiarEmbedding => {
                let next_emb = if normalize_diarization_embedding(&cfg.diarization_embedding_model)
                    == DIARIZATION_EMBEDDING_CAMPPLUS
                {
                    DIARIZATION_EMBEDDING_TITANET
                } else {
                    DIARIZATION_EMBEDDING_CAMPPLUS
                };
                Err(Command::SetDiarizationConfig {
                    enabled: cfg.diarization_enabled,
                    embedding_model: next_emb.into(),
                    threshold: cfg.diarization_threshold,
                    max_speakers: cfg.diarization_max_speakers,
                    threads: cfg.diarization_threads,
                })
            }
            ModelOptField::DiarThreshold => Ok(input(
                "화자 구분 임계값",
                Cow::Borrowed("0.1~1.5 실수 (기본 0.5)"),
                format!("{:.2}", cfg.diarization_threshold),
                Box::new(|text, snap| {
                    let val: f32 = text
                        .parse()
                        .map_err(|_| "0.1~1.5 사이 숫자를 입력하세요".to_owned())?;
                    if !val.is_finite() || !(0.1..=1.5).contains(&val) {
                        return Err("0.1~1.5 사이 숫자를 입력하세요".into());
                    }
                    let c = &snap.config;
                    Ok(Some(Command::SetDiarizationConfig {
                        enabled: c.diarization_enabled,
                        embedding_model: c.diarization_embedding_model.clone(),
                        threshold: val,
                        max_speakers: c.diarization_max_speakers,
                        threads: c.diarization_threads,
                    }))
                }),
            )),
            ModelOptField::DiarMaxSpeakers => Ok(input(
                "최대 화자 수",
                Cow::Borrowed("0은 자동 감지, 1~20명"),
                cfg.diarization_max_speakers.to_string(),
                Box::new(|text, snap| {
                    let val = parse_u8_range(text, 0, 20, "0~20 사이 정수를 입력하세요")?;
                    let c = &snap.config;
                    Ok(Some(Command::SetDiarizationConfig {
                        enabled: c.diarization_enabled,
                        embedding_model: c.diarization_embedding_model.clone(),
                        threshold: c.diarization_threshold,
                        max_speakers: val,
                        threads: c.diarization_threads,
                    }))
                }),
            )),
            ModelOptField::DiarThreads => Ok(input(
                "화자 구분 스레드 수",
                Cow::Borrowed("0은 자동, 1~8 사이 정수"),
                cfg.diarization_threads.to_string(),
                Box::new(|text, snap| {
                    let val = parse_u8_range(text, 0, 8, "0~8 사이 정수를 입력하세요")?;
                    let c = &snap.config;
                    Ok(Some(Command::SetDiarizationConfig {
                        enabled: c.diarization_enabled,
                        embedding_model: c.diarization_embedding_model.clone(),
                        threshold: c.diarization_threshold,
                        max_speakers: c.diarization_max_speakers,
                        threads: val,
                    }))
                }),
            )),
        })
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
        if self.no_color {
            for cell in &mut frame.buffer_mut().content {
                cell.fg = Color::Reset;
                cell.bg = Color::Reset;
            }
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
            " Weft 서버  ".fg(ACCENT).bold(),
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
                4 => self.draw_logs(frame, inner, s),
                _ => self.draw_routing(frame, inner, s),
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
            frame.render_widget(hints_fit(&self.keys(), area.width), keys);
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
                    if self.model_options_open {
                        keys.push(("Enter", "편집"));
                        keys.push(("Esc", "목록"));
                    } else {
                        if let Some(model) = selected_model(s, self.model_filter, self.selected) {
                            if let Some(label) = model_action(s, model) {
                                keys.push(("Enter", label));
                            }
                            if model.option_key.is_some() {
                                keys.push(("o", "설정"));
                            }
                        }
                        keys.push(("f", "필터"));
                        if s.download.as_ref().is_some_and(|d| d.active) {
                            keys.push(("c", "받기 취소"));
                        }
                    }
                }
                2 => {
                    keys.push(("n", "만들기"));
                    if self.rows() > 0 {
                        keys.push(("d", "폐기"));
                    }
                }
                3 if self.rows() > 0 => keys.push(("d", "지우기")),
                ROUTING => {
                    let selected = routing_rows(s).get(self.selected).copied();
                    let action = match selected {
                        Some(RoutingRow::SttPrimary | RoutingRow::LlmPrimary) => "전환",
                        Some(RoutingRow::CustomPresetOpenCodeGo) => "프리셋 적용",
                        Some(RoutingRow::CustomHeaderAdd) => "추가",
                        Some(RoutingRow::Secret(_)) => "키 입력",
                        _ => "편집",
                    };
                    keys.push(("Enter", action));
                    match selected {
                        Some(RoutingRow::CustomHeader(_)) => keys.push(("d", "헤더 삭제")),
                        Some(RoutingRow::Secret(key)) if secret_configured(s.secrets, key) => {
                            keys.push(("d", "키 삭제"));
                        }
                        _ => {}
                    }
                }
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
        if self.model_options_open
            && let Some(model) = selected_model(s, self.model_filter, self.selected)
            && let Some(opt_key) = model.option_key.as_deref()
        {
            self.draw_model_options(frame, area, s, model, opt_key);
            return;
        }
        let [filter_area, list, note] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(3),
        ])
        .areas(area);
        let filter_item = |f: ModelFilter, label: &'static str| {
            if self.model_filter == f {
                format!(" [{label}] ").fg(ACCENT).bold()
            } else {
                format!("  {label}  ").dim()
            }
        };
        let mut filter_spans = vec![
            "필터: ".dim(),
            filter_item(ModelFilter::All, "전체"),
            filter_item(ModelFilter::Stt, "전사"),
            filter_item(ModelFilter::Llm, "추론"),
            filter_item(ModelFilter::Diarization, "화자"),
        ];
        if area.width >= 72 && !s.diarization_detail.is_empty() {
            filter_spans.push(" · 화자 구분: ".dim());
            filter_spans.push(Span::styled(
                s.diarization_detail.as_str(),
                if s.diarization_ready {
                    color(Level::Ok)
                } else {
                    Style::new().dim()
                },
            ));
        }
        frame.render_widget(Line::from(filter_spans), filter_area);

        let ordered = filtered_models(s, self.model_filter);
        if ordered.is_empty() {
            draw_empty(frame, list, "모델이 없습니다");
        } else {
            enum VisualRow<'a> {
                Group(&'static str),
                Item(usize, &'a ModelRow),
            }
            let mut visual = Vec::new();
            let mut visual_selected = 0usize;
            let mut last_group = None;
            let show_groups = ordered.len() > 1;
            for (idx, m) in ordered.iter().enumerate() {
                if show_groups && last_group != Some(m.group) {
                    last_group = Some(m.group);
                    visual.push(VisualRow::Group(model_group_title(m.group)));
                }
                if idx == self.selected {
                    visual_selected = visual.len();
                }
                visual.push(VisualRow::Item(idx, m));
            }
            let state_width = if s.download.as_ref().is_some_and(|d| d.active) {
                24u16
            } else if area.width < 68 {
                14u16
            } else {
                20u16
            };
            let role_w = 4u16;
            let size_w = 8u16;
            let gap = 2u16;
            let fixed = role_w + size_w + state_width + gap * 3;
            let name_w = list.width.saturating_sub(fixed).max(6);
            let [hdr_area, body_area] =
                Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(list);
            let col_line = |role: &str, name: &str, size: &str, right: Line<'static>| {
                let mut spans = vec![
                    Span::raw(pad_end(role, usize::from(role_w))),
                    Span::raw("  "),
                    Span::raw(pad_end(name, usize::from(name_w))),
                    Span::raw("  "),
                    Span::raw(pad_start(size, usize::from(size_w))),
                    Span::raw("  "),
                ];
                spans.extend(right.spans);
                Line::from(spans)
            };
            frame.render_widget(
                col_line("용도", "모델", "크기", Line::from("상태")).dim(),
                hdr_area,
            );
            let visible_h = usize::from(body_area.height);
            let scroll = if visual_selected >= visible_h {
                visual_selected + 1 - visible_h
            } else {
                0
            };
            for (row_offset, entry) in visual.iter().skip(scroll).take(visible_h).enumerate() {
                let y = body_area.y + row_offset as u16;
                let row_rect = Rect::new(body_area.x, y, body_area.width, 1);
                match entry {
                    VisualRow::Group(title) => {
                        frame.render_widget(Line::from((*title).fg(ACCENT).bold()), row_rect);
                    }
                    VisualRow::Item(idx, m) => {
                        let role = match m.group {
                            ModelGroup::Stt => "전사",
                            ModelGroup::Llm => "요약",
                            ModelGroup::Diarization => "화자",
                            ModelGroup::Runtime => "실행",
                        };
                        let size = if m.size == 0 { "-".into() } else { gb(m.size) };
                        let (level, state) = model_state(s, m);
                        let mut line = col_line(
                            role,
                            m.name.as_str(),
                            &size,
                            Line::from(vec![mark(level), state.into()]),
                        );
                        if *idx == self.selected {
                            line = line.style(Style::new().reversed());
                        }
                        frame.render_widget(line, row_rect);
                    }
                }
            }
        }
        if let Some(model) = ordered.get(self.selected).copied() {
            let block = Block::new()
                .borders(ratatui::widgets::Borders::TOP)
                .border_style(Style::new().dim());
            let stopped = s
                .download
                .as_ref()
                .filter(|p| p.id == model.id && !p.active && !model.installed);
            let main_note = stopped.map_or(model.note.as_str(), |p| p.detail.as_str());
            let summary = model
                .option_key
                .as_deref()
                .map(|k| format!("설정: {} (o로 편집)", model_options_summary(s, k)));
            let mut lines = vec![Line::from(main_note)];
            if let Some(sum) = summary {
                lines.push(Line::from(sum).dim());
            }
            let text = Paragraph::new(lines).wrap(Wrap { trim: true }).block(block);
            frame.render_widget(text, note);
        }
    }

    fn draw_model_options(
        &self,
        frame: &mut Frame,
        area: Rect,
        s: &Snapshot,
        model: &ModelRow,
        opt_key: &str,
    ) {
        let [head, list] =
            Layout::vertical([Constraint::Length(2), Constraint::Fill(1)]).areas(area);
        let head_lines = vec![
            Line::from(vec![
                "하위 설정 · ".fg(ACCENT).bold(),
                model.name.as_str().bold(),
            ]),
            Line::from(model.note.as_str()).dim(),
        ];
        frame.render_widget(Paragraph::new(head_lines), head);
        let fields = model_option_fields(opt_key);
        let rows: Vec<Row> = fields
            .iter()
            .map(|&field| {
                let (label, value) = format_model_option(s, field);
                Row::new([Cell::from(label), Cell::from(value)])
            })
            .collect();
        let widths = [Constraint::Length(22), Constraint::Fill(1)];
        let table = Table::new(rows, widths)
            .header(Row::new(["항목", "값"]).dim())
            .column_spacing(2)
            .row_highlight_style(Style::new().reversed());
        let mut state = TableState::new().with_selected(self.model_option_selected);
        frame.render_stateful_widget(table, list, &mut state);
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
        let [summary, list] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
        let q = s.queue;
        let max_jobs = s
            .config
            .max_queued_jobs
            .filter(|&n| n > 0)
            .map_or("무제한".into(), |n| format!("{n}건"));
        let max_audio = s
            .config
            .max_pending_audio_minutes
            .filter(|&m| m > 0)
            .map_or("무제한".into(), |m| format!("{m}분"));
        let mut line = Vec::new();
        if q.overloaded {
            line.push(mark(Level::Warn));
            line.push(Span::styled("과부하 · ", color(Level::Warn)));
        }
        let text = if area.width < 64 {
            format!(
                "대기 {}/{max_jobs} · 실행 {} · {}/{max_audio}",
                q.queued,
                q.running,
                format_audio_ms(q.pending_audio_ms)
            )
        } else {
            format!(
                "대기 {} (상한 {max_jobs}) · 실행 {} · 오디오 {} (상한 {max_audio})",
                q.queued,
                q.running,
                format_audio_ms(q.pending_audio_ms)
            )
        };
        line.push(text.dim());
        frame.render_widget(Line::from(line), summary);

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
        self.table(frame, list, &header, rows.collect(), &widths, empty);
    }

    fn draw_routing(&self, frame: &mut Frame, area: Rect, s: &Snapshot) {
        let egress = egress_summary(s.egress);
        let notice_line = if s.cloud_enabled {
            Line::from(vec![
                mark(Level::Warn),
                Span::styled(
                    format!("클라우드 활성: 외부 전송·비용 가능 ({egress})"),
                    color(Level::Warn),
                ),
            ])
        } else if s.egress.llm_uses_acp {
            Line::from(vec![
                mark(Level::Warn),
                Span::styled(
                    format!("ACP 활성: 요약 텍스트 외부 전송 ({egress})"),
                    color(Level::Warn),
                ),
            ])
        } else {
            Line::from(vec![
                mark(Level::Off),
                format!(
                    "로컬 전용: 클라우드 경로를 고르기 전에는 데이터가 밖으로 나가지 않습니다 ({egress})"
                )
                .dim(),
            ])
        };
        let notice_height = wrapped_height(&notice_line, area.width);
        let [notice_area, list] =
            Layout::vertical([Constraint::Length(notice_height), Constraint::Fill(1)]).areas(area);
        let notice = Paragraph::new(notice_line).wrap(Wrap { trim: true });
        frame.render_widget(notice, notice_area);

        let cfg = &s.config;
        let opt_text = |v: &Option<String>, fallback: &str| {
            v.as_deref()
                .filter(|x| !x.is_empty())
                .map_or_else(|| fallback.to_owned(), str::to_owned)
        };
        let stt_fb = if cfg.stt_fallbacks.is_empty() {
            "없음".to_owned()
        } else {
            cfg.stt_fallbacks
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join(" → ")
        };
        let llm_fb = if cfg.llm_fallbacks.is_empty() {
            "없음".to_owned()
        } else {
            cfg.llm_fallbacks
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join(" → ")
        };
        let limit_text = |v: Option<u32>, unit: &str| {
            v.filter(|&n| n > 0)
                .map_or_else(|| "무제한".to_owned(), |n| format!("{n}{unit}"))
        };
        let secret_cell = |configured: bool| {
            if configured {
                Cell::from(Line::from(vec![mark(Level::Ok), "설정됨".into()]))
            } else {
                Cell::from(Line::from(vec![mark(Level::Off), "미설정".into()]))
            }
        };
        let row = |kind: &'static str, name: &'static str, value: Cell<'static>| {
            Row::new([Cell::from(kind).dim(), Cell::from(name), value])
        };
        let rows = routing_rows(s)
            .into_iter()
            .map(|entry| match entry {
                RoutingRow::SttPrimary => row(
                    "전사",
                    "전사 1순위",
                    Cell::from(cfg.stt_primary.as_str().to_owned()),
                ),
                RoutingRow::SttFallbacks => {
                    row("전사", "전사 Fallback", Cell::from(stt_fb.clone()))
                }
                RoutingRow::GeminiSttModel => row(
                    "전사",
                    "Gemini 전사 모델",
                    Cell::from(opt_text(
                        &cfg.gemini_stt_model,
                        "기본 (gemini-transcribe-1)",
                    )),
                ),
                RoutingRow::DeepgramModel => row(
                    "전사",
                    "Deepgram 모델",
                    Cell::from(opt_text(&cfg.deepgram_model, "기본 (nova-3)")),
                ),
                RoutingRow::LlmPrimary => row(
                    "요약",
                    "요약 1순위",
                    Cell::from(cfg.llm_primary.as_str().to_owned()),
                ),
                RoutingRow::LlmFallbacks => {
                    row("요약", "요약 Fallback", Cell::from(llm_fb.clone()))
                }
                RoutingRow::OpenaiModel => row(
                    "요약",
                    "OpenAI 모델",
                    Cell::from(opt_text(&cfg.openai_model, "기본 (gpt-6-luna)")),
                ),
                RoutingRow::GeminiLlmModel => row(
                    "요약",
                    "Gemini 요약 모델",
                    Cell::from(opt_text(
                        &cfg.gemini_llm_model,
                        "기본 (gemini-3.5-flash-lite)",
                    )),
                ),
                RoutingRow::AnthropicModel => row(
                    "요약",
                    "Anthropic 모델",
                    Cell::from(opt_text(&cfg.anthropic_model, "기본 (claude-haiku-5-5)")),
                ),
                RoutingRow::CustomLlmUrl => row(
                    "요약",
                    "Custom LLM 주소",
                    Cell::from(opt_text(&cfg.custom_llm_url, "미설정")),
                ),
                RoutingRow::CustomLlmModel => row(
                    "요약",
                    "Custom LLM 모델",
                    Cell::from(opt_text(&cfg.custom_llm_model, "미설정")),
                ),
                RoutingRow::CustomPresetOpenCodeGo => row(
                    "요약",
                    "OpenCode Go 프리셋",
                    Cell::from("URL·x-opencode-session"),
                ),
                RoutingRow::CustomHeader(index) => {
                    let text = s
                        .custom_llm_header_views
                        .get(index)
                        .map(|h| format!("{}: {}", h.name, format_header_view(h)))
                        .unwrap_or_default();
                    row("헤더", "추가 헤더", Cell::from(text))
                }
                RoutingRow::CustomHeaderAdd => row(
                    "헤더",
                    "커스텀 헤더 추가",
                    Cell::from("이름:값 ({{session_id}})"),
                ),
                RoutingRow::AcpModel => row(
                    "요약",
                    "ACP 에이전트",
                    Cell::from(opt_text(&cfg.acp_model, "기본")),
                ),
                RoutingRow::MaxQueuedJobs => row(
                    "상한",
                    "최대 대기 건수",
                    Cell::from(limit_text(cfg.max_queued_jobs, "건")),
                ),
                RoutingRow::MaxPendingAudioMinutes => row(
                    "상한",
                    "최대 대기 오디오(분)",
                    Cell::from(limit_text(cfg.max_pending_audio_minutes, "분")),
                ),
                RoutingRow::Secret(SecretKey::Gemini) => {
                    row("키", "gemini", secret_cell(s.secrets.gemini))
                }
                RoutingRow::Secret(SecretKey::Deepgram) => {
                    row("키", "deepgram", secret_cell(s.secrets.deepgram))
                }
                RoutingRow::Secret(SecretKey::Openai) => {
                    row("키", "openai", secret_cell(s.secrets.openai))
                }
                RoutingRow::Secret(SecretKey::Anthropic) => {
                    row("키", "anthropic", secret_cell(s.secrets.anthropic))
                }
                RoutingRow::Secret(SecretKey::CustomLlm) => {
                    row("키", "custom_llm", secret_cell(s.secrets.custom_llm))
                }
            })
            .collect();
        let widths = [
            Constraint::Length(4),
            Constraint::Length(20),
            Constraint::Fill(1),
        ];
        let header = ["구분", "항목", "값"];
        self.table(frame, list, &header, rows, &widths, "");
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

fn hints_fit(keys: &[(&'static str, &'static str)], width: u16) -> Line<'static> {
    let full = hints(keys);
    if full.width() <= usize::from(width) {
        return full;
    }
    let compact: Vec<(&'static str, &'static str)> = keys
        .iter()
        .map(|&(k, l)| match (k, l) {
            ("c", "받기 취소") => (k, "취소"),
            ("Tab", "다음 화면") => (k, "다음"),
            ("↑↓", "고르기") => (k, "이동"),
            _ => (k, l),
        })
        .collect();
    let line = hints(&compact);
    if line.width() <= usize::from(width) {
        return line;
    }
    let tight: Vec<Span<'static>> = compact
        .iter()
        .flat_map(|(key, label)| {
            [
                format!("{key} ").fg(ACCENT).bold(),
                format!("{label} ").dim(),
            ]
        })
        .collect();
    Line::from(tight)
}

fn pad_end(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let mut buf = [0u8; 4];
        let w = Span::raw(&*ch.encode_utf8(&mut buf)).width();
        if used + w > width {
            break;
        }
        out.push(ch);
        used += w;
    }
    if used < width {
        out.push_str(&" ".repeat(width - used));
    }
    out
}

fn pad_start(text: &str, width: usize) -> String {
    let w = Span::raw(text).width();
    if w >= width {
        return text.to_owned();
    }
    format!("{}{text}", " ".repeat(width - w))
}

/// 전각·공백 기준 낱말 줄바꿈이 차지하는 줄 수를 보수적으로 센다.
fn wrapped_height(line: &Line<'_>, width: u16) -> u16 {
    let limit = usize::from(width.max(1));
    let mut lines = 1usize;
    let mut col = 0usize;
    let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    for word in text.split(' ') {
        let w = Span::raw(word).width();
        let need = if col == 0 { w } else { 1 + w };
        if col > 0 && col + need > limit {
            lines += 1;
            col = w;
        } else {
            col += need;
        }
    }
    lines.clamp(1, 4) as u16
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
            title,
            hint,
            text,
            masked,
            ..
        } => {
            // 길면 커서가 있는 끝쪽을 보인다. 비밀 키는 마스킹해 원문을 절대 그리지 않는다.
            let mut shown = if *masked {
                "•".repeat(text.chars().count())
            } else {
                text.clone()
            };
            while Span::raw(shown.as_str()).width() >= usize::from(inside) {
                let step = shown.chars().next().map_or(0, char::len_utf8);
                shown.drain(..step);
            }
            let cursor = Span::raw(shown.as_str()).width() as u16;
            let lines = vec![
                Line::from(shown).underlined(),
                Line::default(),
                hint_line(hint.as_ref()),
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
                "Weft 서버".bold().into(),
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
        Popup::Input { .. } => 4 + wrapped_height(&lines[2], inside),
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
    let mut queue_spans = vec![
        format!(
            "대기 {}, 전사 중 {}, ",
            count(Status::Queued),
            count(Status::Running)
        )
        .into(),
        failed,
    ];
    if s.queue.overloaded {
        queue_spans.push(" ".into());
        queue_spans.push(mark(Level::Warn));
        queue_spans.push(Span::styled("과부하", color(Level::Warn)));
    }
    rest.extend([
        pair("대기열", queue_spans),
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
    let egress = egress_summary(s.egress);
    if s.cloud_enabled || s.egress.llm_uses_acp {
        rest.push(pair(
            "외부 전송",
            vec![mark(Level::Warn), Span::styled(egress, color(Level::Warn))],
        ));
    } else if s.egress.local_only_capable {
        rest.push(pair("외부 전송", vec![egress.into()]));
    }
    frame.render_widget(Paragraph::new(rest), below);
}

fn egress_summary(egress: crate::config::EgressStatus) -> String {
    let mut external = Vec::new();
    if egress.stt_uses_external {
        external.push("전사 외부");
    }
    if egress.llm_uses_external {
        external.push("요약 외부");
    }
    if egress.llm_uses_acp {
        external.push("ACP");
    }
    let ext = if external.is_empty() {
        "외부 전송 없음".to_owned()
    } else {
        external.join("·")
    };
    if egress.local_only_capable {
        format!("{ext} · 로컬 전용 지원")
    } else {
        ext
    }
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

fn model_group_title(group: ModelGroup) -> &'static str {
    match group {
        ModelGroup::Stt => "전사 모델 (STT)",
        ModelGroup::Llm => "추론 · 번역 모델 (LLM)",
        ModelGroup::Diarization => "공용 화자 구분 모델 (Diarization)",
        ModelGroup::Runtime => "실행 프로그램 (런타임)",
    }
}

fn filtered_models(s: &Snapshot, filter: ModelFilter) -> Vec<&ModelRow> {
    let mut out = Vec::new();
    for group in [
        ModelGroup::Stt,
        ModelGroup::Llm,
        ModelGroup::Diarization,
        ModelGroup::Runtime,
    ] {
        if !filter.matches(group) {
            continue;
        }
        out.extend(s.models.iter().filter(|m| m.group == group));
    }
    out
}

fn selected_model(s: &Snapshot, filter: ModelFilter, idx: usize) -> Option<&ModelRow> {
    filtered_models(s, filter).get(idx).copied()
}

fn model_option_fields(key: &str) -> &'static [ModelOptField] {
    match key {
        "tinyasr" => &[
            ModelOptField::Language("tinyasr"),
            ModelOptField::Threads("tinyasr"),
        ],
        "sense_voice" => &[
            ModelOptField::Language("sense_voice"),
            ModelOptField::UseItn("sense_voice"),
            ModelOptField::Threads("sense_voice"),
        ],
        "cohere" => &[
            ModelOptField::Language("cohere"),
            ModelOptField::UsePunct,
            ModelOptField::UseItn("cohere"),
            ModelOptField::Threads("cohere"),
        ],
        "qwen_asr" => &[
            ModelOptField::Language("qwen_asr"),
            ModelOptField::ChunkSeconds,
            ModelOptField::Threads("qwen_asr"),
            ModelOptField::Hotwords,
        ],
        "whisper" => &[
            ModelOptField::Language("whisper"),
            ModelOptField::Threads("whisper"),
        ],
        "nemotron" => &[ModelOptField::LatencyMs, ModelOptField::Threads("nemotron")],
        "llm" => &[
            ModelOptField::DisableThinking,
            ModelOptField::UseGpu,
            ModelOptField::ContextSize,
            ModelOptField::Threads("llm"),
        ],
        "diarization" => &[
            ModelOptField::DiarEnabled,
            ModelOptField::DiarEmbedding,
            ModelOptField::DiarThreshold,
            ModelOptField::DiarMaxSpeakers,
            ModelOptField::DiarThreads,
        ],
        _ => &[],
    }
}

fn model_threads(opts: &OnDeviceModelOptions, section: &str) -> u8 {
    match section {
        "tinyasr" => opts.tinyasr.threads,
        "sense_voice" => opts.sense_voice.threads,
        "cohere" => opts.cohere.threads,
        "qwen_asr" => opts.qwen_asr.threads,
        "whisper" => opts.whisper.threads,
        "nemotron" => opts.nemotron.threads,
        _ => opts.llm.threads,
    }
}

fn set_model_threads(opts: &mut OnDeviceModelOptions, section: &str, value: u8) {
    match section {
        "tinyasr" => opts.tinyasr.threads = value,
        "sense_voice" => opts.sense_voice.threads = value,
        "cohere" => opts.cohere.threads = value,
        "qwen_asr" => opts.qwen_asr.threads = value,
        "whisper" => opts.whisper.threads = value,
        "nemotron" => opts.nemotron.threads = value,
        _ => opts.llm.threads = value,
    }
}

fn parse_u8_range(text: &str, min: u8, max: u8, err: &str) -> Result<u8, String> {
    let val: u8 = text.parse().map_err(|_| err.to_owned())?;
    if val < min || val > max {
        return Err(err.to_owned());
    }
    Ok(val)
}

fn on_off(v: bool) -> String {
    if v { "켜짐" } else { "꺼짐" }.into()
}

fn auto_or(v: u8, unit: &str) -> String {
    if v == 0 {
        "자동".into()
    } else {
        format!("{v}{unit}")
    }
}

fn lang_or_auto(s: &str) -> String {
    if s.trim().is_empty() {
        "자동".into()
    } else {
        s.trim().to_owned()
    }
}

fn format_model_option(s: &Snapshot, field: ModelOptField) -> (&'static str, String) {
    let cfg = &s.config;
    let opts = &cfg.model_options;
    match field {
        ModelOptField::Language(sec) => {
            let lang = match sec {
                "tinyasr" => &opts.tinyasr.language,
                "sense_voice" => &opts.sense_voice.language,
                "cohere" => &opts.cohere.language,
                "qwen_asr" => &opts.qwen_asr.language,
                _ => &opts.whisper.language,
            };
            ("언어 코드", lang_or_auto(lang))
        }
        ModelOptField::Threads(sec) => ("스레드 수", auto_or(model_threads(opts, sec), "")),
        ModelOptField::UsePunct => ("문장부호", on_off(opts.cohere.use_punct)),
        ModelOptField::UseItn(sec) => (
            "역텍스트 정규화(ITN)",
            on_off(if sec == "cohere" {
                opts.cohere.use_itn
            } else {
                opts.sense_voice.use_itn
            }),
        ),
        ModelOptField::ChunkSeconds => {
            ("VAD 청크(초)", format!("{}초", opts.qwen_asr.chunk_seconds))
        }
        ModelOptField::Hotwords => (
            "용어 힌트",
            if opts.qwen_asr.hotwords.is_empty() {
                "없음".into()
            } else {
                opts.qwen_asr.hotwords.clone()
            },
        ),
        ModelOptField::LatencyMs => ("스트리밍 지연", format!("{}ms", opts.nemotron.latency_ms)),
        ModelOptField::DisableThinking => ("사고 모드 끄기", on_off(opts.llm.disable_thinking)),
        ModelOptField::UseGpu => ("GPU/Metal 가속", on_off(opts.llm.use_gpu)),
        ModelOptField::ContextSize => ("컨텍스트 크기", format!("{} 토큰", opts.llm.context_size)),
        ModelOptField::DiarEnabled => ("공용 화자 구분", on_off(cfg.diarization_enabled)),
        ModelOptField::DiarEmbedding => (
            "임베딩 모델",
            if normalize_diarization_embedding(&cfg.diarization_embedding_model)
                == DIARIZATION_EMBEDDING_TITANET
            {
                "titanet (NeMo TitaNet)".into()
            } else {
                "campplus (3D-Speaker)".into()
            },
        ),
        ModelOptField::DiarThreshold => (
            "임계값(0.1~1.5)",
            format!("{:.2}", cfg.diarization_threshold),
        ),
        ModelOptField::DiarMaxSpeakers => {
            ("최대 화자 수", auto_or(cfg.diarization_max_speakers, "명"))
        }
        ModelOptField::DiarThreads => ("스레드 수", auto_or(cfg.diarization_threads, "")),
    }
}

fn model_options_summary(s: &Snapshot, opt_key: &str) -> String {
    let opts = &s.config.model_options;
    let c = &s.config;
    match opt_key {
        "tinyasr" => format!(
            "언어 {} · 스레드 {}",
            lang_or_auto(&opts.tinyasr.language),
            auto_or(opts.tinyasr.threads, "")
        ),
        "sense_voice" => format!(
            "언어 {} · ITN {} · 스레드 {}",
            lang_or_auto(&opts.sense_voice.language),
            on_off(opts.sense_voice.use_itn),
            auto_or(opts.sense_voice.threads, "")
        ),
        "cohere" => format!(
            "언어 {} · 문장부호 {} · ITN {} · 스레드 {}",
            lang_or_auto(&opts.cohere.language),
            on_off(opts.cohere.use_punct),
            on_off(opts.cohere.use_itn),
            auto_or(opts.cohere.threads, "")
        ),
        "qwen_asr" => format!(
            "언어 {} · 청크 {}초 · 스레드 {}",
            lang_or_auto(&opts.qwen_asr.language),
            opts.qwen_asr.chunk_seconds,
            auto_or(opts.qwen_asr.threads, "")
        ),
        "whisper" => format!(
            "언어 {} · 스레드 {}",
            lang_or_auto(&opts.whisper.language),
            auto_or(opts.whisper.threads, "")
        ),
        "nemotron" => format!(
            "지연 {}ms · 스레드 {}",
            opts.nemotron.latency_ms,
            auto_or(opts.nemotron.threads, "")
        ),
        "llm" => format!(
            "사고 끄기 {} · GPU {} · 문맥 {} · 스레드 {}",
            on_off(opts.llm.disable_thinking),
            on_off(opts.llm.use_gpu),
            opts.llm.context_size,
            auto_or(opts.llm.threads, "")
        ),
        "diarization" => format!(
            "{} · {} · 임계 {:.2} · 최대 {}",
            on_off(c.diarization_enabled),
            c.diarization_embedding_model,
            c.diarization_threshold,
            auto_or(c.diarization_max_speakers, "명")
        ),
        _ => String::new(),
    }
}

fn chosen(s: &Snapshot, model: &ModelRow) -> bool {
    let id = Some(&model.id);
    match model.group {
        ModelGroup::Diarization => match model.id.as_str() {
            models::PYANNOTE_ID => model.installed && s.config.diarization_enabled,
            models::CAMPPLUS_ID => {
                model.installed
                    && normalize_diarization_embedding(&s.config.diarization_embedding_model)
                        == DIARIZATION_EMBEDDING_CAMPPLUS
            }
            models::TITANET_LARGE_ID => {
                model.installed
                    && normalize_diarization_embedding(&s.config.diarization_embedding_model)
                        == DIARIZATION_EMBEDDING_TITANET
            }
            _ => false,
        },
        ModelGroup::Runtime => {
            if model.runtime_kind == RuntimeKind::SherpaOnnx {
                s.active_sherpa_runtime.as_ref() == id
            } else {
                s.active_runtime.as_ref() == id
            }
        }
        ModelGroup::Stt | ModelGroup::Llm => {
            s.config.stt_model.as_ref() == id || s.config.llm_model.as_ref() == id
        }
    }
}

fn model_action(s: &Snapshot, model: &ModelRow) -> Option<&'static str> {
    let busy = s.download.as_ref().is_some_and(|d| d.active);
    match model {
        m if !m.installed && m.size == 0 => Some("설치 방법"),
        m if !m.installed => (!busy).then_some("받기"),
        m if m.group == ModelGroup::Runtime => (!chosen(s, m)).then_some("쓰기"),
        m if m.id == models::CAMPPLUS_ID || m.id == models::TITANET_LARGE_ID => {
            (!chosen(s, m)).then_some("쓰기")
        }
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

fn format_audio_ms(ms: u64) -> String {
    let total_secs = ms / 1_000;
    if total_secs < 60 {
        return format!("{total_secs}초");
    }
    let minutes = total_secs / 60;
    let secs = total_secs % 60;
    if minutes < 60 {
        return format!("{minutes}분 {secs}초");
    }
    format!("{}시간 {}분", minutes / 60, minutes % 60)
}

fn opt(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn next_stt(current: SttProvider) -> SttProvider {
    match current {
        SttProvider::Local => SttProvider::Gemini,
        SttProvider::Gemini => SttProvider::Deepgram,
        SttProvider::Deepgram => SttProvider::Local,
    }
}

fn next_llm(current: LlmProvider) -> LlmProvider {
    match current {
        LlmProvider::Local => LlmProvider::Acp,
        LlmProvider::Acp => LlmProvider::Openai,
        LlmProvider::Openai => LlmProvider::Gemini,
        LlmProvider::Gemini => LlmProvider::Anthropic,
        LlmProvider::Anthropic => LlmProvider::Custom,
        LlmProvider::Custom => LlmProvider::Local,
    }
}

fn parse_stt_list(text: &str) -> Result<Vec<SttProvider>, String> {
    let mut out = Vec::new();
    for raw in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let provider = match raw.to_ascii_lowercase().as_str() {
            "local" => SttProvider::Local,
            "gemini" => SttProvider::Gemini,
            "deepgram" => SttProvider::Deepgram,
            other => return Err(format!("알 수 없는 전사 공급자: {other}")),
        };
        if !out.contains(&provider) {
            out.push(provider);
        }
    }
    Ok(out)
}

fn parse_llm_list(text: &str) -> Result<Vec<LlmProvider>, String> {
    let mut out = Vec::new();
    for raw in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let provider = match raw.to_ascii_lowercase().as_str() {
            "local" => LlmProvider::Local,
            "acp" => LlmProvider::Acp,
            "openai" => LlmProvider::Openai,
            "gemini" => LlmProvider::Gemini,
            "anthropic" => LlmProvider::Anthropic,
            "custom" => LlmProvider::Custom,
            other => return Err(format!("알 수 없는 요약 공급자: {other}")),
        };
        if !out.contains(&provider) {
            out.push(provider);
        }
    }
    Ok(out)
}

fn parse_limit(text: &str) -> Result<Option<u32>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let value: u32 = trimmed
        .parse()
        .map_err(|_| "0 이상의 정수를 적으세요".to_owned())?;
    Ok((value > 0).then_some(value))
}

fn stt_command(
    cfg: &Config,
    primary: SttProvider,
    fallbacks: Option<Vec<SttProvider>>,
    gemini_model: Option<Option<String>>,
    deepgram_model: Option<Option<String>>,
) -> Command {
    Command::SetSttRouting {
        primary,
        fallbacks: fallbacks.unwrap_or_else(|| cfg.stt_fallbacks.clone()),
        gemini_model: gemini_model.unwrap_or_else(|| cfg.gemini_stt_model.clone()),
        deepgram_model: deepgram_model.unwrap_or_else(|| cfg.deepgram_model.clone()),
    }
}

fn llm_uses_custom(cfg: &Config) -> bool {
    cfg.llm_primary == LlmProvider::Custom || cfg.llm_fallbacks.contains(&LlmProvider::Custom)
}

fn routing_rows(s: &Snapshot) -> Vec<RoutingRow> {
    let cfg = &s.config;
    let mut rows = vec![
        RoutingRow::SttPrimary,
        RoutingRow::SttFallbacks,
        RoutingRow::GeminiSttModel,
        RoutingRow::DeepgramModel,
        RoutingRow::LlmPrimary,
        RoutingRow::LlmFallbacks,
        RoutingRow::OpenaiModel,
        RoutingRow::GeminiLlmModel,
        RoutingRow::AnthropicModel,
    ];
    if llm_uses_custom(cfg) {
        rows.push(RoutingRow::CustomLlmUrl);
        rows.push(RoutingRow::CustomLlmModel);
        rows.push(RoutingRow::CustomPresetOpenCodeGo);
        for index in 0..s.custom_llm_header_views.len() {
            rows.push(RoutingRow::CustomHeader(index));
        }
        rows.push(RoutingRow::CustomHeaderAdd);
    }
    rows.extend([
        RoutingRow::AcpModel,
        RoutingRow::MaxQueuedJobs,
        RoutingRow::MaxPendingAudioMinutes,
        RoutingRow::Secret(SecretKey::Gemini),
        RoutingRow::Secret(SecretKey::Deepgram),
        RoutingRow::Secret(SecretKey::Openai),
        RoutingRow::Secret(SecretKey::Anthropic),
        RoutingRow::Secret(SecretKey::CustomLlm),
    ]);
    rows
}

fn draft_headers(s: &Snapshot) -> Vec<CustomHeader> {
    s.custom_llm_header_views
        .iter()
        .map(|view| CustomHeader {
            name: view.name.clone(),
            value: if view.public_value == OPENCODE_GO_SESSION_VALUE {
                view.public_value.clone()
            } else {
                String::new()
            },
        })
        .collect()
}

fn format_header_view(view: &CustomHeaderView) -> String {
    if view.public_value == OPENCODE_GO_SESSION_VALUE {
        view.public_value.clone()
    } else if view.configured {
        if view.has_session_placeholder {
            "설정됨 ({{session_id}})".to_owned()
        } else {
            "설정됨".to_owned()
        }
    } else {
        "미설정".to_owned()
    }
}

fn opencode_go_headers(existing: &[CustomHeader]) -> Vec<CustomHeader> {
    let mut next = existing.to_vec();
    let preset = opencode_go_header();
    if let Some(slot) = next
        .iter_mut()
        .find(|h| h.name.eq_ignore_ascii_case(OPENCODE_GO_SESSION_HEADER))
    {
        *slot = preset;
    } else {
        next.push(preset);
    }
    next
}

fn parse_header_entry(text: &str) -> Result<CustomHeader, String> {
    let Some((raw_name, raw_value)) = text.split_once(':') else {
        return Err("이름: 값 형식으로 입력하세요".into());
    };
    let name = raw_name.trim();
    let value = raw_value.trim_matches(' ');
    validate_custom_header(name, value)
        .map_err(|reason| custom_header_error_message(reason).to_owned())?;
    Ok(CustomHeader {
        name: name.to_owned(),
        value: value.to_owned(),
    })
}

fn llm_command(
    cfg: &Config,
    primary: LlmProvider,
    fallbacks: Option<Vec<LlmProvider>>,
    mutate: impl FnOnce(&mut Command, &Config),
) -> Command {
    let mut cmd = Command::SetLlmRouting {
        primary,
        fallbacks: fallbacks.unwrap_or_else(|| cfg.llm_fallbacks.clone()),
        openai_model: cfg.openai_model.clone(),
        gemini_model: cfg.gemini_llm_model.clone(),
        anthropic_model: cfg.anthropic_model.clone(),
        custom_url: cfg.custom_llm_url.clone(),
        custom_model: cfg.custom_llm_model.clone(),
        custom_headers: None,
        acp_model: cfg.acp_model.clone(),
    };
    mutate(&mut cmd, cfg);
    cmd
}

fn secret_configured(status: SecretsStatus, key: SecretKey) -> bool {
    match key {
        SecretKey::Gemini => status.gemini,
        SecretKey::Deepgram => status.deepgram,
        SecretKey::Openai => status.openai,
        SecretKey::Anthropic => status.anthropic,
        SecretKey::CustomLlm => status.custom_llm,
    }
}

fn secret_input(key: SecretKey) -> Popup {
    let (title, submit): (&'static str, SubmitFn) = match key {
        SecretKey::Gemini => (
            "gemini API 키",
            Box::new(|text, _| require_secret(SecretKey::Gemini, text)),
        ),
        SecretKey::Deepgram => (
            "deepgram API 키",
            Box::new(|text, _| require_secret(SecretKey::Deepgram, text)),
        ),
        SecretKey::Openai => (
            "openai API 키",
            Box::new(|text, _| require_secret(SecretKey::Openai, text)),
        ),
        SecretKey::Anthropic => (
            "anthropic API 키",
            Box::new(|text, _| require_secret(SecretKey::Anthropic, text)),
        ),
        SecretKey::CustomLlm => (
            "custom_llm API 키",
            Box::new(|text, _| require_secret(SecretKey::CustomLlm, text)),
        ),
    };
    Popup::Input {
        title,
        hint: Cow::Borrowed("입력값은 화면에 표시되지 않습니다. 삭제는 d를 누르세요"),
        text: String::new(),
        masked: true,
        trim_input: true,
        submit,
    }
}

fn require_secret(key: SecretKey, text: &str) -> Result<Option<Command>, String> {
    if text.trim().is_empty() {
        return Err("API 키를 입력하세요. 삭제하려면 d를 누르세요".into());
    }
    Ok(Some(Command::SetSecret {
        key,
        value: Some(text.trim().to_owned()),
    }))
}

#[doc(hidden)]
pub fn render_routing_for_test(
    snapshot: Snapshot,
    width: u16,
    height: u16,
    selected: usize,
    open_popup: bool,
) -> String {
    let mut app = App::new(false);
    app.receive(Ok(Reply {
        snapshot: Some(snapshot),
        ..Reply::default()
    }));
    app.open_tab(ROUTING);
    app.selected = selected.min(app.rows().saturating_sub(1));
    if open_popup {
        let _ = app.key(KeyCode::Enter.into());
    }
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
        .expect("test terminal");
    terminal.draw(|f| app.draw(f)).expect("draw routing");
    terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect()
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
        models::{Progress, Role},
    };

    fn snapshot() -> Snapshot {
        let model = |id: &str, role, installed| ModelRow {
            id: id.into(),
            name: format!("모델 {id}"),
            family: String::new(),
            note: "설명".into(),
            size: 2_000_000_000,
            role,
            group: match role {
                Some(Role::Stt) => ModelGroup::Stt,
                Some(Role::Llm) => ModelGroup::Llm,
                None => ModelGroup::Runtime,
            },
            option_key: None,
            runtime_kind: RuntimeKind::LlamaServer,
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
            active_sherpa_runtime: None,
            diarization_ready: false,
            diarization_detail: String::new(),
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
            egress: crate::config::EgressStatus {
                local_only_capable: true,
                ..Default::default()
            },
            custom_llm_header_views: Vec::new(),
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
                family: "런타임".into(),
                note: "NVIDIA GPU용".into(),
                size: 683_160_908,
                role: None,
                group: ModelGroup::Runtime,
                option_key: None,
                runtime_kind: RuntimeKind::LlamaServer,
                installed: true,
            },
            ModelRow {
                id: "llama.cpp-b13678-vulkan".into(),
                name: "llama.cpp b13678 (Vulkan)".into(),
                family: "런타임".into(),
                note: "Vulkan GPU용".into(),
                size: 29_505_234,
                role: None,
                group: ModelGroup::Runtime,
                option_key: None,
                runtime_kind: RuntimeKind::LlamaServer,
                installed: true,
            },
            ModelRow {
                id: "llama.cpp-b13678-cpu".into(),
                name: "llama.cpp b13678 (CPU)".into(),
                family: "런타임".into(),
                note: "CPU 전용".into(),
                size: 24_821_060,
                role: None,
                group: ModelGroup::Runtime,
                option_key: None,
                runtime_kind: RuntimeKind::LlamaServer,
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

    #[test]
    fn routing_tab_fits_all_sizes_and_shows_cloud_and_overload_warnings() {
        let mut app = app(false);
        {
            let s = app.snapshot.as_mut().unwrap();
            s.cloud_enabled = true;
            s.egress = crate::config::EgressStatus {
                local_only_capable: true,
                stt_uses_external: true,
                llm_uses_external: true,
                llm_uses_acp: false,
            };
            s.config.stt_primary = SttProvider::Local;
            s.config.stt_fallbacks = vec![SttProvider::Gemini];
            s.config.llm_primary = LlmProvider::Local;
            s.config.llm_fallbacks = vec![LlmProvider::Openai];
            s.config.max_queued_jobs = Some(3);
            s.config.max_pending_audio_minutes = Some(15);
            s.secrets.gemini = true;
            s.queue = crate::queue::QueueStats {
                queued: 3,
                running: 1,
                pending_audio_ms: 240_000,
                overloaded: true,
            };
        }
        for (width, height) in [(60, 16), (80, 24), (120, 40)] {
            press(&mut app, &typed("1"));
            let status = sized(&app, width, height);
            assert!(
                status.contains("과부하"),
                "{width}×{height} status: {status}"
            );

            press(&mut app, &typed("4"));
            let jobs = sized(&app, width, height);
            let want_limit = if width < 68 { "3/3건" } else { "상한3건" };
            assert!(
                jobs.contains(want_limit) && jobs.contains("과부하"),
                "{width}×{height} jobs: {jobs}"
            );

            press(&mut app, &typed("6"));
            let routing = sized(&app, width, height);
            for want in ["클라우드활성", "전사1순위", "Enter전환", "q닫기"] {
                assert!(
                    routing.contains(want),
                    "{width}×{height} routing {want}: {routing}"
                );
            }
        }
        assert!(sized(&app, 40, 10).contains("넓히세요"));
    }

    #[test]
    fn routing_commands_validate_and_preserve_other_fields() {
        let mut app = app(false);
        {
            let s = app.snapshot.as_mut().unwrap();
            s.config.stt_fallbacks = vec![SttProvider::Deepgram];
            s.config.gemini_stt_model = Some("g-stt".into());
            s.config.llm_fallbacks = vec![LlmProvider::Anthropic];
            s.config.openai_model = Some("o-llm".into());
            s.config.max_queued_jobs = Some(4);
        }
        press(&mut app, &typed("6"));

        // Row 0: 전사 1순위 순환
        let cmd = press(&mut app, &[KeyCode::Enter]);
        assert_eq!(
            cmd,
            Some(Command::SetSttRouting {
                primary: SttProvider::Gemini,
                fallbacks: vec![SttProvider::Deepgram],
                gemini_model: Some("g-stt".into()),
                deepgram_model: None,
            })
        );

        // Row 1: 전사 Fallback 입력 오류는 팝업을 닫지 않고 안내한다.
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        press(&mut app, &[KeyCode::Backspace; 8]);
        press(&mut app, &typed("bad"));
        assert_eq!(press(&mut app, &[KeyCode::Enter]), None);
        assert!(screen(&app).contains("알수없는전사공급자"));
        press(&mut app, &[KeyCode::Backspace; 3]);
        press(&mut app, &typed("gemini, deepgram"));
        assert_eq!(
            press(&mut app, &[KeyCode::Enter]),
            Some(Command::SetSttRouting {
                primary: SttProvider::Local,
                fallbacks: vec![SttProvider::Gemini, SttProvider::Deepgram],
                gemini_model: Some("g-stt".into()),
                deepgram_model: None,
            })
        );

        // Custom 미선택 시에는 Custom URL/모델/프리셋/헤더 행이 숨겨진다.
        let hidden_routing = screen(&app);
        assert!(
            !hidden_routing.contains("CustomLLM주소")
                && !hidden_routing.contains("OpenCodeGo프리셋")
                && !hidden_routing.contains("커스텀헤더추가"),
            "{hidden_routing}"
        );

        // Row 9: ACP 에이전트 검증 (Custom 숨김 상태)
        for _ in 0..8 {
            press(&mut app, &[KeyCode::Down]);
        }
        press(&mut app, &[KeyCode::Enter]);
        press(&mut app, &typed("unknown-agent"));
        assert_eq!(press(&mut app, &[KeyCode::Enter]), None);
        assert!(screen(&app).contains("claude-haiku"));
        press(&mut app, &[KeyCode::Backspace; 13]);
        press(&mut app, &typed("claude-haiku"));
        assert!(matches!(
            press(&mut app, &[KeyCode::Enter]),
            Some(Command::SetLlmRouting {
                acp_model: Some(ref m),
                openai_model: Some(ref o),
                custom_headers: None,
                ..
            }) if m == "claude-haiku" && o == "o-llm"
        ));

        // Row 11: 최대 대기 오디오(분) — 0은 무제한(None)
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
        press(&mut app, &typed("0"));
        assert_eq!(
            press(&mut app, &[KeyCode::Enter]),
            Some(Command::SetOverloadLimits {
                max_queued_jobs: Some(4),
                max_pending_audio_minutes: None,
            })
        );

        // Custom이 Fallback에 포함되면 Custom 주소/모델/프리셋/헤더 행이 나타난다.
        app.snapshot.as_mut().unwrap().config.llm_fallbacks = vec![LlmProvider::Custom];
        app.selected = 9;
        press(&mut app, &[KeyCode::Enter]);
        press(&mut app, &typed("ftp://invalid"));
        assert_eq!(press(&mut app, &[KeyCode::Enter]), None);
        assert!(screen(&app).contains("http://또는https://"));
        press(&mut app, &[KeyCode::Esc]);
    }

    #[test]
    fn no_color_strips_ansi_colors_while_keeping_symbols_and_text() {
        let mut app = app(false);
        app.no_color = true;
        for tab in ["1", "2", "3", "4", "5", "6"] {
            press(&mut app, &typed(tab));
            let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
            terminal.draw(|f| app.draw(f)).unwrap();
            let buf = terminal.backend().buffer();
            for cell in buf.content() {
                assert_eq!(cell.fg, Color::Reset, "tab {tab} fg={:?}", cell.fg);
                assert_eq!(cell.bg, Color::Reset, "tab {tab} bg={:?}", cell.bg);
            }
            let text: String = buf.content().iter().map(|c| c.symbol().trim()).collect();
            assert!(
                text.contains("●") && text.contains("q닫기"),
                "tab {tab}: {text}"
            );
        }
    }

    #[test]
    fn routing_notice_and_models_name_do_not_truncate_at_narrow_sizes() {
        let mut app = app(false);
        for (width, height) in [(60, 16), (80, 24), (120, 40)] {
            // 로컬 전용 고지 끝부분까지 잘리지 않아야 한다.
            press(&mut app, &typed("6"));
            let routing = sized(&app, width, height);
            assert!(
                routing.contains("로컬전용지원)"),
                "{width}×{height} local routing: {routing}"
            );
            // 클라우드 활성 고지 끝부분까지 잘리지 않아야 한다.
            {
                let s = app.snapshot.as_mut().unwrap();
                s.cloud_enabled = true;
                s.egress.stt_uses_external = true;
                s.egress.llm_uses_external = true;
            }
            let cloud = sized(&app, width, height);
            assert!(
                cloud.contains("로컬전용지원)"),
                "{width}×{height} cloud routing: {cloud}"
            );
            // 다음 해상도를 위해 복구
            let s = app.snapshot.as_mut().unwrap();
            s.cloud_enabled = false;
            s.egress.stt_uses_external = false;
            s.egress.llm_uses_external = false;
        }
        // 진행 중인 다운로드가 없을 때 60×16에서도 모델 이름이 잘리지 않는다.
        app.snapshot.as_mut().unwrap().download = None;
        app.snapshot.as_mut().unwrap().models[0].name = "Cohere Transcribe 2".into();
        press(&mut app, &typed("2"));
        let models = sized(&app, 60, 16);
        assert!(
            models.contains("CohereTranscribe2"),
            "60×16 models: {models}"
        );
    }

    #[test]
    fn secret_input_is_masked_and_delete_requires_configured_key() {
        let mut app = app(false);
        app.snapshot.as_mut().unwrap().secrets.deepgram = true;
        press(&mut app, &typed("6"));
        // Custom 미선택 시 Row 12: gemini (미설정) — d 삭제 힌트가 보이지 않는다.
        for _ in 0..12 {
            press(&mut app, &[KeyCode::Down]);
        }
        assert!(!screen(&app).contains("d키삭제"));
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(press(&mut app, &[KeyCode::Enter]), None);
        assert!(screen(&app).contains("API키를입력하세요"));

        let secret = "sk-top-secret-key-999";
        press(&mut app, &typed(secret));
        let shown = sized(&app, 80, 24);
        assert!(!shown.contains(secret), "키 원문이 화면에 보이면 안 된다");
        assert!(shown.contains("••••"), "마스킹 문자가 보여야 한다");
        assert_eq!(
            press(&mut app, &[KeyCode::Enter]),
            Some(Command::SetSecret {
                key: SecretKey::Gemini,
                value: Some(secret.into()),
            })
        );

        // Row 13: deepgram (설정됨) — d 키 삭제가 보이고 확인을 거친다.
        press(&mut app, &[KeyCode::Down]);
        assert!(screen(&app).contains("d키삭제"));
        assert_eq!(press(&mut app, &typed("dn")), None);
        assert_eq!(
            press(&mut app, &typed("dy")),
            Some(Command::SetSecret {
                key: SecretKey::Deepgram,
                value: None,
            })
        );
    }

    #[test]
    fn custom_llm_section_is_conditional_and_supports_preset_and_header_crud() {
        let mut app = app(false);
        press(&mut app, &typed("6"));
        assert!(!llm_uses_custom(&app.snapshot.as_ref().unwrap().config));
        assert!(!screen(&app).contains("OpenCodeGo프리셋"));

        // Fallback에 custom이 포함되면 즉시 노출되고 모든 해상도에서 깨지지 않는다.
        {
            let s = app.snapshot.as_mut().unwrap();
            s.config.llm_fallbacks = vec![LlmProvider::Custom];
            s.custom_llm_header_views = vec![CustomHeaderView {
                name: "x-team".into(),
                public_value: String::new(),
                configured: true,
                has_session_placeholder: false,
            }];
            s.config.custom_llm_headers = vec![CustomHeader {
                name: "x-team".into(),
                value: "alpha".into(),
            }];
        }
        for (width, height) in [(60, 16), (80, 24), (120, 40)] {
            app.selected = 11; // OpenCode Go 프리셋 행
            let preset_shown = sized(&app, width, height);
            assert!(
                preset_shown.contains("OpenCodeGo프리셋")
                    && preset_shown.contains("URL·x-opencode-session")
                    && preset_shown.contains("Enter프리셋적용"),
                "{width}×{height} preset: {preset_shown}"
            );
            app.selected = 13; // 커스텀 헤더 추가 행까지 스크롤
            let add_shown = sized(&app, width, height);
            assert!(
                add_shown.contains("x-team:설정됨")
                    && !add_shown.contains("alpha")
                    && add_shown.contains("{{session_id}}")
                    && add_shown.contains("Enter추가"),
                "{width}×{height} add: {add_shown}"
            );
        }

        // OpenCode Go 프리셋 적용: 기존 헤더(x-team)는 빈 값으로 보존 요청하고 x-opencode-session을 추가한다.
        app.selected = 11;
        let preset_cmd = press(&mut app, &[KeyCode::Enter]);
        assert_eq!(
            preset_cmd,
            Some(Command::SetLlmRouting {
                primary: LlmProvider::Local,
                fallbacks: vec![LlmProvider::Custom],
                openai_model: None,
                gemini_model: None,
                anthropic_model: None,
                custom_url: Some(OPENCODE_GO_BASE_URL.into()),
                custom_model: None,
                custom_headers: Some(vec![
                    CustomHeader {
                        name: "x-team".into(),
                        value: String::new(),
                    },
                    opencode_go_header(),
                ]),
                acp_model: None,
            })
        );

        // 커스텀 헤더 값 교체 (Row 12: x-team) — 빈 입력·마스킹, 빈 Enter는 유지/취소, CR/LF 거부 및 값 비노출.
        app.selected = 12;
        assert!(sized(&app, 80, 24).contains("d헤더삭제"));
        press(&mut app, &[KeyCode::Enter]);
        let popup_shown = sized(&app, 80, 24);
        assert!(popup_shown.contains("커스텀헤더값교체"));
        assert!(!popup_shown.contains("alpha"));
        assert_eq!(
            press(&mut app, &[KeyCode::Enter]),
            None,
            "빈 값이면 유지·취소"
        );
        assert!(app.popup.is_none());

        press(&mut app, &[KeyCode::Enter]);
        let canary = "canary-val-no-leak";
        press(&mut app, &typed(canary));
        let masked_popup = sized(&app, 80, 24);
        assert!(!masked_popup.contains(canary));
        assert!(masked_popup.contains("••••"));
        press(&mut app, &[KeyCode::Char('\r')]);
        assert_eq!(press(&mut app, &[KeyCode::Enter]), None);
        let err_screen = sized(&app, 80, 24);
        assert!(err_screen.contains("줄바꿈"), "{err_screen}");
        assert!(!app.message.contains(canary));
        press(&mut app, &[KeyCode::Backspace]);
        let replace_cmd = press(&mut app, &[KeyCode::Enter]);
        assert_eq!(
            replace_cmd,
            Some(Command::SetLlmRouting {
                primary: LlmProvider::Local,
                fallbacks: vec![LlmProvider::Custom],
                openai_model: None,
                gemini_model: None,
                anthropic_model: None,
                custom_url: None,
                custom_model: None,
                custom_headers: Some(vec![CustomHeader {
                    name: "x-team".into(),
                    value: canary.into(),
                }]),
                acp_model: None,
            })
        );

        // 커스텀 헤더 추가 (Row 13) — 예약 헤더·후행 CR·빈 이름 거부, 정상 입력.
        app.selected = 13;
        press(&mut app, &[KeyCode::Enter]);
        press(&mut app, &typed(&format!("Authorization: {canary}")));
        assert_eq!(press(&mut app, &[KeyCode::Enter]), None);
        assert!(sized(&app, 80, 24).contains("예약헤더"));
        assert!(!app.message.contains(canary));
        press(&mut app, &[KeyCode::Backspace; 33]);
        press(&mut app, &typed(": empty-name"));
        assert_eq!(press(&mut app, &[KeyCode::Enter]), None);
        assert!(app.message.contains("헤더 이름"));
        assert!(!app.message.contains("empty-name"));
        press(&mut app, &[KeyCode::Backspace; 12]);
        press(&mut app, &typed("x-bad: ok"));
        press(&mut app, &[KeyCode::Char('\r')]);
        assert_eq!(press(&mut app, &[KeyCode::Enter]), None);
        assert!(app.message.contains("줄바꿈"));
        assert!(!app.message.contains("ok"));
        press(&mut app, &[KeyCode::Backspace; 10]);
        press(&mut app, &typed("x-env: prod"));
        let add_cmd = press(&mut app, &[KeyCode::Enter]);
        assert!(matches!(
            add_cmd,
            Some(Command::SetLlmRouting {
                custom_headers: Some(ref hs),
                ..
            }) if hs.len() == 2
                && hs[0].name == "x-team"
                && hs[0].value.is_empty()
                && hs[1].name == "x-env"
                && hs[1].value == "prod"
        ));

        // 커스텀 헤더 삭제 (Row 12) — 확인 팝업에 헤더 값 원문을 노출하지 않는다.
        app.selected = 12;
        press(&mut app, &[KeyCode::Char('d')]);
        assert!(matches!(
            &app.popup,
            Some(Popup::Confirm(msg, _)) if msg.contains("x-team") && !msg.contains("alpha")
        ));
        assert!(sized(&app, 80, 24).contains("커스텀헤더를삭제할까요?"));
        assert_eq!(press(&mut app, &[KeyCode::Char('n')]), None);
        press(&mut app, &[KeyCode::Char('d')]);
        assert!(matches!(
            press(&mut app, &[KeyCode::Char('y')]),
            Some(Command::SetLlmRouting {
                custom_headers: Some(ref hs),
                ..
            }) if hs.is_empty()
        ));

        // llm_primary == Custom이어도 노출된다.
        let cfg = &mut app.snapshot.as_mut().unwrap().config;
        cfg.llm_primary = LlmProvider::Custom;
        cfg.llm_fallbacks.clear();
        assert!(llm_uses_custom(cfg));
    }

    #[test]
    fn models_tab_groups_filters_and_edits_dependent_options() {
        let mut app = app(false);
        {
            let s = app.snapshot.as_mut().unwrap();
            s.download = None;
            s.diarization_ready = true;
            s.diarization_detail = "준비됨 (임베딩 campplus)".into();
            s.models = vec![
                ModelRow {
                    id: models::TINYASR_MODEL_ID.into(),
                    name: "Telegram TinyASR (ko/en/ja/zh)".into(),
                    family: "TinyASR".into(),
                    note: "초경량 실시간".into(),
                    size: 152_999_999,
                    role: Some(Role::Stt),
                    group: ModelGroup::Stt,
                    option_key: Some("tinyasr".into()),
                    runtime_kind: RuntimeKind::TinyAsr,
                    installed: true,
                },
                ModelRow {
                    id: "qwen3-4b-q4_k_m".into(),
                    name: "Qwen3 4B (Q4_K_M)".into(),
                    family: "Qwen".into(),
                    note: "로컬 추론".into(),
                    size: 2_497_280_256,
                    role: Some(Role::Llm),
                    group: ModelGroup::Llm,
                    option_key: Some("llm".into()),
                    runtime_kind: RuntimeKind::LlamaServer,
                    installed: true,
                },
                ModelRow {
                    id: models::PYANNOTE_ID.into(),
                    name: "pyannote-segmentation-3.0".into(),
                    family: "화자 분할".into(),
                    note: "공용 화자 분할".into(),
                    size: 1_540_506,
                    role: None,
                    group: ModelGroup::Diarization,
                    option_key: Some("diarization".into()),
                    runtime_kind: RuntimeKind::SherpaOnnx,
                    installed: true,
                },
            ];
        }
        press(&mut app, &typed("2"));
        for (width, height) in [(60, 16), (80, 24), (120, 40)] {
            let shown = sized(&app, width, height);
            for want in [
                "전사모델(STT)",
                "추론·번역모델(LLM)",
                "공용화자구분모델",
                "o설정",
                "f필터",
            ] {
                assert!(
                    shown.contains(want),
                    "{width}×{height} missing {want}: {shown}"
                );
            }
        }
        // f 필터 순환: 전체 → 전사 → 추론 → 화자
        press(&mut app, &typed("f"));
        assert_eq!(app.model_filter, ModelFilter::Stt);
        let stt_only = sized(&app, 80, 24);
        assert!(stt_only.contains("TinyASR") && !stt_only.contains("Qwen34B"));

        press(&mut app, &typed("f"));
        assert_eq!(app.model_filter, ModelFilter::Llm);
        // Qwen3 하위 설정 패널 열기 & 사고 모드 토글
        press(&mut app, &typed("o"));
        assert!(app.model_options_open);
        let opts_view = sized(&app, 80, 24);
        assert!(opts_view.contains("사고모드끄기") && opts_view.contains("Esc목록"));
        let cmd = press(&mut app, &[KeyCode::Enter]);
        assert!(matches!(
            cmd,
            Some(Command::SetModelOptions { options }) if !options.llm.disable_thinking
        ));
        press(&mut app, &[KeyCode::Esc]);
        assert!(!app.model_options_open);

        // 화자 구분 필터 → 임베딩 토글
        press(&mut app, &typed("f"));
        assert_eq!(app.model_filter, ModelFilter::Diarization);
        press(&mut app, &typed("o"));
        press(&mut app, &[KeyCode::Down]);
        let diar_cmd = press(&mut app, &[KeyCode::Enter]);
        assert!(matches!(
            diar_cmd,
            Some(Command::SetDiarizationConfig { embedding_model, .. }) if embedding_model == "titanet"
        ));
    }
}
