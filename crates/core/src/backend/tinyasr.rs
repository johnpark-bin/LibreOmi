//! 코어 내장 Telegram TinyASR 온디바이스 전사 백엔드(순수 Rust).
//! 계약: docs/specs/processing-backends.md 온디바이스 4·6, docs/13-model-selection.md §7.1·§9.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use super::{
    AudioFormat, BackendError, BackendResult, Cancel, LiveTranscriber, SttBackend, SttEvent,
    SttOptions, SttSink,
};
use crate::{
    audio::SAMPLE_RATE, model::Segment, recording::RecordingFile,
    replacements::merge_tinyasr_bias_terms,
};

/// 설정 `on_device_stt_model`에서 코어 내장 Telegram TinyASR을 고를 때 쓰는 모델 ID.
pub const MODEL_ID: &str = "tinyasr";

/// 유휴 상태가 이만큼 이어지면 모델 메모리를 내린다.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

const VAD_FILE: &str = "silero_vad.onnx";
const VAD_DIR: &str = "tinyasr-vad";
const LID_FILE: &str = "tinylid.bin";
const LID_DIR: &str = "tinyasr-lid";

/// 실시간·파일 자동 언어 감지 시 `tinylid`에 넘길 최대 창(초)과 샘플 수.
const LID_WINDOW_SAMPLES: usize = SAMPLE_RATE as usize * 30;
/// 실시간 자동 감지 시 처음 판단을 시도하기 전에 모을 최소 오디오(1.5초).
const LIVE_LID_MIN_SAMPLES: usize = SAMPLE_RATE as usize * 3 / 2;
/// 실시간 자동 감지에서 말소리가 없을 때 유지할 최대 버퍼(6초).
const LIVE_LID_MAX_SAMPLES: usize = SAMPLE_RATE as usize * 6;
/// 파일 전사 시 `Transcription::push`에 넘기는 단위(1초).
const FILE_CHUNK_SAMPLES: usize = SAMPLE_RATE as usize;
/// 오디오 스트림과 유닉스 시각 사이가 이만큼 어긋나면 기준점을 다시 잡는다.
const DRIFT_MS: i64 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PackSpec {
    id: &'static str,
    file: &'static str,
    /// `langs[0]`은 자동 감지(`tinylid`) 후보와 단일 팩 기본 언어로 쓴다.
    langs: &'static [&'static str],
}

const PACKS: &[PackSpec] = &[
    // 기존 4개 ID 하위 호환 유지
    PackSpec {
        id: "tinyasr-ko",
        file: "ko.tzf",
        langs: &["ko"],
    },
    PackSpec {
        id: "tinyasr-en",
        file: "en-ru-uk.tzf",
        langs: &["en", "ru", "uk"],
    },
    PackSpec {
        id: "tinyasr-ja",
        file: "ja.tzf",
        langs: &["ja"],
    },
    PackSpec {
        id: "tinyasr-zh",
        file: "zh.tzf",
        langs: &["zh"],
    },
    // 나머지 34개 팩 (TelegramMessenger/TinyASR 0b8ad96c)
    PackSpec {
        id: "tinyasr-am",
        file: "am.tzf",
        langs: &["am"],
    },
    PackSpec {
        id: "tinyasr-ar",
        file: "ar.tzf",
        langs: &["ar"],
    },
    PackSpec {
        id: "tinyasr-be",
        file: "be.tzf",
        langs: &["be"],
    },
    PackSpec {
        id: "tinyasr-bg-sr-hr-bs-sl-mk",
        file: "bg-sr-hr-bs-sl-mk.tzf",
        langs: &["bg", "sr", "hr", "bs", "sl", "mk"],
    },
    PackSpec {
        id: "tinyasr-bn",
        file: "bn.tzf",
        langs: &["bn"],
    },
    PackSpec {
        id: "tinyasr-el",
        file: "el.tzf",
        langs: &["el"],
    },
    PackSpec {
        id: "tinyasr-en-es-it-pt",
        file: "en-es-it-pt.tzf",
        langs: &["en", "es", "it", "pt"],
    },
    PackSpec {
        id: "tinyasr-en-fa",
        file: "en-fa.tzf",
        langs: &["en", "fa"],
    },
    PackSpec {
        id: "tinyasr-en-km",
        file: "en-km.tzf",
        langs: &["en", "km"],
    },
    PackSpec {
        id: "tinyasr-fa",
        file: "fa.tzf",
        langs: &["fa"],
    },
    PackSpec {
        id: "tinyasr-fr-de",
        file: "fr-de.tzf",
        langs: &["fr", "de"],
    },
    PackSpec {
        id: "tinyasr-gu-bn-pa-si-or-as",
        file: "gu-bn-pa-si-or-as.tzf",
        langs: &["gu", "bn", "pa", "si", "or", "as"],
    },
    PackSpec {
        id: "tinyasr-he",
        file: "he.tzf",
        langs: &["he"],
    },
    PackSpec {
        id: "tinyasr-hi-mr-ur",
        file: "hi-mr-ur.tzf",
        langs: &["hi", "mr", "ur"],
    },
    PackSpec {
        id: "tinyasr-hu-fi-et",
        file: "hu-fi-et.tzf",
        langs: &["hu", "fi", "et"],
    },
    PackSpec {
        id: "tinyasr-id-ms",
        file: "id-ms.tzf",
        langs: &["id", "ms"],
    },
    PackSpec {
        id: "tinyasr-ka-hy",
        file: "ka-hy.tzf",
        langs: &["ka", "hy"],
    },
    PackSpec {
        id: "tinyasr-kk-ky",
        file: "kk-ky.tzf",
        langs: &["kk", "ky"],
    },
    PackSpec {
        id: "tinyasr-ku",
        file: "ku.tzf",
        langs: &["ku"],
    },
    PackSpec {
        id: "tinyasr-lt-lv",
        file: "lt-lv.tzf",
        langs: &["lt", "lv"],
    },
    PackSpec {
        id: "tinyasr-mn",
        file: "mn.tzf",
        langs: &["mn"],
    },
    PackSpec {
        id: "tinyasr-my",
        file: "my.tzf",
        langs: &["my"],
    },
    PackSpec {
        id: "tinyasr-nl-sv-no-da-is-af",
        file: "nl-sv-no-da-is-af.tzf",
        langs: &["nl", "sv", "no", "da", "is", "af"],
    },
    PackSpec {
        id: "tinyasr-pl-cs-sk",
        file: "pl-cs-sk.tzf",
        langs: &["pl", "cs", "sk"],
    },
    PackSpec {
        id: "tinyasr-ro-sq",
        file: "ro-sq.tzf",
        langs: &["ro", "sq"],
    },
    PackSpec {
        id: "tinyasr-ta-te-kn-ml",
        file: "ta-te-kn-ml.tzf",
        langs: &["ta", "te", "kn", "ml"],
    },
    PackSpec {
        id: "tinyasr-tg",
        file: "tg.tzf",
        langs: &["tg"],
    },
    PackSpec {
        id: "tinyasr-th-lo",
        file: "th-lo.tzf",
        langs: &["th", "lo"],
    },
    PackSpec {
        id: "tinyasr-tk",
        file: "tk.tzf",
        langs: &["tk"],
    },
    PackSpec {
        id: "tinyasr-tr-az",
        file: "tr-az.tzf",
        langs: &["tr", "az"],
    },
    PackSpec {
        id: "tinyasr-tt-ba",
        file: "tt-ba.tzf",
        langs: &["tt", "ba"],
    },
    PackSpec {
        id: "tinyasr-uz",
        file: "uz.tzf",
        langs: &["uz"],
    },
    PackSpec {
        id: "tinyasr-vi",
        file: "vi.tzf",
        langs: &["vi"],
    },
    PackSpec {
        id: "tinyasr-yue",
        file: "yue.tzf",
        langs: &["yue"],
    },
];

/// 여러 팩에 걸친 중복 언어(`en`, `bn`, `fa`)는 전용/앞선 팩을 우선 고른다.
fn pack_priority(lang: &str) -> Option<&'static [&'static str]> {
    match lang {
        "en" => Some(&[
            "tinyasr-en",
            "tinyasr-en-es-it-pt",
            "tinyasr-en-fa",
            "tinyasr-en-km",
        ]),
        "bn" => Some(&["tinyasr-bn", "tinyasr-gu-bn-pa-si-or-as"]),
        "fa" => Some(&["tinyasr-fa", "tinyasr-en-fa"]),
        _ => None,
    }
}

/// 설정 `tinyasr_threads`를 실제 실행 스레드 수로 바꾼다.
/// `0`은 자동(코어 수 기준 1–4스레드), 그 외는 1–8로 제한한다.
pub fn resolve_threads(configured: u8) -> usize {
    if configured == 0 {
        thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(1, 4)
    } else {
        usize::from(configured.clamp(1, 8))
    }
}

/// `model`이 코어 내장 TinyASR 계열인지. `"tinyasr"` 또는 `"tinyasr-*"`만 해당한다.
pub fn is_tinyasr_model(model: &str) -> bool {
    let model = model.trim();
    model == MODEL_ID || model.starts_with("tinyasr-")
}

/// `tinyasr::Word` 목록을 `join` 플래그에 맞춰 한 문자열로 합친다.
/// `join == true`이면 앞 단어와 공백 없이 이어 붙여 한국어·중국어 음절 사이 불필요한 공백을 막는다.
pub fn join_words(words: &[tinyasr::Word]) -> String {
    let mut out = String::new();
    append_words(&mut out, words);
    out
}

fn append_words(out: &mut String, words: &[tinyasr::Word]) {
    for word in words {
        let text = word.text.trim();
        if text.is_empty() {
            continue;
        }
        if !out.is_empty() && !word.join {
            out.push(' ');
        }
        out.push_str(text);
    }
}

fn join_partial(open: &[tinyasr::Word], tail: &[tinyasr::Word]) -> String {
    let mut out = String::new();
    append_words(&mut out, open);
    append_words(&mut out, tail);
    out
}

fn normalize_lang(raw: &str) -> String {
    let base = raw
        .trim()
        .to_ascii_lowercase()
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_owned();
    match base.as_str() {
        "nb" | "nn" => "no".to_owned(),
        _ => base,
    }
}

/// `tinylid`가 돌려준 방언/문자 코드(`ku-Sorani`, `uz-Cyrl` 등)는 살리고 `nb`/`nn`만 `no`로 맞춘다.
fn lang_for_tinyasr(detected: &str) -> String {
    let base = normalize_lang(detected);
    if base == "no" {
        "no".to_owned()
    } else {
        detected.trim().to_owned()
    }
}

/// 평면 폴더(`<dir>/<file>`)와 Android `ModelStore` 구조(`<dir>/<pack_id>/<file>`)를 모두 찾는다.
fn locate(root: &Path, pack_dir: &str, file_name: &str) -> Option<PathBuf> {
    let flat = root.join(file_name);
    if flat.is_file() {
        return Some(flat);
    }
    let nested = root.join(pack_dir).join(file_name);
    if nested.is_file() {
        return Some(nested);
    }
    None
}

#[derive(Debug, Clone)]
struct ResolvedPack {
    spec: PackSpec,
    lang: String,
    asr_path: PathBuf,
}

#[derive(Debug, Clone)]
enum Selection {
    Single {
        pack: ResolvedPack,
        vad_path: PathBuf,
    },
    Auto {
        packs: Vec<ResolvedPack>,
        lid_path: PathBuf,
        vad_path: PathBuf,
    },
}

fn installed_packs(root: &Path) -> Vec<ResolvedPack> {
    PACKS
        .iter()
        .filter_map(|&spec| {
            let asr_path = locate(root, spec.id, spec.file)?;
            Some(ResolvedPack {
                spec,
                lang: spec.langs[0].to_owned(),
                asr_path,
            })
        })
        .collect()
}

fn find_installed_pack_for_lang(root: &Path, lang: &str) -> Option<ResolvedPack> {
    if let Some(priority) = pack_priority(lang) {
        for &id in priority {
            if let Some(&spec) = PACKS.iter().find(|p| p.id == id)
                && let Some(asr_path) = locate(root, spec.id, spec.file)
            {
                return Some(ResolvedPack {
                    spec,
                    lang: lang.to_owned(),
                    asr_path,
                });
            }
        }
        return None;
    }
    for &spec in PACKS {
        if spec.langs.contains(&lang)
            && let Some(asr_path) = locate(root, spec.id, spec.file)
        {
            return Some(ResolvedPack {
                spec,
                lang: lang.to_owned(),
                asr_path,
            });
        }
    }
    None
}

fn find_preferred_pack(packs: &[ResolvedPack], raw_lang: &str) -> Option<ResolvedPack> {
    let base = normalize_lang(raw_lang);
    if base.is_empty() {
        return None;
    }
    let chosen_lang = lang_for_tinyasr(raw_lang);
    if let Some(priority) = pack_priority(&base) {
        for &id in priority {
            if let Some(pack) = packs.iter().find(|p| p.spec.id == id) {
                return Some(ResolvedPack {
                    spec: pack.spec,
                    lang: chosen_lang,
                    asr_path: pack.asr_path.clone(),
                });
            }
        }
    }
    packs
        .iter()
        .find(|p| p.spec.langs.contains(&base.as_str()))
        .map(|pack| ResolvedPack {
            spec: pack.spec,
            lang: chosen_lang,
            asr_path: pack.asr_path.clone(),
        })
}

fn auto_candidates(packs: &[ResolvedPack]) -> Vec<&'static str> {
    let mut out = Vec::new();
    for pack in packs {
        for &lang in pack.spec.langs {
            if !out.contains(&lang) {
                out.push(lang);
            }
        }
    }
    out
}

fn resolve_selection(root: &Path, language: &str) -> BackendResult<Selection> {
    if !root.is_dir() {
        return Err(BackendError::NotConfigured("stt model"));
    }
    let vad_path =
        locate(root, VAD_DIR, VAD_FILE).ok_or(BackendError::NotConfigured("stt vad model"))?;
    let lang = normalize_lang(language);
    if !lang.is_empty() {
        let pack = find_installed_pack_for_lang(root, &lang)
            .ok_or(BackendError::NotConfigured("stt model"))?;
        return Ok(Selection::Single { pack, vad_path });
    }
    let mut packs = installed_packs(root);
    match packs.len() {
        0 => Err(BackendError::NotConfigured("stt model")),
        1 => {
            let only = packs.remove(0);
            if only.spec.langs.len() > 1
                && let Some(lid_path) = locate(root, LID_DIR, LID_FILE)
            {
                Ok(Selection::Auto {
                    packs: vec![only],
                    lid_path,
                    vad_path,
                })
            } else {
                Ok(Selection::Single {
                    pack: only,
                    vad_path,
                })
            }
        }
        _ => {
            let lid_path = locate(root, LID_DIR, LID_FILE)
                .ok_or(BackendError::NotConfigured("tinylid model"))?;
            Ok(Selection::Auto {
                packs,
                lid_path,
                vad_path,
            })
        }
    }
}

fn map_load_err(what: &str, err: &str) -> BackendError {
    if err.contains("cannot read") {
        BackendError::Retryable(format!("tinyasr: cannot read {what}"))
    } else {
        BackendError::Permanent(format!("tinyasr: corrupt {what}"))
    }
}

fn pcm16_to_f32(bytes: &[u8], out: &mut Vec<f32>) {
    out.extend(
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f32::from(i16::from_le_bytes(*b)) / 32_768.0),
    );
}

fn i16_to_f32(samples: &[i16], out: &mut Vec<f32>) {
    out.extend(samples.iter().map(|&s| f32::from(s) / 32_768.0));
}

fn apply_terms_session(session: &mut tinyasr::Session<'_>, terms: &[String], hints: &[String]) {
    let merged = merge_tinyasr_bias_terms(terms, hints);
    let refs: Vec<&str> = merged.iter().map(String::as_str).collect();
    if !refs.is_empty() {
        session.set_context_phrases(&refs, tinyasr::DEFAULT_CONTEXT_SCORE);
    }
}

fn apply_terms_file(tx: &mut tinyasr::Transcription<'_>, terms: &[String], hints: &[String]) {
    let merged = merge_tinyasr_bias_terms(terms, hints);
    let refs: Vec<&str> = merged.iter().map(String::as_str).collect();
    if !refs.is_empty() {
        tx.set_context_phrases(&refs, tinyasr::DEFAULT_CONTEXT_SCORE);
    }
}

fn words_to_segment(words: &[tinyasr::Word], map_ms: impl Fn(i64, bool) -> i64) -> Option<Segment> {
    let text = join_words(words);
    if text.is_empty() {
        return None;
    }
    let start_s = words.first().map(|w| w.start).unwrap_or(0.0).max(0.0);
    let end_s = words.last().map(|w| w.end).unwrap_or(start_s).max(start_s);
    let start_ms = (f64::from(start_s) * 1_000.0).round() as i64;
    let end_ms = (f64::from(end_s) * 1_000.0).round() as i64;
    let start_at = map_ms(start_ms, false);
    let end_at = map_ms(end_ms, true).max(start_at);
    Some(Segment {
        text,
        speaker_id: 0,
        is_user: false,
        start: f64::from(start_s),
        end: f64::from(end_s),
        start_at: Some(start_at),
        end_at: Some(end_at),
        raw_text: None,
        user_edited: false,
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// --- 모델 캐시와 유휴 해제 -----------------------------------------------------

struct CacheState {
    dir: Option<PathBuf>,
    threads: u8,
    replacement_hints: Vec<String>,
    generation: u64,
    models: HashMap<String, Arc<tinyasr::Models>>,
    lid: Option<Arc<tinyasr::lid::Model>>,
    active: usize,
    last_used: Instant,
    sweeper_running: bool,
    stopping: bool,
}

impl CacheState {
    fn is_loaded(&self) -> bool {
        !self.models.is_empty() || self.lid.is_some()
    }

    fn clear_cache(&mut self) {
        self.models.clear();
        self.lid = None;
    }
}

struct Inner {
    state: Mutex<CacheState>,
    wake: Condvar,
    sweeper: Mutex<Option<JoinHandle<()>>>,
    idle_timeout: Duration,
}

/// 캐시된 모델이 쓰이는 동안 유휴 해제를 막는다.
struct ModelLease {
    inner: Arc<Inner>,
    generation: u64,
}

impl Drop for ModelLease {
    fn drop(&mut self) {
        let mut state = lock(&self.inner.state);
        state.active = state.active.saturating_sub(1);
        if state.active == 0 {
            state.last_used = Instant::now();
            if self.generation != state.generation {
                state.clear_cache();
            }
            self.inner.wake.notify_all();
        }
    }
}

/// 코어 내장 Telegram TinyASR 백엔드. 실시간·파일 작업이 모델 캐시를 공유한다.
#[derive(Clone)]
pub struct TinyAsr {
    inner: Arc<Inner>,
}

impl Default for TinyAsr {
    fn default() -> Self {
        Self::new(None)
    }
}

impl TinyAsr {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self::with_idle_timeout(dir, DEFAULT_IDLE_TIMEOUT)
    }

    pub fn with_idle_timeout(dir: Option<PathBuf>, idle_timeout: Duration) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(CacheState {
                    dir,
                    threads: 0,
                    replacement_hints: Vec::new(),
                    generation: 0,
                    models: HashMap::new(),
                    lid: None,
                    active: 0,
                    last_used: Instant::now(),
                    sweeper_running: false,
                    stopping: false,
                }),
                wake: Condvar::new(),
                sweeper: Mutex::new(None),
                idle_timeout,
            }),
        }
    }

    pub fn dir(&self) -> Option<PathBuf> {
        lock(&self.inner.state).dir.clone()
    }

    pub fn threads(&self) -> u8 {
        lock(&self.inner.state).threads
    }

    pub fn replacement_hints(&self) -> Vec<String> {
        lock(&self.inner.state).replacement_hints.clone()
    }

    /// 교정 사전의 `from` 오인식어를 TinyASR 바이어싱 힌트로 갱신한다.
    /// 세션/전사 시작 시점마다 적용하므로 모델 캐시는 비우지 않는다.
    pub fn set_replacement_hints(&self, hints: Vec<String>) {
        let cleaned = hints
            .into_iter()
            .map(|h| h.trim().to_owned())
            .filter(|h| !h.is_empty())
            .collect();
        lock(&self.inner.state).replacement_hints = cleaned;
    }

    /// TinyASR 추론 스레드 설정을 바꾼다(`0`=자동 최대 4, `1..=8`). 바뀌면 캐시 모델을 내려 즉시 반영한다.
    pub fn set_threads(&self, threads: u8) {
        let clamped = threads.min(8);
        let mut state = lock(&self.inner.state);
        if state.threads == clamped {
            return;
        }
        state.threads = clamped;
        state.generation = state.generation.wrapping_add(1);
        if state.active == 0 {
            state.clear_cache();
        }
        self.inner.wake.notify_all();
    }

    /// 모델 폴더를 바꾼다. 폴더가 달라지면 캐시된 모델은 바로(사용 중이면 반납 즉시) 내린다.
    pub fn set_dir(&self, dir: Option<PathBuf>) {
        let mut state = lock(&self.inner.state);
        if state.dir == dir {
            return;
        }
        state.dir = dir;
        state.generation = state.generation.wrapping_add(1);
        if state.active == 0 {
            state.clear_cache();
        }
        self.inner.wake.notify_all();
    }

    pub fn is_loaded(&self) -> bool {
        lock(&self.inner.state).is_loaded()
    }

    pub fn active_leases(&self) -> usize {
        lock(&self.inner.state).active
    }

    /// 유휴 시간이 지났고 사용 중인 작업이 없을 때만 모델을 내린다.
    pub fn evict_if_idle(&self, now: Instant) -> bool {
        let mut state = lock(&self.inner.state);
        if state.active == 0
            && state.is_loaded()
            && now.saturating_duration_since(state.last_used) >= self.inner.idle_timeout
        {
            state.clear_cache();
            self.inner.wake.notify_all();
            true
        } else {
            false
        }
    }

    /// 엔진 종료 시 유휴 감시 스레드를 정리하고 캐시를 비운다.
    pub fn shutdown(&self) {
        {
            let mut state = lock(&self.inner.state);
            state.stopping = true;
            if state.active == 0 {
                state.clear_cache();
            }
            self.inner.wake.notify_all();
        }
        if let Some(handle) = lock(&self.inner.sweeper).take() {
            let _ = handle.join();
        }
    }

    fn require_dir(&self) -> BackendResult<PathBuf> {
        self.dir().ok_or(BackendError::NotConfigured("stt model"))
    }

    fn acquire(&self) -> ModelLease {
        let mut state = lock(&self.inner.state);
        state.active += 1;
        state.last_used = Instant::now();
        let generation = state.generation;
        drop(state);
        ModelLease {
            inner: self.inner.clone(),
            generation,
        }
    }

    fn ensure_sweeper(&self) {
        let mut state = lock(&self.inner.state);
        if state.sweeper_running || state.stopping || !state.is_loaded() {
            return;
        }
        state.sweeper_running = true;
        drop(state);
        let inner = self.inner.clone();
        let prev = lock(&self.inner.sweeper).take();
        if let Some(handle) = prev {
            let _ = handle.join();
        }
        match thread::Builder::new()
            .name("tinyasr-idle".into())
            .spawn(move || sweep_loop(inner))
        {
            Ok(handle) => {
                *lock(&self.inner.sweeper) = Some(handle);
            }
            Err(_) => {
                lock(&self.inner.state).sweeper_running = false;
            }
        }
    }

    fn load_pack(
        &self,
        lease: &ModelLease,
        pack: &ResolvedPack,
        vad_path: &Path,
    ) -> BackendResult<Arc<tinyasr::Models>> {
        let threads_setting = {
            let state = lock(&self.inner.state);
            if lease.generation == state.generation
                && let Some(models) = state.models.get(pack.spec.id)
            {
                return Ok(models.clone());
            }
            state.threads
        };
        let mut loaded = tinyasr::Models::load_file(&pack.asr_path, vad_path)
            .map_err(|e| map_load_err("model file", e))?;
        loaded.set_threads(resolve_threads(threads_setting));
        let arc = Arc::new(loaded);
        let should_sweep = {
            let mut state = lock(&self.inner.state);
            if lease.generation == state.generation {
                state.models.insert(pack.spec.id.to_owned(), arc.clone());
                true
            } else {
                false
            }
        };
        if should_sweep {
            self.ensure_sweeper();
        }
        Ok(arc)
    }

    fn load_lid(
        &self,
        lease: &ModelLease,
        lid_path: &Path,
        vad_path: &Path,
    ) -> BackendResult<Arc<tinyasr::lid::Model>> {
        {
            let state = lock(&self.inner.state);
            if lease.generation == state.generation
                && let Some(lid) = &state.lid
            {
                return Ok(lid.clone());
            }
        }
        let mut lid = tinyasr::lid::Model::from_file(lid_path)
            .map_err(|e| map_load_err("tinylid model", e))?;
        let vad_bytes = std::fs::read(vad_path)
            .map_err(|_| BackendError::Retryable("tinyasr: cannot read vad model".into()))?;
        lid.set_vad(&vad_bytes)
            .map_err(|e| map_load_err("vad model", e))?;
        let arc = Arc::new(lid);
        let should_sweep = {
            let mut state = lock(&self.inner.state);
            if lease.generation == state.generation {
                state.lid = Some(arc.clone());
                true
            } else {
                false
            }
        };
        if should_sweep {
            self.ensure_sweeper();
        }
        Ok(arc)
    }
}

fn sweep_loop(inner: Arc<Inner>) {
    let mut state = lock(&inner.state);
    loop {
        if state.stopping || !state.is_loaded() {
            state.sweeper_running = false;
            return;
        }
        if state.active > 0 {
            state = inner
                .wake
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        }
        let elapsed = Instant::now().saturating_duration_since(state.last_used);
        if elapsed >= inner.idle_timeout {
            state.clear_cache();
            state.sweeper_running = false;
            return;
        }
        let wait = inner.idle_timeout - elapsed;
        let (guard, _) = inner
            .wake
            .wait_timeout(state, wait)
            .unwrap_or_else(PoisonError::into_inner);
        state = guard;
    }
}

// --- SttBackend 구현 -----------------------------------------------------------

impl SttBackend for TinyAsr {
    fn open_live(
        &self,
        options: &SttOptions,
        sink: SttSink,
    ) -> BackendResult<Box<dyn LiveTranscriber>> {
        let dir = self.require_dir()?;
        let selection = resolve_selection(&dir, &options.language)?;
        let lease = self.acquire();
        let init = match selection {
            Selection::Single { pack, vad_path } => {
                let models = self.load_pack(&lease, &pack, &vad_path)?;
                LiveInit::Ready { models, pack }
            }
            Selection::Auto {
                packs,
                lid_path,
                vad_path,
            } => {
                let lid = self.load_lid(&lease, &lid_path, &vad_path)?;
                LiveInit::Detect {
                    lid,
                    packs,
                    vad_path,
                }
            }
        };
        let (commands, rx) = mpsc::channel();
        let backend = self.clone();
        let terms = options.terms.clone();
        let hints = self.replacement_hints();
        thread::Builder::new()
            .name("tinyasr-live".into())
            .spawn(move || live_loop(backend, lease, init, terms, hints, sink, &rx))
            .map_err(|_| BackendError::Retryable("tinyasr: cannot start live thread".into()))?;
        Ok(Box::new(LiveHandle { commands }))
    }

    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        self.transcribe_with_progress(recording, options, cancel, None, None)
    }
}

impl TinyAsr {
    /// 파일 전사를 수행하면서 오디오 길이(`duration_ms`)를 알면 진행률(`0.0..=1.0`)을 콜백으로 알린다.
    pub fn transcribe_with_progress(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
        duration_ms: Option<i64>,
        on_progress: Option<&dyn Fn(f32)>,
    ) -> BackendResult<Vec<Segment>> {
        cancel.check()?;
        let dir = self.require_dir()?;
        let selection = resolve_selection(&dir, &options.language)?;
        let lease = self.acquire();
        let (models, lang) = match selection {
            Selection::Single { pack, vad_path } => {
                let models = self.load_pack(&lease, &pack, &vad_path)?;
                (models, pack.lang)
            }
            Selection::Auto {
                packs,
                lid_path,
                vad_path,
            } => {
                let lid = self.load_lid(&lease, &lid_path, &vad_path)?;
                let Some(pack) = detect_pack_in_recording(&lid, recording, &packs, cancel)? else {
                    if let Some(cb) = on_progress {
                        cb(1.0);
                    }
                    return Ok(Vec::new());
                };
                let models = self.load_pack(&lease, &pack, &vad_path)?;
                (models, pack.lang)
            }
        };
        cancel.check()?;
        let mut tx = tinyasr::Transcription::new(&models, &lang, tinyasr::DEFAULT_BEAM)
            .map_err(|e| BackendError::Permanent(format!("tinyasr: {e}")))?;
        let hints = self.replacement_hints();
        apply_terms_file(&mut tx, &options.terms, &hints);

        let mut pcm = recording
            .pcm()
            .map_err(|e| BackendError::Permanent(format!("recording: {}", e.kind())))?;
        let mut buffer = Vec::with_capacity(FILE_CHUNK_SAMPLES);
        let mut segments = Vec::new();
        let base_at = recording.started_at;
        let total_samples = duration_ms
            .filter(|&ms| ms > 0)
            .map(|ms| (ms as f64) * (SAMPLE_RATE as f64) / 1_000.0);
        let mut processed_samples: u64 = 0;

        for frame in &mut pcm {
            cancel.check()?;
            let samples =
                frame.map_err(|e| BackendError::Permanent(format!("recording: {}", e.kind())))?;
            i16_to_f32(&samples, &mut buffer);
            if buffer.len() >= FILE_CHUNK_SAMPLES {
                let chunk_len = buffer.len() as u64;
                tx.push(&buffer);
                buffer.clear();
                drain_transcription(&mut tx, base_at, &mut segments);
                processed_samples += chunk_len;
                if let (Some(total), Some(cb)) = (total_samples, on_progress) {
                    cb((processed_samples as f64 / total).clamp(0.0, 0.99) as f32);
                }
            }
        }
        if !buffer.is_empty() {
            tx.push(&buffer);
        }
        tx.finish();
        for words in tx {
            cancel.check()?;
            if let Some(seg) = words_to_segment(&words, |ms, _| base_at.saturating_add(ms)) {
                segments.push(seg);
            }
        }
        if let Some(cb) = on_progress {
            cb(1.0);
        }
        Ok(segments)
    }
}

fn drain_transcription(tx: &mut tinyasr::Transcription<'_>, base_at: i64, out: &mut Vec<Segment>) {
    for words in tx.by_ref() {
        if let Some(seg) = words_to_segment(&words, |ms, _| base_at.saturating_add(ms)) {
            out.push(seg);
        }
    }
}

fn detect_pack_in_recording(
    lid: &tinyasr::lid::Model,
    recording: &RecordingFile,
    packs: &[ResolvedPack],
    cancel: &Cancel,
) -> BackendResult<Option<ResolvedPack>> {
    let candidates = auto_candidates(packs);
    let mut pcm = recording
        .pcm()
        .map_err(|e| BackendError::Permanent(format!("recording: {}", e.kind())))?;
    let mut window = Vec::with_capacity(LID_WINDOW_SAMPLES);
    for frame in &mut pcm {
        cancel.check()?;
        let samples =
            frame.map_err(|e| BackendError::Permanent(format!("recording: {}", e.kind())))?;
        i16_to_f32(&samples, &mut window);
        if window.len() >= LID_WINDOW_SAMPLES {
            if let Some((lang, _)) = lid.detect(&window, &candidates) {
                return Ok(find_preferred_pack(packs, &lang));
            }
            window.clear();
        }
    }
    if !window.is_empty()
        && let Some((lang, _)) = lid.detect(&window, &candidates)
    {
        return Ok(find_preferred_pack(packs, &lang));
    }
    Ok(None)
}

// --- 실시간 세션 ---------------------------------------------------------------

enum LiveCmd {
    Audio(Vec<u8>, i64),
    Finish,
}

struct LiveHandle {
    commands: Sender<LiveCmd>,
}

impl LiveTranscriber for LiveHandle {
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

enum LiveInit {
    Ready {
        models: Arc<tinyasr::Models>,
        pack: ResolvedPack,
    },
    Detect {
        lid: Arc<tinyasr::lid::Model>,
        packs: Vec<ResolvedPack>,
        vad_path: PathBuf,
    },
}

struct Anchors {
    sent_samples: i64,
    points: Vec<(i64, i64)>,
}

impl Anchors {
    fn new() -> Self {
        Self {
            sent_samples: 0,
            points: Vec::new(),
        }
    }

    fn record(&mut self, samples: usize, at_ms: i64) {
        let rate = i64::from(SAMPLE_RATE) / 1_000;
        let stream_ms = self.sent_samples / rate;
        if self.points.is_empty() || (self.wall_clock(stream_ms, false) - at_ms).abs() > DRIFT_MS {
            self.points.push((stream_ms, at_ms));
        }
        self.sent_samples += samples as i64;
    }

    fn wall_clock(&self, stream_ms: i64, is_end: bool) -> i64 {
        let count = self
            .points
            .partition_point(|a| a.0 < stream_ms || (a.0 == stream_ms && !is_end));
        self.points
            .get(count.saturating_sub(1))
            .map_or(stream_ms, |(s, u)| u.saturating_add(stream_ms - s))
    }
}

fn live_loop(
    backend: TinyAsr,
    lease: ModelLease,
    init: LiveInit,
    terms: Vec<String>,
    hints: Vec<String>,
    sink: SttSink,
    rx: &Receiver<LiveCmd>,
) {
    sink(SttEvent::Ready);
    let mut anchors = Anchors::new();
    match init {
        LiveInit::Ready { models, pack } => {
            run_session(
                &models,
                &pack.lang,
                &terms,
                &hints,
                &[],
                &mut anchors,
                &sink,
                rx,
            );
        }
        LiveInit::Detect {
            lid,
            packs,
            vad_path,
        } => {
            let candidates = auto_candidates(&packs);
            let mut buffer = Vec::new();
            let mut finishing = false;
            loop {
                match rx.recv() {
                    Ok(LiveCmd::Audio(bytes, at)) => {
                        let before = buffer.len();
                        pcm16_to_f32(&bytes, &mut buffer);
                        anchors.record(buffer.len() - before, at);
                    }
                    Ok(LiveCmd::Finish) => finishing = true,
                    Err(_) => return,
                }
                if buffer.len() >= LIVE_LID_MIN_SAMPLES || finishing {
                    let detected = (!buffer.is_empty())
                        .then(|| lid.detect(&buffer, &candidates))
                        .flatten();
                    if let Some((lang, _)) = detected {
                        let Some(pack) = find_preferred_pack(&packs, &lang) else {
                            sink(SttEvent::Failed(BackendError::NotConfigured("stt model")));
                            return;
                        };
                        let models = match backend.load_pack(&lease, &pack, &vad_path) {
                            Ok(m) => m,
                            Err(e) => {
                                sink(SttEvent::Failed(e));
                                return;
                            }
                        };
                        if finishing {
                            emit_one_shot(
                                &models, &pack.lang, &terms, &hints, &buffer, &anchors, &sink,
                            );
                            return;
                        }
                        run_session(
                            &models,
                            &pack.lang,
                            &terms,
                            &hints,
                            &buffer,
                            &mut anchors,
                            &sink,
                            rx,
                        );
                        return;
                    }
                    if finishing {
                        sink(SttEvent::Finished);
                        return;
                    }
                    if buffer.len() > LIVE_LID_MAX_SAMPLES {
                        let drop_n = buffer.len() - LIVE_LID_MAX_SAMPLES;
                        buffer.drain(..drop_n);
                    }
                }
            }
        }
    }
    drop(lease);
}

fn emit_events(events: Vec<tinyasr::Event>, anchors: &Anchors, sink: &SttSink) {
    for event in events {
        match event {
            tinyasr::Event::Commit(words) => {
                if let Some(seg) = words_to_segment(&words, |ms, end| anchors.wall_clock(ms, end)) {
                    sink(SttEvent::Segment(seg));
                }
            }
            tinyasr::Event::Replace(_words) => {
                // `Replace`는 tinypar 사용 시 세션 전체를 재포맷해 내려주므로,
                // 단건 추가(`SttEvent::Segment`)로 흘리면 기존 확정 문장이 중복 저장된다.
                log::debug!("task=tinyasr.live event=replace_ignored_no_bulk_replace");
            }
            tinyasr::Event::Partial { open, tail } => {
                let text = join_partial(&open, &tail);
                if !text.is_empty() {
                    sink(SttEvent::Partial(text));
                }
            }
            tinyasr::Event::Eou { .. } => {}
        }
    }
}

fn emit_one_shot(
    models: &tinyasr::Models,
    lang: &str,
    terms: &[String],
    hints: &[String],
    buffer: &[f32],
    anchors: &Anchors,
    sink: &SttSink,
) {
    let mut session = match tinyasr::Session::new(models, lang, tinyasr::Options::default()) {
        Ok(s) => s,
        Err(e) => {
            sink(SttEvent::Failed(BackendError::Permanent(format!(
                "tinyasr: {e}"
            ))));
            return;
        }
    };
    apply_terms_session(&mut session, terms, hints);
    emit_events(session.push(buffer), anchors, sink);
    emit_events(session.finish(), anchors, sink);
    sink(SttEvent::Finished);
}

#[expect(clippy::too_many_arguments, reason = "실시간 세션 실행 인자")]
fn run_session(
    models: &tinyasr::Models,
    lang: &str,
    terms: &[String],
    hints: &[String],
    prefill: &[f32],
    anchors: &mut Anchors,
    sink: &SttSink,
    rx: &Receiver<LiveCmd>,
) {
    let mut session = match tinyasr::Session::new(models, lang, tinyasr::Options::default()) {
        Ok(s) => s,
        Err(e) => {
            sink(SttEvent::Failed(BackendError::Permanent(format!(
                "tinyasr: {e}"
            ))));
            return;
        }
    };
    apply_terms_session(&mut session, terms, hints);
    if !prefill.is_empty() {
        emit_events(session.push(prefill), anchors, sink);
    }
    let mut pcm = Vec::new();
    loop {
        match rx.recv() {
            Ok(LiveCmd::Audio(bytes, at)) => {
                pcm.clear();
                pcm16_to_f32(&bytes, &mut pcm);
                anchors.record(pcm.len(), at);
                emit_events(session.push(&pcm), anchors, sink);
                while let Ok(cmd) = rx.try_recv() {
                    match cmd {
                        LiveCmd::Audio(more, more_at) => {
                            pcm.clear();
                            pcm16_to_f32(&more, &mut pcm);
                            anchors.record(pcm.len(), more_at);
                            emit_events(session.push(&pcm), anchors, sink);
                        }
                        LiveCmd::Finish => {
                            emit_events(session.finish(), anchors, sink);
                            sink(SttEvent::Finished);
                            return;
                        }
                    }
                }
            }
            Ok(LiveCmd::Finish) => {
                emit_events(session.finish(), anchors, sink);
                sink(SttEvent::Finished);
                return;
            }
            Err(_) => return,
        }
        // 채널이 비었을 때만 드롭되지 않도록 확인한다.
        if matches!(rx.try_recv(), Err(TryRecvError::Disconnected)) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::RecordingWriter;

    fn word(text: &str, start: f32, end: f32, join: bool) -> tinyasr::Word {
        tinyasr::Word {
            text: text.into(),
            start,
            end,
            join,
        }
    }

    fn write_empty_recording(dir: &Path) -> RecordingFile {
        let path = dir.join("rec.pcm");
        let mut writer = RecordingWriter::create(&path).unwrap();
        writer.write(&vec![0u8; 640]).unwrap();
        writer.finish().unwrap();
        RecordingFile {
            path,
            format: AudioFormat::Pcm16,
            started_at: 1_000_000,
        }
    }

    fn opts(language: &str) -> SttOptions {
        SttOptions {
            input: AudioFormat::Pcm16,
            language: language.into(),
            terms: Vec::new(),
        }
    }

    #[test]
    fn word_join_respects_join_flag() {
        let ko = [
            word("안", 0.0, 0.1, false),
            word("녕", 0.1, 0.2, true),
            word("하", 0.2, 0.3, true),
            word("세", 0.3, 0.4, true),
            word("요.", 0.4, 0.5, true),
            word("오늘", 0.6, 0.8, false),
            word("회의입니다.", 0.9, 1.2, false),
        ];
        assert_eq!(join_words(&ko), "안녕하세요. 오늘 회의입니다.");

        let zh = [
            word("你", 0.0, 0.1, true),
            word("好", 0.1, 0.2, true),
            word(" ", 0.2, 0.2, false),
            word("世", 0.2, 0.3, true),
            word("界", 0.3, 0.4, true),
        ];
        assert_eq!(join_words(&zh), "你好世界");

        let en = [
            word("Hello", 0.0, 0.2, false),
            word("world!", 0.3, 0.5, false),
        ];
        assert_eq!(join_words(&en), "Hello world!");

        assert_eq!(
            join_partial(
                &[word("반", 0.0, 0.1, false)],
                &[word("갑", 0.1, 0.2, true)]
            ),
            "반갑"
        );
        assert_eq!(
            join_partial(
                &[word("Hello", 0.0, 0.1, false)],
                &[word("there", 0.1, 0.2, false)]
            ),
            "Hello there"
        );
    }

    #[test]
    fn model_id_routing() {
        assert!(is_tinyasr_model("tinyasr"));
        assert!(is_tinyasr_model(" tinyasr "));
        assert!(is_tinyasr_model("tinyasr-ko"));
        assert!(!is_tinyasr_model(""));
        assert!(!is_tinyasr_model("nemotron-3.5-streaming-560ms"));
        assert!(!is_tinyasr_model("cohere-transcribe-2.0-nano-int8"));
    }

    #[test]
    fn missing_dir_and_uninstalled_packs_return_not_configured() {
        let dir = tempfile::tempdir().unwrap();
        let rec = write_empty_recording(dir.path());
        let sink = || Box::new(|_| {});

        // 폴더 미지정
        let backend = TinyAsr::new(None);
        assert_eq!(
            backend.open_live(&opts("ko"), sink()).err(),
            Some(BackendError::NotConfigured("stt model"))
        );
        assert_eq!(
            backend.transcribe(&rec, &opts("ko"), &Cancel::default()),
            Err(BackendError::NotConfigured("stt model"))
        );

        // 없는 폴더
        let missing = TinyAsr::new(Some(dir.path().join("nope")));
        assert_eq!(
            missing.open_live(&opts("ko"), sink()).err(),
            Some(BackendError::NotConfigured("stt model"))
        );

        // VAD 없음
        let empty = dir.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(
            TinyAsr::new(Some(empty.clone()))
                .open_live(&opts("ko"), sink())
                .err(),
            Some(BackendError::NotConfigured("stt vad model"))
        );

        // VAD만 있고 언어팩 없음
        std::fs::write(empty.join(VAD_FILE), b"dummy").unwrap();
        assert_eq!(
            TinyAsr::new(Some(empty.clone()))
                .open_live(&opts("ko"), sink())
                .err(),
            Some(BackendError::NotConfigured("stt model"))
        );
        assert_eq!(
            TinyAsr::new(Some(empty.clone()))
                .open_live(&opts(""), sink())
                .err(),
            Some(BackendError::NotConfigured("stt model"))
        );

        // 지원하지 않는 언어 코드 및 미설치 팩
        assert_eq!(
            TinyAsr::new(Some(empty.clone()))
                .open_live(&opts("xx"), sink())
                .err(),
            Some(BackendError::NotConfigured("stt model"))
        );
        assert_eq!(
            TinyAsr::new(Some(empty.clone()))
                .open_live(&opts("fr"), sink())
                .err(),
            Some(BackendError::NotConfigured("stt model"))
        );

        // 언어팩 2개 이상 자동 감지인데 tinylid 없음
        std::fs::write(empty.join("ko.tzf"), b"ko").unwrap();
        std::fs::write(empty.join("en-ru-uk.tzf"), b"en").unwrap();
        assert_eq!(
            TinyAsr::new(Some(empty)).open_live(&opts(""), sink()).err(),
            Some(BackendError::NotConfigured("tinylid model"))
        );
    }

    #[test]
    fn resolve_supports_flat_and_nested_model_store_layouts() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("nested");
        std::fs::create_dir_all(nested.join(VAD_DIR)).unwrap();
        std::fs::create_dir_all(nested.join("tinyasr-ko")).unwrap();
        std::fs::create_dir_all(nested.join("tinyasr-ja")).unwrap();
        std::fs::create_dir_all(nested.join(LID_DIR)).unwrap();
        std::fs::write(nested.join(VAD_DIR).join(VAD_FILE), b"vad").unwrap();
        std::fs::write(nested.join("tinyasr-ko").join("ko.tzf"), b"ko").unwrap();
        std::fs::write(nested.join("tinyasr-ja").join("ja.tzf"), b"ja").unwrap();
        std::fs::write(nested.join(LID_DIR).join(LID_FILE), b"lid").unwrap();

        match resolve_selection(&nested, "ko-KR").unwrap() {
            Selection::Single { pack, vad_path } => {
                assert_eq!(pack.lang, "ko");
                assert!(pack.asr_path.ends_with("tinyasr-ko/ko.tzf"));
                assert!(vad_path.ends_with("tinyasr-vad/silero_vad.onnx"));
            }
            Selection::Auto { .. } => panic!("expected single pack"),
        }
        match resolve_selection(&nested, "").unwrap() {
            Selection::Auto {
                packs,
                lid_path,
                vad_path,
            } => {
                assert_eq!(packs.len(), 2);
                assert!(lid_path.ends_with("tinyasr-lid/tinylid.bin"));
                assert!(vad_path.ends_with("tinyasr-vad/silero_vad.onnx"));
            }
            Selection::Single { .. } => panic!("expected auto selection"),
        }
    }

    #[test]
    fn corrupt_model_files_return_permanent() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::write(models.join(VAD_FILE), b"not an onnx").unwrap();
        std::fs::write(models.join("ko.tzf"), b"not a tzf").unwrap();
        std::fs::write(models.join("en-ru-uk.tzf"), b"not a tzf").unwrap();
        std::fs::write(models.join(LID_FILE), b"not a tinylid").unwrap();

        let backend = TinyAsr::new(Some(models));
        let err = backend.open_live(&opts("ko"), Box::new(|_| {})).err();
        assert!(matches!(err, Some(BackendError::Permanent(_))), "{err:?}");

        let lid_err = backend.open_live(&opts(""), Box::new(|_| {})).err();
        assert!(
            matches!(lid_err, Some(BackendError::Permanent(_))),
            "{lid_err:?}"
        );
    }

    #[test]
    fn idle_eviction_never_unloads_active_lease() {
        let backend = TinyAsr::with_idle_timeout(None, Duration::from_millis(50));
        let lease = backend.acquire();
        // 가짜 캐시 상태를 꽂아 lease 보호와 유휴 해제를 직접 확인한다.
        let dummy_path = std::env::var_os("TINYASR_MODELS_DIR").map(PathBuf::from);
        if let Some(ref root) = dummy_path
            && root.join(VAD_FILE).is_file()
            && root.join(LID_FILE).is_file()
        {
            let lid = backend
                .load_lid(&lease, &root.join(LID_FILE), &root.join(VAD_FILE))
                .unwrap();
            drop(lid);
            assert!(backend.is_loaded());
            assert_eq!(backend.active_leases(), 1);
            // 사용 중에는 시간이 지나도 내리지 않는다.
            assert!(!backend.evict_if_idle(Instant::now() + Duration::from_secs(120)));
            assert!(backend.is_loaded());
            drop(lease);
            assert_eq!(backend.active_leases(), 0);
            thread::sleep(Duration::from_millis(120));
            assert!(!backend.is_loaded(), "sweeper should evict idle model");
        } else {
            assert_eq!(backend.active_leases(), 1);
            assert!(!backend.evict_if_idle(Instant::now() + Duration::from_secs(120)));
            drop(lease);
            assert_eq!(backend.active_leases(), 0);
        }
        backend.shutdown();
    }

    #[test]
    fn set_dir_bumps_generation_and_clears_after_lease_drop() {
        let backend = TinyAsr::with_idle_timeout(Some(PathBuf::from("/a")), DEFAULT_IDLE_TIMEOUT);
        let lease = backend.acquire();
        backend.set_dir(Some(PathBuf::from("/b")));
        assert_eq!(backend.dir(), Some(PathBuf::from("/b")));
        assert_eq!(lock(&backend.inner.state).generation, 1);
        drop(lease);
        assert_eq!(backend.active_leases(), 0);
        backend.shutdown();
    }

    #[test]
    fn resolve_threads_and_set_threads_clamp_and_bump_generation() {
        assert!((1..=4).contains(&resolve_threads(0)));
        assert_eq!(resolve_threads(1), 1);
        assert_eq!(resolve_threads(4), 4);
        assert_eq!(resolve_threads(32), 8);
        let backend = TinyAsr::with_idle_timeout(None, DEFAULT_IDLE_TIMEOUT);
        assert_eq!(backend.threads(), 0);
        backend.set_threads(12);
        assert_eq!(backend.threads(), 8);
        assert_eq!(lock(&backend.inner.state).generation, 1);
        backend.set_threads(8);
        assert_eq!(lock(&backend.inner.state).generation, 1);
        backend.set_threads(4);
        assert_eq!(backend.threads(), 4);
        assert_eq!(lock(&backend.inner.state).generation, 2);
        backend.shutdown();
    }

    #[test]
    fn set_replacement_hints_trims_without_bumping_generation() {
        let backend = TinyAsr::with_idle_timeout(None, DEFAULT_IDLE_TIMEOUT);
        assert!(backend.replacement_hints().is_empty());
        backend.set_replacement_hints(vec![
            " 리버오미 ".into(),
            "".into(),
            "  ".into(),
            "오미".into(),
        ]);
        assert_eq!(backend.replacement_hints(), ["리버오미", "오미"]);
        assert_eq!(lock(&backend.inner.state).generation, 0);
        backend.shutdown();
    }

    #[test]
    fn packs_cover_all_38_models_with_unique_ids_and_legacy_aliases() {
        use std::collections::HashSet;
        assert_eq!(PACKS.len(), 38);
        let ids: HashSet<&str> = PACKS.iter().map(|p| p.id).collect();
        let files: HashSet<&str> = PACKS.iter().map(|p| p.file).collect();
        assert_eq!(ids.len(), 38);
        assert_eq!(files.len(), 38);

        let by_id = |id: &str| PACKS.iter().find(|p| p.id == id).unwrap();
        assert_eq!(by_id("tinyasr-ko").file, "ko.tzf");
        assert_eq!(by_id("tinyasr-en").file, "en-ru-uk.tzf");
        assert_eq!(by_id("tinyasr-ja").file, "ja.tzf");
        assert_eq!(by_id("tinyasr-zh").file, "zh.tzf");
        assert_eq!(by_id("tinyasr-fr-de").file, "fr-de.tzf");
        assert_eq!(by_id("tinyasr-en-es-it-pt").file, "en-es-it-pt.tzf");
    }

    #[test]
    fn norwegian_aliases_and_tinylid_variants_normalize_correctly() {
        assert_eq!(normalize_lang("nb"), "no");
        assert_eq!(normalize_lang("nb-NO"), "no");
        assert_eq!(normalize_lang("nn"), "no");
        assert_eq!(normalize_lang("nn_NO"), "no");
        assert_eq!(lang_for_tinyasr("nb-NO"), "no");
        assert_eq!(lang_for_tinyasr("nn"), "no");
        assert_eq!(lang_for_tinyasr("ku-Sorani"), "ku-Sorani");
        assert_eq!(lang_for_tinyasr("uz-Cyrl"), "uz-Cyrl");

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(VAD_FILE), b"vad").unwrap();
        std::fs::write(root.join("nl-sv-no-da-is-af.tzf"), b"nordic").unwrap();

        for code in ["no", "nb", "nb-NO", "nn"] {
            match resolve_selection(root, code).unwrap() {
                Selection::Single { pack, .. } => {
                    assert_eq!(pack.spec.id, "tinyasr-nl-sv-no-da-is-af");
                    assert_eq!(pack.lang, "no");
                }
                Selection::Auto { .. } => panic!("expected single pack for {code}"),
            }
        }
    }

    #[test]
    fn duplicate_language_priority_selects_preferred_installed_pack() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(VAD_FILE), b"vad").unwrap();

        // bn: gu-bn-pa-si-or-as만 있으면 그것을, bn 전용 팩이 설치되면 bn 우선
        std::fs::write(root.join("gu-bn-pa-si-or-as.tzf"), b"indic").unwrap();
        let pick_id = |lang: &str| match resolve_selection(root, lang).unwrap() {
            Selection::Single { pack, .. } => pack.spec.id,
            Selection::Auto { .. } => panic!("expected single pack for {lang}"),
        };
        assert_eq!(pick_id("bn"), "tinyasr-gu-bn-pa-si-or-as");
        std::fs::write(root.join("bn.tzf"), b"bn").unwrap();
        assert_eq!(pick_id("bn"), "tinyasr-bn");

        // fa: en-fa만 있으면 그것을, fa 전용 팩이 설치되면 fa 우선
        std::fs::write(root.join("en-fa.tzf"), b"en-fa").unwrap();
        assert_eq!(pick_id("fa"), "tinyasr-en-fa");
        std::fs::write(root.join("fa.tzf"), b"fa").unwrap();
        assert_eq!(pick_id("fa"), "tinyasr-fa");

        // en: en-km → en-fa → en-es-it-pt → en-ru-uk
        std::fs::write(root.join("en-km.tzf"), b"en-km").unwrap();
        assert_eq!(pick_id("en"), "tinyasr-en-fa");
        std::fs::write(root.join("en-es-it-pt.tzf"), b"en-es").unwrap();
        assert_eq!(pick_id("en"), "tinyasr-en-es-it-pt");
        std::fs::write(root.join("en-ru-uk.tzf"), b"en-ru").unwrap();
        assert_eq!(pick_id("en"), "tinyasr-en");

        let installed = installed_packs(root);
        let candidates = auto_candidates(&installed);
        // 중복 제거 확인
        assert_eq!(candidates.iter().filter(|&&c| c == "en").count(), 1);
        assert_eq!(candidates.iter().filter(|&&c| c == "bn").count(), 1);
        assert_eq!(candidates.iter().filter(|&&c| c == "fa").count(), 1);
        assert!(candidates.contains(&"ru"));
        assert!(candidates.contains(&"es"));
        assert!(candidates.contains(&"km"));
        assert!(candidates.contains(&"gu"));

        assert_eq!(
            find_preferred_pack(&installed, "en").unwrap().spec.id,
            "tinyasr-en"
        );
        assert_eq!(
            find_preferred_pack(&installed, "bn").unwrap().spec.id,
            "tinyasr-bn"
        );
        assert_eq!(
            find_preferred_pack(&installed, "fa").unwrap().spec.id,
            "tinyasr-fa"
        );
        std::fs::write(root.join("ku.tzf"), b"ku").unwrap();
        let installed = installed_packs(root);
        let ku = find_preferred_pack(&installed, "ku-Sorani").unwrap();
        assert_eq!(ku.spec.id, "tinyasr-ku");
        assert_eq!(ku.lang, "ku-Sorani");
    }

    #[test]
    fn single_multilang_pack_uses_lid_when_available_and_falls_back_otherwise() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(VAD_FILE), b"vad").unwrap();
        std::fs::write(root.join("fr-de.tzf"), b"fr-de").unwrap();

        // tinylid 없으면 langs[0] 폴백
        match resolve_selection(root, "").unwrap() {
            Selection::Single { pack, .. } => {
                assert_eq!(pack.spec.id, "tinyasr-fr-de");
                assert_eq!(pack.lang, "fr");
            }
            Selection::Auto { .. } => panic!("expected single fallback without tinylid"),
        }

        // tinylid 있으면 단일 다국어 팩이라도 Auto로 선택해 후보 전체(fr, de)를 넘긴다
        std::fs::write(root.join(LID_FILE), b"lid").unwrap();
        match resolve_selection(root, "").unwrap() {
            Selection::Auto { packs, .. } => {
                assert_eq!(packs.len(), 1);
                assert_eq!(auto_candidates(&packs), vec!["fr", "de"]);
            }
            Selection::Single { .. } => panic!("expected auto selection with tinylid"),
        }
    }
}
