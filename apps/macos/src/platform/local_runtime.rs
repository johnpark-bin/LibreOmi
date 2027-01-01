#![allow(dead_code)]
//! macOS `llama-server` 자식 프로세스 감독기 및 온디바이스 Cohere STT / Gemma LLM 백엔드(OM-01).
//!
//! `crates/server/src/infer.rs`의 검증된 보안·수명 패턴을 재사용한다:
//! - `127.0.0.1:0` 임의 포트 바인딩 + `--offline` + `-np 1 --cache-ram 0 --no-ui`
//! - 랜덤 로컬 토큰은 `LLAMA_API_KEY` 환경변수로만 전달하고 로그·오류에 노출하지 않는다
//! - stdin 파이프 워치독 + `Drop` 종료로 고아 `llama-server` 프로세스를 남기지 않는다
//! - 단일 감독기가 한 번에 대형 모델 1개만 유지하고, 교체 시 이전 자식을 먼저 종료하며 유휴 120초 뒤 해제한다.

use std::{
    ffi::OsString,
    io::{BufRead, BufReader},
    net::{Ipv4Addr, TcpListener},
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde_json::Value;
use weft_core::{
    audio::{SAMPLE_RATE, bytes_to_pcm, pcm_to_bytes, wav_header},
    backend::{
        AudioFormat, BackendError, BackendResult, Cancel, LiveTranscriber, LlmBackend, LlmReply,
        LlmRequest, SttBackend, SttEvent, SttOptions, SttSink, http, openai::OpenAi,
    },
    model::{Segment, new_id},
    recording::RecordingFile,
    settings::{LocalLlmOptions, clamp_llm_context_size, clamp_qwen_chunk_seconds},
};

use crate::{
    platform::offline_models::{
        COHERE_STT_MODEL_ID, GEMMA_12B_MODEL_ID, GEMMA_26B_MODEL_ID, HY_MT3_1_8B_MODEL_ID,
        QWEN3_4B_MODEL_ID, QWEN3_5_4B_MODEL_ID, QWEN3_5_9B_MODEL_ID, QWEN3_8B_MODEL_ID,
        QWEN3_14B_MODEL_ID, QWEN3_ASR_1_7B_MODEL_ID, find_llama_server, offline_model_paths,
    },
    state::shared_models_dir,
    vad_chunker::{AudioChunk, VadChunkConfig, map_deduped_segment},
};

/// 유휴 상태가 이만큼 이어지면 `llama-server` 자식 프로세스를 종료해 메모리를 회수한다.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_HEALTH_TIMEOUT: Duration = Duration::from_secs(90);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const STOP_GRACE: Duration = Duration::from_secs(3);
const ANCHOR_DRIFT_MS: i64 = 250;
const LLM_CONTEXT_CHARS: usize = 16_000;

/// 부모가 SIGKILL로 죽어도 stdin 파이프가 닫히면 셸 워치독이 `llama-server`를 종료한다.
/// 그룹 TERM 시에도 `$child`가 종료될 때까지 대기해 리더 조기 회수와 PID 재사용 오폭을 막는다.
const WRAPPER: &str = r#"exec 3<&0
"$@" </dev/null 3<&- & child=$!
trap 'kill $child 2>/dev/null' TERM
{ cat <&3; kill $child; sleep 5; kill -9 $child; } >/dev/null 2>&1 & watch=$!
exec 3<&-
while :; do
    wait $child; code=$?
    kill -0 $child 2>/dev/null || break
done
kill $watch 2>/dev/null
exit $code"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlamaModel {
    CohereStt,
    Qwen3Asr1_7bStt,
    Gemma12b,
    Gemma26b,
    Qwen3_4b,
    Qwen3_8b,
    Qwen3_14b,
    Qwen3_5_4b,
    Qwen3_5_9b,
    HyMt3_1_8b,
}

impl LlamaModel {
    pub fn model_id(self) -> &'static str {
        match self {
            Self::CohereStt => COHERE_STT_MODEL_ID,
            Self::Qwen3Asr1_7bStt => QWEN3_ASR_1_7B_MODEL_ID,
            Self::Gemma12b => GEMMA_12B_MODEL_ID,
            Self::Gemma26b => GEMMA_26B_MODEL_ID,
            Self::Qwen3_4b => QWEN3_4B_MODEL_ID,
            Self::Qwen3_8b => QWEN3_8B_MODEL_ID,
            Self::Qwen3_14b => QWEN3_14B_MODEL_ID,
            Self::Qwen3_5_4b => QWEN3_5_4B_MODEL_ID,
            Self::Qwen3_5_9b => QWEN3_5_9B_MODEL_ID,
            Self::HyMt3_1_8b => HY_MT3_1_8B_MODEL_ID,
        }
    }

    pub fn from_stt_id(id: &str) -> Option<Self> {
        match id.trim() {
            COHERE_STT_MODEL_ID => Some(Self::CohereStt),
            QWEN3_ASR_1_7B_MODEL_ID => Some(Self::Qwen3Asr1_7bStt),
            _ => None,
        }
    }

    pub fn from_llm_id(id: &str) -> Option<Self> {
        match id.trim() {
            GEMMA_12B_MODEL_ID => Some(Self::Gemma12b),
            GEMMA_26B_MODEL_ID => Some(Self::Gemma26b),
            QWEN3_4B_MODEL_ID => Some(Self::Qwen3_4b),
            QWEN3_8B_MODEL_ID => Some(Self::Qwen3_8b),
            QWEN3_14B_MODEL_ID => Some(Self::Qwen3_14b),
            QWEN3_5_4B_MODEL_ID => Some(Self::Qwen3_5_4b),
            QWEN3_5_9B_MODEL_ID => Some(Self::Qwen3_5_9b),
            HY_MT3_1_8B_MODEL_ID => Some(Self::HyMt3_1_8b),
            _ => None,
        }
    }

    fn is_llm(self) -> bool {
        !matches!(self, Self::CohereStt | Self::Qwen3Asr1_7bStt)
    }

    fn not_configured_label(self) -> &'static str {
        if self.is_llm() {
            "macOS LLM model"
        } else {
            "macOS STT model"
        }
    }
}

/// `llama-server` 기동 시 모델 하위 설정에서 전달되는 인자 묶음.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LlamaLaunchOptions {
    pub threads: u8,
    pub disable_thinking: bool,
    pub use_gpu: bool,
    pub context_size: u32,
}

impl Default for LlamaLaunchOptions {
    fn default() -> Self {
        Self {
            threads: 0,
            disable_thinking: true,
            use_gpu: true,
            context_size: 16_384,
        }
    }
}

impl LlamaLaunchOptions {
    pub fn from_llm_options(opts: &LocalLlmOptions) -> Self {
        Self {
            threads: opts.threads.min(8),
            disable_thinking: opts.disable_thinking,
            use_gpu: opts.use_gpu,
            context_size: clamp_llm_context_size(opts.context_size),
        }
    }

    pub fn for_stt_threads(threads: u8) -> Self {
        Self {
            threads: threads.min(8),
            disable_thinking: true,
            use_gpu: true,
            context_size: 16_384,
        }
    }
}

/// 로컬 추론 HTTP 주소는 오직 `http://127.0.0.1:<port>`(선택적 `/경로`)만 허용한다.
/// 외부 호스트·userinfo·DNS 이름(`localhost` 포함)·`https://`는 모두 거부한다.
pub(crate) fn validate_loopback_base_url(url: &str) -> BackendResult<()> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| BackendError::BlockedByPolicy("non-loopback runtime URL rejected".into()))?;
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains('?')
        || authority.contains('#')
    {
        return Err(BackendError::BlockedByPolicy(
            "non-loopback runtime URL rejected".into(),
        ));
    }
    let Some((host, port_str)) = authority.split_once(':') else {
        return Err(BackendError::BlockedByPolicy(
            "non-loopback runtime URL rejected".into(),
        ));
    };
    if host != "127.0.0.1" {
        return Err(BackendError::BlockedByPolicy(
            "non-loopback runtime URL rejected".into(),
        ));
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| BackendError::BlockedByPolicy("non-loopback runtime URL rejected".into()))?;
    if port == 0 {
        return Err(BackendError::BlockedByPolicy(
            "non-loopback runtime URL rejected".into(),
        ));
    }
    Ok(())
}

fn random_local_token() -> String {
    format!("{}{}", new_id(), new_id()).replace('-', "")
}

/// 환경변수 프록시를 타지 않는 loopback 전용 ureq 에이전트.
fn loopback_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .proxy(None)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(timeout))
        .user_agent("Weft")
        .build()
        .into()
}

fn signal_process_group(pgid: u32, signal: &str) {
    if pgid <= 1 {
        return;
    }
    let _ = Command::new("/bin/kill")
        .args(["-s", signal, "--", &format!("-{pgid}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn process_group_alive(pgid: u32) -> bool {
    if pgid <= 1 {
        return false;
    }
    Command::new("/bin/kill")
        .args(["-0", "--", &format!("-{pgid}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

struct RunningChild {
    model: LlamaModel,
    launch_opts: LlamaLaunchOptions,
    port: u16,
    token: String,
    child: Child,
    stdin: Option<ChildStdin>,
    stderr_reader: Option<JoinHandle<()>>,
    last_error: Arc<Mutex<Option<String>>>,
    last_used: Instant,
    reaped: bool,
    stopped: bool,
}

impl RunningChild {
    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn is_alive(&mut self) -> bool {
        if self.reaped {
            return false;
        }
        match self.child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) => {
                self.reaped = true;
                false
            }
            Err(_) => false,
        }
    }

    fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        let pgid = self.child.id();
        // stdin 파이프를 닫고 프로세스 그룹 전체에 TERM을 보내 래퍼·실서버·손자 프로세스를 함께 종료한다.
        self.stdin.take();
        if !self.reaped {
            signal_process_group(pgid, "TERM");
            let deadline = Instant::now() + STOP_GRACE;
            loop {
                match self.child.try_wait() {
                    Ok(Some(_)) => {
                        self.reaped = true;
                        // 리더(WRAPPER)가 TERM에 먼저 종료되더라도 그룹에 남은 손자 프로세스를 KILL로 정리한다.
                        if process_group_alive(pgid) {
                            signal_process_group(pgid, "KILL");
                        }
                        break;
                    }
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(25));
                    }
                    _ => {
                        // 리더를 회수하기 전에 그룹 전체에 KILL을 보내 PID 재사용 오폭과 고아를 막는다.
                        signal_process_group(pgid, "KILL");
                        let _ = self.child.wait();
                        self.reaped = true;
                        break;
                    }
                }
            }
        }
        if let Some(reader) = self.stderr_reader.take() {
            let _ = reader.join();
        }
        log::info!("event=macos_llama_stopped model={}", self.model.model_id());
    }
}

impl Drop for RunningChild {
    fn drop(&mut self) {
        self.stop();
    }
}

struct SupervisorState {
    active: Option<RunningChild>,
    busy: bool,
    reaper_started: bool,
}

struct SupervisorInner {
    state: Mutex<SupervisorState>,
    cond: Condvar,
    stop_reaper: AtomicBool,
    runtime_override: Option<PathBuf>,
    models_root_override: Option<PathBuf>,
    idle_timeout: Duration,
    health_timeout: Duration,
    request_timeout: Duration,
}

impl SupervisorInner {
    fn resolve_runtime(&self) -> BackendResult<PathBuf> {
        if let Some(path) = &self.runtime_override {
            return if path.is_file() {
                Ok(path.clone())
            } else {
                Err(BackendError::NotConfigured("llama-server runtime"))
            };
        }
        find_llama_server().ok_or(BackendError::NotConfigured("llama-server runtime"))
    }

    fn resolve_model_paths(&self, model: LlamaModel) -> BackendResult<Vec<PathBuf>> {
        let root = self
            .models_root_override
            .clone()
            .unwrap_or_else(shared_models_dir);
        offline_model_paths(&root, model.model_id())
            .ok_or_else(|| BackendError::NotConfigured(model.not_configured_label()))
    }
}

impl Drop for SupervisorInner {
    fn drop(&mut self) {
        self.stop_reaper.store(true, Ordering::Relaxed);
        let active = self.state.lock().ok().and_then(|mut s| s.active.take());
        if let Some(mut child) = active {
            child.stop();
        }
    }
}

struct BusyLease {
    inner: Arc<SupervisorInner>,
    port: u16,
    token: String,
}

impl BusyLease {
    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for BusyLease {
    fn drop(&mut self) {
        if let Ok(mut state) = self.inner.state.lock() {
            if let Some(active) = state.active.as_mut() {
                active.last_used = Instant::now();
            }
            state.busy = false;
            self.inner.cond.notify_all();
        }
    }
}

/// 단일 대형 모델만 상주시키는 `llama-server` 감독기.
/// STT와 LLM이 같은 감독기를 공유하므로 동시 메모리 과다를 원천 방지한다.
pub struct LlamaSupervisor {
    inner: Arc<SupervisorInner>,
}

impl Default for LlamaSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl LlamaSupervisor {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(SupervisorInner {
                state: Mutex::new(SupervisorState {
                    active: None,
                    busy: false,
                    reaper_started: false,
                }),
                cond: Condvar::new(),
                stop_reaper: AtomicBool::new(false),
                runtime_override: None,
                models_root_override: None,
                idle_timeout: DEFAULT_IDLE_TIMEOUT,
                health_timeout: DEFAULT_HEALTH_TIMEOUT,
                request_timeout: DEFAULT_REQUEST_TIMEOUT,
            }),
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        runtime: PathBuf,
        models_root: PathBuf,
        idle_timeout: Duration,
        health_timeout: Duration,
        request_timeout: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(SupervisorInner {
                state: Mutex::new(SupervisorState {
                    active: None,
                    busy: false,
                    reaper_started: false,
                }),
                cond: Condvar::new(),
                stop_reaper: AtomicBool::new(false),
                runtime_override: Some(runtime),
                models_root_override: Some(models_root),
                idle_timeout,
                health_timeout,
                request_timeout,
            }),
        }
    }

    pub fn is_configured(&self, model: LlamaModel) -> bool {
        self.check_configured(model).is_ok()
    }

    pub fn check_configured(&self, model: LlamaModel) -> BackendResult<()> {
        let _ = self.inner.resolve_model_paths(model)?;
        let _ = self.inner.resolve_runtime()?;
        Ok(())
    }

    pub fn active_model_id(&self) -> Option<String> {
        self.inner
            .state
            .lock()
            .ok()?
            .active
            .as_ref()
            .map(|c| c.model.model_id().to_owned())
    }

    pub fn active_pid(&self) -> Option<u32> {
        self.inner
            .state
            .lock()
            .ok()?
            .active
            .as_ref()
            .map(RunningChild::pid)
    }

    #[cfg(test)]
    pub(crate) fn active_port(&self) -> Option<u16> {
        self.inner
            .state
            .lock()
            .ok()?
            .active
            .as_ref()
            .map(|c| c.port)
    }

    #[cfg(test)]
    pub(crate) fn is_busy(&self) -> bool {
        self.inner.state.lock().is_ok_and(|s| s.busy)
    }

    pub fn shutdown(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        let old = state.active.take();
        drop(state);
        if let Some(mut child) = old {
            child.stop();
        }
    }

    fn ensure_reaper_started(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.reaper_started {
            return;
        }
        state.reaper_started = true;
        let weak: Weak<SupervisorInner> = Arc::downgrade(&self.inner);
        let sleep_step =
            (self.inner.idle_timeout / 4).clamp(Duration::from_millis(50), Duration::from_secs(5));
        drop(state);
        thread::spawn(move || {
            loop {
                thread::sleep(sleep_step);
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                if inner.stop_reaper.load(Ordering::Relaxed) {
                    break;
                }
                let expired = {
                    let mut state = inner.state.lock().unwrap_or_else(|e| e.into_inner());
                    if !state.busy
                        && state
                            .active
                            .as_ref()
                            .is_some_and(|c| c.last_used.elapsed() >= inner.idle_timeout)
                    {
                        state.active.take()
                    } else {
                        None
                    }
                };
                if let Some(mut child) = expired {
                    log::info!(
                        "event=macos_llama_idle_unload model={}",
                        child.model.model_id()
                    );
                    child.stop();
                }
            }
        });
    }

    fn acquire_ready(
        &self,
        model: LlamaModel,
        launch_opts: LlamaLaunchOptions,
        cancel: &Cancel,
    ) -> BackendResult<BusyLease> {
        cancel.check()?;
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        while state.busy {
            cancel.check()?;
            let (guard, _) = self
                .inner
                .cond
                .wait_timeout(state, POLL_INTERVAL)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
        }
        state.busy = true;

        // 이미 같은 모델과 동일 기동 옵션이 살아 있으면 재사용한다.
        let mut stale = None;
        if let Some(active) = state.active.as_mut() {
            if active.model == model && active.launch_opts == launch_opts && active.is_alive() {
                active.last_used = Instant::now();
                let lease = BusyLease {
                    inner: self.inner.clone(),
                    port: active.port,
                    token: active.token.clone(),
                };
                return Ok(lease);
            }
            stale = state.active.take();
        }
        drop(state);

        // 다른 모델(STT <-> LLM) 또는 변경된 옵션으로 바꾸기 전에 기존 프로세스를 완전히 종료해 메모리 중복을 막는다.
        if let Some(mut prev) = stale {
            prev.stop();
        }

        let spawn_result = (|| -> BackendResult<RunningChild> {
            let paths = self.inner.resolve_model_paths(model)?;
            let program = self.inner.resolve_runtime()?;
            self.ensure_reaper_started();
            spawn_and_wait_ready(
                model,
                launch_opts,
                program,
                paths,
                self.inner.health_timeout,
                cancel,
            )
        })();

        match spawn_result {
            Ok(child) => {
                let port = child.port;
                let token = child.token.clone();
                let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
                state.active = Some(child);
                Ok(BusyLease {
                    inner: self.inner.clone(),
                    port,
                    token,
                })
            }
            Err(err) => {
                let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
                state.busy = false;
                self.inner.cond.notify_all();
                Err(err)
            }
        }
    }

    /// 16 kHz 모노 PCM16 청크를 로컬 `llama-server` `/v1/audio/transcriptions`에 전송해 전사한다.
    pub fn transcribe_chunk(
        &self,
        pcm: &[i16],
        language: &str,
        cancel: &Cancel,
    ) -> BackendResult<String> {
        self.transcribe_chunk_for(LlamaModel::CohereStt, pcm, language, 0, cancel)
    }

    pub fn transcribe_chunk_for(
        &self,
        model: LlamaModel,
        pcm: &[i16],
        language: &str,
        threads: u8,
        cancel: &Cancel,
    ) -> BackendResult<String> {
        if pcm.is_empty() {
            return Ok(String::new());
        }
        let lease =
            self.acquire_ready(model, LlamaLaunchOptions::for_stt_threads(threads), cancel)?;
        let url = format!("{}/v1/audio/transcriptions", lease.base_url());
        validate_loopback_base_url(&lease.base_url())?;

        let boundary = random_local_token();
        let pcm_bytes = pcm_to_bytes(pcm);
        let lang = language.trim().to_owned();
        let part =
            |name: &str| format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"");
        let body = [
            format!("{}\r\n\r\n{lang}\r\n", part("language")).as_bytes(),
            format!(
                "{}; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n",
                part("file")
            )
            .as_bytes(),
            &wav_header(pcm_bytes.len() as u32),
            &pcm_bytes,
            format!("\r\n--{boundary}--\r\n").as_bytes(),
        ]
        .concat();
        let content_type = format!("multipart/form-data; boundary={boundary}");
        let token = lease.token.clone();
        let timeout = self.inner.request_timeout;

        let reply: Value = http::cancellable(cancel, move || {
            // 취소 후에도 분리된 HTTP 스레드가 끝날 때까지 lease를 유지해 조기 모델 교체 경합을 막는다.
            let _lease = lease;
            let mut response = loopback_agent(timeout)
                .post(&url)
                .header("Authorization", format!("Bearer {token}"))
                .content_type(&content_type)
                .send(&body)
                .map_err(|_| BackendError::Retryable("local STT unavailable".into()))?;
            let status = response.status().as_u16();
            match status {
                200 => response
                    .body_mut()
                    .read_json()
                    .map_err(|_| BackendError::Retryable("local STT invalid response".into())),
                400..=499 => Err(BackendError::Permanent("local STT rejected request".into())),
                _ => Err(BackendError::Retryable("local STT unavailable".into())),
            }
        })?;
        let text = reply["text"]
            .as_str()
            .ok_or_else(|| BackendError::Retryable("local STT missing text".into()))?;
        Ok(text.trim().to_owned())
    }
}

pub(crate) fn build_llama_server_args(
    model: LlamaModel,
    launch_opts: LlamaLaunchOptions,
    model_paths: &[PathBuf],
    port: u16,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    for (flag, path) in ["-m", "--mmproj"].iter().zip(model_paths.iter()) {
        args.extend([(*flag).into(), path.as_os_str().to_owned()]);
    }
    args.extend(
        ["-np", "1", "--cache-ram", "0", "--no-ui", "--offline"]
            .iter()
            .map(Into::into),
    );
    if model.is_llm() {
        let ctx = clamp_llm_context_size(launch_opts.context_size).to_string();
        args.extend(["-c".into(), ctx.into()]);
        if launch_opts.disable_thinking {
            args.extend(["--reasoning".into(), "off".into()]);
        }
        if !launch_opts.use_gpu {
            args.extend(["-ngl".into(), "0".into()]);
        }
    }
    if launch_opts.threads > 0 {
        let threads = launch_opts.threads.clamp(1, 8).to_string();
        args.extend(["-t".into(), threads.into()]);
    }
    args.extend(
        ["--host", "127.0.0.1", "--port", &port.to_string()]
            .iter()
            .map(Into::into),
    );
    args
}

fn spawn_and_wait_ready(
    model: LlamaModel,
    launch_opts: LlamaLaunchOptions,
    program: PathBuf,
    model_paths: Vec<PathBuf>,
    health_timeout: Duration,
    cancel: &Cancel,
) -> BackendResult<RunningChild> {
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| BackendError::Retryable(format!("local port bind failed: {e}")))?;
    let base_url = format!("http://127.0.0.1:{port}");
    validate_loopback_base_url(&base_url)?;
    let token = random_local_token();

    let args = build_llama_server_args(model, launch_opts, &model_paths, port);

    let mut child = Command::new("/bin/sh")
        .args(["-c", WRAPPER, "llama"])
        .arg(&program)
        .args(&args)
        // 인자로 넘기면 `ps`에 노출되므로 환경변수로만 전달한다.
        .env("LLAMA_API_KEY", &token)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| BackendError::Retryable("failed to spawn llama-server".into()))?;

    let stdin = child.stdin.take();
    let last_error = Arc::new(Mutex::new(Some(String::new())));
    let stderr_token = token.clone();
    let stderr_reader = child.stderr.take().map(|stderr| {
        let last_error = last_error.clone();
        thread::spawn(move || {
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                if let Some(kept) = &mut *last_error.lock().unwrap_or_else(|e| e.into_inner()) {
                    let text = String::from_utf8_lossy(&line);
                    if text.contains("error") || text.contains("failed") {
                        let sanitized = text.replace(&stderr_token, "[redacted]");
                        *kept = sanitized.trim().chars().take(160).collect();
                    }
                }
            }
        })
    });

    let mut running = RunningChild {
        model,
        launch_opts,
        port,
        token,
        child,
        stdin,
        stderr_reader,
        last_error,
        last_used: Instant::now(),
        reaped: false,
        stopped: false,
    };
    log::info!("event=macos_llama_started model={}", model.model_id());

    let agent = loopback_agent(Duration::from_secs(2));
    let health_url = format!("{base_url}/health");
    let deadline = Instant::now() + health_timeout;
    loop {
        if cancel.is_cancelled() {
            running.stop();
            return Err(BackendError::Cancelled);
        }
        match running.child.try_wait() {
            Ok(None) => {}
            Ok(Some(_)) => {
                running.reaped = true;
                running.stop();
                let reason = running
                    .last_error
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                    .unwrap_or_default();
                let msg = if reason.is_empty() {
                    "llama-server exited before ready".to_owned()
                } else {
                    format!("llama-server exited: {reason}")
                };
                return Err(BackendError::Retryable(msg));
            }
            Err(_) => {
                running.stop();
                return Err(BackendError::Retryable("llama-server wait failed".into()));
            }
        }
        if agent
            .get(&health_url)
            .call()
            .is_ok_and(|r| r.status().as_u16() == 200)
        {
            // 준비 완료 후 출력에는 전사 원문이 섞일 수 있으므로 저장을 중단하고 버린다.
            *running.last_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
            running.last_used = Instant::now();
            log::info!("event=macos_llama_ready model={}", model.model_id());
            return Ok(running);
        }
        if Instant::now() >= deadline {
            running.stop();
            return Err(BackendError::Retryable(
                "llama-server health check timed out".into(),
            ));
        }
        thread::sleep(POLL_INTERVAL);
    }
}

/// 앱 전역 단일 `llama-server` 감독기(STT/LLM 메모리 공유 보호).
pub fn shared_llama_supervisor() -> Arc<LlamaSupervisor> {
    static SHARED: OnceLock<Arc<LlamaSupervisor>> = OnceLock::new();
    SHARED
        .get_or_init(|| Arc::new(LlamaSupervisor::new()))
        .clone()
}

// --- 스트리밍 VAD 어댑터 ------------------------------------------------------

struct StreamingVad {
    cfg: VadChunkConfig,
    frame_samples: usize,
    silence_frames: usize,
    max_samples: usize,
    overlap_samples: usize,
    buf: Vec<i16>,
    buf_start_ms: i64,
    in_speech: bool,
    silent_run: usize,
    scan_pos: usize,
    expected_next_ms: Option<i64>,
}

impl StreamingVad {
    fn new(cfg: VadChunkConfig) -> Self {
        Self {
            cfg,
            frame_samples: (SAMPLE_RATE / 50) as usize, // 20 ms = 320 samples
            silence_frames: (cfg.silence_ms / 20).max(1) as usize,
            max_samples: ((u64::from(SAMPLE_RATE) * cfg.max_chunk_ms) / 1_000) as usize,
            overlap_samples: ((u64::from(SAMPLE_RATE) * cfg.overlap_ms) / 1_000) as usize,
            buf: Vec::new(),
            buf_start_ms: 0,
            in_speech: false,
            silent_run: 0,
            scan_pos: 0,
            expected_next_ms: None,
        }
    }

    fn samples_to_ms(samples: usize) -> i64 {
        ((samples as u64 * 1_000) / u64::from(SAMPLE_RATE)) as i64
    }

    fn push(&mut self, samples: &[i16], at_ms: i64) -> Vec<AudioChunk> {
        if samples.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Some(expected) = self.expected_next_ms {
            if (at_ms - expected).abs() > ANCHOR_DRIFT_MS {
                if self.in_speech && !self.buf.is_empty() {
                    out.push(self.take_all());
                } else {
                    self.reset_idle();
                }
                self.buf_start_ms = at_ms;
            }
        } else {
            self.buf_start_ms = at_ms;
        }
        self.expected_next_ms = Some(at_ms + Self::samples_to_ms(samples.len()));
        self.buf.extend_from_slice(samples);
        self.drain_frames(&mut out);
        out
    }

    fn finish(&mut self) -> Vec<AudioChunk> {
        let mut out = Vec::new();
        if self.in_speech && !self.buf.is_empty() {
            out.push(self.take_all());
        } else {
            self.reset_idle();
        }
        out
    }

    fn drain_frames(&mut self, out: &mut Vec<AudioChunk>) {
        while self.scan_pos + self.frame_samples <= self.buf.len() {
            let end = self.scan_pos + self.frame_samples;
            let active = frame_rms(&self.buf[self.scan_pos..end]) >= self.cfg.energy_threshold;
            if active {
                if !self.in_speech {
                    let keep_from = self.scan_pos.saturating_sub(self.overlap_samples);
                    if keep_from > 0 {
                        self.buf.drain(..keep_from);
                        self.buf_start_ms += Self::samples_to_ms(keep_from);
                        self.scan_pos -= keep_from;
                    }
                    self.in_speech = true;
                    self.silent_run = 0;
                    self.scan_pos += self.frame_samples;
                    continue;
                }
                self.silent_run = 0;
            } else if self.in_speech {
                self.silent_run += 1;
                if self.silent_run >= self.silence_frames {
                    out.push(self.emit_prefix(end, 0));
                    continue;
                }
            } else if end > self.overlap_samples {
                // 무음 중에는 발화 시작 직전 overlap만큼만 남겨 메모리를 고정한다.
                let drop_len = end - self.overlap_samples;
                self.buf.drain(..drop_len);
                self.buf_start_ms += Self::samples_to_ms(drop_len);
                self.scan_pos = self.overlap_samples;
                continue;
            }

            let cur_end = self.scan_pos + self.frame_samples;
            if self.in_speech && cur_end >= self.max_samples {
                let keep_overlap = self.overlap_samples.min(cur_end);
                out.push(self.emit_prefix(cur_end, keep_overlap));
                self.in_speech = true;
                continue;
            }
            self.scan_pos = cur_end;
        }
    }

    fn emit_prefix(&mut self, end: usize, keep_overlap: usize) -> AudioChunk {
        let start_ms = self.buf_start_ms;
        let end_ms = start_ms + Self::samples_to_ms(end);
        let pcm = self.buf[..end].to_vec();
        let drop_len = end.saturating_sub(keep_overlap);
        self.buf.drain(..drop_len);
        self.buf_start_ms += Self::samples_to_ms(drop_len);
        self.scan_pos = keep_overlap;
        self.silent_run = 0;
        self.in_speech = keep_overlap > 0;
        AudioChunk {
            start_ms,
            end_ms,
            pcm,
        }
    }

    fn take_all(&mut self) -> AudioChunk {
        let start_ms = self.buf_start_ms;
        let end_ms = start_ms + Self::samples_to_ms(self.buf.len());
        let pcm = std::mem::take(&mut self.buf);
        self.buf_start_ms = end_ms;
        self.scan_pos = 0;
        self.silent_run = 0;
        self.in_speech = false;
        AudioChunk {
            start_ms,
            end_ms,
            pcm,
        }
    }

    fn reset_idle(&mut self) {
        self.buf.clear();
        self.scan_pos = 0;
        self.silent_run = 0;
        self.in_speech = false;
    }
}

fn frame_rms(frame: &[i16]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = frame
        .iter()
        .map(|&s| {
            let n = f64::from(s) / 32_768.0;
            n * n
        })
        .sum();
    (sum_sq / frame.len() as f64).sqrt() as f32
}

// --- Cohere Transcribe 2 (llama-server) STT 백엔드 ----------------------------

pub struct CohereLlamaStt {
    supervisor: Arc<LlamaSupervisor>,
    model: LlamaModel,
    language_override: String,
    threads: u8,
    live_vad: VadChunkConfig,
    file_vad: VadChunkConfig,
}

impl CohereLlamaStt {
    pub fn shared() -> Self {
        Self::new(shared_llama_supervisor())
    }

    pub fn new(supervisor: Arc<LlamaSupervisor>) -> Self {
        Self {
            supervisor,
            model: LlamaModel::CohereStt,
            language_override: String::new(),
            threads: 0,
            live_vad: VadChunkConfig {
                silence_ms: 500,
                max_chunk_ms: 25_000,
                overlap_ms: 500,
                energy_threshold: 0.015,
            },
            file_vad: VadChunkConfig {
                silence_ms: 650,
                max_chunk_ms: 30_000,
                overlap_ms: 500,
                energy_threshold: 0.015,
            },
        }
    }

    pub fn with_model_options(
        supervisor: Arc<LlamaSupervisor>,
        model: LlamaModel,
        language_override: String,
        chunk_seconds: Option<u8>,
        threads: u8,
    ) -> Self {
        let mut stt = Self::new(supervisor);
        stt.model = model;
        stt.language_override = language_override.trim().to_owned();
        stt.threads = threads.min(8);
        if let Some(secs) = chunk_seconds {
            let max_ms = u64::from(clamp_qwen_chunk_seconds(secs)) * 1_000;
            stt.live_vad.max_chunk_ms = max_ms;
            stt.file_vad.max_chunk_ms = max_ms;
        }
        stt
    }

    #[cfg(test)]
    pub(crate) fn with_vad(mut self, live_vad: VadChunkConfig, file_vad: VadChunkConfig) -> Self {
        self.live_vad = live_vad;
        self.file_vad = file_vad;
        self
    }

    fn effective_language(&self, options_lang: &str) -> String {
        if !self.language_override.is_empty() {
            self.language_override.clone()
        } else {
            options_lang.trim().to_owned()
        }
    }
}

enum LiveMsg {
    Audio(Vec<u8>, i64),
    Finish,
    Stop,
}

struct CohereLiveTranscriber {
    tx: mpsc::Sender<LiveMsg>,
    cancel: Cancel,
    worker: Option<JoinHandle<()>>,
}

impl LiveTranscriber for CohereLiveTranscriber {
    fn format(&self) -> AudioFormat {
        AudioFormat::Pcm16
    }

    fn feed(&mut self, audio: &[u8], at: i64) {
        if !audio.is_empty() {
            let _ = self.tx.send(LiveMsg::Audio(audio.to_vec(), at));
        }
    }

    fn finish(&mut self) {
        let _ = self.tx.send(LiveMsg::Finish);
    }
}

impl Drop for CohereLiveTranscriber {
    fn drop(&mut self) {
        self.cancel.cancel();
        let _ = self.tx.send(LiveMsg::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl SttBackend for CohereLlamaStt {
    fn open_live(
        &self,
        options: &SttOptions,
        sink: SttSink,
    ) -> BackendResult<Box<dyn LiveTranscriber>> {
        self.supervisor.check_configured(self.model)?;
        let (tx, rx) = mpsc::channel();
        let cancel = Cancel::default();
        let worker_cancel = cancel.clone();
        let supervisor = self.supervisor.clone();
        let model = self.model;
        let threads = self.threads;
        let language = self.effective_language(&options.language);
        let vad_cfg = self.live_vad;

        let worker = thread::spawn(move || {
            let mut vad = StreamingVad::new(vad_cfg);
            let mut first_started_at: Option<i64> = None;
            let mut last_emitted: Option<Segment> = None;
            sink(SttEvent::Ready);

            let mut transcribe_and_emit =
                |chunks: Vec<AudioChunk>, base_at: i64| -> Result<(), ()> {
                    for chunk in chunks {
                        if worker_cancel.is_cancelled() {
                            return Err(());
                        }
                        match supervisor.transcribe_chunk_for(
                            model,
                            &chunk.pcm,
                            &language,
                            threads,
                            &worker_cancel,
                        ) {
                            Ok(text) if !text.is_empty() => {
                                if let Some(seg) = map_deduped_segment(
                                    text,
                                    chunk.start_ms,
                                    chunk.end_ms,
                                    base_at,
                                    &mut last_emitted,
                                ) {
                                    sink(SttEvent::Segment(seg));
                                }
                            }
                            Ok(_) => {}
                            Err(BackendError::Cancelled) => return Err(()),
                            Err(err) => {
                                sink(SttEvent::Failed(err));
                                return Err(());
                            }
                        }
                    }
                    Ok(())
                };

            while let Ok(msg) = rx.recv() {
                match msg {
                    LiveMsg::Audio(bytes, at) => {
                        let samples = bytes_to_pcm(&bytes);
                        if samples.is_empty() {
                            continue;
                        }
                        let base_at = *first_started_at.get_or_insert(at);
                        let chunks = vad.push(&samples, at);
                        if transcribe_and_emit(chunks, base_at).is_err() {
                            return;
                        }
                    }
                    LiveMsg::Finish => {
                        let base_at = first_started_at.unwrap_or(0);
                        let chunks = vad.finish();
                        if transcribe_and_emit(chunks, base_at).is_ok() {
                            sink(SttEvent::Finished);
                        }
                        return;
                    }
                    LiveMsg::Stop => return,
                }
            }
        });

        Ok(Box::new(CohereLiveTranscriber {
            tx,
            cancel,
            worker: Some(worker),
        }))
    }

    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        cancel.check()?;
        self.supervisor.check_configured(self.model)?;
        let language = self.effective_language(&options.language);
        let frames = recording.pcm().map_err(|e| http::file_error(&e))?;
        let mut vad = StreamingVad::new(self.file_vad);
        let mut cursor_samples = 0usize;
        let mut segments = Vec::new();
        let mut last_emitted: Option<Segment> = None;

        for frame in frames {
            cancel.check()?;
            let pcm = frame.map_err(|e| http::file_error(&e))?;
            if pcm.is_empty() {
                continue;
            }
            let at_ms = recording.started_at + StreamingVad::samples_to_ms(cursor_samples);
            cursor_samples = cursor_samples.saturating_add(pcm.len());
            for chunk in vad.push(&pcm, at_ms) {
                cancel.check()?;
                let text = self.supervisor.transcribe_chunk_for(
                    self.model,
                    &chunk.pcm,
                    &language,
                    self.threads,
                    cancel,
                )?;
                if !text.is_empty()
                    && let Some(seg) = map_deduped_segment(
                        text,
                        chunk.start_ms,
                        chunk.end_ms,
                        recording.started_at,
                        &mut last_emitted,
                    )
                {
                    segments.push(seg);
                }
            }
        }
        for chunk in vad.finish() {
            cancel.check()?;
            let text = self.supervisor.transcribe_chunk_for(
                self.model,
                &chunk.pcm,
                &language,
                self.threads,
                cancel,
            )?;
            if !text.is_empty()
                && let Some(seg) = map_deduped_segment(
                    text,
                    chunk.start_ms,
                    chunk.end_ms,
                    recording.started_at,
                    &mut last_emitted,
                )
            {
                segments.push(seg);
            }
        }
        Ok(segments)
    }
}

// --- 로컬 LLM (Gemma 4 / Qwen3 / Qwen3.5 / Hy-MT3, `llama-server`) -------------

pub struct GemmaLlamaLlm {
    supervisor: Arc<LlamaSupervisor>,
    model: LlamaModel,
    launch_opts: LlamaLaunchOptions,
}

impl GemmaLlamaLlm {
    pub fn shared(model_id: &str) -> BackendResult<Self> {
        Self::new(shared_llama_supervisor(), model_id)
    }

    pub fn new(supervisor: Arc<LlamaSupervisor>, model_id: &str) -> BackendResult<Self> {
        let model = LlamaModel::from_llm_id(model_id)
            .ok_or(BackendError::NotConfigured("macOS LLM model"))?;
        Ok(Self {
            supervisor,
            model,
            launch_opts: LlamaLaunchOptions::default(),
        })
    }

    pub fn with_llm_options(
        supervisor: Arc<LlamaSupervisor>,
        model_id: &str,
        opts: &LocalLlmOptions,
    ) -> BackendResult<Self> {
        let model = LlamaModel::from_llm_id(model_id)
            .ok_or(BackendError::NotConfigured("macOS LLM model"))?;
        Ok(Self {
            supervisor,
            model,
            launch_opts: LlamaLaunchOptions::from_llm_options(opts),
        })
    }
}

impl LlmBackend for GemmaLlamaLlm {
    fn complete(&self, request: &LlmRequest, cancel: &Cancel) -> BackendResult<LlmReply> {
        cancel.check()?;
        let lease = self
            .supervisor
            .acquire_ready(self.model, self.launch_opts, cancel)?;
        let base_url = format!("{}/v1", lease.base_url());
        validate_loopback_base_url(&base_url)?;
        let client = OpenAi::custom(&base_url, &lease.token, self.model.model_id()).without_proxy();
        client.complete(request, cancel)
    }

    fn max_input_chars(&self) -> usize {
        LLM_CONTEXT_CHARS
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt, path::Path, sync::atomic::AtomicU64};

    use weft_core::{backend::LlmMessage, recording::RecordingWriter, settings::EgressPolicy};

    use super::*;
    use crate::platform::offline_models::{LLAMA_RUNTIME_ID, find_offline_model};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(prefix: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("{prefix}-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// `/health`, `/v1/audio/transcriptions`, `/v1/chat/completions`를 처리하고 실행 인자와 동시 실행 여부를 기록하는 가짜 `llama-server`.
    const FAKE_LLAMA_SERVER: &str = r#"#!/usr/bin/env python3
import http.server, json, os, signal, subprocess, sys, time

here = os.path.dirname(os.path.abspath(__file__))
def arg(name):
    return sys.argv[sys.argv.index(name) + 1]

model_path = arg("-m")
has_mmproj = "--mmproj" in sys.argv
token_in_argv = os.environ["LLAMA_API_KEY"] in sys.argv
offline = "--offline" in sys.argv
no_ui = "--no-ui" in sys.argv
cache_zero = "--cache-ram" in sys.argv and arg("--cache-ram") == "0"
reasoning_off = ("--reasoning" in sys.argv and arg("--reasoning") == "off") if not has_mmproj else True
ctx_ok = ("-c" in sys.argv and arg("-c") == "16384") if not has_mmproj else True

# 이전 프로세스가 아직 살아 있는지 기록해 순차 전환을 검증한다.
alive_pids = []
pid_file = os.path.join(here, "pids")
if os.path.exists(pid_file):
    with open(pid_file) as f:
        for line in f:
            p = int(line.strip())
            try:
                os.kill(p, 0)
                alive_pids.append(p)
            except OSError:
                pass
with open(pid_file, "a") as f:
    f.write(f"{os.getpid()}\n")

if os.path.exists(os.path.join(here, "ignore_term")):
    grandchild = subprocess.Popen(["/bin/sh", "-c", "trap '' TERM; exec /bin/sleep 60"])
    with open(os.path.join(here, "grandchild.pid"), "w") as f:
        f.write(f"{grandchild.pid}\n")
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
elif os.path.exists(os.path.join(here, "leader_exits_on_term")):
    grandchild = subprocess.Popen(["/bin/sh", "-c", "trap '' TERM; exec /bin/sleep 60"])
    with open(os.path.join(here, "grandchild.pid"), "w") as f:
        f.write(f"{grandchild.pid}\n")
    def handle_term(signum, frame):
        sys.exit(0)
    signal.signal(signal.SIGTERM, handle_term)
else:
    def handle_term(signum, frame):
        sys.exit(0)
    signal.signal(signal.SIGTERM, handle_term)

with open(os.path.join(here, "runs.jsonl"), "a") as f:
    f.write(json.dumps({
        "pid": os.getpid(),
        "host": arg("--host"),
        "model": os.path.basename(model_path),
        "has_mmproj": has_mmproj,
        "token_in_argv": token_in_argv,
        "offline": offline,
        "no_ui": no_ui,
        "cache_zero": cache_zero,
        "reasoning_off": reasoning_off,
        "ctx_ok": ctx_ok,
        "alive_before": alive_pids,
    }) + "\n")

class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass
    def reply(self, code, body):
        raw = json.dumps(body).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)
    def do_GET(self):
        if self.path == "/health":
            return self.reply(200, {"status": "ok"})
        self.reply(404, {})
    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length)
        if self.headers.get("Authorization") != "Bearer " + os.environ["LLAMA_API_KEY"]:
            return self.reply(401, {"error": {"message": "unauthorized"}})
        if os.path.exists(os.path.join(here, "slow")):
            time.sleep(2.0)
        if self.path == "/v1/audio/transcriptions":
            if os.path.exists(os.path.join(here, "slow_stt")):
                with open(os.path.join(here, "stt_started"), "w") as f:
                    f.write("1")
                time.sleep(0.7)
            reply_path = os.path.join(here, "reply_text")
            if os.path.exists(reply_path):
                with open(reply_path) as f:
                    return self.reply(200, {"text": f.read()})
            wav_idx = body.index(b"RIFF")
            wav_data_len = int.from_bytes(body[wav_idx + 40:wav_idx + 44], "little")
            lang_ko = b"\r\n\r\nko\r\n" in body
            return self.reply(200, {"text": f" ko={lang_ko} bytes={wav_data_len} "})
        if self.path == "/v1/chat/completions":
            payload = json.loads(body.decode())
            return self.reply(200, {
                "choices": [{"message": {"content": "summary:" + payload["model"]}}],
                "usage": {"prompt_tokens": 11, "completion_tokens": 7, "total_tokens": 18},
            })
        self.reply(404, {})

http.server.HTTPServer((arg("--host"), int(arg("--port"))), Handler).serve_forever()
"#;

    fn setup_fixture(idle_timeout: Duration) -> (TempDir, PathBuf, PathBuf, Arc<LlamaSupervisor>) {
        let dir = TempDir::new("weft-local-runtime");
        let runtime_dir = dir.path().join("runtime").join(LLAMA_RUNTIME_ID);
        let models_dir = dir.path().join("models");
        fs::create_dir_all(&runtime_dir).unwrap();
        fs::create_dir_all(&models_dir).unwrap();
        let program = runtime_dir.join("llama-server");
        fs::write(&program, FAKE_LLAMA_SERVER).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();

        for id in [COHERE_STT_MODEL_ID, GEMMA_12B_MODEL_ID, GEMMA_26B_MODEL_ID] {
            let spec = find_offline_model(id).unwrap();
            for file in spec.files {
                fs::write(models_dir.join(file.name), b"fake-gguf").unwrap();
            }
        }
        let sup = Arc::new(LlamaSupervisor::for_test(
            program,
            models_dir.clone(),
            idle_timeout,
            Duration::from_secs(10),
            Duration::from_secs(10),
        ));
        (dir, runtime_dir, models_dir, sup)
    }

    fn read_runs(runtime_dir: &Path) -> Vec<Value> {
        fs::read_to_string(runtime_dir.join("runs.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn pid_alive(pid: u32) -> bool {
        Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cond() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn validates_loopback_urls_strictly_and_reports_not_configured() {
        assert!(validate_loopback_base_url("http://127.0.0.1:8080").is_ok());
        assert!(validate_loopback_base_url("http://127.0.0.1:8080/v1").is_ok());
        for bad in [
            "https://127.0.0.1:8080",
            "http://example.com:8080",
            "http://localhost:8080",
            "http://0.0.0.0:8080",
            "http://127.0.0.2:8080",
            "http://user@127.0.0.1:8080",
            "http://127.0.0.1:0",
            "http://127.0.0.1",
            "http://[::1]:8080",
        ] {
            assert!(
                matches!(
                    validate_loopback_base_url(bad),
                    Err(BackendError::BlockedByPolicy(_))
                ),
                "expected rejection for {bad}"
            );
        }

        let dir = TempDir::new("weft-local-missing");
        let sup = Arc::new(LlamaSupervisor::for_test(
            dir.path().join("missing-llama-server"),
            dir.path().join("empty-models"),
            DEFAULT_IDLE_TIMEOUT,
            Duration::from_secs(2),
            Duration::from_secs(2),
        ));
        let stt = CohereLlamaStt::new(sup.clone());
        let opts = SttOptions {
            input: AudioFormat::Pcm16,
            language: "ko".into(),
            terms: vec![],
        };
        assert!(matches!(
            stt.open_live(&opts, Box::new(|_| {})),
            Err(BackendError::NotConfigured(_))
        ));
        let llm = GemmaLlamaLlm::new(sup.clone(), GEMMA_12B_MODEL_ID).unwrap();
        let req = LlmRequest {
            system: "sys".into(),
            messages: vec![LlmMessage {
                from_user: true,
                text: "hi".into(),
            }],
            max_tokens: 32,
            json_schema: None,
            session_id: None,
        };
        assert!(matches!(
            llm.complete(&req, &Cancel::default()),
            Err(BackendError::NotConfigured(_))
        ));
        assert!(matches!(
            GemmaLlamaLlm::new(sup, "unknown-llm"),
            Err(BackendError::NotConfigured(_))
        ));
    }

    #[test]
    fn runs_cohere_stt_gemma_llm_sequentially_reuses_flags_and_stops_cleanly() {
        let _policy = EgressPolicy::DeviceOnly;
        let (dir, runtime_dir, _models_dir, sup) = setup_fixture(Duration::from_secs(30));

        // 1) Cohere STT 파일 전사 + VAD 분할 + 타임스탬프 매핑
        let rec_path = dir.path().join("sample.rec");
        let mut writer = RecordingWriter::create(&rec_path).unwrap();
        let sr = SAMPLE_RATE as usize;
        let mut pcm = vec![0i16; sr / 2]; // 0.5s silence
        pcm.extend(vec![4_000i16; sr]); // 1.0s speech #1
        pcm.extend(vec![0i16; sr]); // 1.0s silence
        pcm.extend(vec![4_000i16; sr]); // 1.0s speech #2
        for chunk in pcm.chunks(320) {
            writer.write(&pcm_to_bytes(chunk)).unwrap();
        }
        writer.finish().unwrap();
        let rec = RecordingFile {
            path: rec_path,
            format: AudioFormat::Pcm16,
            started_at: 10_000,
        };
        let opts = SttOptions {
            input: AudioFormat::Pcm16,
            language: "ko".into(),
            terms: vec![],
        };
        let stt = CohereLlamaStt::new(sup.clone());
        let segments = stt.transcribe(&rec, &opts, &Cancel::default()).unwrap();
        assert_eq!(segments.len(), 2);
        assert!(segments[0].text.contains("ko=True"));
        assert!(segments[0].start_at.unwrap() >= 10_000);
        assert!(segments[0].end_at.unwrap() <= segments[1].start_at.unwrap());
        let stt_pid = sup.active_pid().unwrap();
        assert!(pid_alive(stt_pid));

        // 2) Cohere 실시간 VAD 스트리밍
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let mut live = stt
            .open_live(
                &opts,
                Box::new(move |ev| {
                    seen.lock().unwrap().push(ev);
                }),
            )
            .unwrap();
        assert_eq!(live.format(), AudioFormat::Pcm16);
        let speech_chunk = pcm_to_bytes(&vec![5_000i16; sr]);
        let silence_chunk = pcm_to_bytes(&vec![0i16; sr]);
        live.feed(&speech_chunk, 20_000);
        live.feed(&silence_chunk, 21_000);
        live.finish();
        wait_until("live finished", || {
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, SttEvent::Finished))
        });
        drop(live);
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, SttEvent::Ready))
        );
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, SttEvent::Segment(s) if s.text.contains("ko=True")))
        );

        // 3) Gemma LLM으로 순차 전환 -> STT PID가 먼저 죽고 LLM PID만 실행됨
        let llm = GemmaLlamaLlm::new(sup.clone(), GEMMA_12B_MODEL_ID).unwrap();
        let req = LlmRequest {
            system: "summarize".into(),
            messages: vec![LlmMessage {
                from_user: true,
                text: "hello".into(),
            }],
            max_tokens: 64,
            json_schema: None,
            session_id: None,
        };
        let reply = llm.complete(&req, &Cancel::default()).unwrap();
        assert_eq!(reply.text, format!("summary:{GEMMA_12B_MODEL_ID}"));
        assert_eq!((reply.input_tokens, reply.output_tokens), (11, 7));
        let llm_pid = sup.active_pid().unwrap();
        assert_ne!(stt_pid, llm_pid);
        assert!(!pid_alive(stt_pid));
        assert!(pid_alive(llm_pid));

        let runs = read_runs(&runtime_dir);
        assert_eq!(runs.len(), 2);
        let inner_stt_pid = runs[0]["pid"].as_u64().unwrap() as u32;
        let inner_llm_pid = runs[1]["pid"].as_u64().unwrap() as u32;
        assert!(!pid_alive(inner_stt_pid));
        assert!(pid_alive(inner_llm_pid));
        assert_eq!(runs[0]["host"], "127.0.0.1");
        assert_eq!(runs[0]["has_mmproj"], true);
        assert_eq!(runs[0]["token_in_argv"], false);
        assert_eq!(runs[0]["offline"], true);
        assert_eq!(runs[0]["no_ui"], true);
        assert_eq!(runs[0]["cache_zero"], true);
        assert_eq!(runs[1]["host"], "127.0.0.1");
        assert_eq!(runs[1]["has_mmproj"], false);
        assert_eq!(runs[1]["token_in_argv"], false);
        assert_eq!(runs[1]["offline"], true);
        assert_eq!(runs[1]["reasoning_off"], true);
        assert_eq!(runs[1]["ctx_ok"], true);
        assert_eq!(runs[1]["alive_before"], serde_json::json!([]));

        // 잘못된 로컬 API 키는 401로 거부된다.
        let active_port = sup.active_port().unwrap();
        let unauth = loopback_agent(Duration::from_secs(2))
            .post(format!(
                "http://127.0.0.1:{active_port}/v1/chat/completions"
            ))
            .header("Authorization", "Bearer wrong-token")
            .content_type("application/json")
            .send(b"{}".as_slice())
            .unwrap();
        assert_eq!(unauth.status().as_u16(), 401);

        // 4) 취소 응답 확인
        fs::write(runtime_dir.join("slow"), b"1").unwrap();
        let cancel = Cancel::default();
        let cancel_clone = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(120));
            cancel_clone.cancel();
        });
        assert_eq!(llm.complete(&req, &cancel), Err(BackendError::Cancelled));
        fs::remove_file(runtime_dir.join("slow")).unwrap();

        // 5) Drop 시 래퍼와 실제 llama-server 자식 모두 종료(고아 0)
        drop(llm);
        drop(stt);
        drop(sup);
        wait_until("wrapper exit on drop", || !pid_alive(llm_pid));
        wait_until("inner child exit on drop", || !pid_alive(inner_llm_pid));
    }

    #[test]
    fn idle_timeout_unloads_llama_server_automatically() {
        let (_dir, _runtime_dir, _models_dir, sup) = setup_fixture(Duration::from_millis(250));
        let llm = GemmaLlamaLlm::new(sup.clone(), GEMMA_26B_MODEL_ID).unwrap();
        let req = LlmRequest {
            system: "sys".into(),
            messages: vec![LlmMessage {
                from_user: true,
                text: "ping".into(),
            }],
            max_tokens: 16,
            json_schema: None,
            session_id: None,
        };
        let reply = llm.complete(&req, &Cancel::default()).unwrap();
        assert_eq!(reply.text, format!("summary:{GEMMA_26B_MODEL_ID}"));
        let pid = sup.active_pid().unwrap();
        assert!(pid_alive(pid));
        wait_until("idle unload", || {
            sup.active_pid().is_none() && !pid_alive(pid)
        });
    }

    #[test]
    fn gemma_llm_and_cohere_stt_bypass_env_proxy() {
        if std::env::var_os("WEFT_TEST_PROXY_CHILD").is_some() {
            let (_dir, _runtime_dir, _models_dir, sup) = setup_fixture(Duration::from_secs(30));
            let llm = GemmaLlamaLlm::new(sup.clone(), GEMMA_12B_MODEL_ID).unwrap();
            let req = LlmRequest {
                system: "sys".into(),
                messages: vec![LlmMessage {
                    from_user: true,
                    text: "ping".into(),
                }],
                max_tokens: 16,
                json_schema: None,
                session_id: None,
            };
            let reply = llm.complete(&req, &Cancel::default()).unwrap();
            assert_eq!(reply.text, format!("summary:{GEMMA_12B_MODEL_ID}"));

            let pcm = vec![4_000i16; SAMPLE_RATE as usize / 2];
            let text = sup
                .transcribe_chunk(&pcm, "ko", &Cancel::default())
                .unwrap();
            assert!(text.contains("ko=True"));
            return;
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let trap_addr = listener.local_addr().unwrap();
        let trap_url = format!("http://{trap_addr}");
        listener.set_nonblocking(true).unwrap();

        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let hits_bg = hits.clone();
        let stop_bg = stop.clone();
        let trap = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((_stream, _)) => {
                        hits_bg.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        let test_path = module_path!()
            .split_once("::")
            .map(|(_, rest)| format!("{rest}::gemma_llm_and_cohere_stt_bypass_env_proxy"))
            .unwrap_or_else(|| "gemma_llm_and_cohere_stt_bypass_env_proxy".to_owned());
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test_path, "--nocapture"])
            .env("WEFT_TEST_PROXY_CHILD", "1")
            .env("HTTP_PROXY", &trap_url)
            .env("http_proxy", &trap_url)
            .env("ALL_PROXY", &trap_url)
            .env("all_proxy", &trap_url)
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .output()
            .unwrap();

        stop.store(true, Ordering::Relaxed);
        trap.join().unwrap();

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "proxy bypass child failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        assert!(
            stdout.contains("1 passed"),
            "expected child test to execute\nstdout:\n{stdout}"
        );
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "local loopback inference leaked to proxy trap"
        );
    }

    #[test]
    fn stop_kills_entire_process_group_including_term_ignoring_grandchild() {
        let (_dir, runtime_dir, _models_dir, sup) = setup_fixture(Duration::from_secs(30));
        fs::write(runtime_dir.join("ignore_term"), b"1").unwrap();

        let llm = GemmaLlamaLlm::new(sup.clone(), GEMMA_12B_MODEL_ID).unwrap();
        let req = LlmRequest {
            system: "sys".into(),
            messages: vec![LlmMessage {
                from_user: true,
                text: "hi".into(),
            }],
            max_tokens: 16,
            json_schema: None,
            session_id: None,
        };
        assert_eq!(
            llm.complete(&req, &Cancel::default()).unwrap().text,
            format!("summary:{GEMMA_12B_MODEL_ID}")
        );
        let wrapper_pid = sup.active_pid().unwrap();
        let runs = read_runs(&runtime_dir);
        let inner_pid = runs[0]["pid"].as_u64().unwrap() as u32;
        wait_until("grandchild pid recorded", || {
            runtime_dir.join("grandchild.pid").is_file()
        });
        let grandchild_pid: u32 = fs::read_to_string(runtime_dir.join("grandchild.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(pid_alive(wrapper_pid));
        assert!(pid_alive(inner_pid));
        assert!(pid_alive(grandchild_pid));

        sup.shutdown();
        wait_until("wrapper exit", || !pid_alive(wrapper_pid));
        wait_until("inner server exit", || !pid_alive(inner_pid));
        wait_until("grandchild exit", || !pid_alive(grandchild_pid));
    }

    #[test]
    fn stop_kills_surviving_grandchild_even_when_leader_exits_on_term() {
        let (_dir, runtime_dir, _models_dir, sup) = setup_fixture(Duration::from_secs(30));
        fs::write(runtime_dir.join("leader_exits_on_term"), b"1").unwrap();

        let llm = GemmaLlamaLlm::new(sup.clone(), GEMMA_12B_MODEL_ID).unwrap();
        let req = LlmRequest {
            system: "sys".into(),
            messages: vec![LlmMessage {
                from_user: true,
                text: "hi".into(),
            }],
            max_tokens: 16,
            json_schema: None,
            session_id: None,
        };
        assert_eq!(
            llm.complete(&req, &Cancel::default()).unwrap().text,
            format!("summary:{GEMMA_12B_MODEL_ID}")
        );
        let wrapper_pid = sup.active_pid().unwrap();
        let runs = read_runs(&runtime_dir);
        let inner_pid = runs[0]["pid"].as_u64().unwrap() as u32;
        wait_until("grandchild pid recorded", || {
            runtime_dir.join("grandchild.pid").is_file()
        });
        let grandchild_pid: u32 = fs::read_to_string(runtime_dir.join("grandchild.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(pid_alive(wrapper_pid));
        assert!(pid_alive(inner_pid));
        assert!(pid_alive(grandchild_pid));

        sup.shutdown();
        wait_until("wrapper exit", || !pid_alive(wrapper_pid));
        wait_until("inner server exit", || !pid_alive(inner_pid));
        wait_until("surviving grandchild exit", || !pid_alive(grandchild_pid));
    }

    #[test]
    fn transcribe_chunk_cancel_holds_busy_lease_until_worker_finishes() {
        let (_dir, runtime_dir, _models_dir, sup) = setup_fixture(Duration::from_secs(30));
        let pcm = vec![4_000i16; SAMPLE_RATE as usize / 2];
        // 먼저 서버를 띄워 기동 시간과 HTTP 요청 취소 타이밍을 분리한다.
        let _ = sup
            .transcribe_chunk(&pcm, "ko", &Cancel::default())
            .unwrap();
        fs::write(runtime_dir.join("slow_stt"), b"1").unwrap();

        let cancel = Cancel::default();
        let worker_cancel = cancel.clone();
        let worker_sup = sup.clone();
        let worker_pcm = pcm.clone();
        let handle =
            thread::spawn(move || worker_sup.transcribe_chunk(&worker_pcm, "ko", &worker_cancel));

        wait_until("slow stt request reached server", || {
            runtime_dir.join("stt_started").is_file()
        });
        cancel.cancel();
        let res = handle.join().unwrap();
        assert_eq!(res, Err(BackendError::Cancelled));
        // 취소 직후에도 분리된 HTTP 스레드가 끝날 때까지 lease가 유지돼야 한다.
        assert!(sup.is_busy());

        wait_until("busy lease released after worker completes", || {
            !sup.is_busy()
        });
        let _ = fs::remove_file(runtime_dir.join("slow_stt"));

        // lease 해제 뒤에는 LLM으로 정상 전환된다.
        let llm = GemmaLlamaLlm::new(sup.clone(), GEMMA_12B_MODEL_ID).unwrap();
        let req = LlmRequest {
            system: "sys".into(),
            messages: vec![LlmMessage {
                from_user: true,
                text: "after-cancel".into(),
            }],
            max_tokens: 16,
            json_schema: None,
            session_id: None,
        };
        assert_eq!(
            llm.complete(&req, &Cancel::default()).unwrap().text,
            format!("summary:{GEMMA_12B_MODEL_ID}")
        );
    }

    #[test]
    fn cohere_stt_deduplicates_overlapping_chunk_text() {
        let (dir, runtime_dir, _models_dir, sup) = setup_fixture(Duration::from_secs(30));
        fs::write(runtime_dir.join("reply_text"), "겹치는 문장").unwrap();

        let rec_path = dir.path().join("overlap.rec");
        let mut writer = RecordingWriter::create(&rec_path).unwrap();
        let sr = SAMPLE_RATE as usize;
        // 3초 연속 발화를 2초 상한 + 500ms 겹침으로 분할해 겹치는 동일 문장이 중복 제거되는지 확인한다.
        let pcm = vec![4_000i16; 3 * sr];
        for chunk in pcm.chunks(320) {
            writer.write(&pcm_to_bytes(chunk)).unwrap();
        }
        writer.finish().unwrap();
        let rec = RecordingFile {
            path: rec_path,
            format: AudioFormat::Pcm16,
            started_at: 5_000,
        };
        let opts = SttOptions {
            input: AudioFormat::Pcm16,
            language: "ko".into(),
            terms: vec![],
        };
        let vad = VadChunkConfig {
            silence_ms: 500,
            max_chunk_ms: 2_000,
            overlap_ms: 500,
            energy_threshold: 0.015,
        };
        let stt = CohereLlamaStt::new(sup).with_vad(vad, vad);
        let segments = stt.transcribe(&rec, &opts, &Cancel::default()).unwrap();
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "겹치는 문장");
    }

    #[test]
    fn builds_llama_server_args_for_new_llms_and_thinking_context_options() {
        let paths = vec![PathBuf::from("/models/Qwen3.5-4B-Q4_K_M.gguf")];
        let opts_no_think = LlamaLaunchOptions {
            threads: 4,
            disable_thinking: true,
            use_gpu: true,
            context_size: 8_192,
        };
        let args: Vec<String> =
            build_llama_server_args(LlamaModel::Qwen3_5_4b, opts_no_think, &paths, 9999)
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
        assert!(args.windows(2).any(|w| w == ["-c", "8192"]));
        assert!(args.windows(2).any(|w| w == ["--reasoning", "off"]));
        assert!(args.windows(2).any(|w| w == ["-t", "4"]));
        assert!(!args.iter().any(|a| a == "-ngl"));

        let opts_think_cpu = LlamaLaunchOptions {
            threads: 0,
            disable_thinking: false,
            use_gpu: false,
            context_size: 4_096,
        };
        let args2: Vec<String> =
            build_llama_server_args(LlamaModel::HyMt3_1_8b, opts_think_cpu, &paths, 9999)
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
        assert!(args2.windows(2).any(|w| w == ["-c", "4096"]));
        assert!(!args2.iter().any(|a| a == "--reasoning"));
        assert!(args2.windows(2).any(|w| w == ["-ngl", "0"]));
        assert!(!args2.iter().any(|a| a == "-t"));

        assert_eq!(
            LlamaModel::from_stt_id(QWEN3_ASR_1_7B_MODEL_ID),
            Some(LlamaModel::Qwen3Asr1_7bStt)
        );
        for id in [
            GEMMA_12B_MODEL_ID,
            GEMMA_26B_MODEL_ID,
            QWEN3_4B_MODEL_ID,
            QWEN3_8B_MODEL_ID,
            QWEN3_14B_MODEL_ID,
            QWEN3_5_4B_MODEL_ID,
            QWEN3_5_9B_MODEL_ID,
            HY_MT3_1_8B_MODEL_ID,
        ] {
            assert!(LlamaModel::from_llm_id(id).is_some(), "missing LLM {id}");
        }
    }
}
