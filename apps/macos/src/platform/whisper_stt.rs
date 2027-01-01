#![allow(dead_code)]
//! macOS `whisper-cli` 외부 서브프로세스 기반 `Whisper large-v3-turbo (Q8)` STT 어댑터(OM-02, OMA-2, OMA-3).
//!
//! `whisper-rs` 정적 링크 대신 외부 `whisper-cli` 바이너리를 셸 미경유(`Command::new`)로 실행해
//! `apps/macos`의 `unsafe_code = "deny"`, 번들 크기·빌드 시간 0 증가, `codesign` 무충돌,
//! `ggml` 심볼 충돌 0, Homebrew `whisper.cpp`의 Metal 자동 가속(`libggml-metal.so`)을 확보한다.
//! 전사 원문과 로컬 경로는 로그·오류 메시지에 남기지 않는다.

use std::{
    env,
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

use serde::Deserialize;
use weft_core::{
    audio::{SAMPLE_RATE, bytes_to_pcm, pcm_to_bytes, wav_header},
    backend::{
        AudioFormat, BackendError, BackendResult, Cancel, LiveTranscriber, SttBackend, SttEvent,
        SttOptions, SttSink,
    },
    model::Segment,
    recording::RecordingFile,
};

use crate::{
    platform::offline_models::HIGH_ACCURACY_OFFLINE_MODELS,
    vad_chunker::{AudioChunk, VadChunkConfig, chunk_by_vad},
};

/// `Settings.on_device_stt_model` 및 `offline_models` 카탈로그의 Whisper 모델 ID.
pub const MODEL_ID: &str = "whisper-large-v3-turbo-q8";
pub const SMALL_MODEL_ID: &str = "whisper-small-q8";
/// Whisper Q8 GGML 가중치 파일명.
pub const MODEL_FILE: &str = "ggml-large-v3-turbo-q8_0.bin";
/// `whisper-cli` 미설치 시 안내할 설치 명령.
pub const WHISPER_INSTALL_HINT: &str = "brew install whisper-cpp";
/// 런타임 바이너리 경로 재지정용 선택 환경변수.
pub const WHISPER_CLI_ENV: &str = "WEFT_WHISPER_CLI";

const FRAME_SAMPLES: usize = (SAMPLE_RATE / 50) as usize; // 20 ms = 320 samples
const POLL_INTERVAL: Duration = Duration::from_millis(20);
const LIVE_RECV_TIMEOUT: Duration = Duration::from_millis(25);
const CHUNK_TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_THREADS: usize = 4;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 실시간 녹음용 VAD 설정(침묵 0.5초, 최대 25초, 겹침 0.5초).
pub fn live_vad_config() -> VadChunkConfig {
    VadChunkConfig {
        silence_ms: 500,
        max_chunk_ms: 25_000,
        overlap_ms: 500,
        energy_threshold: 0.015,
    }
}

/// 파일 전사용 VAD 설정(침묵 0.65초, 최대 30초, 겹침 0.5초).
pub fn file_vad_config() -> VadChunkConfig {
    VadChunkConfig {
        silence_ms: 650,
        max_chunk_ms: 30_000,
        overlap_ms: 500,
        energy_threshold: 0.015,
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub(crate) fn find_whisper_cli_in(
    env_override: Option<&Path>,
    app_runtime: Option<&Path>,
    search_dirs: &[PathBuf],
) -> Option<PathBuf> {
    if let Some(p) = env_override
        && is_executable_file(p)
    {
        return Some(p.to_path_buf());
    }
    if let Some(p) = app_runtime
        && is_executable_file(p)
    {
        return Some(p.to_path_buf());
    }
    for dir in search_dirs {
        let candidate = dir.join("whisper-cli");
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// `WEFT_WHISPER_CLI` → `~/Library/Application Support/Weft/runtime/whisper-cli` → `PATH`·Homebrew 순으로 탐지한다.
pub fn whisper_cli_path() -> Option<PathBuf> {
    let env_override = env::var_os(WHISPER_CLI_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let app_runtime = env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| h.join("Library/Application Support/Weft/runtime/whisper-cli"));
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    find_whisper_cli_in(env_override.as_deref(), app_runtime.as_deref(), &dirs)
}

/// 공용 모델 저장소(평면 또는 모델 ID 하위 경로)에서 Whisper 가중치 파일 경로를 찾는다.
pub fn whisper_model_path(models_root: &Path) -> Option<PathBuf> {
    whisper_model_path_for(models_root, MODEL_ID)
}

/// 지정한 Whisper 모델 ID(`whisper-small-q8` / `whisper-large-v3-turbo-q8`) 가중치 파일 경로를 찾는다.
pub fn whisper_model_path_for(models_root: &Path, model_id: &str) -> Option<PathBuf> {
    let id = match model_id.trim() {
        SMALL_MODEL_ID => SMALL_MODEL_ID,
        MODEL_ID => MODEL_ID,
        _ => return None,
    };
    let spec = HIGH_ACCURACY_OFFLINE_MODELS.iter().find(|m| m.id == id)?;
    let file = spec.files.first()?;
    [
        models_root.join(file.name),
        models_root.join(spec.id).join(file.name),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// `whisper-cli` 실행 파일과 Whisper 가중치 파일이 모두 준비됐는지 확인한다.
pub fn whisper_ready(models_root: &Path) -> bool {
    whisper_cli_path().is_some() && whisper_model_path(models_root).is_some()
}

/// `speech_language`를 `whisper-cli -l` 인자(`auto`, `ko`, `en`, `ja`, `zh` 등)로 정규화한다.
pub fn normalize_whisper_language(raw: &str) -> String {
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

/// 알려진 `whisper.cpp` 빈 출력·비음성 태그·무음 환각을 제거하고, 유효 문장이 없으면 `None`을 반환한다.
pub fn filter_whisper_text(raw: &str) -> Option<String> {
    let mut text = raw.trim().to_owned();
    if text.is_empty() {
        return None;
    }

    const INLINE_BLANK_TOKENS: &[&str] = &[
        "[blank_audio]",
        "[no_speech]",
        "[silence]",
        "(blank audio)",
        "(no speech)",
        "(silence)",
    ];
    for token in INLINE_BLANK_TOKENS {
        text = remove_ascii_case_insensitive(&text, token);
    }

    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }

    let lower = collapsed.to_ascii_lowercase();
    const STANDALONE_NOISE_TAGS: &[&str] = &[
        "[music]",
        "(music)",
        "[applause]",
        "(applause)",
        "[laughter]",
        "(laughter)",
        "[inaudible]",
        "(inaudible)",
        "[sound]",
        "(sound)",
        "[noise]",
        "(noise)",
        "[음악]",
        "(음악)",
        "[박수]",
        "(박수)",
        "[웃음]",
        "(웃음)",
        "[침묵]",
        "(침묵)",
        "[무음]",
        "(무음)",
        "(자막)",
        "[자막]",
    ];
    if STANDALONE_NOISE_TAGS.contains(&lower.as_str()) {
        return None;
    }

    let stripped = lower.trim_end_matches(['.', '!', '?', '~', '…', '。']);
    const HALLUCINATION_PHRASES: &[&str] = &[
        "thank you for watching",
        "thanks for watching",
        "시청해 주셔서 감사합니다",
        "자막 제작",
        "자막 제공",
    ];
    if HALLUCINATION_PHRASES.contains(&stripped) {
        return None;
    }

    if !collapsed.chars().any(char::is_alphanumeric) {
        return None;
    }

    Some(collapsed)
}

fn remove_ascii_case_insensitive(input: &str, needle_lower: &str) -> String {
    let lower = input.to_ascii_lowercase();
    if !lower.contains(needle_lower) {
        return input.to_owned();
    }
    // ASCII 토큰 치환 시 바이트 인덱스가 원문과 동일하게 정렬되는 경우만 직접 슬라이스한다.
    if lower.len() != input.len() {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find(needle_lower) {
        let start = cursor + rel;
        let end = start + needle_lower.len();
        out.push_str(&input[cursor..start]);
        out.push(' ');
        cursor = end;
    }
    out.push_str(&input[cursor..]);
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedWhisperSegment {
    pub from_ms: i64,
    pub to_ms: i64,
    pub text: String,
}

#[derive(Debug, Deserialize)]
struct WhisperJsonOutput {
    #[serde(default)]
    transcription: Vec<WhisperJsonSegment>,
}

#[derive(Debug, Deserialize)]
struct WhisperJsonSegment {
    #[serde(default)]
    offsets: Option<WhisperOffsets>,
    #[serde(default)]
    timestamps: Option<WhisperTimestamps>,
    #[serde(default)]
    text: String,
}

#[derive(Debug, Deserialize)]
struct WhisperOffsets {
    from: Option<i64>,
    to: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct WhisperTimestamps {
    from: Option<String>,
    to: Option<String>,
}

fn parse_timestamp_ms(raw: &str) -> Option<i64> {
    let s = raw.trim().replace(',', ".");
    let mut parts = s.split(':');
    let h: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let sec_part = parts.next()?;
    let (sec_str, ms_str) = sec_part.split_once('.').unwrap_or((sec_part, "0"));
    let sec: i64 = sec_str.parse().ok()?;
    let ms_norm = match ms_str.len() {
        0 => 0,
        1 => ms_str.parse::<i64>().ok()? * 100,
        2 => ms_str.parse::<i64>().ok()? * 10,
        _ => ms_str[..3].parse::<i64>().ok()?,
    };
    Some(((h * 3_600) + (m * 60) + sec) * 1_000 + ms_norm)
}

/// `whisper-cli -oj` JSON 출력을 파싱하고 빈 출력·환각을 걸러 청크 내 상대 시각(ms)과 텍스트를 반환한다.
pub fn parse_whisper_json(
    bytes: &[u8],
    chunk_duration_ms: i64,
) -> Result<Vec<ParsedWhisperSegment>, String> {
    let parsed: WhisperJsonOutput =
        serde_json::from_slice(bytes).map_err(|_| "invalid whisper json output".to_owned())?;
    let max_ms = chunk_duration_ms.max(0);
    let mut out = Vec::with_capacity(parsed.transcription.len());
    for entry in parsed.transcription {
        let Some(text) = filter_whisper_text(&entry.text) else {
            continue;
        };
        let (raw_from, raw_to) = if let Some(off) = entry.offsets {
            (off.from.unwrap_or(0), off.to.unwrap_or(max_ms))
        } else if let Some(ts) = entry.timestamps {
            let f = ts.from.as_deref().and_then(parse_timestamp_ms).unwrap_or(0);
            let t = ts
                .to
                .as_deref()
                .and_then(parse_timestamp_ms)
                .unwrap_or(max_ms);
            (f, t)
        } else {
            (0, max_ms)
        };
        let from_ms = raw_from.clamp(0, max_ms);
        let to_ms = raw_to.clamp(from_ms, max_ms);
        out.push(ParsedWhisperSegment {
            from_ms,
            to_ms,
            text,
        });
    }
    Ok(out)
}

fn recommended_threads() -> usize {
    thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(1, DEFAULT_THREADS))
        .unwrap_or(DEFAULT_THREADS)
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

/// 스트리밍 PCM16 입력을 `vad_chunker::chunk_by_vad` 규칙으로 발화 단위 청크로 나눈다.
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
        let silence_frames = (cfg.silence_ms / 20).max(1) as usize;
        let max_samples = ((u64::from(SAMPLE_RATE) * cfg.max_chunk_ms) / 1_000) as usize;
        let overlap_samples = ((u64::from(SAMPLE_RATE) * cfg.overlap_ms) / 1_000) as usize;
        Self {
            cfg,
            samples: Vec::new(),
            pending: Vec::new(),
            buffer_start_ms: None,
            in_speech: false,
            silent_run_frames: 0,
            silence_frames,
            max_samples: max_samples.max(FRAME_SAMPLES),
            overlap_samples,
        }
    }

    fn samples_to_ms(count: usize) -> i64 {
        ((count as u64 * 1_000) / u64::from(SAMPLE_RATE)) as i64
    }

    fn push(&mut self, pcm: &[i16], at_ms: i64) -> Vec<AudioChunk> {
        if pcm.is_empty() {
            return Vec::new();
        }
        let mut emitted = Vec::new();

        // 프레임 간 큰 시간 공백이 생기면 이전 발화를 먼저 내보내고 새 기준점을 잡는다.
        if let Some(start_ms) = self.buffer_start_ms {
            let buffered_samples = self.samples.len() + self.pending.len();
            let expected_end = start_ms.saturating_add(Self::samples_to_ms(buffered_samples));
            let gap = at_ms.saturating_sub(expected_end);
            if gap > self.cfg.silence_ms as i64 {
                emitted.extend(self.flush());
            }
        }

        if self.buffer_start_ms.is_none() {
            self.buffer_start_ms = Some(at_ms);
        }
        self.pending.extend_from_slice(pcm);

        while self.pending.len() >= FRAME_SAMPLES {
            let frame: Vec<i16> = self.pending.drain(..FRAME_SAMPLES).collect();
            self.process_frame(&frame, &mut emitted);
        }
        emitted
    }

    fn process_frame(&mut self, frame: &[i16], emitted: &mut Vec<AudioChunk>) {
        let active = frame_rms(frame) >= self.cfg.energy_threshold;
        self.samples.extend_from_slice(frame);

        if active {
            self.in_speech = true;
            self.silent_run_frames = 0;
        } else if self.in_speech {
            self.silent_run_frames += 1;
            if self.silent_run_frames >= self.silence_frames {
                let base_ms = self.buffer_start_ms.unwrap_or(0);
                let consumed_ms = Self::samples_to_ms(self.samples.len());
                emitted.extend(chunk_by_vad(&self.samples, base_ms, self.cfg));
                self.samples.clear();
                self.in_speech = false;
                self.silent_run_frames = 0;
                // 동일 push() 호출에 남은 pending 샘플은 버리지 않고 다음 기준 시각으로 이어간다.
                self.buffer_start_ms = if self.pending.is_empty() {
                    None
                } else {
                    Some(base_ms.saturating_add(consumed_ms))
                };
                return;
            }
        } else if self.samples.len() > self.overlap_samples {
            // 무음이 길어질 때 메모리 상한을 지키면서 pre-roll(overlap)만 유지한다.
            let drop_len = self.samples.len() - self.overlap_samples;
            self.samples.drain(..drop_len);
            if let Some(start) = self.buffer_start_ms {
                self.buffer_start_ms = Some(start.saturating_add(Self::samples_to_ms(drop_len)));
            }
        }

        if self.in_speech && self.samples.len() >= self.max_samples {
            let base_ms = self.buffer_start_ms.unwrap_or(0);
            emitted.extend(chunk_by_vad(&self.samples, base_ms, self.cfg));
            let keep_len = self.overlap_samples.min(self.samples.len());
            let drop_len = self.samples.len() - keep_len;
            self.samples.drain(..drop_len);
            let next_start = base_ms.saturating_add(Self::samples_to_ms(drop_len));
            self.buffer_start_ms = Some(next_start);
            self.in_speech = self
                .samples
                .chunks(FRAME_SAMPLES)
                .any(|f| frame_rms(f) >= self.cfg.energy_threshold);
            self.silent_run_frames = 0;
        }
    }

    fn flush(&mut self) -> Vec<AudioChunk> {
        if !self.pending.is_empty() {
            let tail = std::mem::take(&mut self.pending);
            let active = frame_rms(&tail) >= self.cfg.energy_threshold;
            self.samples.extend_from_slice(&tail);
            if active {
                self.in_speech = true;
            }
        }
        let emitted = if self.in_speech && !self.samples.is_empty() {
            let base_ms = self.buffer_start_ms.unwrap_or(0);
            chunk_by_vad(&self.samples, base_ms, self.cfg)
        } else {
            Vec::new()
        };
        self.reset(None);
        emitted
    }

    fn reset(&mut self, next_start_ms: Option<i64>) {
        self.samples.clear();
        self.pending.clear();
        self.buffer_start_ms = next_start_ms;
        self.in_speech = false;
        self.silent_run_frames = 0;
    }
}

/// 임시 WAV·JSON 파일을 생성·보유하고 스코프 종료(성공·오류·취소·패닉) 시 즉시 삭제한다.
struct TempRunFiles {
    wav_path: PathBuf,
    output_prefix: PathBuf,
    json_path: PathBuf,
}

impl TempRunFiles {
    fn create_with_wav(pcm: &[i16]) -> BackendResult<Self> {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let base_dir = env::temp_dir();
        let stem = format!("weft-whisper-{}-{seq}", std::process::id());
        let wav_path = base_dir.join(format!("{stem}.wav"));
        let output_prefix = base_dir.join(format!("{stem}-out"));
        let json_path = base_dir.join(format!("{stem}-out.json"));
        let files = Self {
            wav_path,
            output_prefix,
            json_path,
        };

        let pcm_bytes = pcm_to_bytes(pcm);
        let data_len = u32::try_from(pcm_bytes.len())
            .map_err(|_| BackendError::Permanent("whisper audio chunk too large".into()))?;
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&files.wav_path)
            .map_err(|_| BackendError::Retryable("whisper temp wav open failed".into()))?;
        file.write_all(&wav_header(data_len))
            .and_then(|()| file.write_all(&pcm_bytes))
            .and_then(|()| file.flush())
            .map_err(|_| BackendError::Retryable("whisper temp wav write failed".into()))?;
        Ok(files)
    }
}

impl Drop for TempRunFiles {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.wav_path);
        let _ = fs::remove_file(&self.json_path);
        let _ = fs::remove_file(&self.output_prefix);
    }
}

/// 스코프 종료 시 미종료 자식 프로세스를 강제 종료·회수해 고아 프로세스를 방지한다.
struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn kill_and_wait(&mut self) {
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

fn map_chunk_segments(
    parsed: Vec<ParsedWhisperSegment>,
    chunk_start_ms: i64,
    base_at_ms: i64,
    last_emitted: &mut Option<Segment>,
) -> Vec<Segment> {
    let mut out = Vec::with_capacity(parsed.len());
    for item in parsed {
        let start_at = chunk_start_ms.saturating_add(item.from_ms);
        let end_at = chunk_start_ms.saturating_add(item.to_ms).max(start_at);
        if let Some(seg) = crate::vad_chunker::map_deduped_segment(
            item.text,
            start_at,
            end_at,
            base_at_ms,
            last_emitted,
        ) {
            out.push(seg);
        }
    }
    out
}

/// `whisper-cli` 외부 서브프로세스 기반 온디바이스 Whisper STT 백엔드.
#[derive(Debug, Clone)]
pub struct WhisperCliStt {
    models_root: Option<PathBuf>,
    model_id: String,
    language_override: String,
    cli_override: Option<Option<PathBuf>>,
    model_override: Option<Option<PathBuf>>,
    threads: usize,
    chunk_timeout: Duration,
}

impl WhisperCliStt {
    /// 공용 모델 디렉터리에서 가중치를, 기본 탐색 경로에서 `whisper-cli`를 매 호출마다 확인한다.
    pub fn new(models_root: PathBuf) -> Self {
        Self {
            models_root: Some(models_root),
            model_id: MODEL_ID.to_owned(),
            language_override: String::new(),
            cli_override: None,
            model_override: None,
            threads: recommended_threads(),
            chunk_timeout: CHUNK_TIMEOUT,
        }
    }

    /// 지정한 Whisper 모델 ID와 하위 옵션(언어·스레드)으로 실행기를 만든다.
    pub fn new_for_model(
        models_root: PathBuf,
        model_id: &str,
        language_override: String,
        threads: u8,
        cli_override: Option<Option<PathBuf>>,
    ) -> Self {
        let effective_threads = if threads == 0 {
            recommended_threads()
        } else {
            usize::from(threads.clamp(1, 8))
        };
        Self {
            models_root: Some(models_root),
            model_id: model_id.trim().to_owned(),
            language_override: language_override.trim().to_owned(),
            cli_override,
            model_override: None,
            threads: effective_threads,
            chunk_timeout: CHUNK_TIMEOUT,
        }
    }

    /// 테스트나 명시 경로 실행을 위해 `whisper-cli` 및 모델 경로를 직접 고정한다.
    pub fn with_paths(cli_path: Option<PathBuf>, model_path: Option<PathBuf>) -> Self {
        Self {
            models_root: None,
            model_id: MODEL_ID.to_owned(),
            language_override: String::new(),
            cli_override: Some(cli_path),
            model_override: Some(model_path),
            threads: recommended_threads(),
            chunk_timeout: CHUNK_TIMEOUT,
        }
    }

    fn effective_language(&self, raw: &str) -> String {
        if !self.language_override.is_empty() {
            normalize_whisper_language(&self.language_override)
        } else {
            normalize_whisper_language(raw)
        }
    }

    fn resolve_paths(&self) -> BackendResult<(PathBuf, PathBuf)> {
        let cli = match &self.cli_override {
            Some(Some(p)) if is_executable_file(p) => Some(p.clone()),
            Some(_) => None,
            None => whisper_cli_path(),
        };
        let Some(cli_path) = cli else {
            log::warn!("event=whisper_runtime_missing hint=\"{WHISPER_INSTALL_HINT}\"");
            return Err(BackendError::NotConfigured("whisper runtime"));
        };

        let model = match &self.model_override {
            Some(Some(p)) if p.is_file() => Some(p.clone()),
            Some(_) => None,
            None => self
                .models_root
                .as_deref()
                .and_then(|root| whisper_model_path_for(root, &self.model_id)),
        };
        let Some(model_path) = model else {
            log::warn!("event=whisper_model_missing model={}", self.model_id);
            return Err(BackendError::NotConfigured("whisper model"));
        };

        Ok((cli_path, model_path))
    }

    fn transcribe_chunk(
        &self,
        cli_path: &Path,
        model_path: &Path,
        chunk: &AudioChunk,
        language: &str,
        cancel: &Cancel,
    ) -> BackendResult<Vec<ParsedWhisperSegment>> {
        cancel.check()?;
        if chunk.pcm.is_empty() {
            return Ok(Vec::new());
        }
        let started = Instant::now();
        let temp = TempRunFiles::create_with_wav(&chunk.pcm)?;
        let lang = normalize_whisper_language(language);
        let threads = self.threads.max(1).to_string();

        let child = Command::new(cli_path)
            .arg("-m")
            .arg(model_path)
            .arg("-f")
            .arg(&temp.wav_path)
            .arg("-l")
            .arg(&lang)
            .arg("-oj")
            .arg("-of")
            .arg(&temp.output_prefix)
            .arg("-np")
            .arg("-nf")
            .arg("-sns")
            .arg("-t")
            .arg(&threads)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    log::warn!("event=whisper_runtime_missing hint=\"{WHISPER_INSTALL_HINT}\"");
                    BackendError::NotConfigured("whisper runtime")
                } else {
                    log::warn!("event=whisper_cli_spawn_failed");
                    BackendError::Retryable("whisper runtime launch failed".into())
                }
            })?;

        let mut guard = ChildGuard(Some(child));
        let status = loop {
            if cancel.is_cancelled() {
                guard.kill_and_wait();
                return Err(BackendError::Cancelled);
            }
            if started.elapsed() >= self.chunk_timeout {
                guard.kill_and_wait();
                log::warn!("event=whisper_cli_timeout");
                return Err(BackendError::Retryable("whisper runtime timed out".into()));
            }
            let Some(child_ref) = guard.0.as_mut() else {
                return Err(BackendError::Retryable(
                    "whisper runtime disappeared".into(),
                ));
            };
            match child_ref.try_wait() {
                Ok(Some(st)) => {
                    guard.0.take();
                    break st;
                }
                Ok(None) => thread::sleep(POLL_INTERVAL),
                Err(_) => {
                    guard.kill_and_wait();
                    return Err(BackendError::Retryable(
                        "whisper runtime wait failed".into(),
                    ));
                }
            }
        };

        if !status.success() {
            let code = status.code().unwrap_or(-1);
            log::warn!("event=whisper_cli_failed code={code}");
            return Err(BackendError::Retryable(format!(
                "whisper runtime exited with code {code}"
            )));
        }

        let json_bytes = fs::read(&temp.json_path)
            .map_err(|_| BackendError::Retryable("whisper runtime output missing".into()))?;
        let chunk_duration_ms = ((chunk.pcm.len() as u64 * 1_000) / u64::from(SAMPLE_RATE)) as i64;
        let parsed = parse_whisper_json(&json_bytes, chunk_duration_ms)
            .map_err(|_| BackendError::Retryable("whisper runtime output invalid".into()))?;
        log::debug!(
            "event=whisper_chunk_done duration_ms={chunk_duration_ms} segments={} elapsed_ms={}",
            parsed.len(),
            started.elapsed().as_millis()
        );
        Ok(parsed)
    }
}

enum LiveCmd {
    Audio(Vec<u8>, i64),
    Finish,
}

struct WhisperLiveHandle {
    commands: Sender<LiveCmd>,
    cancel: Cancel,
}

impl LiveTranscriber for WhisperLiveHandle {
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

impl Drop for WhisperLiveHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl SttBackend for WhisperCliStt {
    fn open_live(
        &self,
        options: &SttOptions,
        sink: SttSink,
    ) -> BackendResult<Box<dyn LiveTranscriber>> {
        let (cli_path, model_path) = self.resolve_paths()?;
        let (commands, rx) = mpsc::channel();
        let cancel = Cancel::default();
        let worker_cancel = cancel.clone();
        let runner = self.clone();
        let language = self.effective_language(&options.language);

        thread::Builder::new()
            .name("whisper-cli-live".into())
            .spawn(move || {
                live_loop(
                    runner,
                    cli_path,
                    model_path,
                    language,
                    worker_cancel,
                    sink,
                    &rx,
                );
            })
            .map_err(|_| BackendError::Retryable("whisper: cannot start live thread".into()))?;

        Ok(Box::new(WhisperLiveHandle { commands, cancel }))
    }

    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        cancel.check()?;
        let (cli_path, model_path) = self.resolve_paths()?;
        let language = self.effective_language(&options.language);
        let mut pcm_iter = recording
            .pcm()
            .map_err(|e| BackendError::Permanent(format!("recording: {}", e.kind())))?;

        let mut vad = LiveVadBuffer::new(file_vad_config());
        let mut segments = Vec::new();
        let mut last_emitted = None;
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
                let parsed =
                    self.transcribe_chunk(&cli_path, &model_path, &chunk, &language, cancel)?;
                segments.extend(map_chunk_segments(
                    parsed,
                    chunk.start_ms,
                    recording.started_at,
                    &mut last_emitted,
                ));
            }
        }

        for chunk in vad.flush() {
            cancel.check()?;
            let parsed =
                self.transcribe_chunk(&cli_path, &model_path, &chunk, &language, cancel)?;
            segments.extend(map_chunk_segments(
                parsed,
                chunk.start_ms,
                recording.started_at,
                &mut last_emitted,
            ));
        }

        Ok(segments)
    }
}

fn live_loop(
    runner: WhisperCliStt,
    cli_path: PathBuf,
    model_path: PathBuf,
    language: String,
    cancel: Cancel,
    sink: SttSink,
    rx: &Receiver<LiveCmd>,
) {
    sink(SttEvent::Ready);
    let mut vad = LiveVadBuffer::new(live_vad_config());
    let mut session_start_at: Option<i64> = None;
    let mut last_emitted: Option<Segment> = None;

    let emit_chunks = |chunks: Vec<AudioChunk>,
                       base_at: i64,
                       last: &mut Option<Segment>|
     -> Result<(), BackendError> {
        for chunk in chunks {
            let parsed =
                runner.transcribe_chunk(&cli_path, &model_path, &chunk, &language, &cancel)?;
            for seg in map_chunk_segments(parsed, chunk.start_ms, base_at, last) {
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
                if session_start_at.is_none() {
                    session_start_at = Some(at);
                }
                let pcm = bytes_to_pcm(&bytes);
                let chunks = vad.push(&pcm, at);
                if !chunks.is_empty() {
                    let base = session_start_at.unwrap_or(at);
                    if let Err(err) = emit_chunks(chunks, base, &mut last_emitted) {
                        if !cancel.is_cancelled() {
                            sink(SttEvent::Failed(err));
                        }
                        return;
                    }
                }
            }
            Ok(LiveCmd::Finish) => {
                let chunks = vad.flush();
                if !chunks.is_empty() {
                    let base = session_start_at.unwrap_or(0);
                    if let Err(err) = emit_chunks(chunks, base, &mut last_emitted) {
                        if !cancel.is_cancelled() {
                            sink(SttEvent::Failed(err));
                        }
                        return;
                    }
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
    use std::sync::{Arc, Mutex};

    use weft_core::recording::RecordingWriter;

    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!(
            "weft-whisper-test-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_executable_script(path: &Path, body: &str) {
        fs::write(path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).unwrap();
        }
    }

    fn fake_whisper_script(log_path: &Path) -> String {
        format!(
            r#"#!/bin/sh
out=""
lang=""
wav=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    -of) out="$2"; shift 2 ;;
    -l) lang="$2"; shift 2 ;;
    -f) wav="$2"; shift 2 ;;
    *) shift ;;
  esac
done
printf '%s|%s\n' "$lang" "$wav" >> "{}"
cat > "${{out}}.json" <<'EOF'
{{
  "transcription": [
    {{
      "timestamps": {{ "from": "00:00:00,000", "to": "00:00:00,400" }},
      "offsets": {{ "from": 0, "to": 400 }},
      "text": " [BLANK_AUDIO]"
    }},
    {{
      "timestamps": {{ "from": "00:00:00,400", "to": "00:00:01,200" }},
      "offsets": {{ "from": 400, "to": 1200 }},
      "text": " 안녕하세요 테스트입니다."
    }},
    {{
      "timestamps": {{ "from": "00:00:01,200", "to": "00:00:01,500" }},
      "offsets": {{ "from": 1200, "to": 1500 }},
      "text": "(silence)"
    }}
  ]
}}
EOF
"#,
            log_path.display()
        )
    }

    fn write_recording(path: &Path, started_at: i64, samples: &[i16]) -> RecordingFile {
        let mut writer = RecordingWriter::create(path).unwrap();
        for chunk in samples.chunks(FRAME_SAMPLES) {
            writer.write(&pcm_to_bytes(chunk)).unwrap();
        }
        writer.finish().unwrap();
        RecordingFile {
            path: path.to_path_buf(),
            format: AudioFormat::Pcm16,
            started_at,
        }
    }

    fn wait_for(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if cond() {
                return true;
            }
            thread::sleep(Duration::from_millis(15));
        }
        cond()
    }

    #[test]
    fn model_constants_match_offline_catalog_and_detects_layouts() {
        let spec = HIGH_ACCURACY_OFFLINE_MODELS
            .iter()
            .find(|m| m.id == MODEL_ID)
            .expect("whisper spec present in offline_models");
        assert_eq!(spec.files[0].name, MODEL_FILE);

        let dir = test_dir("layouts");
        assert!(whisper_model_path(&dir).is_none());

        let flat = dir.join(MODEL_FILE);
        fs::write(&flat, b"weights").unwrap();
        assert_eq!(whisper_model_path(&dir), Some(flat.clone()));
        fs::remove_file(&flat).unwrap();

        let nested = dir.join(MODEL_ID).join(MODEL_FILE);
        fs::create_dir_all(nested.parent().unwrap()).unwrap();
        fs::write(&nested, b"weights").unwrap();
        assert_eq!(whisper_model_path(&dir), Some(nested));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_lookup_respects_precedence_and_executable_bit() {
        let dir = test_dir("lookup");
        let env_bin = dir.join("env-whisper-cli");
        let app_bin = dir.join("app-whisper-cli");
        let path_dir = dir.join("bin");
        fs::create_dir_all(&path_dir).unwrap();
        let path_bin = path_dir.join("whisper-cli");

        fs::write(&env_bin, b"non-exec").unwrap();
        write_executable_script(&app_bin, "#!/bin/sh\nexit 0\n");
        write_executable_script(&path_bin, "#!/bin/sh\nexit 0\n");

        // 실행 권한 없는 env 파일은 건너뛰고 앱 런타임 경로를 선택한다.
        assert_eq!(
            find_whisper_cli_in(
                Some(&env_bin),
                Some(&app_bin),
                std::slice::from_ref(&path_dir)
            ),
            Some(app_bin.clone())
        );
        // 실행 권한 있는 env 파일이 최우선.
        write_executable_script(&env_bin, "#!/bin/sh\nexit 0\n");
        assert_eq!(
            find_whisper_cli_in(
                Some(&env_bin),
                Some(&app_bin),
                std::slice::from_ref(&path_dir)
            ),
            Some(env_bin)
        );
        // 앞선 경로가 없으면 PATH 디렉터리로 폴백.
        assert_eq!(
            find_whisper_cli_in(None, None, std::slice::from_ref(&path_dir)),
            Some(path_bin)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalizes_language_and_filters_whisper_hallucinations() {
        assert_eq!(normalize_whisper_language(""), "auto");
        assert_eq!(normalize_whisper_language("  auto "), "auto");
        assert_eq!(normalize_whisper_language("ko"), "ko");
        assert_eq!(normalize_whisper_language("ko-KR"), "ko");
        assert_eq!(normalize_whisper_language("en_US"), "en");
        assert_eq!(normalize_whisper_language("ja-JP"), "ja");
        assert_eq!(normalize_whisper_language("zh-Hans"), "zh");
        assert_eq!(normalize_whisper_language("ko;rm -rf /"), "auto");

        assert_eq!(filter_whisper_text(""), None);
        assert_eq!(filter_whisper_text("   [BLANK_AUDIO]  "), None);
        assert_eq!(filter_whisper_text("(silence)"), None);
        assert_eq!(filter_whisper_text("[음악]"), None);
        assert_eq!(filter_whisper_text("(music)"), None);
        assert_eq!(filter_whisper_text("Thank you for watching."), None);
        assert_eq!(filter_whisper_text("시청해 주셔서 감사합니다!"), None);
        assert_eq!(filter_whisper_text("♪ ..."), None);
        assert_eq!(
            filter_whisper_text("  [BLANK_AUDIO] 오늘 회의 시작합니다  "),
            Some("오늘 회의 시작합니다".into())
        );
        assert_eq!(
            filter_whisper_text("응답 (네) 확인"),
            Some("응답 (네) 확인".into())
        );
    }

    #[test]
    fn parses_json_with_offsets_and_timestamp_fallback() {
        let json = r#"{
          "transcription": [
            { "timestamps": { "from": "00:00:01,250", "to": "00:00:02,500" }, "text": "첫 번째" },
            { "offsets": { "from": 2600, "to": 99999 }, "text": "두 번째" },
            { "offsets": { "from": 3000, "to": 3500 }, "text": "[NO_SPEECH]" }
          ]
        }"#
        .as_bytes();
        let parsed = parse_whisper_json(json, 5_000).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].from_ms, 1_250);
        assert_eq!(parsed[0].to_ms, 2_500);
        assert_eq!(parsed[0].text, "첫 번째");
        assert_eq!(parsed[1].from_ms, 2_600);
        assert_eq!(parsed[1].to_ms, 5_000);
        assert_eq!(parsed[1].text, "두 번째");
    }

    #[test]
    fn returns_not_configured_when_runtime_or_model_missing() {
        let dir = test_dir("missing");
        let model = dir.join(MODEL_FILE);
        fs::write(&model, b"m").unwrap();
        let cli = dir.join("whisper-cli");
        write_executable_script(&cli, "#!/bin/sh\nexit 0\n");
        let rec = write_recording(&dir.join("a.rec"), 1_000, &[0i16; FRAME_SAMPLES]);
        let opts = SttOptions {
            input: AudioFormat::Pcm16,
            language: "ko".into(),
            terms: vec![],
        };

        let no_runtime = WhisperCliStt::with_paths(None, Some(model));
        assert_eq!(
            no_runtime.open_live(&opts, Box::new(|_| {})).err().unwrap(),
            BackendError::NotConfigured("whisper runtime")
        );
        assert_eq!(
            no_runtime.transcribe(&rec, &opts, &Cancel::default()),
            Err(BackendError::NotConfigured("whisper runtime"))
        );

        let no_model = WhisperCliStt::with_paths(Some(cli), None);
        assert_eq!(
            no_model.open_live(&opts, Box::new(|_| {})).err().unwrap(),
            BackendError::NotConfigured("whisper model")
        );
        assert_eq!(
            no_model.transcribe(&rec, &opts, &Cancel::default()),
            Err(BackendError::NotConfigured("whisper model"))
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_vad_splits_utterances_parses_json_passes_language_and_cleans_wav() {
        let dir = test_dir("live");
        let log_path = dir.join("calls.log");
        let cli = dir.join("whisper-cli");
        let model = dir.join(MODEL_FILE);
        write_executable_script(&cli, &fake_whisper_script(&log_path));
        fs::write(&model, b"m").unwrap();

        let stt = WhisperCliStt::with_paths(Some(cli), Some(model));
        let events = Arc::new(Mutex::new(Vec::<SttEvent>::new()));
        let sink_events = events.clone();
        let opts = SttOptions {
            input: AudioFormat::Pcm16,
            language: "ko-KR".into(),
            terms: vec![],
        };
        let mut live = stt
            .open_live(
                &opts,
                Box::new(move |ev| {
                    sink_events.lock().unwrap().push(ev);
                }),
            )
            .unwrap();

        let sr = SAMPLE_RATE as usize;
        let base = 1_700_000_000_000i64;
        // 발화 #1 (1.0s) + 침묵 (0.6s > 0.5s) → 즉시 분할 방출
        let mut pcm = vec![4_000i16; sr];
        pcm.extend(vec![0i16; sr * 6 / 10]);
        // 발화 #2 (1.0s) + finish() 시 플러시 방출
        pcm.extend(vec![4_000i16; sr]);

        let mut offset = 0usize;
        for chunk in pcm.chunks(sr / 10) {
            let at = base + ((offset as u64 * 1_000) / u64::from(SAMPLE_RATE)) as i64;
            live.feed(&pcm_to_bytes(chunk), at);
            offset += chunk.len();
        }
        live.finish();

        assert!(wait_for(Duration::from_secs(5), || {
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, SttEvent::Finished))
        }));

        let captured = events.lock().unwrap().clone();
        assert!(matches!(captured.first(), Some(SttEvent::Ready)));
        let segs: Vec<Segment> = captured
            .iter()
            .filter_map(|e| match e {
                SttEvent::Segment(s) => Some(s.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].text, "안녕하세요 테스트입니다.");
        assert_eq!(segs[0].start_at, Some(base + 400));
        assert_eq!(segs[0].end_at, Some(base + 1_200));
        // 발화 #2는 발화 #1의 침묵 경계(1.5s) 직후 0.1s pre-roll을 포함해 base + 1.5s부터 시작하며
        // 청크 길이(1.1s)를 넘는 JSON offset.to(1200ms)는 1100ms로 안전하게 클램프된다.
        assert_eq!(segs[1].start_at, Some(base + 1_500 + 400));
        assert_eq!(segs[1].end_at, Some(base + 1_500 + 1_100));

        let log_content = fs::read_to_string(&log_path).unwrap();
        let lines: Vec<&str> = log_content.lines().collect();
        assert_eq!(lines.len(), 2);
        for line in lines {
            let (lang, wav) = line.split_once('|').unwrap();
            assert_eq!(lang, "ko");
            assert!(!Path::new(wav).exists(), "temp wav must be removed");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_transcribe_maps_chunk_timestamps_and_defaults_empty_language_to_auto() {
        let dir = test_dir("file");
        let log_path = dir.join("calls.log");
        let cli = dir.join("whisper-cli");
        let model = dir.join(MODEL_FILE);
        write_executable_script(&cli, &fake_whisper_script(&log_path));
        fs::write(&model, b"m").unwrap();

        let sr = SAMPLE_RATE as usize;
        let base = 50_000i64;
        // 0.5s 무음 + 1.0s 발화 + 1.0s 침묵 + 1.0s 발화
        let mut pcm = vec![0i16; sr / 2];
        pcm.extend(vec![4_000i16; sr]);
        pcm.extend(vec![0i16; sr]);
        pcm.extend(vec![4_000i16; sr]);
        let rec = write_recording(&dir.join("meeting.rec"), base, &pcm);

        let stt = WhisperCliStt::with_paths(Some(cli), Some(model));
        let opts = SttOptions {
            input: AudioFormat::Pcm16,
            language: "".into(),
            terms: vec![],
        };
        let segs = stt.transcribe(&rec, &opts, &Cancel::default()).unwrap();
        assert_eq!(segs.len(), 2);
        // 발화 #1은 pre-roll(0.5s)을 포함해 0ms부터 시작하며 오프셋 400..1200ms를 반영.
        assert_eq!(segs[0].start_at, Some(base + 400));
        assert_eq!(segs[0].end_at, Some(base + 1_200));
        assert!((segs[0].start - 0.4).abs() < 0.05);
        assert!((segs[0].end - 1.2).abs() < 0.05);
        // 발화 #2는 침묵 뒤 2.0s(pre-roll 0.5s 포함)부터 시작.
        assert!(segs[1].start_at.unwrap() > segs[0].end_at.unwrap());
        assert!(segs[1].start > segs[0].end);

        let log_content = fs::read_to_string(&log_path).unwrap();
        for line in log_content.lines() {
            let (lang, wav) = line.split_once('|').unwrap();
            assert_eq!(lang, "auto");
            assert!(!Path::new(wav).exists(), "temp wav must be removed");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_kills_child_process_and_removes_temp_wav() {
        let dir = test_dir("cancel");
        let marker = dir.join("spawned.txt");
        let cli = dir.join("whisper-cli");
        let model = dir.join(MODEL_FILE);
        let script = format!(
            r#"#!/bin/sh
wav=""
out=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    -f) wav="$2"; shift 2 ;;
    -of) out="$2"; shift 2 ;;
    *) shift ;;
  esac
done
printf '{{}}' > "${{out}}.json"
printf '%s|%s|%s.json\n' "$$" "$wav" "$out" > "{}"
exec sleep 30
"#,
            marker.display()
        );
        write_executable_script(&cli, &script);
        fs::write(&model, b"m").unwrap();

        let sr = SAMPLE_RATE as usize;
        let rec = write_recording(&dir.join("long.rec"), 0, &vec![4_000i16; sr]);
        let stt = WhisperCliStt::with_paths(Some(cli), Some(model));
        let cancel = Cancel::default();
        let worker_cancel = cancel.clone();
        let opts = SttOptions {
            input: AudioFormat::Pcm16,
            language: "ko".into(),
            terms: vec![],
        };

        let handle = thread::spawn(move || stt.transcribe(&rec, &opts, &worker_cancel));
        assert!(wait_for(Duration::from_secs(3), || {
            fs::read_to_string(&marker).is_ok_and(|s| s.matches('|').count() == 2)
        }));
        let line = fs::read_to_string(&marker).unwrap();
        let mut parts = line.trim().split('|');
        let pid_str = parts.next().unwrap();
        let wav_path = parts.next().unwrap();
        let json_path = parts.next().unwrap();
        assert!(Path::new(wav_path).exists());
        assert!(Path::new(json_path).exists());

        cancel.cancel();
        let res = handle.join().unwrap();
        assert_eq!(res, Err(BackendError::Cancelled));
        assert!(
            !Path::new(wav_path).exists(),
            "temp wav must be removed on cancel"
        );
        assert!(
            !Path::new(json_path).exists(),
            "temp json must be removed on cancel"
        );

        #[cfg(unix)]
        {
            let dead = wait_for(Duration::from_secs(2), || {
                Command::new("/bin/kill")
                    .args(["-0", pid_str])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|st| !st.success())
            });
            assert!(dead, "whisper-cli child process must terminate on cancel");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_drop_kills_child_process_and_removes_temp_wav() {
        let dir = test_dir("live-drop");
        let marker = dir.join("spawned.txt");
        let cli = dir.join("whisper-cli");
        let model = dir.join(MODEL_FILE);
        let script = format!(
            r#"#!/bin/sh
wav=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    -f) wav="$2"; shift 2 ;;
    *) shift ;;
  esac
done
printf '%s|%s\n' "$$" "$wav" > "{}"
exec sleep 30
"#,
            marker.display()
        );
        write_executable_script(&cli, &script);
        fs::write(&model, b"m").unwrap();

        let stt = WhisperCliStt::with_paths(Some(cli), Some(model));
        let opts = SttOptions {
            input: AudioFormat::Pcm16,
            language: "ko".into(),
            terms: vec![],
        };
        let mut live = stt.open_live(&opts, Box::new(|_| {})).unwrap();
        let sr = SAMPLE_RATE as usize;
        let mut pcm = vec![4_000i16; sr];
        pcm.extend(vec![0i16; sr * 6 / 10]);
        live.feed(&pcm_to_bytes(&pcm), 1_000);

        assert!(wait_for(Duration::from_secs(3), || {
            fs::read_to_string(&marker).is_ok_and(|s| s.contains('|'))
        }));
        let line = fs::read_to_string(&marker).unwrap();
        let (pid_str, wav_path) = line.trim().split_once('|').unwrap();
        assert!(Path::new(wav_path).exists());

        drop(live);

        assert!(
            wait_for(Duration::from_secs(2), || !Path::new(wav_path).exists()),
            "temp wav must be removed on live drop"
        );
        #[cfg(unix)]
        assert!(
            wait_for(Duration::from_secs(2), || {
                Command::new("/bin/kill")
                    .args(["-0", pid_str])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|st| !st.success())
            }),
            "whisper-cli child process must terminate on live drop"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_vad_buffer_preserves_remaining_samples_in_single_push() {
        let sr = SAMPLE_RATE as usize;
        let mut pcm = vec![4_000i16; sr]; // 1.0s speech #1
        pcm.extend(vec![0i16; sr * 6 / 10]); // 0.6s silence
        pcm.extend(vec![4_000i16; sr]); // 1.0s speech #2
        let mut vad = LiveVadBuffer::new(live_vad_config());
        let mut chunks = vad.push(&pcm, 10_000);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].start_ms, 10_000);
        assert_eq!(chunks[0].end_ms, 11_500);
        chunks.extend(vad.flush());
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[1].start_ms, 11_500);
        assert_eq!(chunks[1].end_ms, 12_600);
    }

    #[test]
    fn detects_homebrew_whisper_cli_when_installed() {
        if Path::new("/opt/homebrew/bin/whisper-cli").is_file() {
            assert!(whisper_cli_path().is_some());
        }
    }
}
