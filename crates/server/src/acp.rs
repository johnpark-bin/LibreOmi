//! 요약을 맡기는 에이전트. Agent Client Protocol v1로 어댑터를 요청마다 새로 띄운다.
//! 형식 확인(2026-12-24): <https://agentclientprotocol.com/protocol/v1/initialization>
//!
//! 전사문은 믿을 수 없는 글이고 에이전트는 원래 도구를 쓴다. 그래서 도구와 사용자 설정을 끄고, 파일과
//! 터미널을 내주지 않고, 허락 요청을 모두 거절한다. 끈 결과는 docs/specs/server.md에 있다.

use std::{
    env,
    ffi::OsString,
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

use crate::infer::InferError;

/// ACP의 "로그인이 필요함".
const AUTH_REQUIRED: i64 = -32_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Claude,
    Codex,
    Antigravity,
}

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
];

impl Kind {
    /// 사용자가 설치하고 로그인한 CLI.
    fn cli(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "agy",
        }
    }

    /// CLI가 ACP를 직접 말하지 않을 때의 어댑터와, 거기에 CLI의 경로를 알리는 환경 변수.
    fn adapter(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Claude => Some(("claude-agent-acp", "CLAUDE_CODE_EXECUTABLE")),
            Self::Codex => Some(("codex-acp", "CODEX_PATH")),
            Self::Antigravity => None,
        }
    }
}

pub fn find(id: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|a| a.id == id)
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

impl Agent {
    /// 바로 쓸 수 없으면 사용자가 할 일.
    pub fn missing(&self, dir: &Path) -> Option<String> {
        let cli = self.kind.cli();
        if program(cli).is_none() {
            return Some(format!("{cli} CLI를 설치하고 로그인하세요"));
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

    /// 고르기 전에 알아야 할 것.
    pub fn notice(&self) -> &'static str {
        match self.kind {
            Kind::Antigravity => {
                "준비됨. 요약할 글을 Google로 보냅니다. 데이터 사용을 끄지 않으면 사람이 볼 수 있습니다"
            }
            _ => "준비됨. 요약할 글을 업체로 보냅니다",
        }
    }

    fn command(&self, dir: &Path) -> Option<Command> {
        let cli = program(self.kind.cli())?;
        let mut command = match self.kind.adapter() {
            Some((adapter, variable)) => {
                let mut command = Command::new(program(adapter)?);
                command.env(variable, cli);
                command
            }
            None => Command::new(cli),
        };
        command.env("PATH", search_path());
        match self.kind {
            // Claude Code 안에서 서버를 띄웠을 때 자식이 자신을 그 안의 일로 여기지 않게 한다.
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
        }
        Some(command)
    }

    /// 세션을 연 뒤에 고르는 값. 받아들이지 않으면 다른 모델로 넘어가지 않고 실패한다.
    fn options(&self) -> Vec<(&'static str, &'static str)> {
        match self.kind {
            Kind::Antigravity => vec![("model", self.model), ("thought_level", "low")],
            _ => Vec::new(),
        }
    }

    /// 세션을 남기지 않고 도구를 끄는, 어댑터마다 다른 값.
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
            Kind::Antigravity => json!({}),
        }
    }
}

/// 서버만 쓰는 Codex 폴더.
pub fn codex_home(dir: &Path) -> PathBuf {
    dir.join("codex")
}

/// 요청마다 새로 만들고 지운다. Antigravity는 대화를 늘 디스크에 남기기 때문이다. 로그인은 키체인에 있다.
fn antigravity_home(dir: &Path) -> PathBuf {
    dir.join("antigravity")
}

fn prepare_antigravity(home: &Path) -> io::Result<()> {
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

fn codex_config(model: &str) -> Value {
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

#[derive(Debug, PartialEq, Eq)]
pub enum AgentError {
    /// 사용자가 다시 로그인해야 한다.
    Login,
    /// 관리 화면에 보일 이유. 전사 내용이 섞일 수 있는 에이전트의 문장은 넣지 않는다.
    Failed(String),
    Refused,
}

impl From<&AgentError> for InferError {
    fn from(e: &AgentError) -> Self {
        match e {
            AgentError::Refused => Self::Rejected("rejected_by_model"),
            _ => Self::Unavailable,
        }
    }
}

fn failed(reason: impl Into<String>) -> AgentError {
    AgentError::Failed(reason.into())
}

/// OpenAI Chat Completions 요청을 에이전트에 맡기고 같은 모양의 답을 돌려준다.
pub fn complete(
    agent: &Agent,
    dir: &Path,
    body: &Value,
    timeout: Duration,
) -> Result<Value, AgentError> {
    // 어댑터는 절대 경로만 받는다.
    let dir = &std::path::absolute(dir).map_err(|e| failed(e.to_string()))?;
    let command = agent
        .command(dir)
        .ok_or_else(|| failed("실행 파일이 없음"))?;
    let ask = || {
        run(
            command,
            &agent.session_meta(),
            &agent.options(),
            dir,
            body,
            timeout,
        )
    };
    if agent.kind != Kind::Antigravity {
        return ask();
    }
    let home = antigravity_home(dir);
    remove_dir(&home)
        .and_then(|()| prepare_antigravity(&home))
        .map_err(|e| failed(e.to_string()))?;
    let result = ask();
    if let Err(e) = remove_dir(&home) {
        log::error!("event=agent_cleanup_failed error=\"{e}\"");
    }
    result
}

fn run(
    mut command: Command,
    meta: &Value,
    options: &[(&str, &str)],
    dir: &Path,
    body: &Value,
    timeout: Duration,
) -> Result<Value, AgentError> {
    // 빈 폴더에서 돌린다. 에이전트가 읽을 프로젝트 설정이 없어야 한다.
    let cwd = dir.join("agent");
    for path in [&cwd, &codex_home(dir)] {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .map_err(|e| failed(e.to_string()))?;
    }
    let mut child = command
        .current_dir(&cwd)
        // 어댑터가 띄운 CLI까지 한꺼번에 끝낼 수 있게 묶는다.
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| failed(e.to_string()))?;
    let (tx, lines) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    let stdin = child.stdin.take().ok_or_else(|| failed("stdin이 없음"))?;
    let mut session = Session {
        child,
        stdin,
        lines,
        until: Instant::now() + timeout,
        next_id: 0,
        text: String::new(),
        message: Value::Null,
    };

    let hello = session.call(
        "initialize",
        &json!({
            "protocolVersion": 1,
            // 파일과 터미널을 내주지 않는다.
            "clientCapabilities": {},
            "clientInfo": {"name": "libreomi-server", "version": env!("CARGO_PKG_VERSION")},
        }),
    )?;
    if hello["protocolVersion"] != 1 {
        return Err(failed("ACP v1을 지원하지 않음"));
    }
    let (system, prompt) = prompts(body);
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
        return Err(failed("시스템 지시를 받지 않는 어댑터"));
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
        Some("refusal") => return Err(AgentError::Refused),
        other => return Err(failed(format!("멈춘 이유: {}", other.unwrap_or("-")))),
    };
    if session.text.trim().is_empty() {
        return Err(failed("답이 비어 있음"));
    }
    Ok(json!({
        "object": "chat.completion",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": session.text},
            "finish_reason": finish,
        }],
    }))
}

/// 시스템 지시와 사용자 글. ACP에는 출력 스키마가 없어 지시로 적는다.
fn prompts(body: &Value) -> (String, String) {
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
    // 어댑터는 `/`로 시작하는 글을 명령으로 읽는다.
    if prompt.trim_start().starts_with('/') {
        prompt.insert_str(0, "Text:\n");
    }
    (system.join("\n\n"), prompt)
}

struct Session {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    until: Instant,
    next_id: u64,
    /// 마지막 메시지. 답에 앞서 하는 말은 버린다.
    text: String,
    message: Value,
}

impl Session {
    fn send(&mut self, message: &Value) -> Result<(), AgentError> {
        writeln!(self.stdin, "{message}").map_err(|_| failed("에이전트가 끝남"))
    }

    fn call(&mut self, method: &str, params: &Value) -> Result<Value, AgentError> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            let left = self.until.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => failed("시간 초과"),
                mpsc::RecvTimeoutError::Disconnected => failed("에이전트가 끝남"),
            })?;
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
                        AgentError::Login
                    } else {
                        failed(format!("{method} 오류 {code}"))
                    });
                }
                None => {}
            }
        }
    }

    fn update(&mut self, update: &Value) -> Result<(), AgentError> {
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {}
            // 요약에는 도구가 필요 없다. 쓰려고 했으면 전사문에 섞인 지시를 따른 것으로 본다. 끝내면 하던
            // 일도 함께 멈춘다.
            Some("tool_call") => return Err(failed("도구를 쓰려고 해서 멈춤")),
            _ => return Ok(()),
        }
        if update["messageId"] != self.message {
            self.message = update["messageId"].clone();
            self.text.clear();
        }
        if let Some(text) = update["content"]["text"].as_str() {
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

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(group) = rustix::process::Pid::from_raw(self.child.id() as i32) {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 정해진 줄을 내는 셸 대역. 받은 줄은 `dir/agent/in`에 남긴다.
    fn fake(script: &str, body: &Value, timeout: Duration) -> (Result<Value, AgentError>, String) {
        let dir = tempfile::tempdir().unwrap();
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            &format!("n() {{ IFS= read -r l; printf '%s\\n' \"$l\" >> in; }}\n{script}"),
        ]);
        let result = run(
            command,
            &json!({"probe": 1}),
            &[("model", "m")],
            dir.path(),
            body,
            timeout,
        );
        let sent = std::fs::read_to_string(dir.path().join("agent/in")).unwrap_or_default();
        (result, sent)
    }

    const HELLO: &str = r#"n; echo '{"id":0,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"systemPrompt":{"mode":{"override":{}}}}}}}'"#;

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
n; echo '{{"id":1,"result":{{"sessionId":"s"}}}}'
n; echo '{{"id":2,"result":{{}}}}'
n
echo 'not json'
echo '{{"method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"a","content":{{"type":"text","text":"먼저"}}}}}}}}'
echo '{{"id":9,"method":"session/request_permission","params":{{"options":[{{"optionId":"y","kind":"allow_once"}},{{"optionId":"no","kind":"reject_once"}}]}}}}'
n
echo '{{"id":"f","method":"fs/read_text_file","params":{{}}}}'
n
echo '{{"method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"b","content":{{"type":"text","text":"{{\"a\""}}}}}}}}'
echo '{{"method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"b","content":{{"type":"text","text":":1}}"}}}}}}}}'
echo '{{"id":3,"result":{{"stopReason":"end_turn"}}}}'
sleep 30"#
        );
        // sh의 echo가 역슬래시를 풀지 않게 printf로 바꾼다.
        let script = script.replace("echo '", "printf '%s\\n' '");
        let started = Instant::now();
        let (result, sent) = fake(&script, &body(), Duration::from_secs(10));
        assert_eq!(
            result.unwrap()["choices"][0]["message"]["content"],
            r#"{"a":1}"#
        );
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
        let short = Duration::from_millis(300);
        let after_hello = |rest: &str| fake(&format!("{HELLO}\n{rest}"), &body(), short).0;
        assert_eq!(
            after_hello(r#"n; echo '{"id":1,"error":{"code":-32000,"message":"x"}}'"#),
            Err(AgentError::Login)
        );
        assert_eq!(
            after_hello(
                r#"n; echo '{"id":1,"result":{"sessionId":"s"}}'; n; echo '{"id":2,"result":{}}'; n; echo '{"id":3,"result":{"stopReason":"refusal"}}'"#
            ),
            Err(AgentError::Refused)
        );
        assert_eq!(
            after_hello(
                r#"n; echo '{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call"}}}'; sleep 30"#
            ),
            Err(failed("도구를 쓰려고 해서 멈춤"))
        );
        assert_eq!(after_hello("n; sleep 30"), Err(failed("시간 초과")));
        assert_eq!(after_hello("n"), Err(failed("에이전트가 끝남")));
        // 오류 문장에 섞인 내용은 화면과 로그로 나가지 않는다.
        assert_eq!(
            after_hello(r#"n; echo '{"id":1,"error":{"code":-32603,"message":"비밀 전사"}}'"#),
            Err(failed("session/new 오류 -32603"))
        );
    }

    #[test]
    fn a_leading_slash_is_not_a_command() {
        let body = json!({"messages": [{"role": "user", "content": " /logout"}]});
        assert_eq!(prompts(&body).1, "Text:\n /logout");
    }

    #[test]
    fn tools_and_user_settings_are_off() {
        let claude = find("claude-haiku").unwrap().session_meta();
        let options = &claude["claudeCode"]["options"];
        assert_eq!(
            (&options["tools"], &options["settingSources"]),
            (&json!([]), &json!([]))
        );
        let config = codex_config("m");
        assert_eq!(config["features"]["shell_tool"], false);
        assert_eq!(config["web_search"], "disabled");

        let dir = tempfile::tempdir().unwrap();
        prepare_antigravity(dir.path()).unwrap();
        let settings = fs::read(dir.path().join("antigravity-cli/settings.json")).unwrap();
        let settings: Value = serde_json::from_slice(&settings).unwrap();
        assert_eq!(settings["permissions"]["deny"][0], "command(*)");
    }
}
