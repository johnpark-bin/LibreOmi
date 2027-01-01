//! 추론. `llama-server`(GGUF), `weft_core::backend::tinyasr`(순수 Rust),
//! `whisper-cli`, `sherpa-onnx` v2.0.4 CLI(`SenseVoice`·`Nemotron`·공용 화자 구분)를 함께 관리한다.

#[cfg(any(unix, test))]
use std::env;
use std::{
    ffi::OsString,
    io::{self, BufRead, BufReader, Write},
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tempfile::NamedTempFile;
use weft_core::{
    audio::{pcm_to_bytes, wav_header},
    backend::{AudioFormat, Cancel, SttBackend, SttOptions, http, tinyasr::TinyAsr},
    diarization::{
        SpeakerTurn, assign_speakers_by_relative_overlap, should_run_on_device_diarization,
    },
    model::Segment,
    recording::RecordingFile,
    settings::OnDeviceModelOptions,
};

use crate::{
    acp::{self, Agent, AgentError},
    admin::Level,
    config::{Config, Store, random_secret},
    models::{self, Model, Role, RuntimeKind},
    queue::Piece,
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
const TEMP_FRAME_SAMPLES: usize = 1_600;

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
    /// 현재 설정과 모델 설치 상태를 기준으로 공용 화자 구분을 실행할 수 있는지 반환한다.
    fn diarization_enabled(&self, _stt_model_id: &str) -> bool {
        false
    }
    /// 공용 화자 구분(`pyannote-segmentation-3.0` + `CAM++`/`TitaNet`)을 실행해 화자 구간을 돌려준다.
    fn diarize_wav(&self, _wav_path: &Path, _stt_model_id: &str) -> Vec<SpeakerTurn> {
        Vec::new()
    }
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
    tinyasr: Mutex<Option<TinyAsr>>,
    /// 에이전트를 부른 마지막 결과. 부르는 동안 잡고 있어 한 번에 하나만 돈다.
    agent: Mutex<()>,
    agent_error: Mutex<Option<(&'static str, String)>>,
}

impl Llama {
    /// 역할마다 스레드 하나가 설정과 모델 파일을 보고 자식을 띄우거나 내장/CLI 상태를 갱신한다.
    pub fn start(store: Arc<Store>) -> Arc<Self> {
        let llama = Arc::new(Self {
            store,
            slots: Default::default(),
            tinyasr: Mutex::default(),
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

    fn set(
        &self,
        role: Role,
        model: Option<&str>,
        ready: bool,
        detail: String,
        endpoint: Option<Endpoint>,
    ) {
        let mut slot = self.slot(role);
        slot.status = RoleStatus {
            model: model.map(str::to_owned),
            ready,
            detail,
        };
        slot.endpoint = endpoint.map(Arc::new);
    }

    fn non_llama_stt_status(&self, model: &Model) -> (bool, String) {
        if !model.installed(&self.store.dir) {
            return (false, "모델을 내려받지 않음".into());
        }
        match model.runtime_kind {
            RuntimeKind::TinyAsr => {
                if models::tinyasr_root(&self.store.dir).is_some() {
                    (true, "준비됨 (코어 내장 TinyASR)".into())
                } else {
                    (false, "TinyASR 모델 팩을 내려받으세요".into())
                }
            }
            RuntimeKind::WhisperCli => {
                if models::whisper_cli(&self.store.dir).is_some() {
                    (true, "준비됨 (whisper-cli)".into())
                } else {
                    (
                        false,
                        "whisper-cli가 필요합니다 (예: brew install whisper-cpp)".into(),
                    )
                }
            }
            RuntimeKind::SherpaOnnx => {
                let bin_name = sherpa_stt_bin_name(model.id);
                if models::sherpa_bin(&self.store.dir, bin_name).is_some() {
                    (true, "준비됨 (sherpa-onnx)".into())
                } else {
                    (
                        false,
                        "모델 화면에서 sherpa-onnx v2.0.4 런타임을 받으세요".into(),
                    )
                }
            }
            RuntimeKind::LlamaServer | RuntimeKind::Acp => (false, "지원하지 않는 런타임".into()),
        }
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
        if model.runtime_kind != RuntimeKind::LlamaServer {
            return Err((Some(id), ""));
        }
        if !model.installed(&self.store.dir) {
            return Err((Some(id), "모델을 내려받지 않음"));
        }
        let Some(program) = models::llama_server(&self.store.dir, config.runtime.as_deref()) else {
            return Err((Some(id), "모델 화면에서 llama.cpp를 받으세요"));
        };
        let args = build_llama_args(role, model, &self.store.dir, &config.model_options);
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
            if role == Role::Stt
                && let Some(model) = self.stt_model()
                && model.runtime_kind != RuntimeKind::LlamaServer
            {
                let (ready, detail) = self.non_llama_stt_status(model);
                self.set(role, Some(model.id), ready, detail, None);
                thread::sleep(POLL);
                continue;
            }
            let wanted = match self.wanted(role) {
                Ok(wanted) => wanted,
                Err((model, reason)) => {
                    self.set(role, model.as_deref(), false, reason.into(), None);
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
            self.set(role, Some(wanted.model), false, detail, None);
            let until = Instant::now() + backoff;
            while Instant::now() < until && self.wanted(role).as_ref() == Ok(&wanted) {
                thread::sleep(POLL);
            }
            backoff = (backoff * 2).min(MAX_BACKOFF);
        }
    }

    fn stt_model(&self) -> Option<&'static Model> {
        let id = self.store.get().stt_model?;
        models::find(&id).filter(|m| m.role == Some(Role::Stt))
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
        self.set(role, Some(wanted.model), false, LOADING.into(), None);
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

        let agent = http::agent_no_proxy(Duration::from_secs(2));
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
                self.set(role, Some(wanted.model), false, STOPPING.into(), None);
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
                self.set(
                    role,
                    Some(wanted.model),
                    true,
                    "준비됨".into(),
                    Some(endpoint),
                );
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
        let mut response = http::agent_no_proxy(timeout)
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

    fn transcribe_tinyasr(
        &self,
        pcm: &[i16],
        language: &str,
        config: &Config,
    ) -> Result<String, InferError> {
        let root = models::tinyasr_root(&self.store.dir).ok_or(InferError::Unavailable)?;
        let backend = {
            let mut slot = self.tinyasr.lock().unwrap();
            let engine = slot.get_or_insert_with(|| TinyAsr::new(Some(root.clone())));
            engine.set_dir(Some(root));
            engine.set_threads(config.model_options.tinyasr.threads);
            engine.clone()
        };
        let temp = write_temp_pcm_recording(pcm).map_err(|_| InferError::Unavailable)?;
        let recording = RecordingFile {
            path: temp.path().to_owned(),
            format: AudioFormat::Pcm16,
            started_at: 0,
        };
        let effective_lang = effective_language(language, &config.model_options.tinyasr.language);
        let options = SttOptions {
            input: AudioFormat::Pcm16,
            language: effective_lang.to_owned(),
            terms: Vec::new(),
        };
        let segments = backend
            .transcribe(&recording, &options, &Cancel::default())
            .map_err(|_| InferError::Unavailable)?;
        let text = segments
            .into_iter()
            .map(|s| s.text.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        Ok(text)
    }

    fn transcribe_whisper(
        &self,
        model: &Model,
        pcm: &[i16],
        language: &str,
        config: &Config,
    ) -> Result<String, InferError> {
        let cli = models::whisper_cli(&self.store.dir).ok_or(InferError::Unavailable)?;
        let file = model.files.first().ok_or(InferError::Unavailable)?;
        let model_path = models::resolve_model_file(&self.store.dir, model, file);
        if !model_path.is_file() {
            return Err(InferError::Unavailable);
        }
        let wav = write_temp_wav(pcm).map_err(|_| InferError::Unavailable)?;
        let lang = effective_language(language, &config.model_options.whisper.language);
        let mut cmd = Command::new(cli);
        cmd.args(["-m"])
            .arg(&model_path)
            .args(["-f"])
            .arg(wav.path())
            .args(["-l", if lang.is_empty() { "auto" } else { lang }])
            .args(["-nt", "-np"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if config.model_options.whisper.threads > 0 {
            cmd.args(["-t", &config.model_options.whisper.threads.to_string()]);
        }
        let output = cmd.output().map_err(|_| InferError::Unavailable)?;
        if !output.status.success() {
            return Err(InferError::Unavailable);
        }
        Ok(clean_whisper_output(&String::from_utf8_lossy(
            &output.stdout,
        )))
    }

    fn transcribe_sherpa(
        &self,
        model: &Model,
        pcm: &[i16],
        language: &str,
        config: &Config,
    ) -> Result<String, InferError> {
        let bin_name = sherpa_stt_bin_name(model.id);
        let cli = models::sherpa_bin(&self.store.dir, bin_name).ok_or(InferError::Unavailable)?;
        let wav = write_temp_wav(pcm).map_err(|_| InferError::Unavailable)?;
        let args = build_sherpa_stt_args(
            model,
            &self.store.dir,
            wav.path(),
            language,
            &config.model_options,
        )
        .ok_or(InferError::Unavailable)?;
        let mut cmd = Command::new(&cli);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        apply_sherpa_lib_env(&mut cmd, &cli);
        let output = cmd.output().map_err(|_| InferError::Unavailable)?;
        if !output.status.success() {
            return Err(InferError::Unavailable);
        }
        Ok(parse_sherpa_stt_output(&String::from_utf8_lossy(
            &output.stdout,
        )))
    }

    fn transcribe_llama(
        &self,
        model: &Model,
        pcm: &[i16],
        language: &str,
        config: &Config,
    ) -> Result<String, InferError> {
        let opt_lang = match model.id {
            models::COHERE_2B_ID => config.model_options.cohere.language.as_str(),
            models::QWEN3_ASR_1_7B_ID | models::QWEN3_ASR_0_6B_ID => {
                config.model_options.qwen_asr.language.as_str()
            }
            _ => "",
        };
        let lang = effective_language(language, opt_lang);
        let boundary = random_secret();
        let part =
            |name: &str| format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"");
        let pcm = pcm_to_bytes(pcm);
        let body = [
            format!("{}\r\n\r\n{lang}\r\n", part("language")).as_bytes(),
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
}

fn sherpa_stt_bin_name(model_id: &str) -> &'static str {
    if model_id == models::NEMOTRON_560MS_ID {
        "sherpa-onnx"
    } else {
        "sherpa-onnx-offline"
    }
}

fn effective_language<'a>(requested: &'a str, configured: &'a str) -> &'a str {
    let req = requested.trim();
    if !req.is_empty() {
        req
    } else {
        configured.trim()
    }
}

fn build_llama_args(
    role: Role,
    model: &Model,
    dir: &Path,
    opts: &OnDeviceModelOptions,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    for (flag, file) in ["-m", "--mmproj"].iter().zip(model.files) {
        args.extend([
            (*flag).into(),
            models::resolve_model_file(dir, model, file).into(),
        ]);
    }
    // 요청을 하나씩 처리하고 프롬프트 캐시를 끈다. 기본값은 메모리를 8 GiB까지 더 쓴다.
    args.extend(
        ["-np", "1", "--cache-ram", "0", "--no-ui", "--offline"]
            .iter()
            .map(Into::into),
    );
    match role {
        Role::Stt => {
            let threads = match model.id {
                models::COHERE_2B_ID => opts.cohere.threads,
                models::QWEN3_ASR_1_7B_ID | models::QWEN3_ASR_0_6B_ID => opts.qwen_asr.threads,
                _ => 0,
            };
            if threads > 0 {
                args.extend(["-t".into(), threads.to_string().into()]);
            }
        }
        Role::Llm => {
            args.extend(["-c".into(), opts.llm.context_size.to_string().into()]);
            // 사고 과정이 max_tokens를 먹으면 요약이 잘린다. Qwen 계열에서만 `--reasoning off`를 넘긴다.
            let is_qwen = model.family.eq_ignore_ascii_case("qwen")
                || model.id.to_ascii_lowercase().starts_with("qwen");
            if opts.llm.disable_thinking && is_qwen {
                args.extend(["--reasoning".into(), "off".into()]);
            }
            if !opts.llm.use_gpu {
                args.extend(["-ngl".into(), "0".into()]);
            }
            if opts.llm.threads > 0 {
                args.extend(["-t".into(), opts.llm.threads.to_string().into()]);
            }
        }
    }
    args
}

fn build_sherpa_stt_args(
    model: &Model,
    dir: &Path,
    wav_path: &Path,
    language: &str,
    opts: &OnDeviceModelOptions,
) -> Option<Vec<OsString>> {
    let mut args = Vec::new();
    if model.id == models::SENSEVOICE_SMALL_ID {
        let model_file = models::resolve_model_file(dir, model, model.files.first()?);
        let tokens_file = models::resolve_model_file(dir, model, model.files.get(1)?);
        let lang = effective_language(language, &opts.sense_voice.language);
        let lang = if lang.is_empty() { "auto" } else { lang };
        args.push(format!("--tokens={}", tokens_file.display()).into());
        args.push(format!("--sense-voice-model={}", model_file.display()).into());
        args.push(format!("--sense-voice-language={lang}").into());
        args.push(
            format!(
                "--sense-voice-use-itn={}",
                if opts.sense_voice.use_itn { 1 } else { 0 }
            )
            .into(),
        );
        if opts.sense_voice.threads > 0 {
            args.push(format!("--num-threads={}", opts.sense_voice.threads).into());
        }
        args.push(wav_path.as_os_str().to_owned());
        return Some(args);
    }
    if model.id == models::NEMOTRON_560MS_ID {
        let (enc, dec, joi, tok) = models::resolve_nemotron_files(dir)?;
        args.push("--model-type=nemotron".into());
        args.push(format!("--encoder={}", enc.display()).into());
        args.push(format!("--decoder={}", dec.display()).into());
        args.push(format!("--joiner={}", joi.display()).into());
        args.push(format!("--tokens={}", tok.display()).into());
        if opts.nemotron.threads > 0 {
            args.push(format!("--num-threads={}", opts.nemotron.threads).into());
        }
        args.push(wav_path.as_os_str().to_owned());
        return Some(args);
    }
    None
}

fn clean_whisper_output(raw: &str) -> String {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.eq_ignore_ascii_case("[BLANK_AUDIO]"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `sherpa-onnx` CLI stdout(JSON `{"text": ...}` 또는 평문)에서 전사 텍스트만 추출한다.
pub fn parse_sherpa_stt_output(stdout: &str) -> String {
    let mut json_texts = Vec::new();
    for line in stdout.lines().map(str::trim) {
        if line.starts_with('{')
            && let Ok(val) = serde_json::from_str::<Value>(line)
            && let Some(text) = val["text"].as_str()
        {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                json_texts.push(trimmed.to_owned());
            }
        }
    }
    if !json_texts.is_empty() {
        return json_texts.join(" ");
    }
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.chars().all(|c| c == '-'))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `sherpa-onnx-offline-speaker-diarization` stdout 줄을 [`SpeakerTurn`] 목록으로 파싱한다.
/// 예: `0.00 -- 4.25 speaker_0`, `4.500 --> 8.100 speaker_01`, `8.30 -- 12.00 0`.
pub fn parse_diarization_output(stdout: &str) -> Vec<SpeakerTurn> {
    let mut turns = Vec::new();
    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let (left, right) = if let Some(pair) = line.split_once("-->") {
            pair
        } else if let Some(pair) = line.split_once("--") {
            pair
        } else {
            continue;
        };
        let Ok(start_s) = left.trim().parse::<f64>() else {
            continue;
        };
        let mut rest = right.split_whitespace();
        let Some(Ok(end_s)) = rest.next().map(|s| s.parse::<f64>()) else {
            continue;
        };
        if !start_s.is_finite() || !end_s.is_finite() || end_s <= start_s {
            continue;
        }
        let Some(speaker_token) = rest.next() else {
            continue;
        };
        let speaker_num_str = speaker_token
            .strip_prefix("speaker_")
            .or_else(|| speaker_token.strip_prefix("SPEAKER_"))
            .unwrap_or(speaker_token);
        let Ok(speaker_id) = speaker_num_str.parse::<i64>() else {
            continue;
        };
        let start_ms = (start_s * 1_000.0).round() as i64;
        let end_ms = (end_s * 1_000.0).round() as i64;
        if end_ms > start_ms && start_ms >= 0 {
            turns.push(SpeakerTurn {
                start_ms,
                end_ms,
                speaker_id: speaker_id.max(0),
            });
        }
    }
    weft_core::diarization::compact_speaker_turns(&mut turns);
    turns
}

/// `sherpa-onnx-offline-speaker-diarization` CLI 인자를 구성한다.
pub fn build_diarization_args(
    pyannote_model: &Path,
    embedding_model: &Path,
    wav_path: &Path,
    config: &Config,
) -> Vec<OsString> {
    let mut args = vec![
        format!("--segmentation.pyannote-model={}", pyannote_model.display()).into(),
        format!("--embedding.model={}", embedding_model.display()).into(),
    ];
    if config.diarization_max_speakers > 0 {
        args.push(
            format!(
                "--clustering.num-clusters={}",
                config.diarization_max_speakers
            )
            .into(),
        );
    } else {
        args.push(
            format!(
                "--clustering.cluster-threshold={:.2}",
                config.diarization_threshold
            )
            .into(),
        );
    }
    if config.diarization_threads > 0 {
        let t = config.diarization_threads;
        args.push(format!("--segmentation.num-threads={t}").into());
        args.push(format!("--embedding.num-threads={t}").into());
    }
    args.push(wav_path.as_os_str().to_owned());
    args
}

/// `sherpa-onnx-offline-speaker-diarization` 서브프로세스를 실행해 화자 구간을 추출한다.
pub fn diarize_wav_with_cli(
    cli: &Path,
    pyannote_model: &Path,
    embedding_model: &Path,
    wav_path: &Path,
    config: &Config,
) -> io::Result<Vec<SpeakerTurn>> {
    let mut cmd = Command::new(cli);
    cmd.args(build_diarization_args(
        pyannote_model,
        embedding_model,
        wav_path,
        config,
    ))
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    apply_sherpa_lib_env(&mut cmd, cli);
    let output = cmd.output()?;
    if !output.status.success() {
        return Err(io::Error::other("화자 구분 실행 실패"));
    }
    Ok(parse_diarization_output(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

/// 상대 시간 겹침으로 화자 ID를 전사 조각 목록에 자동 매핑한다.
pub fn apply_diarization_to_pieces(
    pieces: &mut [Piece],
    job_started_at: i64,
    turns: &[SpeakerTurn],
) {
    if pieces.is_empty() || turns.is_empty() {
        return;
    }
    let mut segments: Vec<Segment> = pieces
        .iter()
        .map(|p| Segment {
            text: p.text.clone(),
            speaker_id: p.speaker_id,
            start: ((p.start_at - job_started_at).max(0) as f64) / 1_000.0,
            end: ((p.end_at - job_started_at).max(0) as f64) / 1_000.0,
            is_user: false,
            start_at: None,
            end_at: None,
            raw_text: None,
            user_edited: false,
        })
        .collect();
    assign_speakers_by_relative_overlap(&mut segments, turns);
    for (piece, seg) in pieces.iter_mut().zip(segments) {
        piece.speaker_id = seg.speaker_id;
    }
}

fn apply_sherpa_lib_env(cmd: &mut Command, cli: &Path) {
    #[cfg(unix)]
    {
        let mut dirs = Vec::new();
        if let Some(bin_dir) = cli.parent() {
            dirs.push(bin_dir.to_path_buf());
            if let Some(parent) = bin_dir.parent() {
                let lib_dir = parent.join("lib");
                if lib_dir.is_dir() {
                    dirs.insert(0, lib_dir);
                }
            }
        }
        #[cfg(target_os = "macos")]
        let var = "DYLD_LIBRARY_PATH";
        #[cfg(not(target_os = "macos"))]
        let var = "LD_LIBRARY_PATH";
        let mut existing = env::var_os(var);
        for d in dirs.into_iter().rev() {
            existing = Some(prepend_search_path(&d, existing));
        }
        if let Some(val) = existing {
            cmd.env(var, val);
        }
    }
    #[cfg(not(unix))]
    let _ = (cmd, cli);
}

fn write_temp_wav(pcm: &[i16]) -> io::Result<NamedTempFile> {
    let mut temp = NamedTempFile::new()?;
    let bytes = pcm_to_bytes(pcm);
    temp.write_all(&wav_header(bytes.len() as u32))?;
    temp.write_all(&bytes)?;
    temp.flush()?;
    Ok(temp)
}

fn write_temp_pcm_recording(pcm: &[i16]) -> io::Result<NamedTempFile> {
    let mut temp = NamedTempFile::new()?;
    for chunk in pcm.chunks(TEMP_FRAME_SAMPLES) {
        let bytes = pcm_to_bytes(chunk);
        temp.write_all(&(bytes.len() as u32).to_le_bytes())?;
        temp.write_all(&bytes)?;
    }
    temp.flush()?;
    Ok(temp)
}

#[cfg(any(unix, test))]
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
        let config = self.store.get();
        let id = config.stt_model.as_deref().ok_or(InferError::Unavailable)?;
        let model = models::find(id)
            .filter(|m| m.role == Some(Role::Stt))
            .ok_or(InferError::Unavailable)?;
        match model.runtime_kind {
            RuntimeKind::TinyAsr => self.transcribe_tinyasr(pcm, language, &config),
            RuntimeKind::WhisperCli => self.transcribe_whisper(model, pcm, language, &config),
            RuntimeKind::SherpaOnnx => self.transcribe_sherpa(model, pcm, language, &config),
            RuntimeKind::LlamaServer => self.transcribe_llama(model, pcm, language, &config),
            RuntimeKind::Acp => Err(InferError::Unavailable),
        }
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

    fn diarization_enabled(&self, stt_model_id: &str) -> bool {
        let config = self.store.get();
        if !should_run_on_device_diarization(&config.as_core_diarization_settings(), stt_model_id) {
            return false;
        }
        models::sherpa_bin(&self.store.dir, "sherpa-onnx-offline-speaker-diarization").is_some()
            && models::diarization_paths(&self.store.dir, &config.diarization_embedding_model)
                .is_some()
    }

    fn diarize_wav(&self, wav_path: &Path, stt_model_id: &str) -> Vec<SpeakerTurn> {
        let config = self.store.get();
        if !should_run_on_device_diarization(&config.as_core_diarization_settings(), stt_model_id) {
            return Vec::new();
        }
        let Some(cli) =
            models::sherpa_bin(&self.store.dir, "sherpa-onnx-offline-speaker-diarization")
        else {
            return Vec::new();
        };
        let Some((seg_model, emb_model)) =
            models::diarization_paths(&self.store.dir, &config.diarization_embedding_model)
        else {
            return Vec::new();
        };
        match diarize_wav_with_cli(&cli, &seg_model, &emb_model, wav_path, &config) {
            Ok(turns) => turns,
            Err(e) => {
                log::warn!("event=diarization_failed error=\"{e}\"");
                Vec::new()
            }
        }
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
        let model = models::find(models::COHERE_2B_ID).unwrap();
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

    #[test]
    fn diarization_output_parses_and_maps_speakers_by_overlap() {
        let stdout = "\
progress 50.0%
0.00 -- 2.50 speaker_0
2.500 --> 5.000 speaker_01
5.00 -- 5.00 speaker_2
bad line
5.20 -- 8.00 2
";
        let turns = parse_diarization_output(stdout);
        assert_eq!(
            turns,
            vec![
                SpeakerTurn {
                    start_ms: 0,
                    end_ms: 2_500,
                    speaker_id: 0,
                },
                SpeakerTurn {
                    start_ms: 2_500,
                    end_ms: 5_000,
                    speaker_id: 1,
                },
                SpeakerTurn {
                    start_ms: 5_200,
                    end_ms: 8_000,
                    speaker_id: 2,
                },
            ]
        );
        let base = 1_790_000_000_000;
        let mut pieces = vec![
            Piece {
                text: "안녕".into(),
                speaker_id: 0,
                start_at: base + 100,
                end_at: base + 2_200,
            },
            Piece {
                text: "반가워요".into(),
                speaker_id: 0,
                start_at: base + 2_600,
                end_at: base + 4_900,
            },
            Piece {
                text: "회의 시작".into(),
                speaker_id: 0,
                start_at: base + 5_500,
                end_at: base + 7_800,
            },
        ];
        apply_diarization_to_pieces(&mut pieces, base, &turns);
        assert_eq!(
            pieces.iter().map(|p| p.speaker_id).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn diarize_cli_and_sherpa_stt_parse_outputs() {
        let dir = tempfile::tempdir().unwrap();
        let fake_diar = dir.path().join("fake-diar");
        fs::write(
            &fake_diar,
            "#!/bin/sh\necho '0.00 -- 1.50 speaker_0'\necho '1.60 -- 3.20 speaker_1'\n",
        )
        .unwrap();
        fs::set_permissions(&fake_diar, fs::Permissions::from_mode(0o755)).unwrap();
        let wav = dir.path().join("a.wav");
        fs::write(&wav, b"").unwrap();
        let cfg = Config::default();
        let turns = diarize_wav_with_cli(
            &fake_diar,
            Path::new("seg.onnx"),
            Path::new("emb.onnx"),
            &wav,
            &cfg,
        )
        .unwrap();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[1].speaker_id, 1);

        let stt_json = "----\n{\"text\":\"안녕하세요\",\"lang\":\"<|ko|>\"}\n----\n";
        assert_eq!(parse_sherpa_stt_output(stt_json), "안녕하세요");
        assert_eq!(clean_whisper_output("[BLANK_AUDIO]\n  테스트  "), "테스트");
    }

    #[test]
    fn llama_args_include_reasoning_off_and_context_size() {
        let dir = tempfile::tempdir().unwrap();
        let llm = models::find("qwen3-4b-q4_k_m").unwrap();
        let mut opts = OnDeviceModelOptions::default();
        opts.llm.disable_thinking = true;
        opts.llm.context_size = 16_384;
        opts.llm.use_gpu = false;
        opts.llm.threads = 4;
        let args: Vec<String> = build_llama_args(Role::Llm, llm, dir.path(), &opts)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.windows(2).any(|w| w == ["-c", "16384"]));
        assert!(args.windows(2).any(|w| w == ["--reasoning", "off"]));
        assert!(args.windows(2).any(|w| w == ["-ngl", "0"]));
        assert!(args.windows(2).any(|w| w == ["-t", "4"]));

        opts.llm.disable_thinking = false;
        let args_no_off: Vec<String> = build_llama_args(Role::Llm, llm, dir.path(), &opts)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(!args_no_off.iter().any(|a| a == "--reasoning"));

        // Gemma(비-Qwen)에서는 disable_thinking=true여도 `--reasoning off`를 붙이지 않는다.
        opts.llm.disable_thinking = true;
        let gemma = models::find("gemma-4-26b-a4b-qat-q4").unwrap();
        let gemma_args: Vec<String> = build_llama_args(Role::Llm, gemma, dir.path(), &opts)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(!gemma_args.iter().any(|a| a == "--reasoning"));

        // 공용 화자 구분 CLI 임계값 플래그는 `--clustering.cluster-threshold`여야 한다.
        let cfg = Config::default();
        let diar_args: Vec<String> = build_diarization_args(
            Path::new("seg.onnx"),
            Path::new("emb.onnx"),
            Path::new("a.wav"),
            &cfg,
        )
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            diar_args
                .iter()
                .any(|a| a == "--clustering.cluster-threshold=0.50")
        );
        assert!(
            !diar_args
                .iter()
                .any(|a| a.starts_with("--clustering.threshold="))
        );

        // SenseVoice ITN 플래그는 1/0 정수 형식이다.
        let sv = models::find(models::SENSEVOICE_SMALL_ID).unwrap();
        opts.sense_voice.use_itn = true;
        let sv_on: Vec<String> =
            build_sherpa_stt_args(sv, dir.path(), Path::new("a.wav"), "ko", &opts)
                .unwrap()
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
        assert!(sv_on.iter().any(|a| a == "--sense-voice-use-itn=1"));
        opts.sense_voice.use_itn = false;
        let sv_off: Vec<String> =
            build_sherpa_stt_args(sv, dir.path(), Path::new("a.wav"), "ko", &opts)
                .unwrap()
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
        assert!(sv_off.iter().any(|a| a == "--sense-voice-use-itn=0"));
    }
}
