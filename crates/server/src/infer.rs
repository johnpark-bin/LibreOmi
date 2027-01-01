//! 추론. 실제 구현은 `llama-server`를 전사와 LLM에 하나씩 자식 프로세스로 둔다.

#[cfg(any(target_os = "linux", test))]
use std::{env, path::Path};
use std::{
    ffi::OsString,
    io::{BufRead, BufReader},
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use weft_core::{
    audio::{pcm_to_bytes, wav_header},
    backend::http,
};

use crate::{
    acp::{self, Agent, AgentError},
    admin::Level,
    config::{Store, random_secret},
    models::{self, Role},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InferError {
    /// 모델이 준비되지 않았거나 추론이 죽었다. 다시 하면 될 수 있다.
    Unavailable,
    /// 모델이 요청을 거부했다.
    Rejected(&'static str),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleStatus {
    pub model: Option<String>,
    pub ready: bool,
    /// 관리 화면에 보여 줄 설명.
    pub detail: String,
}

const LOADING: &str = "모델을 올리는 중";
const STOPPING: &str = "멈추는 중";
const LAST_FAILED: &str = "마지막 요청 실패";

impl RoleStatus {
    pub fn level(&self) -> Level {
        match self.detail.as_str() {
            _ if self.model.is_none() => Level::Off,
            LOADING | STOPPING => Level::Busy,
            detail if self.ready && !detail.starts_with(LAST_FAILED) => Level::Ok,
            _ => Level::Warn,
        }
    }
}

/// 블로킹이다. 비동기 코드는 `spawn_blocking`이나 전용 스레드에서 부른다.
pub trait Inference: Send + Sync {
    fn status(&self, role: Role) -> RoleStatus;
    /// 발화 하나(16 kHz 모노, 30초까지). 빈 언어는 자동 감지다.
    fn transcribe(&self, pcm: &[i16], language: &str) -> Result<String, InferError>;
    /// OpenAI Chat Completions 요청과 응답 본문.
    fn complete(&self, body: &Value) -> Result<Value, InferError>;
}

const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(120);
/// 폰의 LLM 시간 제한과 같다. 폰이 포기한 요청이 더 오래 모델을 붙잡지 않는다.
const COMPLETE_TIMEOUT: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_millis(300);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// 이만큼 살아 있었으면 다음 실패의 대기를 처음부터 센다.
const STABLE: Duration = Duration::from_secs(60);

/// 서버가 SIGKILL로 죽어도 자식이 남지 않게 한다. macOS·Linux 공통으로
/// 서버가 쥔 stdin 파이프가 닫히면 셸이 자식을 끝낸다.
const WRAPPER: &str = r#"exec 3<&0
"$@" </dev/null 3<&- & child=$!
{ cat <&3; kill $child; sleep 5; kill -9 $child; } >/dev/null 2>&1 & watch=$!
exec 3<&-
wait $child; code=$?
kill $watch 2>/dev/null
exit $code"#;

struct Endpoint {
    url: String,
    key: String,
}

#[derive(Default)]
struct Slot {
    status: RoleStatus,
    endpoint: Option<Arc<Endpoint>>,
}

#[derive(PartialEq)]
struct Wanted {
    model: &'static str,
    program: PathBuf,
    args: Vec<OsString>,
}

pub struct Llama {
    store: Arc<Store>,
    slots: [Mutex<Slot>; 2],
    /// 에이전트를 부른 마지막 결과. 부르는 동안 잡고 있어 한 번에 하나만 돈다.
    agent: Mutex<()>,
    agent_error: Mutex<Option<(&'static str, String)>>,
}

impl Llama {
    /// 역할마다 스레드 하나가 설정과 모델 파일을 보고 자식을 띄우고, 바뀌면 다시 띄운다.
    pub fn start(store: Arc<Store>) -> Arc<Self> {
        let llama = Arc::new(Self {
            store,
            slots: Default::default(),
            agent: Mutex::default(),
            agent_error: Mutex::default(),
        });
        for role in [Role::Stt, Role::Llm] {
            let llama = llama.clone();
            thread::spawn(move || llama.supervise(role));
        }
        llama
    }

    fn slot(&self, role: Role) -> std::sync::MutexGuard<'_, Slot> {
        self.slots[role as usize].lock().unwrap()
    }

    fn set(&self, role: Role, model: Option<&str>, detail: String, endpoint: Option<Endpoint>) {
        let mut slot = self.slot(role);
        slot.status = RoleStatus {
            model: model.map(str::to_owned),
            ready: endpoint.is_some(),
            detail,
        };
        slot.endpoint = endpoint.map(Arc::new);
    }

    fn wanted(&self, role: Role) -> Result<Wanted, (Option<String>, &'static str)> {
        let config = self.store.get();
        let id = match role {
            Role::Stt => config.stt_model,
            Role::Llm => config.llm_model,
        };
        let id = id.ok_or((None, "모델을 고르지 않음"))?;
        let Some(model) = models::find(&id).filter(|m| m.role == Some(role)) else {
            return Err((Some(id), "모르는 모델"));
        };
        if !model.installed(&self.store.dir) {
            return Err((Some(id), "모델을 내려받지 않음"));
        }
        let Some(program) = models::llama_server(&self.store.dir, config.runtime.as_deref()) else {
            return Err((Some(id), "모델 화면에서 llama.cpp를 받으세요"));
        };
        let mut args: Vec<OsString> = Vec::new();
        for (flag, file) in ["-m", "--mmproj"].iter().zip(model.files) {
            args.extend([(*flag).into(), file.resolve_path(&self.store.dir).into()]);
        }
        // 요청을 하나씩 처리하고 프롬프트 캐시를 끈다. 기본값은 메모리를 8 GiB까지 더 쓴다.
        args.extend(
            ["-np", "1", "--cache-ram", "0", "--no-ui", "--offline"]
                .iter()
                .map(Into::into),
        );
        if role == Role::Llm {
            // 사고 과정이 max_tokens를 먹으면 요약이 잘린다.
            args.extend(["-c", "16384", "--reasoning", "off"].iter().map(Into::into));
        }
        Ok(Wanted {
            model: model.id,
            program,
            args,
        })
    }

    fn supervise(&self, role: Role) {
        let mut backoff = Duration::from_secs(1);
        loop {
            if role == Role::Llm
                && let Some(agent) = self.agent()
            {
                self.watch_agent(agent);
                thread::sleep(POLL);
                continue;
            }
            let wanted = match self.wanted(role) {
                Ok(wanted) => wanted,
                Err((model, reason)) => {
                    self.set(role, model.as_deref(), reason.into(), None);
                    thread::sleep(POLL);
                    continue;
                }
            };
            let started = Instant::now();
            let Some(reason) = self.run_child(role, &wanted) else {
                backoff = Duration::from_secs(1);
                continue;
            };
            if started.elapsed() > STABLE {
                backoff = Duration::from_secs(1);
            }
            log::warn!(
                "event=inference_exited role={role:?} model={} retry_s={} reason=\"{reason}\"",
                wanted.model,
                backoff.as_secs()
            );
            let detail = format!("{}초 뒤 다시 시작: {reason}", backoff.as_secs());
            self.set(role, Some(wanted.model), detail, None);
            let until = Instant::now() + backoff;
            while Instant::now() < until && self.wanted(role).as_ref() == Ok(&wanted) {
                thread::sleep(POLL);
            }
            backoff = (backoff * 2).min(MAX_BACKOFF);
        }
    }

    fn agent(&self) -> Option<&'static Agent> {
        acp::find(&self.store.get().llm_model?)
    }

    fn watch_agent(&self, agent: &'static Agent) {
        let missing = agent.missing(&self.store.dir);
        let failed = self.agent_error.lock().unwrap().clone();
        let mut slot = self.slot(Role::Llm);
        slot.endpoint = None;
        slot.status = RoleStatus {
            model: Some(agent.id.into()),
            ready: missing.is_none(),
            detail: match (missing, failed) {
                (Some(todo), _) => todo,
                (None, Some((id, reason))) if id == agent.id => {
                    format!("{LAST_FAILED}: {reason}")
                }
                _ => agent.notice().into(),
            },
        };
    }

    fn ask_agent(&self, agent: &'static Agent, body: &Value) -> Result<Value, InferError> {
        let _one = self.agent.lock().unwrap();
        let result = acp::complete(agent, &self.store.dir, body, COMPLETE_TIMEOUT);
        let reason = result.as_ref().err().map(|e| match e {
            AgentError::Login => "로그인이 필요합니다".to_owned(),
            AgentError::Refused => "모델이 거절함".to_owned(),
            AgentError::Cancelled => "취소됨".to_owned(),
            AgentError::Failed(reason) => reason.clone(),
        });
        if let Some(reason) = &reason {
            log::warn!("event=agent_failed agent={} reason=\"{reason}\"", agent.id);
        }
        *self.agent_error.lock().unwrap() = reason.map(|r| (agent.id, r));
        result.map_err(|e| (&e).into())
    }

    /// 자식이 스스로 끝나면 이유를, 설정이 바뀌어 끝냈으면 `None`을 돌려준다.
    fn run_child(&self, role: Role, wanted: &Wanted) -> Option<String> {
        self.set(role, Some(wanted.model), LOADING.into(), None);
        let port = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).and_then(|l| l.local_addr()) {
            Ok(addr) => addr.port(),
            Err(e) => return Some(e.to_string()),
        };
        let key = random_secret();
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", WRAPPER, "llama"])
            .arg(&wanted.program)
            .args(&wanted.args)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            // 인자로 넘기면 `ps`에 보인다.
            .env("LLAMA_API_KEY", &key)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(target_os = "linux")]
        if let Some(dir) = wanted.program.parent() {
            command.env(
                "LD_LIBRARY_PATH",
                prepend_search_path(dir, env::var_os("LD_LIBRARY_PATH")),
            );
        }
        let child = command.spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(e) => return Some(e.to_string()),
        };
        let started = Instant::now();
        log::info!(
            "event=inference_started role={role:?} model={}",
            wanted.model
        );

        // 준비된 뒤의 출력에는 전사 내용이 섞일 수 있어 읽기만 하고 버린다.
        let last_error = Arc::new(Mutex::new(Some(String::new())));
        let reader = child.stderr.take().map(|stderr| {
            let last_error = last_error.clone();
            thread::spawn(move || {
                for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                    if let Some(kept) = &mut *last_error.lock().unwrap() {
                        let line = String::from_utf8_lossy(&line);
                        if line.contains("error") || line.contains("failed") {
                            *kept = line.trim().chars().take(200).collect();
                        }
                    }
                }
            })
        });

        let agent = http::agent(Duration::from_secs(2));
        let url = format!("http://127.0.0.1:{port}");
        let mut ready = false;
        loop {
            match child.try_wait() {
                Ok(None) => {}
                Ok(Some(status)) => {
                    // 자식이 닫은 파이프에 남은 마지막 줄까지 읽는다.
                    if let Some(reader) = reader {
                        let _ = reader.join();
                    }
                    let line = last_error.lock().unwrap().take().unwrap_or_default();
                    return Some(if line.is_empty() {
                        status.to_string()
                    } else {
                        line
                    });
                }
                Err(e) => return Some(e.to_string()),
            }
            if self.wanted(role).as_ref() != Ok(wanted) {
                self.set(role, Some(wanted.model), STOPPING.into(), None);
                // `wait`가 stdin을 먼저 닫아 셸이 자식을 끝낸다.
                let _ = child.wait();
                log::info!(
                    "event=inference_stopped role={role:?} model={}",
                    wanted.model
                );
                return None;
            }
            if !ready
                && agent
                    .get(format!("{url}/health"))
                    .call()
                    .is_ok_and(|r| r.status() == 200)
            {
                ready = true;
                *last_error.lock().unwrap() = None;
                let endpoint = Endpoint {
                    url: url.clone(),
                    key: key.clone(),
                };
                self.set(role, Some(wanted.model), "준비됨".into(), Some(endpoint));
                log::info!(
                    "event=inference_ready role={role:?} model={} load_ms={}",
                    wanted.model,
                    started.elapsed().as_millis()
                );
            }
            thread::sleep(POLL);
        }
    }

    fn post(
        &self,
        role: Role,
        path: &str,
        content_type: &str,
        body: &[u8],
        timeout: Duration,
    ) -> Result<Value, InferError> {
        let endpoint = self
            .slot(role)
            .endpoint
            .clone()
            .ok_or(InferError::Unavailable)?;
        let mut response = http::agent(timeout)
            .post(format!("{}{path}", endpoint.url))
            .header("Authorization", format!("Bearer {}", endpoint.key))
            .content_type(content_type)
            .send(body)
            .map_err(|_| InferError::Unavailable)?;
        let status = response.status().as_u16();
        let value: Value = response.body_mut().read_json().unwrap_or_default();
        match status {
            200 => Ok(value),
            400..=499 if value["error"]["type"] == "exceed_context_size_error" => {
                Err(InferError::Rejected("context_too_long"))
            }
            400..=499 => Err(InferError::Rejected("rejected_by_model")),
            _ => Err(InferError::Unavailable),
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn prepend_search_path(dir: &Path, existing: Option<OsString>) -> OsString {
    let mut dirs = vec![dir.to_path_buf()];
    if let Some(existing) = existing {
        dirs.extend(env::split_paths(&existing).filter(|p| !p.as_os_str().is_empty()));
    }
    env::join_paths(dirs).unwrap_or_else(|_| dir.as_os_str().to_os_string())
}

impl Inference for Llama {
    fn status(&self, role: Role) -> RoleStatus {
        self.slot(role).status.clone()
    }

    fn transcribe(&self, pcm: &[i16], language: &str) -> Result<String, InferError> {
        let boundary = random_secret();
        let part =
            |name: &str| format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"");
        let pcm = pcm_to_bytes(pcm);
        let body = [
            format!("{}\r\n\r\n{language}\r\n", part("language")).as_bytes(),
            format!(
                "{}; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n",
                part("file")
            )
            .as_bytes(),
            &wav_header(pcm.len() as u32),
            &pcm,
            format!("\r\n--{boundary}--\r\n").as_bytes(),
        ]
        .concat();
        let reply = self.post(
            Role::Stt,
            "/v1/audio/transcriptions",
            &format!("multipart/form-data; boundary={boundary}"),
            &body,
            TRANSCRIBE_TIMEOUT,
        )?;
        let text = reply["text"].as_str().ok_or(InferError::Unavailable)?;
        Ok(text.trim().to_owned())
    }

    fn complete(&self, body: &Value) -> Result<Value, InferError> {
        if let Some(agent) = self.agent() {
            return self.ask_agent(agent, body);
        }
        self.post(
            Role::Llm,
            "/v1/chat/completions",
            "application/json",
            body.to_string().as_bytes(),
            COMPLETE_TIMEOUT,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};

    use super::*;

    /// `/health`와 전사에 답하고 실행 기록을 남기는 가짜 `llama-server`.
    const FAKE: &str = r#"#!/usr/bin/env python3
import http.server, json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
arg = lambda name: sys.argv[sys.argv.index(name) + 1]
with open(here + "/runs", "a") as f:
    f.write(json.dumps([os.getpid(), arg("--host"), arg("-m"), os.environ["LLAMA_API_KEY"] in sys.argv, os.environ.get("LD_LIBRARY_PATH", "")]) + "\n")
if os.path.exists(here + "/broken"):
    sys.exit("error: cannot load")
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def reply(self, code, body):
        body = json.dumps(body).encode()
        self.send_response(code)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self): self.reply(200, {})
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        if self.headers["Authorization"] != "Bearer " + os.environ["LLAMA_API_KEY"]:
            return self.reply(401, {})
        wav = body[body.index(b"RIFF"):]
        self.reply(200, {"text": " %d %s" % (int.from_bytes(wav[40:44], "little"), b"\r\n\r\nko\r\n" in body)})
http.server.HTTPServer((arg("--host"), int(arg("--port"))), H).serve_forever()
"#;

    fn runs(dir: &Path) -> Vec<Value> {
        fs::read_to_string(dir.join("runs"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn until(what: &str, mut check: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !check() {
            assert!(Instant::now() < deadline, "{what}");
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn alive(pid: &Value) -> bool {
        Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    #[test]
    fn child_is_private_restarted_and_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path().into()).unwrap());
        let program = models::runtime_program(dir.path());
        let runtime = program.parent().unwrap().to_owned();
        fs::create_dir_all(&runtime).unwrap();
        fs::write(&program, FAKE).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let model = models::CATALOG
            .iter()
            .find(|m| m.role == Some(Role::Stt))
            .unwrap();
        fs::create_dir_all(dir.path().join("models")).unwrap();
        for file in model.files {
            fs::write(file.path(dir.path()), "").unwrap();
        }

        let llama = Llama::start(store.clone());
        assert_eq!(
            llama.transcribe(&[0; 10], "ko"),
            Err(InferError::Unavailable)
        );
        store
            .update(|c| c.stt_model = Some(model.id.into()))
            .unwrap();
        let ready = || llama.status(Role::Stt).ready;
        until("준비", ready);
        assert_eq!(llama.transcribe(&[0; 10], "ko").unwrap(), "20 True");
        let first = runs(&runtime)[0].clone();
        assert_eq!((&first[1], &first[3]), (&"127.0.0.1".into(), &false.into()));
        #[cfg(target_os = "linux")]
        assert_eq!(
            first[4].as_str().unwrap().split(':').next(),
            Some(runtime.to_str().unwrap())
        );

        // 죽으면 다시 띄운다. 계속 실패하는 동안에는 이유를 보여 준다.
        fs::write(runtime.join("broken"), "").unwrap();
        Command::new("/bin/kill")
            .args(["-9", &first[0].to_string()])
            .status()
            .unwrap();
        until("실패 이유", || {
            llama.status(Role::Stt).detail.contains("cannot load")
        });
        assert_eq!(
            llama.transcribe(&[0; 10], "ko"),
            Err(InferError::Unavailable)
        );
        fs::remove_file(runtime.join("broken")).unwrap();
        until("재시작", ready);

        let last = runs(&runtime).last().unwrap()[0].clone();
        assert!(alive(&last));
        store.update(|c| c.stt_model = None).unwrap();
        until("종료", || !alive(&last));
        until("상태", || llama.status(Role::Stt).model.is_none());
    }

    #[test]
    fn prepend_search_path_puts_runtime_dir_first() {
        let dir = Path::new("/opt/libreomi/runtime");
        assert_eq!(prepend_search_path(dir, None), OsString::from(dir));
        assert_eq!(
            prepend_search_path(dir, Some(OsString::from("/usr/lib:/usr/local/lib"))),
            OsString::from("/opt/libreomi/runtime:/usr/lib:/usr/local/lib")
        );
    }
}
