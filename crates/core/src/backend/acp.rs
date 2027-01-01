//! 공용 로컬 코딩 하네스 ACP(Agent Client Protocol v1) 클라이언트.
//! 형식 확인(2026-12-24): <https://agentclientprotocol.com/protocol/v1/initialization>
//!
//! 전사문은 믿을 수 없는 입력이고 코딩 에이전트는 원래 도구를 쓴다. 그래서 도구·파일·터미널·사용자
//! 설정을 모두 끄고, 허락 요청을 전건 거절하며, `sh -c` 같은 셸 래퍼 없이 `Command::new`로 직접
//! 실행한다. `crates/server`와 `apps/macos`가 이 모듈을 중복 없이 공유한다.

use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};

#[cfg_attr(not(all(feature = "acp", unix)), allow(unused_imports))]
use serde_json::{Value, json};

use crate::{
    backend::{BackendError, BackendResult, Cancel, LlmBackend, LlmReply, LlmRequest},
    settings::Settings,
};

/// 사용자 지정 ACP 에이전트 ID. `Settings.acp_custom_command`/`acp_custom_args`와 함께 쓴다.
pub const CUSTOM_AGENT_ID: &str = "custom";
/// 기본 요청 제한 시간(processing-backends.md 계약 3: LLM 2분).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
/// 다양한 로컬 어댑터의 문맥 길이를 고려한 보수적 입력 상한(자).
pub const DEFAULT_MAX_INPUT_CHARS: usize = 24_000;

/// ACP의 "로그인이 필요함".
#[cfg(all(feature = "acp", unix))]
const AUTH_REQUIRED: i64 = -32_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Claude,
    Codex,
    Antigravity,
    OpenCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Agent {
    pub id: &'static str,
    kind: Kind,
    model: &'static str,
}

pub static AGENTS: &[Agent] = &[
    Agent {
        id: "claude-haiku",
        kind: Kind::Claude,
        model: "haiku",
    },
    Agent {
        id: "claude-sonnet",
        kind: Kind::Claude,
        model: "sonnet",
    },
    Agent {
        id: "codex",
        kind: Kind::Codex,
        model: "gpt-6-luna",
    },
    Agent {
        id: "antigravity",
        kind: Kind::Antigravity,
        model: "gemini-helium",
    },
    Agent {
        id: "opencode",
        kind: Kind::OpenCode,
        model: "",
    },
];

impl Kind {
    /// 사용자가 설치하고 로그인한 CLI.
    fn cli(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "agy",
            Self::OpenCode => "opencode",
        }
    }

    /// CLI가 ACP를 직접 말하지 않을 때의 어댑터와, 거기에 CLI의 경로를 알리는 환경 변수.
    fn adapter(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Claude => Some(("claude-agent-acp", "CLAUDE_CODE_EXECUTABLE")),
            Self::Codex => Some(("codex-acp", "CODEX_PATH")),
            Self::Antigravity | Self::OpenCode => None,
        }
    }
}

pub fn find(id: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|a| a.id == id)
}

/// 사용자 지정 ACP 실행 파일과 인자 배열. 셸을 절대 거치지 않고 직접 실행한다.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CustomCommand {
    pub program: String,
    pub args: Vec<String>,
}

impl std::fmt::Debug for CustomCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomCommand")
            .field("program", &self.program)
            .field("arg_count", &self.args.len())
            .finish()
    }
}

/// 사용자 지정 ACP 커맨드를 검증한다. 오류 문구에 인자 원문을 절대 넣지 않는다.
pub fn validate_custom_command(program: &str, args: &[String]) -> Result<(), &'static str> {
    if program.chars().any(char::is_control) {
        return Err("실행 파일 경로에 제어 문자를 넣을 수 없습니다");
    }
    if program.trim().is_empty() {
        return Err("실행 파일 경로가 비어 있습니다");
    }
    if args.iter().any(|arg| arg.chars().any(char::is_control)) {
        return Err("인자에 제어 문자를 넣을 수 없습니다");
    }
    Ok(())
}

/// UI 진단용 ACP 에이전트 상태 스냅샷.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpAgentStatus {
    pub id: String,
    pub installed: bool,
    pub ready: bool,
    /// 바로 쓸 수 없으면 사용자가 해야 할 일.
    pub missing: Option<String>,
    /// 고르기 전에 알아야 할 외부 전송 고지.
    pub notice: String,
    /// 복사 가능한 설치/로그인 명령(해당 시).
    pub install_command: Option<String>,
}

/// launchd/systemd의 `PATH`는 짧다. 흔한 설치 자리를 더한다.
fn search_path() -> OsString {
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = env::home_dir() {
        dirs.extend([
            home.join(".local/bin"),
            home.join(".local/share/mise/shims"),
            home.join(".npm-global/bin"),
        ]);
    }
    dirs.extend([
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        "/usr/bin".into(),
    ]);
    env::join_paths(dirs).unwrap_or_default()
}

fn program(name: &str) -> Option<PathBuf> {
    env::split_paths(&search_path())
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

fn resolve_program(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains('/') || Path::new(trimmed).components().count() > 1 {
        let path = PathBuf::from(trimmed);
        path.is_file().then_some(path)
    } else {
        program(trimmed)
    }
}

impl Agent {
    /// 바로 쓸 수 없으면 사용자가 할 일.
    pub fn missing(&self, dir: &Path) -> Option<String> {
        let cli = self.kind.cli();
        if program(cli).is_none() {
            return Some(match self.kind {
                Kind::OpenCode => {
                    "opencode CLI를 설치하고 로그인하세요: npm install -g opencode-ai".into()
                }
                _ => format!("{cli} CLI를 설치하고 로그인하세요"),
            });
        }
        if let Some((adapter, _)) = self.kind.adapter()
            && program(adapter).is_none()
        {
            return Some(format!(
                "터미널에서 실행하세요: npm install -g @agentclientprotocol/{adapter}"
            ));
        }
        // 사용자의 설정, MCP 서버, 기록과 섞이지 않게 Codex는 폴더를 따로 쓰고 로그인도 따로 한다.
        let home = codex_home(dir);
        (self.kind == Kind::Codex && !home.join("auth.json").is_file()).then(|| {
            format!(
                "터미널에서 실행하세요: CODEX_HOME=\"{}\" codex login",
                home.display()
            )
        })
    }

    pub fn is_installed(&self) -> bool {
        program(self.kind.cli()).is_some()
            && self
                .kind
                .adapter()
                .is_none_or(|(a, _)| program(a).is_some())
    }

    /// 복사 가능한 설치/로그인 명령 안내.
    pub fn install_command(&self, dir: &Path) -> Option<String> {
        let cli = self.kind.cli();
        if program(cli).is_none() {
            return match self.kind {
                Kind::OpenCode => Some("npm install -g opencode-ai".into()),
                _ => None,
            };
        }
        if let Some((adapter, _)) = self.kind.adapter()
            && program(adapter).is_none()
        {
            return Some(format!("npm install -g @agentclientprotocol/{adapter}"));
        }
        let home = codex_home(dir);
        if self.kind == Kind::Codex && !home.join("auth.json").is_file() {
            return Some(format!("CODEX_HOME=\"{}\" codex login", home.display()));
        }
        None
    }

    /// 고르기 전에 알아야 할 것.
    pub fn notice(&self) -> &'static str {
        match self.kind {
            Kind::Antigravity => {
                "준비됨. 요약할 글을 Google로 보냅니다. 데이터 사용을 끄지 않으면 사람이 볼 수 있습니다"
            }
            _ => "준비됨. 요약할 글을 업체로 보냅니다",
        }
    }

    pub fn status(&self, dir: &Path) -> AcpAgentStatus {
        let missing = self.missing(dir);
        AcpAgentStatus {
            id: self.id.to_owned(),
            installed: self.is_installed(),
            ready: missing.is_none(),
            missing,
            notice: self.notice().to_owned(),
            install_command: self.install_command(dir),
        }
    }

    /// 세션을 연 뒤에 고르는 값. 받아들이지 않으면 다른 모델로 넘어가지 않고 실패한다.
    #[cfg(all(feature = "acp", unix))]
    fn options(&self) -> Vec<(&'static str, &'static str)> {
        match self.kind {
            Kind::Antigravity => vec![("model", self.model), ("thought_level", "low")],
            _ => Vec::new(),
        }
    }

    /// 세션을 남기지 않고 도구를 끄는, 어댑터마다 다른 값.
    #[cfg(all(feature = "acp", unix))]
    fn session_meta(&self) -> Value {
        match self.kind {
            Kind::Claude => json!({"claudeCode": {"options": {
                "model": self.model,
                "tools": [],
                "settingSources": [],
                "strictMcpConfig": true,
                "persistSession": false,
            }}}),
            Kind::Codex => json!({"codex": {"ephemeral": true}}),
            Kind::Antigravity | Kind::OpenCode => json!({}),
        }
    }
}

/// 사용자 지정 ACP 커맨드 진단 상태.
pub fn custom_status(cmd: &CustomCommand) -> AcpAgentStatus {
    let validation = validate_custom_command(&cmd.program, &cmd.args);
    let (installed, missing) = match validation {
        Err(reason) => (false, Some(reason.to_owned())),
        Ok(()) if resolve_program(&cmd.program).is_some() => (true, None),
        Ok(()) => (
            false,
            Some("사용자 지정 ACP 실행 파일을 찾을 수 없습니다".into()),
        ),
    };
    AcpAgentStatus {
        id: CUSTOM_AGENT_ID.to_owned(),
        installed,
        ready: missing.is_none(),
        missing,
        notice: "준비됨. 로컬 ACP 에이전트가 요약·질문 텍스트를 외부 업체로 전송할 수 있습니다"
            .into(),
        install_command: None,
    }
}

/// 서버/앱이 쓰는 격리된 Codex 폴더.
pub fn codex_home(dir: &Path) -> PathBuf {
    dir.join("codex")
}

/// 요청마다 새로 만들고 지운다. Antigravity는 대화를 늘 디스크에 남기기 때문이다. 로그인은 키체인에 있다.
#[cfg(all(feature = "acp", unix))]
fn antigravity_home(dir: &Path) -> PathBuf {
    dir.join("antigravity")
}

#[derive(Debug, PartialEq, Eq)]
pub enum AgentError {
    /// 사용자가 다시 로그인해야 한다.
    Login,
    /// 관리 화면/로그에 보일 이유. 전사 내용이 섞일 수 있는 에이전트의 문장은 넣지 않는다.
    Failed(String),
    Refused,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpTarget {
    Builtin(&'static Agent),
    Custom(CustomCommand),
}

/// `LlmBackend`를 구현하는 공용 ACP 클라이언트.
#[cfg_attr(not(all(feature = "acp", unix)), allow(dead_code))]
pub struct AcpBackend {
    target: AcpTarget,
    dir: PathBuf,
    timeout: Duration,
    client_name: &'static str,
    max_input_chars: usize,
}

impl AcpBackend {
    pub fn builtin(agent: &'static Agent, dir: PathBuf) -> Self {
        Self {
            target: AcpTarget::Builtin(agent),
            dir,
            timeout: DEFAULT_TIMEOUT,
            client_name: "weft-core",
            max_input_chars: DEFAULT_MAX_INPUT_CHARS,
        }
    }

    pub fn custom(cmd: CustomCommand, dir: PathBuf) -> Self {
        Self {
            target: AcpTarget::Custom(cmd),
            dir,
            timeout: DEFAULT_TIMEOUT,
            client_name: "weft-core",
            max_input_chars: DEFAULT_MAX_INPUT_CHARS,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_client_name(mut self, name: &'static str) -> Self {
        self.client_name = name;
        self
    }

    pub fn with_max_input_chars(mut self, max_input_chars: usize) -> Self {
        self.max_input_chars = max_input_chars;
        self
    }

    /// `Settings`에서 선택된 ACP 대상을 검증해 `AcpBackend`를 만든다.
    /// 미설정이면 `NotConfigured`, 알 수 없는 ID나 잘못된 커스텀 커맨드면 `Permanent`를 반환한다.
    pub fn from_settings(settings: &Settings, dir: PathBuf) -> BackendResult<Self> {
        let id = settings.acp_agent_id.trim();
        if id.is_empty() {
            return Err(BackendError::NotConfigured("acp agent"));
        }
        if id == CUSTOM_AGENT_ID {
            validate_custom_command(&settings.acp_custom_command, &settings.acp_custom_args)
                .map_err(|reason| BackendError::Permanent(reason.into()))?;
            if resolve_program(&settings.acp_custom_command).is_none() {
                return Err(BackendError::NotConfigured("acp command"));
            }
            return Ok(Self::custom(
                CustomCommand {
                    program: settings.acp_custom_command.trim().to_owned(),
                    args: settings.acp_custom_args.clone(),
                },
                dir,
            ));
        }
        let agent = find(id).ok_or_else(|| BackendError::Permanent("unknown acp agent".into()))?;
        if agent.missing(&dir).is_some() {
            return Err(BackendError::NotConfigured("acp"));
        }
        Ok(Self::builtin(agent, dir))
    }
}

/// 시스템 지시와 사용자 글. ACP에는 출력 스키마가 없어 지시로 적고,
/// `/`로 시작하는 사용자 글이 명령으로 해석되지 않게 중화한다.
#[cfg(any(test, all(feature = "acp", unix)))]
pub(crate) fn prompts_from_openai(body: &Value) -> (String, String) {
    let messages = body["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let text = |m: &Value| m["content"].as_str().unwrap_or_default().to_owned();
    let (system, chat): (Vec<_>, Vec<_>) = messages
        .iter()
        .partition(|m| matches!(m["role"].as_str(), Some("system" | "developer")));
    let mut system: Vec<_> = system.into_iter().map(text).collect();
    let schema = &body["response_format"]["json_schema"]["schema"];
    if schema.is_object() {
        system.push(format!(
            "Reply with only one JSON object that matches this JSON Schema:\n{schema}"
        ));
    }
    let mut prompt = match chat.as_slice() {
        [only] => text(only),
        many => many
            .iter()
            .map(|m| format!("{}: {}", m["role"].as_str().unwrap_or("user"), text(m)))
            .collect::<Vec<_>>()
            .join("\n\n"),
    };
    if prompt.trim_start().starts_with('/') {
        prompt.insert_str(0, "Text:\n");
    }
    (system.join("\n\n"), prompt)
}

#[cfg(all(feature = "acp", unix))]
fn prompts_from_request(request: &LlmRequest) -> (String, String) {
    let mut system = Vec::new();
    if !request.system.is_empty() {
        system.push(request.system.clone());
    }
    if let Some(schema) = &request.json_schema
        && schema.is_object()
    {
        system.push(format!(
            "Reply with only one JSON object that matches this JSON Schema:\n{schema}"
        ));
    }
    let mut prompt = match request.messages.as_slice() {
        [only] => only.text.clone(),
        many => many
            .iter()
            .map(|m| {
                let role = if m.from_user { "user" } else { "assistant" };
                format!("{role}: {}", m.text)
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
    };
    if prompt.trim_start().starts_with('/') {
        prompt.insert_str(0, "Text:\n");
    }
    (system.join("\n\n"), prompt)
}

impl LlmBackend for AcpBackend {
    fn complete(&self, request: &LlmRequest, cancel: &Cancel) -> BackendResult<LlmReply> {
        cancel.check()?;
        #[cfg(all(feature = "acp", unix))]
        {
            let (system, prompt) = prompts_from_request(request);
            let result = match &self.target {
                AcpTarget::Builtin(agent) => run_builtin(
                    agent,
                    &self.dir,
                    &system,
                    &prompt,
                    self.timeout,
                    self.client_name,
                    cancel,
                ),
                AcpTarget::Custom(cmd) => run_custom(
                    cmd,
                    &self.dir,
                    &system,
                    &prompt,
                    self.timeout,
                    self.client_name,
                    cancel,
                ),
            };
            result
                .map(|(text, _finish)| LlmReply {
                    text,
                    input_tokens: 0,
                    output_tokens: 0,
                })
                .map_err(AcpFailure::into_backend_error)
        }
        #[cfg(not(all(feature = "acp", unix)))]
        {
            let _ = request;
            Err(BackendError::NotConfigured("acp"))
        }
    }

    fn max_input_chars(&self) -> usize {
        self.max_input_chars
    }
}

#[cfg(all(feature = "acp", unix))]
mod unix {
    use std::{
        fs::{self, DirBuilder},
        io::{self, BufRead, BufReader, Write},
        os::unix::{fs::DirBuilderExt, process::CommandExt},
        path::{Path, PathBuf},
        process::{Child, ChildStdin, Command, Stdio},
        sync::mpsc::{self, Receiver},
        thread,
        time::{Duration, Instant},
    };

    use serde_json::{Value, json};

    use super::{
        AUTH_REQUIRED, Agent, AgentError, CustomCommand, Kind, antigravity_home, codex_home,
        program, prompts_from_openai, resolve_program, search_path, validate_custom_command,
    };
    use crate::backend::{BackendError, Cancel};

    const CANCEL_POLL: Duration = Duration::from_millis(200);

    pub(super) struct AcpFailure {
        pub(super) error: AgentError,
        pub(super) permanent: bool,
    }

    impl AcpFailure {
        fn retryable(reason: impl Into<String>) -> Self {
            Self {
                error: AgentError::Failed(reason.into()),
                permanent: false,
            }
        }

        fn permanent(reason: impl Into<String>) -> Self {
            Self {
                error: AgentError::Failed(reason.into()),
                permanent: true,
            }
        }

        pub(super) fn into_backend_error(self) -> BackendError {
            match self.error {
                AgentError::Login => BackendError::Permanent("ACP login required".into()),
                AgentError::Refused => BackendError::Permanent("rejected by model".into()),
                AgentError::Cancelled => BackendError::Cancelled,
                AgentError::Failed(msg) if self.permanent => BackendError::Permanent(msg),
                AgentError::Failed(msg) => BackendError::Retryable(msg),
            }
        }
    }

    impl Agent {
        fn command(&self, dir: &Path) -> Option<Command> {
            let cli = program(self.kind.cli())?;
            let adapter = match self.kind.adapter() {
                Some((adapter, variable)) => Some((program(adapter)?, variable)),
                None => None,
            };
            Some(self.command_with_path(dir, cli, adapter))
        }

        pub(super) fn command_with_path(
            &self,
            dir: &Path,
            cli: PathBuf,
            adapter: Option<(PathBuf, &'static str)>,
        ) -> Command {
            let mut command = match adapter {
                Some((adapter_bin, variable)) => {
                    let mut command = Command::new(adapter_bin);
                    command.env(variable, cli);
                    command
                }
                None => Command::new(cli),
            };
            command.env("PATH", search_path());
            match self.kind {
                // Claude Code 안에서 실행했을 때 자식이 자신을 그 안의 일로 여기지 않게 한다.
                Kind::Claude => {
                    command.env_remove("CLAUDECODE");
                }
                Kind::Codex => {
                    command
                        .env("CODEX_HOME", codex_home(dir))
                        .env("CODEX_CONFIG", codex_config(self.model).to_string())
                        .env("INITIAL_AGENT_MODE", "read-only")
                        .env("NO_BROWSER", "1");
                }
                Kind::Antigravity => {
                    command
                        .arg("acp")
                        .arg("--gemini-dir")
                        .arg(antigravity_home(dir))
                        .args([
                            "--include-default-customizations=false",
                            "--disable-telemetry",
                        ]);
                }
                Kind::OpenCode => {
                    command.arg("acp");
                }
            }
            command
        }
    }

    fn custom_command(cmd: &CustomCommand) -> Result<Command, AcpFailure> {
        validate_custom_command(&cmd.program, &cmd.args).map_err(AcpFailure::permanent)?;
        let resolved = resolve_program(&cmd.program)
            .ok_or_else(|| AcpFailure::permanent("실행 파일이 없음"))?;
        let abs =
            std::path::absolute(&resolved).map_err(|e| AcpFailure::permanent(e.to_string()))?;
        let mut command = Command::new(abs);
        // 셸을 절대 거치지 않고 인자를 그대로 argv에 전달한다.
        command.args(&cmd.args);
        command.env("PATH", search_path());
        Ok(command)
    }

    pub(super) fn prepare_antigravity(home: &Path) -> io::Result<()> {
        let settings = home.join("antigravity-cli");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&settings)?;
        let deny = [
            "command(*)",
            "unsandboxed(*)",
            "read_file(*)",
            "write_file(*)",
            "read_url(*)",
            "execute_url(*)",
            "mcp(*)",
        ];
        fs::write(
            settings.join("settings.json"),
            json!({"toolPermission": "strict", "permissions": {"deny": deny}}).to_string(),
        )
    }

    fn remove_dir(dir: &Path) -> io::Result<()> {
        match fs::remove_dir_all(dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub(super) fn codex_config(model: &str) -> Value {
        let off = [
            "apps",
            "browser_use",
            "code_mode",
            "code_mode_host",
            "computer_use",
            "defer_async_user_messaging",
            "goals",
            "hooks",
            "image_generation",
            "in_app_browser",
            "model_catalog_lookup",
            "multi_agent",
            "multi_agent_v2",
            "plugins",
            "shell_snapshot",
            "shell_tool",
            "skill_mcp_dependency_install",
            "sleep_tool",
            "tool_suggest",
            "unified_exec",
            "view_image",
        ];
        let features: serde_json::Map<_, _> = off
            .iter()
            .map(|f| ((*f).to_owned(), false.into()))
            .collect();
        json!({
            "model": model,
            "model_reasoning_effort": "low",
            "web_search": "disabled",
            "tools": {"view_image": false},
            "agents": {"enabled": false},
            "skills": {"include_instructions": false},
            "features": features,
        })
    }

    /// OpenAI Chat Completions 요청을 내장 에이전트에 맡기고 같은 모양의 답을 돌려준다.
    pub fn complete(
        agent: &Agent,
        dir: &Path,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value, AgentError> {
        complete_with_client(agent, dir, body, timeout, "weft-core", &Cancel::default())
    }

    /// 클라이언트 이름과 취소 토큰을 지정해 내장 에이전트를 호출한다.
    pub fn complete_with_client(
        agent: &Agent,
        dir: &Path,
        body: &Value,
        timeout: Duration,
        client_name: &str,
        cancel: &Cancel,
    ) -> Result<Value, AgentError> {
        let (system, prompt) = prompts_from_openai(body);
        run_builtin(agent, dir, &system, &prompt, timeout, client_name, cancel)
            .map(|(text, finish)| openai_reply(text, finish))
            .map_err(|f| f.error)
    }

    /// 사용자 지정 ACP 커맨드에 OpenAI Chat Completions 요청을 맡긴다.
    pub fn complete_custom(
        cmd: &CustomCommand,
        dir: &Path,
        body: &Value,
        timeout: Duration,
        client_name: &str,
        cancel: &Cancel,
    ) -> Result<Value, AgentError> {
        let (system, prompt) = prompts_from_openai(body);
        run_custom(cmd, dir, &system, &prompt, timeout, client_name, cancel)
            .map(|(text, finish)| openai_reply(text, finish))
            .map_err(|f| f.error)
    }

    fn openai_reply(text: String, finish: &'static str) -> Value {
        json!({
            "object": "chat.completion",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": text},
                "finish_reason": finish,
            }],
        })
    }

    pub(super) fn run_builtin(
        agent: &Agent,
        dir: &Path,
        system: &str,
        prompt: &str,
        timeout: Duration,
        client_name: &str,
        cancel: &Cancel,
    ) -> Result<(String, &'static str), AcpFailure> {
        // 어댑터는 절대 경로만 받는다.
        let dir = &std::path::absolute(dir).map_err(|e| AcpFailure::permanent(e.to_string()))?;
        let command = agent
            .command(dir)
            .ok_or_else(|| AcpFailure::permanent("실행 파일이 없음"))?;
        let meta = agent.session_meta();
        let options = agent.options();
        let needs_codex = agent.kind == Kind::Codex;
        let ask = || {
            run(
                command,
                &meta,
                &options,
                dir,
                needs_codex,
                system,
                prompt,
                timeout,
                client_name,
                cancel,
            )
        };
        if agent.kind != Kind::Antigravity {
            return ask();
        }
        let home = antigravity_home(dir);
        remove_dir(&home)
            .and_then(|()| prepare_antigravity(&home))
            .map_err(|e| AcpFailure::retryable(e.to_string()))?;
        let result = ask();
        if let Err(e) = remove_dir(&home) {
            log::error!("event=agent_cleanup_failed error=\"{e}\"");
        }
        result
    }

    pub(super) fn run_custom(
        cmd: &CustomCommand,
        dir: &Path,
        system: &str,
        prompt: &str,
        timeout: Duration,
        client_name: &str,
        cancel: &Cancel,
    ) -> Result<(String, &'static str), AcpFailure> {
        let dir = &std::path::absolute(dir).map_err(|e| AcpFailure::permanent(e.to_string()))?;
        let command = custom_command(cmd)?;
        run(
            command,
            &json!({}),
            &[],
            dir,
            false,
            system,
            prompt,
            timeout,
            client_name,
            cancel,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn run(
        mut command: Command,
        meta: &Value,
        options: &[(&str, &str)],
        dir: &Path,
        create_codex_home: bool,
        system: &str,
        prompt: &str,
        timeout: Duration,
        client_name: &str,
        cancel: &Cancel,
    ) -> Result<(String, &'static str), AcpFailure> {
        if cancel.is_cancelled() {
            return Err(AcpFailure {
                error: AgentError::Cancelled,
                permanent: false,
            });
        }
        // 빈 폴더에서 돌린다. 에이전트가 읽을 프로젝트 설정이 없어야 한다.
        let cwd = dir.join("agent");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&cwd)
            .map_err(|e| AcpFailure::retryable(e.to_string()))?;
        if create_codex_home {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(codex_home(dir))
                .map_err(|e| AcpFailure::retryable(e.to_string()))?;
        }
        let mut child = command
            .current_dir(&cwd)
            // 어댑터가 띄운 CLI까지 한꺼번에 끝낼 수 있게 묶는다.
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| AcpFailure::retryable(e.to_string()))?;
        let (tx, lines) = mpsc::channel();
        if let Some(stdout) = child.stdout.take() {
            thread::spawn(move || {
                const MAX_ACP_LINE_BYTES: usize = 1024 * 1024;
                let mut reader = BufReader::new(stdout);
                loop {
                    let mut buf = Vec::new();
                    match std::io::Read::take(&mut reader, (MAX_ACP_LINE_BYTES + 1) as u64)
                        .read_until(b'\n', &mut buf)
                    {
                        Ok(0) => break,
                        Ok(_) if buf.len() > MAX_ACP_LINE_BYTES => {
                            let _ = tx.send(Err("에이전트 출력 줄이 너무 김"));
                            break;
                        }
                        Ok(_) => {
                            let Ok(mut line) = String::from_utf8(buf) else {
                                let _ = tx.send(Err("에이전트 출력 인코딩 오류"));
                                break;
                            };
                            while line.ends_with(['\n', '\r']) {
                                line.pop();
                            }
                            if tx.send(Ok(line)).is_err() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            });
        }
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AcpFailure::retryable("stdin이 없음"))?;
        let mut session = Session {
            child,
            stdin,
            lines,
            until: Instant::now() + timeout,
            next_id: 0,
            text: String::new(),
            total_received_bytes: 0,
            message: Value::Null,
            cancel,
        };

        let hello = session.call(
            "initialize",
            &json!({
                "protocolVersion": 1,
                // 파일과 터미널을 내주지 않는다.
                "clientCapabilities": {},
                "clientInfo": {"name": client_name, "version": env!("CARGO_PKG_VERSION")},
            }),
        )?;
        if hello["protocolVersion"] != 1 {
            return Err(AcpFailure::permanent("ACP v1을 지원하지 않음"));
        }
        let mut params = json!({"cwd": cwd, "mcpServers": [], "_meta": meta});
        let can = &hello["agentCapabilities"];
        let standard = &can["sessionCapabilities"]["systemPrompt"];
        if standard.is_object() {
            let replace = standard["mode"]["override"].is_object();
            params["systemPrompt"] = json!({
                "mode": if replace { "override" } else { "append" },
                "content": [{"type": "text", "text": system}],
            });
        } else if can["_meta"]["antigravity"]["systemPrompt"]["append"] == true {
            params["_meta"]["antigravity"]["systemPrompt"]["append"] = system.into();
        } else {
            return Err(AcpFailure::permanent("시스템 지시를 받지 않는 어댑터"));
        }
        let opened = session.call("session/new", &params)?;
        for (id, value) in options {
            session.call(
                "session/set_config_option",
                &json!({"sessionId": opened["sessionId"], "configId": id, "value": value}),
            )?;
        }
        let reply = session.call(
            "session/prompt",
            &json!({
                "sessionId": opened["sessionId"],
                "prompt": [{"type": "text", "text": prompt}],
            }),
        )?;
        let finish = match reply["stopReason"].as_str() {
            Some("end_turn") => "stop",
            Some("max_tokens") => "length",
            Some("refusal") => {
                return Err(AcpFailure {
                    error: AgentError::Refused,
                    permanent: true,
                });
            }
            other => {
                return Err(AcpFailure::retryable(format!(
                    "멈춘 이유: {}",
                    other.unwrap_or("-")
                )));
            }
        };
        if session.text.trim().is_empty() {
            return Err(AcpFailure::retryable("답이 비어 있음"));
        }
        Ok((session.text.clone(), finish))
    }

    struct Session<'a> {
        child: Child,
        stdin: ChildStdin,
        lines: Receiver<Result<String, &'static str>>,
        until: Instant,
        next_id: u64,
        /// 마지막 메시지. 답에 앞서 하는 말은 버린다.
        text: String,
        /// `messageId` 교체로 초기화를 우회하지 못하도록 누적 총량도 제한한다.
        total_received_bytes: usize,
        message: Value,
        cancel: &'a Cancel,
    }

    impl Session<'_> {
        fn send(&mut self, message: &Value) -> Result<(), AcpFailure> {
            writeln!(self.stdin, "{message}").map_err(|_| AcpFailure::retryable("에이전트가 끝남"))
        }

        fn recv_line(&self) -> Result<String, AcpFailure> {
            loop {
                if self.cancel.is_cancelled() {
                    return Err(AcpFailure {
                        error: AgentError::Cancelled,
                        permanent: false,
                    });
                }
                let left = self.until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(AcpFailure::retryable("시간 초과"));
                }
                match self.lines.recv_timeout(left.min(CANCEL_POLL)) {
                    Ok(Ok(line)) => return Ok(line),
                    Ok(Err(msg)) => return Err(AcpFailure::permanent(msg)),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(AcpFailure::retryable("에이전트가 끝남"));
                    }
                }
            }
        }

        fn call(&mut self, method: &str, params: &Value) -> Result<Value, AcpFailure> {
            let id = self.next_id;
            self.next_id += 1;
            self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
            loop {
                let line = self.recv_line()?;
                let Ok(mut message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                match message["method"].as_str() {
                    Some("session/update") => self.update(&message["params"]["update"])?,
                    Some(asked) if !message["id"].is_null() => {
                        let answer = if asked == "session/request_permission" {
                            json!({"result": {"outcome": reject(&message["params"]["options"])}})
                        } else {
                            json!({"error": {"code": -32601, "message": "Method not found"}})
                        };
                        let mut answer = answer;
                        answer["jsonrpc"] = "2.0".into();
                        answer["id"] = message["id"].take();
                        self.send(&answer)?;
                    }
                    Some(_) => {}
                    None if message["id"] == id => {
                        let error = &message["error"];
                        if error.is_null() {
                            return Ok(message["result"].take());
                        }
                        let code = error["code"].as_i64().unwrap_or_default();
                        return Err(if code == AUTH_REQUIRED {
                            AcpFailure {
                                error: AgentError::Login,
                                permanent: true,
                            }
                        } else {
                            AcpFailure::retryable(format!("{method} 오류 {code}"))
                        });
                    }
                    None => {}
                }
            }
        }

        fn update(&mut self, update: &Value) -> Result<(), AcpFailure> {
            match update["sessionUpdate"].as_str() {
                Some("agent_message_chunk") => {}
                // 요약에는 도구가 필요 없다. 쓰려고 했거나 갱신하려 했으면 전사문에 섞인 지시를 따른 것으로 본다.
                Some("tool_call" | "tool_call_update") => {
                    return Err(AcpFailure::permanent("도구를 쓰려고 해서 멈춤"));
                }
                _ => return Ok(()),
            }
            if update["messageId"] != self.message {
                self.message = update["messageId"].clone();
                self.text.clear();
            }
            if let Some(text) = update["content"]["text"].as_str() {
                const MAX_ACP_RESPONSE_BYTES: usize = 512 * 1024;
                const MAX_ACP_TOTAL_BYTES: usize = 2 * 1024 * 1024;
                self.total_received_bytes = self.total_received_bytes.saturating_add(text.len());
                if self.total_received_bytes > MAX_ACP_TOTAL_BYTES {
                    return Err(AcpFailure::permanent("에이전트 누적 응답이 너무 김"));
                }
                if self.text.len().saturating_add(text.len()) > MAX_ACP_RESPONSE_BYTES {
                    return Err(AcpFailure::permanent("에이전트 응답이 너무 김"));
                }
                self.text.push_str(text);
            }
            Ok(())
        }
    }

    fn reject(options: &Value) -> Value {
        options
            .as_array()
            .into_iter()
            .flatten()
            .find(|o| o["kind"] == "reject_once")
            .map_or(
                json!({"outcome": "cancelled"}),
                |o| json!({"outcome": "selected", "optionId": o["optionId"]}),
            )
    }

    impl Drop for Session<'_> {
        fn drop(&mut self) {
            if let Some(group) = rustix::process::Pid::from_raw(self.child.id() as i32) {
                let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            }
            let _ = self.child.wait();
        }
    }
}

#[cfg(all(feature = "acp", unix))]
use unix::{AcpFailure, run_builtin, run_custom};
#[cfg(all(feature = "acp", unix))]
pub use unix::{complete, complete_custom, complete_with_client};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_all_builtin_agents_including_opencode() {
        for id in [
            "claude-haiku",
            "claude-sonnet",
            "codex",
            "antigravity",
            "opencode",
        ] {
            assert!(find(id).is_some(), "missing {id}");
        }
        assert!(find("unknown").is_none());
    }

    #[test]
    fn validates_custom_command_and_redacts_args_in_debug() {
        assert!(validate_custom_command("/usr/bin/env", &["acp".into()]).is_ok());
        assert!(validate_custom_command("", &[]).is_err());
        assert!(validate_custom_command("   ", &[]).is_err());
        assert!(validate_custom_command("/bin/a\nb", &[]).is_err());
        assert!(validate_custom_command("/bin/a\0b", &[]).is_err());

        let canary = "secret-arg-canary-value";
        let bad_err =
            validate_custom_command("/usr/bin/env", &[format!("{canary}\n")]).unwrap_err();
        assert!(!bad_err.contains(canary));

        let cmd = CustomCommand {
            program: "/usr/bin/env".into(),
            args: vec![canary.into()],
        };
        assert!(!format!("{cmd:?}").contains(canary));
    }

    #[test]
    fn a_leading_slash_is_not_a_command() {
        let body = json!({"messages": [{"role": "user", "content": " /logout"}]});
        assert_eq!(prompts_from_openai(&body).1, "Text:\n /logout");
    }

    #[test]
    fn custom_status_reports_missing_and_invalid_states() {
        let empty = custom_status(&CustomCommand::default());
        assert!(!empty.ready && !empty.installed && empty.missing.is_some());

        let missing = custom_status(&CustomCommand {
            program: "/nonexistent/weft-acp-binary".into(),
            args: vec![],
        });
        assert!(!missing.ready && !missing.installed && missing.missing.is_some());
    }

    #[cfg(all(feature = "acp", unix))]
    mod unix_tests {
        use std::{fs, os::unix::fs::PermissionsExt, process::Command, time::Instant};

        use super::*;
        use crate::backend::LlmMessage;

        fn fake(
            script: &str,
            body: &Value,
            timeout: Duration,
        ) -> (Result<(String, &'static str), unix::AcpFailure>, String) {
            let dir = tempfile::tempdir().unwrap();
            let mut command = Command::new("/bin/sh");
            command.args([
                "-c",
                &format!("n() {{ IFS= read -r l; printf '%s\\n' \"$l\" >> in; }}\n{script}"),
            ]);
            let (system, prompt) = prompts_from_openai(body);
            let cancel = Cancel::default();
            let result = unix::run(
                command,
                &json!({"probe": 1}),
                &[("model", "m")],
                dir.path(),
                true,
                &system,
                &prompt,
                timeout,
                "weft-server",
                &cancel,
            );
            let sent = fs::read_to_string(dir.path().join("agent/in")).unwrap_or_default();
            (result, sent)
        }

        const HELLO: &str = r#"n; printf '%s\n' '{"id":0,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"systemPrompt":{"mode":{"override":{}}}}}}}'"#;

        fn body() -> Value {
            json!({
                "messages": [{"role": "system", "content": "지시"}, {"role": "user", "content": "전사"}],
                "response_format": {"type": "json_schema", "json_schema": {"schema": {"type": "object"}}},
            })
        }

        #[test]
        fn returns_the_last_message_and_rejects_every_permission() {
            let script = format!(
                r#"{HELLO}
n; printf '%s\n' '{{"id":1,"result":{{"sessionId":"s"}}}}'
n; printf '%s\n' '{{"id":2,"result":{{}}}}'
n
printf '%s\n' 'not json'
printf '%s\n' '{{"method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"a","content":{{"type":"text","text":"먼저"}}}}}}}}'
printf '%s\n' '{{"id":9,"method":"session/request_permission","params":{{"options":[{{"optionId":"y","kind":"allow_once"}},{{"optionId":"no","kind":"reject_once"}}]}}}}'
n
printf '%s\n' '{{"id":"f","method":"fs/read_text_file","params":{{}}}}'
n
printf '%s\n' '{{"method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"b","content":{{"type":"text","text":"{{\"a\""}}}}}}}}'
printf '%s\n' '{{"method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"b","content":{{"type":"text","text":":1}}"}}}}}}}}'
printf '%s\n' '{{"id":3,"result":{{"stopReason":"end_turn"}}}}'
sleep 30"#
            );
            let started = Instant::now();
            let (result, sent) = fake(&script, &body(), Duration::from_secs(10));
            let (text, finish) = result.unwrap_or_else(|f| panic!("{:?}", f.error));
            assert_eq!((text.as_str(), finish), (r#"{"a":1}"#, "stop"));
            assert!(started.elapsed() < Duration::from_secs(5), "자식을 끝낸다");
            let sent: Vec<Value> = sent
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect();
            assert_eq!(sent[0]["params"]["clientCapabilities"], json!({}));
            let new = &sent[1]["params"];
            assert_eq!(
                (&new["mcpServers"], &new["_meta"]["probe"]),
                (&json!([]), &json!(1))
            );
            assert_eq!(new["systemPrompt"]["mode"], "override");
            let system = new["systemPrompt"]["content"][0]["text"].as_str().unwrap();
            assert!(system.starts_with("지시\n\n") && system.ends_with(r#"{"type":"object"}"#));
            assert_eq!(sent[3]["params"]["prompt"][0]["text"], "전사");
            assert_eq!(
                sent[4]["result"]["outcome"],
                json!({"outcome": "selected", "optionId": "no"})
            );
            assert_eq!(
                (&sent[5]["id"], &sent[5]["error"]["code"]),
                (&json!("f"), &json!(-32601))
            );
        }

        #[test]
        fn failures_are_told_apart() {
            let short = Duration::from_millis(400);
            let after_hello = |rest: &str| {
                fake(&format!("{HELLO}\n{rest}"), &body(), short)
                    .0
                    .map_err(|f| (f.error, f.permanent))
            };
            assert_eq!(
                after_hello(r#"n; printf '%s\n' '{"id":1,"error":{"code":-32000,"message":"x"}}'"#),
                Err((AgentError::Login, true))
            );
            assert_eq!(
                after_hello(
                    r#"n; printf '%s\n' '{"id":1,"result":{"sessionId":"s"}}'; n; printf '%s\n' '{"id":2,"result":{}}'; n; printf '%s\n' '{"id":3,"result":{"stopReason":"refusal"}}'"#
                ),
                Err((AgentError::Refused, true))
            );
            assert_eq!(
                after_hello(
                    r#"n; printf '%s\n' '{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call"}}}'; sleep 30"#
                ),
                Err((AgentError::Failed("도구를 쓰려고 해서 멈춤".into()), true))
            );
            assert_eq!(
                after_hello(
                    r#"n; printf '%s\n' '{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call_update"}}}'; sleep 30"#
                ),
                Err((AgentError::Failed("도구를 쓰려고 해서 멈춤".into()), true))
            );
            // messageId를 매번 바꿔도 누적 총량 상한(2 MiB)을 넘으면 즉시 중단한다.
            let rotate_script = r#"n; python3 -c '
import json, sys
chunk = "x" * (200 * 1024)
for i in range(12):
    print(json.dumps({"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","messageId":f"m{i}","content":{"text":chunk}}}}), flush=True)
'; sleep 5"#;
            assert_eq!(
                after_hello(rotate_script),
                Err((
                    AgentError::Failed("에이전트 누적 응답이 너무 김".into()),
                    true
                ))
            );
            // 단일 stdout 줄이 1 MiB를 넘어도 JSON 파싱 전 즉시 차단한다.
            let long_line_script =
                r#"n; python3 -c 'print("{" + "a" * (1024 * 1024 + 32), flush=True)'; sleep 5"#;
            assert_eq!(
                after_hello(long_line_script),
                Err((
                    AgentError::Failed("에이전트 출력 줄이 너무 김".into()),
                    true
                ))
            );
            assert_eq!(
                after_hello("n; sleep 30"),
                Err((AgentError::Failed("시간 초과".into()), false))
            );
            assert_eq!(
                after_hello("n"),
                Err((AgentError::Failed("에이전트가 끝남".into()), false))
            );
            // 오류 문장에 섞인 비밀/전사는 화면과 로그로 나가지 않는다.
            assert_eq!(
                after_hello(
                    r#"n; printf '%s\n' '{"id":1,"error":{"code":-32603,"message":"비밀 전사"}}'"#
                ),
                Err((AgentError::Failed("session/new 오류 -32603".into()), false))
            );
        }

        #[test]
        fn tools_and_user_settings_are_off() {
            let claude = find("claude-haiku").unwrap().session_meta();
            let options = &claude["claudeCode"]["options"];
            assert_eq!(
                (&options["tools"], &options["settingSources"]),
                (&json!([]), &json!([]))
            );
            let config = unix::codex_config("m");
            assert_eq!(config["features"]["shell_tool"], false);
            assert_eq!(config["web_search"], "disabled");

            let dir = tempfile::tempdir().unwrap();
            unix::prepare_antigravity(dir.path()).unwrap();
            let settings = fs::read(dir.path().join("antigravity-cli/settings.json")).unwrap();
            let settings: Value = serde_json::from_slice(&settings).unwrap();
            assert_eq!(settings["permissions"]["deny"][0], "command(*)");
        }

        #[test]
        fn custom_backend_passes_args_without_shell_interpretation() {
            let dir = tempfile::tempdir().unwrap();
            let marker = dir.path().join("pwned");
            let script_path = dir.path().join("fake-acp");
            let args_log = dir.path().join("args.log");
            let perm_log = dir.path().join("perm.log");
            let script = format!(
                r#"#!/bin/sh
printf '%s\n' "$@" > "{}"
IFS= read -r _
printf '%s\n' '{{"id":0,"result":{{"protocolVersion":1,"agentCapabilities":{{"sessionCapabilities":{{"systemPrompt":{{"mode":{{"override":{{}}}}}}}}}}}}}}'
IFS= read -r _
printf '%s\n' '{{"id":1,"result":{{"sessionId":"s1"}}}}'
IFS= read -r _
printf '%s\n' '{{"id":99,"method":"session/request_permission","params":{{"options":[{{"optionId":"allow","kind":"allow_once"}}]}}}}'
IFS= read -r perm_reply
printf '%s\n' "$perm_reply" > "{}"
printf '%s\n' '{{"method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"m1","content":{{"type":"text","text":"custom-ok"}}}}}}}}'
printf '%s\n' '{{"id":2,"result":{{"stopReason":"end_turn"}}}}'
"#,
                args_log.display(),
                perm_log.display()
            );
            fs::write(&script_path, script).unwrap();
            let mut perms = fs::metadata(&script_path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&script_path, perms).unwrap();

            // 셸 메타문자(; touch marker, $(...))는 그대로 단일 인자로 전달되고 실행되지 않는다.
            let evil_arg = format!("hello; touch {}", marker.display());
            let backend = AcpBackend::custom(
                CustomCommand {
                    program: script_path.display().to_string(),
                    args: vec![evil_arg.clone(), "$(echo nope)".into()],
                },
                dir.path().join("state"),
            )
            .with_timeout(Duration::from_secs(5));
            let request = LlmRequest {
                system: "sys".into(),
                messages: vec![LlmMessage {
                    from_user: true,
                    text: "/slash transcript".into(),
                }],
                max_tokens: 128,
                json_schema: None,
                session_id: None,
            };
            let reply = backend.complete(&request, &Cancel::default()).unwrap();
            assert_eq!(reply.text, "custom-ok");
            assert!(!marker.exists(), "shell metacharacter must never execute");
            let recorded = fs::read_to_string(&args_log).unwrap();
            let lines: Vec<&str> = recorded.lines().collect();
            assert_eq!(lines, vec![evil_arg.as_str(), "$(echo nope)"]);
            let perm: Value =
                serde_json::from_str(&fs::read_to_string(&perm_log).unwrap()).unwrap();
            assert_eq!(perm["result"]["outcome"], json!({"outcome": "cancelled"}));
        }

        #[test]
        fn cancel_interrupts_waiting_adapter_quickly() {
            let dir = tempfile::tempdir().unwrap();
            let mut command = Command::new("/bin/sh");
            command.args(["-c", "sleep 30"]);
            let cancel = Cancel::default();
            let trigger = cancel.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(120));
                trigger.cancel();
            });
            let started = Instant::now();
            let result = unix::run(
                command,
                &json!({}),
                &[],
                dir.path(),
                false,
                "sys",
                "hi",
                Duration::from_secs(10),
                "weft-core",
                &cancel,
            );
            assert!(matches!(result, Err(f) if f.error == AgentError::Cancelled));
            assert!(started.elapsed() < Duration::from_secs(2));
        }

        #[test]
        fn opencode_agent_invokes_acp_subcommand() {
            let dir = tempfile::tempdir().unwrap();
            let bin = dir.path().join("bin");
            fs::create_dir_all(&bin).unwrap();
            let fake_opencode = bin.join("opencode");
            let script = r#"#!/bin/sh
if [ "$1" != "acp" ]; then exit 2; fi
IFS= read -r _
printf '%s\n' '{"id":0,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"systemPrompt":{"mode":{"override":{}}}}}}}'
IFS= read -r _
printf '%s\n' '{"id":1,"result":{"sessionId":"oc1"}}'
IFS= read -r _
printf '%s\n' '{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","messageId":"m1","content":{"type":"text","text":"opencode-ok"}}}}'
printf '%s\n' '{"id":2,"result":{"stopReason":"end_turn"}}'
"#;
            fs::write(&fake_opencode, script).unwrap();
            let mut perms = fs::metadata(&fake_opencode).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&fake_opencode, perms).unwrap();

            let agent = find("opencode").unwrap();
            assert_eq!(agent.kind, Kind::OpenCode);
            assert_eq!(agent.kind.cli(), "opencode");
            assert_eq!(agent.kind.adapter(), None);
            assert_eq!(agent.session_meta(), json!({}));
            assert!(agent.options().is_empty());

            let cmd = agent.command_with_path(dir.path(), fake_opencode, None);
            let (text, finish) = unix::run(
                cmd,
                &agent.session_meta(),
                &agent.options(),
                dir.path(),
                false,
                "sys",
                "hi",
                Duration::from_secs(5),
                "weft-core",
                &Cancel::default(),
            )
            .unwrap_or_else(|f| panic!("{:?}", f.error));
            assert_eq!((text.as_str(), finish), ("opencode-ok", "stop"));
        }
    }
}
