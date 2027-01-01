#![allow(dead_code)]
//! macOS `sherpa-onnx v2.0.4` CLI 외부 서브프로세스 STT 어댑터(UM-06).
//!
//! `apps/macos`의 `unsafe_code = "deny"` 유지 및 `ggml`/`onnxruntime` 심볼 충돌 회피를 위해
//! `sherpa-onnx-v2.0.4-osx-arm64-shared-no-tts.tar.bz2` CLI 실행 파일(`sherpa-onnx-offline`,
//! `sherpa-onnx` 온라인 스트리밍)을 셸 미경유(`Command::new`) 서브프로세스로 호출한다.
//! `@rpath` dylib 로딩을 위한 `DYLD_LIBRARY_PATH`는 자식 프로세스 전용으로 해당 런타임 `lib` 폴더로만 제한한다.

use std::{
    env,
    ffi::OsString,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use weft_core::{
    audio::{SAMPLE_RATE, bytes_to_pcm, pcm_to_bytes, wav_header},
    backend::{
        AudioFormat, BackendError, BackendResult, Cancel, LiveTranscriber, SttBackend, SttEvent,
        SttOptions, SttSink,
    },
    model::Segment,
    recording::RecordingFile,
    settings::{OnDeviceModelOptions, clamp_qwen_chunk_seconds},
};

use crate::{
    platform::offline_models::{
        COHERE_NANO_MODEL_ID, NEMOTRON_160MS_MODEL_ID, NEMOTRON_320MS_MODEL_ID,
        NEMOTRON_560MS_MODEL_ID, NEMOTRON_1120MS_MODEL_ID, QWEN3_ASR_0_6B_MODEL_ID,
        SENSEVOICE_MODEL_ID, find_offline_model, find_sherpa_runtime_dir,
        nemotron_model_id_for_latency, offline_model_installed,
    },
    vad_chunker::{AudioChunk, VadChunkConfig, chunk_by_vad, map_deduped_segment},
};

const FRAME_SAMPLES: usize = (SAMPLE_RATE / 50) as usize; // 20 ms
const POLL_INTERVAL: Duration = Duration::from_millis(20);
const LIVE_RECV_TIMEOUT: Duration = Duration::from_millis(25);
const CHUNK_TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_THREADS: u8 = 4;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// `sherpa-onnx` CLI 바이너리 및 전용 `lib` 디렉터리 경로 묶음.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SherpaRuntimePaths {
    pub root: PathBuf,
    pub offline_bin: PathBuf,
    pub online_bin: Option<PathBuf>,
    pub diarization_bin: Option<PathBuf>,
    pub lib_dir: Option<PathBuf>,
}

/// 런타임 루트 폴더에서 CLI 바이너리와 `lib` 디렉터리를 해석한다.
pub fn resolve_sherpa_paths(root: &Path) -> Option<SherpaRuntimePaths> {
    let find_bin = |name: &str| {
        [root.join("bin").join(name), root.join(name)]
            .into_iter()
            .find(|p| p.is_file())
    };
    let offline_bin = find_bin("sherpa-onnx-offline")?;
    let online_bin = find_bin("sherpa-onnx");
    let diarization_bin = find_bin("sherpa-onnx-offline-speaker-diarization");
    let lib_dir = [root.join("lib")].into_iter().find(|p| p.is_dir());
    Some(SherpaRuntimePaths {
        root: root.to_path_buf(),
        offline_bin,
        online_bin,
        diarization_bin,
        lib_dir,
    })
}

/// 시스템 환경변수를 오염시키지 않고 자식 프로세스에만 `DYLD_LIBRARY_PATH`를 제한 적용한다.
pub(crate) fn apply_scoped_dyld_env(cmd: &mut Command, lib_dir: Option<&Path>) {
    if let Some(dir) = lib_dir {
        cmd.env("DYLD_LIBRARY_PATH", dir);
    } else {
        cmd.env_remove("DYLD_LIBRARY_PATH");
    }
}

/// 스코프 종료 시 미종료 자식 프로세스를 즉시 kill + wait 해 고아 프로세스를 막는다.
pub(crate) struct ChildGuard(pub(crate) Option<Child>);

impl ChildGuard {
    pub(crate) fn kill_and_wait(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

/// 임시 16 kHz 모노 PCM16 WAV 파일(권한 `0o600`). `Drop` 시 자동 삭제된다.
pub(crate) struct TempWavFile {
    pub(crate) path: PathBuf,
}

impl TempWavFile {
    pub(crate) fn create(prefix: &str, pcm: &[i16]) -> BackendResult<Self> {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!("weft-{prefix}-{}-{seq}.wav", std::process::id()));
        let pcm_bytes = pcm_to_bytes(pcm);
        let data_len = u32::try_from(pcm_bytes.len())
            .map_err(|_| BackendError::Permanent("audio chunk too large".into()))?;
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&path)
            .map_err(|_| BackendError::Retryable("temp wav open failed".into()))?;
        file.write_all(&wav_header(data_len))
            .and_then(|()| file.write_all(&pcm_bytes))
            .and_then(|()| file.flush())
            .map_err(|_| BackendError::Retryable("temp wav write failed".into()))?;
        Ok(Self { path })
    }
}

impl Drop for TempWavFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SherpaSttKind {
    SenseVoiceSmall,
    CohereNano,
    Qwen3Asr0_6b,
    WhisperSmallOnnx,
    NemotronStreaming,
}

impl SherpaSttKind {
    pub fn from_model_id(id: &str) -> Option<Self> {
        match id.trim() {
            SENSEVOICE_MODEL_ID => Some(Self::SenseVoiceSmall),
            COHERE_NANO_MODEL_ID => Some(Self::CohereNano),
            QWEN3_ASR_0_6B_MODEL_ID => Some(Self::Qwen3Asr0_6b),
            NEMOTRON_160MS_MODEL_ID
            | NEMOTRON_320MS_MODEL_ID
            | NEMOTRON_560MS_MODEL_ID
            | NEMOTRON_1120MS_MODEL_ID => Some(Self::NemotronStreaming),
            _ => None,
        }
    }

    pub fn effective_model_id(
        self,
        requested_id: &str,
        opts: &OnDeviceModelOptions,
    ) -> &'static str {
        match self {
            Self::SenseVoiceSmall => SENSEVOICE_MODEL_ID,
            Self::CohereNano => COHERE_NANO_MODEL_ID,
            Self::Qwen3Asr0_6b => QWEN3_ASR_0_6B_MODEL_ID,
            Self::WhisperSmallOnnx => "whisper-small-onnx",
            Self::NemotronStreaming => match requested_id.trim() {
                NEMOTRON_160MS_MODEL_ID => NEMOTRON_160MS_MODEL_ID,
                NEMOTRON_320MS_MODEL_ID => NEMOTRON_320MS_MODEL_ID,
                NEMOTRON_1120MS_MODEL_ID => NEMOTRON_1120MS_MODEL_ID,
                _ => nemotron_model_id_for_latency(opts.nemotron.latency_ms),
            },
        }
    }
}

fn effective_threads(raw: u8) -> u8 {
    if raw == 0 {
        thread::available_parallelism()
            .map(|n| (n.get() / 2).clamp(1, usize::from(DEFAULT_THREADS)) as u8)
            .unwrap_or(DEFAULT_THREADS)
    } else {
        raw.clamp(1, 8)
    }
}

fn normalize_lang_or_auto(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "auto" {
        return "auto".to_owned();
    }
    let base = trimmed.split(['-', '_']).next().unwrap_or_default().trim();
    if (2..=3).contains(&base.len()) && base.bytes().all(|b| b.is_ascii_lowercase()) {
        base.to_owned()
    } else {
        "auto".to_owned()
    }
}

fn normalize_cohere_lang(raw: &str) -> String {
    let normalized = normalize_lang_or_auto(raw);
    if normalized == "auto" {
        "en".to_owned()
    } else {
        normalized
    }
}

/// 모델 종류와 `model_options.*`에 맞춰 `sherpa-onnx` CLI 인자 목록을 구성한다.
pub fn build_sherpa_stt_args(
    kind: SherpaSttKind,
    model_dir: &Path,
    wav_path: &Path,
    global_lang: &str,
    opts: &OnDeviceModelOptions,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    match kind {
        SherpaSttKind::SenseVoiceSmall => {
            let lang_raw = if !opts.sense_voice.language.trim().is_empty() {
                &opts.sense_voice.language
            } else {
                global_lang
            };
            let lang = normalize_lang_or_auto(lang_raw);
            let itn = if opts.sense_voice.use_itn { "1" } else { "0" };
            let threads = effective_threads(opts.sense_voice.threads);
            args.push(
                format!(
                    "--sense-voice-model={}",
                    model_dir.join("model.int8.onnx").display()
                )
                .into(),
            );
            args.push(format!("--tokens={}", model_dir.join("tokens.txt").display()).into());
            args.push(format!("--sense-voice-language={lang}").into());
            args.push(format!("--sense-voice-use-itn={itn}").into());
            args.push(format!("--num-threads={threads}").into());
        }
        SherpaSttKind::CohereNano => {
            let lang_raw = if !opts.cohere.language.trim().is_empty() {
                &opts.cohere.language
            } else {
                global_lang
            };
            let lang = normalize_cohere_lang(lang_raw);
            let punct = if opts.cohere.use_punct { "1" } else { "0" };
            let itn = if opts.cohere.use_itn { "1" } else { "0" };
            let threads = effective_threads(opts.cohere.threads);
            args.push(
                format!(
                    "--cohere-transcribe-encoder={}",
                    model_dir.join("encoder.onnx").display()
                )
                .into(),
            );
            args.push(
                format!(
                    "--cohere-transcribe-decoder={}",
                    model_dir.join("decoder.onnx").display()
                )
                .into(),
            );
            args.push(format!("--tokens={}", model_dir.join("tokens.txt").display()).into());
            args.push(format!("--cohere-transcribe-language={lang}").into());
            args.push(format!("--cohere-transcribe-use-punct={punct}").into());
            args.push(format!("--cohere-transcribe-use-itn={itn}").into());
            args.push(format!("--num-threads={threads}").into());
        }
        SherpaSttKind::Qwen3Asr0_6b => {
            let threads = effective_threads(opts.qwen_asr.threads);
            args.push(
                format!(
                    "--qwen3-asr-conv-frontend={}",
                    model_dir.join("conv_frontend.onnx").display()
                )
                .into(),
            );
            args.push(
                format!(
                    "--qwen3-asr-encoder={}",
                    model_dir.join("encoder.int8.onnx").display()
                )
                .into(),
            );
            args.push(
                format!(
                    "--qwen3-asr-decoder={}",
                    model_dir.join("decoder.int8.onnx").display()
                )
                .into(),
            );
            args.push(
                format!(
                    "--qwen3-asr-tokenizer={}",
                    model_dir.join("tokenizer").display()
                )
                .into(),
            );
            let hotwords = opts.qwen_asr.hotwords.trim();
            if !hotwords.is_empty() {
                args.push(format!("--qwen3-asr-hotwords={hotwords}").into());
            }
            args.push(format!("--num-threads={threads}").into());
        }
        SherpaSttKind::WhisperSmallOnnx => {
            let lang_raw = if !opts.whisper.language.trim().is_empty() {
                &opts.whisper.language
            } else {
                global_lang
            };
            let lang = normalize_lang_or_auto(lang_raw);
            let threads = effective_threads(opts.whisper.threads);
            args.push(
                format!(
                    "--whisper-encoder={}",
                    model_dir.join("small-encoder.int8.onnx").display()
                )
                .into(),
            );
            args.push(
                format!(
                    "--whisper-decoder={}",
                    model_dir.join("small-decoder.int8.onnx").display()
                )
                .into(),
            );
            args.push(format!("--tokens={}", model_dir.join("small-tokens.txt").display()).into());
            if lang != "auto" {
                args.push(format!("--whisper-language={lang}").into());
            }
            args.push(format!("--num-threads={threads}").into());
        }
        SherpaSttKind::NemotronStreaming => {
            let threads = effective_threads(opts.nemotron.threads);
            args.push(
                format!(
                    "--encoder={}",
                    model_dir.join("encoder.int8.onnx").display()
                )
                .into(),
            );
            args.push(
                format!(
                    "--decoder={}",
                    model_dir.join("decoder.int8.onnx").display()
                )
                .into(),
            );
            args.push(format!("--joiner={}", model_dir.join("joiner.int8.onnx").display()).into());
            args.push(format!("--tokens={}", model_dir.join("tokens.txt").display()).into());
            args.push("--model-type=nemotron".into());
            args.push("--decoding-method=greedy_search".into());
            args.push("--sample-rate=16000".into());
            args.push("--feature-dim=128".into());
            args.push(format!("--num-threads={threads}").into());
        }
    }
    args.push(wav_path.as_os_str().to_owned());
    args
}

/// `sherpa-onnx-offline` / `sherpa-onnx` stdout에서 전사 텍스트만 추출한다.
/// JSON 라인(`{"text": "..."}`) 및 일반 `----` 구분 블록을 모두 처리하고 진단 줄은 버린다.
pub fn parse_sherpa_stt_output(stdout: &str) -> String {
    let mut json_texts: Vec<String> = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('{')
            && trimmed.ends_with('}')
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
            && let Some(text) = val.get("text").and_then(|v| v.as_str())
        {
            let clean = text.trim();
            if !clean.is_empty() {
                json_texts.push(clean.to_owned());
            }
        }
    }
    if !json_texts.is_empty() {
        return json_texts.join(" ");
    }

    let mut after_sep = false;
    let mut lines: Vec<&str> = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("----") {
            after_sep = true;
            continue;
        }
        let is_diag = trimmed.starts_with("Elapsed seconds:")
            || trimmed.starts_with("Real time factor:")
            || trimmed.starts_with("wave duration:")
            || trimmed.starts_with("num threads:")
            || trimmed.starts_with("Started!")
            || trimmed.starts_with("Done!");
        if is_diag {
            continue;
        }
        if after_sep && !trimmed.ends_with(".wav") {
            lines.push(trimmed);
        }
    }
    lines.join(" ").trim().to_owned()
}

pub fn sherpa_model_ready(models_root: &Path, model_id: &str, opts: &OnDeviceModelOptions) -> bool {
    let Some(kind) = SherpaSttKind::from_model_id(model_id) else {
        return false;
    };
    let effective = kind.effective_model_id(model_id, opts);
    find_offline_model(effective).is_some_and(|spec| offline_model_installed(models_root, spec))
}

fn vad_config_for(kind: SherpaSttKind, opts: &OnDeviceModelOptions, live: bool) -> VadChunkConfig {
    let max_chunk_ms = match kind {
        SherpaSttKind::Qwen3Asr0_6b => {
            u64::from(clamp_qwen_chunk_seconds(opts.qwen_asr.chunk_seconds)) * 1_000
        }
        SherpaSttKind::NemotronStreaming if live => 5_000,
        _ if live => 25_000,
        _ => 30_000,
    };
    VadChunkConfig {
        silence_ms: if live { 500 } else { 650 },
        max_chunk_ms,
        overlap_ms: 500,
        energy_threshold: 0.015,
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

struct LiveVadBuffer {
    cfg: VadChunkConfig,
    samples: Vec<i16>,
    pending: Vec<i16>,
    buffer_start_ms: Option<i64>,
    in_speech: bool,
    silent_run_frames: usize,
    silence_frames: usize,
    max_samples: usize,
    overlap_samples: usize,
}

impl LiveVadBuffer {
    fn new(cfg: VadChunkConfig) -> Self {
        Self {
            cfg,
            samples: Vec::new(),
            pending: Vec::new(),
            buffer_start_ms: None,
            in_speech: false,
            silent_run_frames: 0,
            silence_frames: (cfg.silence_ms / 20).max(1) as usize,
            max_samples: (((u64::from(SAMPLE_RATE) * cfg.max_chunk_ms) / 1_000) as usize)
                .max(FRAME_SAMPLES),
            overlap_samples: ((u64::from(SAMPLE_RATE) * cfg.overlap_ms) / 1_000) as usize,
        }
    }

    fn samples_to_ms(count: usize) -> i64 {
        ((count as u64 * 1_000) / u64::from(SAMPLE_RATE)) as i64
    }

    fn push(&mut self, pcm: &[i16], at_ms: i64) -> Vec<AudioChunk> {
        if pcm.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Some(start_ms) = self.buffer_start_ms {
            let expected_end = start_ms
                .saturating_add(Self::samples_to_ms(self.samples.len() + self.pending.len()));
            if at_ms.saturating_sub(expected_end) > self.cfg.silence_ms as i64 {
                out.extend(self.flush());
            }
        }
        if self.buffer_start_ms.is_none() {
            self.buffer_start_ms = Some(at_ms);
        }
        self.pending.extend_from_slice(pcm);
        while self.pending.len() >= FRAME_SAMPLES {
            let frame: Vec<i16> = self.pending.drain(..FRAME_SAMPLES).collect();
            let active = frame_rms(&frame) >= self.cfg.energy_threshold;
            self.samples.extend_from_slice(&frame);
            if active {
                self.in_speech = true;
                self.silent_run_frames = 0;
            } else if self.in_speech {
                self.silent_run_frames += 1;
                if self.silent_run_frames >= self.silence_frames {
                    let base = self.buffer_start_ms.unwrap_or(0);
                    let consumed = Self::samples_to_ms(self.samples.len());
                    out.extend(chunk_by_vad(&self.samples, base, self.cfg));
                    self.samples.clear();
                    self.in_speech = false;
                    self.silent_run_frames = 0;
                    self.buffer_start_ms = if self.pending.is_empty() {
                        None
                    } else {
                        Some(base.saturating_add(consumed))
                    };
                    continue;
                }
            } else if self.samples.len() > self.overlap_samples {
                let drop_len = self.samples.len() - self.overlap_samples;
                self.samples.drain(..drop_len);
                if let Some(start) = self.buffer_start_ms {
                    self.buffer_start_ms =
                        Some(start.saturating_add(Self::samples_to_ms(drop_len)));
                }
            }

            if self.in_speech && self.samples.len() >= self.max_samples {
                let base = self.buffer_start_ms.unwrap_or(0);
                out.extend(chunk_by_vad(&self.samples, base, self.cfg));
                let keep = self.overlap_samples.min(self.samples.len());
                let drop_len = self.samples.len() - keep;
                self.samples.drain(..drop_len);
                self.buffer_start_ms = Some(base.saturating_add(Self::samples_to_ms(drop_len)));
                self.in_speech = self
                    .samples
                    .chunks(FRAME_SAMPLES)
                    .any(|f| frame_rms(f) >= self.cfg.energy_threshold);
                self.silent_run_frames = 0;
            }
        }
        out
    }

    fn flush(&mut self) -> Vec<AudioChunk> {
        if !self.pending.is_empty() {
            let tail = std::mem::take(&mut self.pending);
            if frame_rms(&tail) >= self.cfg.energy_threshold {
                self.in_speech = true;
            }
            self.samples.extend_from_slice(&tail);
        }
        let emitted = if self.in_speech && !self.samples.is_empty() {
            chunk_by_vad(&self.samples, self.buffer_start_ms.unwrap_or(0), self.cfg)
        } else {
            Vec::new()
        };
        self.samples.clear();
        self.pending.clear();
        self.buffer_start_ms = None;
        self.in_speech = false;
        self.silent_run_frames = 0;
        emitted
    }
}

/// 외부 `sherpa-onnx` CLI 서브프로세스 기반 온디바이스 STT 백엔드.
/// 추론 중 외부 네트워크 요청을 전혀 하지 않는다(`DeviceOnly` 안전).
#[derive(Debug, Clone)]
pub struct SherpaCliStt {
    models_root: PathBuf,
    runtime_override: Option<PathBuf>,
    kind: SherpaSttKind,
    model_id: String,
    options: OnDeviceModelOptions,
    timeout: Duration,
}

impl SherpaCliStt {
    pub fn new(
        models_root: PathBuf,
        runtime_override: Option<PathBuf>,
        model_id: String,
        options: OnDeviceModelOptions,
    ) -> BackendResult<Self> {
        let kind = SherpaSttKind::from_model_id(&model_id)
            .ok_or(BackendError::NotConfigured("sherpa STT model"))?;
        let effective = kind.effective_model_id(&model_id, &options).to_owned();
        Ok(Self {
            models_root,
            runtime_override,
            kind,
            model_id: effective,
            options,
            timeout: CHUNK_TIMEOUT,
        })
    }

    #[cfg(test)]
    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn resolve(&self) -> BackendResult<(SherpaRuntimePaths, PathBuf)> {
        let rt_root = self
            .runtime_override
            .clone()
            .or_else(find_sherpa_runtime_dir)
            .ok_or(BackendError::NotConfigured("sherpa-onnx runtime"))?;
        let paths = resolve_sherpa_paths(&rt_root)
            .ok_or(BackendError::NotConfigured("sherpa-onnx runtime"))?;
        let spec = find_offline_model(&self.model_id)
            .ok_or(BackendError::NotConfigured("sherpa STT model"))?;
        if !offline_model_installed(&self.models_root, spec) {
            return Err(BackendError::NotConfigured("sherpa STT model"));
        }
        Ok((paths, self.models_root.join(spec.id)))
    }

    fn run_chunk(
        &self,
        paths: &SherpaRuntimePaths,
        model_dir: &Path,
        chunk: &AudioChunk,
        global_lang: &str,
        cancel: &Cancel,
    ) -> BackendResult<String> {
        cancel.check()?;
        if chunk.pcm.is_empty() {
            return Ok(String::new());
        }
        let temp = TempWavFile::create("sherpa-stt", &chunk.pcm)?;
        let bin = match self.kind {
            SherpaSttKind::NemotronStreaming => {
                paths.online_bin.as_ref().unwrap_or(&paths.offline_bin)
            }
            _ => &paths.offline_bin,
        };
        let args =
            build_sherpa_stt_args(self.kind, model_dir, &temp.path, global_lang, &self.options);
        let mut cmd = Command::new(bin);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        apply_scoped_dyld_env(&mut cmd, paths.lib_dir.as_deref());

        let child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                BackendError::NotConfigured("sherpa-onnx runtime")
            } else {
                BackendError::Retryable("sherpa-onnx launch failed".into())
            }
        })?;
        let mut guard = ChildGuard(Some(child));
        let started = Instant::now();
        let status = loop {
            if cancel.is_cancelled() {
                guard.kill_and_wait();
                return Err(BackendError::Cancelled);
            }
            if started.elapsed() >= self.timeout {
                guard.kill_and_wait();
                return Err(BackendError::Retryable("sherpa-onnx timed out".into()));
            }
            let Some(child_ref) = guard.0.as_mut() else {
                return Err(BackendError::Retryable("sherpa-onnx disappeared".into()));
            };
            match child_ref.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => thread::sleep(POLL_INTERVAL),
                Err(_) => {
                    guard.kill_and_wait();
                    return Err(BackendError::Retryable("sherpa-onnx wait failed".into()));
                }
            }
        };
        let stdout_bytes = guard
            .0
            .take()
            .and_then(|mut c| {
                use std::io::Read;
                let mut buf = Vec::new();
                c.stdout.take()?.read_to_end(&mut buf).ok()?;
                Some(buf)
            })
            .unwrap_or_default();
        if !status.success() {
            return Err(BackendError::Retryable(format!(
                "sherpa-onnx exited with code {}",
                status.code().unwrap_or(-1)
            )));
        }
        let text = parse_sherpa_stt_output(&String::from_utf8_lossy(&stdout_bytes));
        Ok(text)
    }
}

enum LiveCmd {
    Audio(Vec<u8>, i64),
    Finish,
}

struct SherpaLiveHandle {
    commands: Sender<LiveCmd>,
    cancel: Cancel,
}

impl LiveTranscriber for SherpaLiveHandle {
    fn format(&self) -> AudioFormat {
        AudioFormat::Pcm16
    }

    fn feed(&mut self, audio: &[u8], at: i64) {
        if !audio.is_empty() {
            let _ = self.commands.send(LiveCmd::Audio(audio.to_vec(), at));
        }
    }

    fn finish(&mut self) {
        let _ = self.commands.send(LiveCmd::Finish);
    }
}

impl Drop for SherpaLiveHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl SttBackend for SherpaCliStt {
    fn open_live(
        &self,
        options: &SttOptions,
        sink: SttSink,
    ) -> BackendResult<Box<dyn LiveTranscriber>> {
        let (paths, model_dir) = self.resolve()?;
        let (commands, rx) = mpsc::channel();
        let cancel = Cancel::default();
        let worker_cancel = cancel.clone();
        let runner = self.clone();
        let global_lang = options.language.clone();
        thread::Builder::new()
            .name("sherpa-cli-live".into())
            .spawn(move || {
                live_loop(
                    runner,
                    paths,
                    model_dir,
                    global_lang,
                    worker_cancel,
                    sink,
                    &rx,
                );
            })
            .map_err(|_| BackendError::Retryable("sherpa live thread spawn failed".into()))?;
        Ok(Box::new(SherpaLiveHandle { commands, cancel }))
    }

    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        cancel.check()?;
        let (paths, model_dir) = self.resolve()?;
        let mut pcm_iter = recording
            .pcm()
            .map_err(|e| BackendError::Permanent(format!("recording: {}", e.kind())))?;
        let mut vad = LiveVadBuffer::new(vad_config_for(self.kind, &self.options, false));
        let mut segments = Vec::new();
        let mut last_emitted: Option<Segment> = None;
        let mut sample_cursor = 0u64;

        for frame_res in &mut pcm_iter {
            cancel.check()?;
            let samples = frame_res
                .map_err(|e| BackendError::Permanent(format!("recording: {}", e.kind())))?;
            let at_ms = recording
                .started_at
                .saturating_add(((sample_cursor * 1_000) / u64::from(SAMPLE_RATE)) as i64);
            sample_cursor = sample_cursor.saturating_add(samples.len() as u64);
            for chunk in vad.push(&samples, at_ms) {
                let text = self.run_chunk(&paths, &model_dir, &chunk, &options.language, cancel)?;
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
        for chunk in vad.flush() {
            cancel.check()?;
            let text = self.run_chunk(&paths, &model_dir, &chunk, &options.language, cancel)?;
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

fn live_loop(
    runner: SherpaCliStt,
    paths: SherpaRuntimePaths,
    model_dir: PathBuf,
    global_lang: String,
    cancel: Cancel,
    sink: SttSink,
    rx: &Receiver<LiveCmd>,
) {
    sink(SttEvent::Ready);
    let mut vad = LiveVadBuffer::new(vad_config_for(runner.kind, &runner.options, true));
    let mut base_at: Option<i64> = None;
    let mut last_emitted: Option<Segment> = None;

    let emit = |chunks: Vec<AudioChunk>,
                base: i64,
                last: &mut Option<Segment>|
     -> Result<(), BackendError> {
        for chunk in chunks {
            let text = runner.run_chunk(&paths, &model_dir, &chunk, &global_lang, &cancel)?;
            if !text.is_empty()
                && let Some(seg) =
                    map_deduped_segment(text, chunk.start_ms, chunk.end_ms, base, last)
            {
                sink(SttEvent::Segment(seg));
            }
        }
        Ok(())
    };

    loop {
        if cancel.is_cancelled() {
            return;
        }
        match rx.recv_timeout(LIVE_RECV_TIMEOUT) {
            Ok(LiveCmd::Audio(bytes, at)) => {
                let base = *base_at.get_or_insert(at);
                let chunks = vad.push(&bytes_to_pcm(&bytes), at);
                if !chunks.is_empty()
                    && let Err(err) = emit(chunks, base, &mut last_emitted)
                {
                    if !cancel.is_cancelled() {
                        sink(SttEvent::Failed(err));
                    }
                    return;
                }
            }
            Ok(LiveCmd::Finish) => {
                let chunks = vad.flush();
                if !chunks.is_empty()
                    && let Err(err) = emit(chunks, base_at.unwrap_or(0), &mut last_emitted)
                {
                    if !cancel.is_cancelled() {
                        sink(SttEvent::Failed(err));
                    }
                    return;
                }
                if !cancel.is_cancelled() {
                    sink(SttEvent::Finished);
                }
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use weft_core::recording::RecordingWriter;

    fn arg_strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn builds_cli_args_for_all_sherpa_models_and_options() {
        let dir = Path::new("/models/m");
        let wav = Path::new("/tmp/a.wav");
        let mut opts = OnDeviceModelOptions::default();
        opts.sense_voice.language = "ko".into();
        opts.sense_voice.use_itn = false;
        opts.sense_voice.threads = 2;
        let sv = arg_strings(&build_sherpa_stt_args(
            SherpaSttKind::SenseVoiceSmall,
            dir,
            wav,
            "en",
            &opts,
        ));
        assert!(sv.iter().any(|s| s == "--sense-voice-language=ko"));
        assert!(sv.iter().any(|s| s == "--sense-voice-use-itn=0"));
        assert!(sv.iter().any(|s| s == "--num-threads=2"));
        assert_eq!(sv.last().unwrap(), "/tmp/a.wav");

        opts.cohere.language = "ja".into();
        opts.cohere.use_punct = false;
        opts.cohere.use_itn = true;
        opts.cohere.threads = 4;
        let coh = arg_strings(&build_sherpa_stt_args(
            SherpaSttKind::CohereNano,
            dir,
            wav,
            "",
            &opts,
        ));
        assert!(coh.iter().any(|s| s == "--cohere-transcribe-language=ja"));
        assert!(coh.iter().any(|s| s == "--cohere-transcribe-use-punct=0"));
        assert!(coh.iter().any(|s| s == "--cohere-transcribe-use-itn=1"));

        opts.qwen_asr.hotwords = "Weft, Omi".into();
        let qw = arg_strings(&build_sherpa_stt_args(
            SherpaSttKind::Qwen3Asr0_6b,
            dir,
            wav,
            "",
            &opts,
        ));
        assert!(
            qw.iter()
                .any(|s| s.starts_with("--qwen3-asr-conv-frontend="))
        );
        assert!(qw.iter().any(|s| s == "--qwen3-asr-hotwords=Weft, Omi"));

        let wh = arg_strings(&build_sherpa_stt_args(
            SherpaSttKind::WhisperSmallOnnx,
            dir,
            wav,
            "ko",
            &opts,
        ));
        assert!(wh.iter().any(|s| s.starts_with("--whisper-encoder=")));
        assert!(wh.iter().any(|s| s == "--whisper-language=ko"));

        let nem = arg_strings(&build_sherpa_stt_args(
            SherpaSttKind::NemotronStreaming,
            dir,
            wav,
            "",
            &opts,
        ));
        assert!(nem.iter().any(|s| s == "--model-type=nemotron"));
        assert!(nem.iter().any(|s| s == "--decoding-method=greedy_search"));
    }

    #[test]
    fn parses_json_and_plain_sherpa_stdout() {
        let json_out = "Started!\n/tmp/a.wav\n{\"text\": \"안녕하세요 Weft입니다.\", \"timestamps\": []}\nDone!\nElapsed seconds: 0.42\n";
        assert_eq!(parse_sherpa_stt_output(json_out), "안녕하세요 Weft입니다.");

        let plain_out = "\
num threads: 4
----
/tmp/sample.wav
테스트 발화입니다.
----
Elapsed seconds: 0.25
Real time factor: 0.12
";
        assert_eq!(parse_sherpa_stt_output(plain_out), "테스트 발화입니다.");
    }

    #[test]
    fn runs_fake_sherpa_cli_with_scoped_dyld_and_cleans_temp_wav() {
        let dir = env::temp_dir().join(format!("weft-sherpa-stt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let rt_dir = dir.join("runtime");
        let models_dir = dir.join("models");
        let model_dir = models_dir.join(SENSEVOICE_MODEL_ID);
        fs::create_dir_all(rt_dir.join("bin")).unwrap();
        fs::create_dir_all(rt_dir.join("lib")).unwrap();
        fs::create_dir_all(&model_dir).unwrap();
        fs::write(model_dir.join("model.int8.onnx"), b"m").unwrap();
        fs::write(model_dir.join("tokens.txt"), b"t").unwrap();

        let log_file = dir.join("call.log");
        let bin = rt_dir.join("bin/sherpa-onnx-offline");
        fs::write(
            &bin,
            format!(
                "#!/bin/sh\nprintf '%s|%s\\n' \"$DYLD_LIBRARY_PATH\" \"$*\" > \"{}\"\nprintf '{{\"text\":\"안녕 셰르파\"}}\\n'\n",
                log_file.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();

        let rec_path = dir.join("rec.rec");
        let mut writer = RecordingWriter::create(&rec_path).unwrap();
        let mut pcm = vec![0i16; 4_000];
        pcm.extend(vec![4_000i16; 16_000]);
        pcm.extend(vec![0i16; 4_000]);
        for c in pcm.chunks(FRAME_SAMPLES) {
            writer.write(&pcm_to_bytes(c)).unwrap();
        }
        writer.finish().unwrap();
        let rec = RecordingFile {
            path: rec_path,
            format: AudioFormat::Pcm16,
            started_at: 5_000,
        };

        let mut opts = OnDeviceModelOptions::default();
        opts.sense_voice.use_itn = true;
        opts.sense_voice.threads = 2;
        let stt = SherpaCliStt::new(
            models_dir,
            Some(rt_dir.clone()),
            SENSEVOICE_MODEL_ID.into(),
            opts,
        )
        .unwrap();
        let segs = stt
            .transcribe(
                &rec,
                &SttOptions {
                    input: AudioFormat::Pcm16,
                    language: "ko".into(),
                    terms: vec![],
                },
                &Cancel::default(),
            )
            .unwrap();
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].text, "안녕 셰르파");

        // macOS SIP는 /bin/sh 실행 시 DYLD_LIBRARY_PATH를 제거하므로 Command 환경변수를 직접 검증한다.
        let mut probe_cmd = Command::new(&bin);
        apply_scoped_dyld_env(&mut probe_cmd, Some(&rt_dir.join("lib")));
        let dyld_entry = probe_cmd
            .get_envs()
            .find(|(k, _)| *k == std::ffi::OsStr::new("DYLD_LIBRARY_PATH"))
            .and_then(|(_, v)| v)
            .map(PathBuf::from);
        assert_eq!(dyld_entry, Some(rt_dir.join("lib")));

        let logged = fs::read_to_string(&log_file).unwrap();
        assert!(logged.contains("--sense-voice-use-itn=1"));
        assert!(logged.contains("--sense-voice-language=ko"));
        // 임시 WAV 파일이 남지 않았는지 확인
        let wav_path = logged.split_whitespace().last().unwrap();
        assert!(!Path::new(wav_path).exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
