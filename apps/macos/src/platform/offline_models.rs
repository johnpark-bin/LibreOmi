#![allow(dead_code)]
//! macOS 고정확도 오프라인 STT/LLM 모델 카탈로그, 공용 저장소 설치·검증·삭제 및
//! 로컬 추론 런타임(`llama-server`·`weft-server`) 감지(UX-03, UXD-9).
//!
//! URL·크기·SHA-256 정본은 `docs/13-model-selection.md` §7.2와 `crates/server/src/models.rs`다.

use std::{
    env,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};
use weft_core::settings::EgressPolicy;

use crate::{i18n::Lang, transcribe::can_download_tinyasr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineRole {
    Stt,
    Llm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineFileSpec {
    pub name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineModelSpec {
    pub id: &'static str,
    pub role: OfflineRole,
    pub label: &'static str,
    pub label_en: &'static str,
    pub badge: &'static str,
    pub badge_en: &'static str,
    pub description: &'static str,
    pub description_en: &'static str,
    pub recommended: bool,
    pub files: &'static [OfflineFileSpec],
}

impl OfflineModelSpec {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    pub fn localized_label(&self, lang: Lang) -> &'static str {
        match lang {
            Lang::Ko => self.label,
            Lang::En => self.label_en,
        }
    }

    pub fn localized_badge(&self, lang: Lang) -> &'static str {
        match lang {
            Lang::Ko => self.badge,
            Lang::En => self.badge_en,
        }
    }

    pub fn localized_description(&self, lang: Lang) -> &'static str {
        match lang {
            Lang::Ko => self.description,
            Lang::En => self.description_en,
        }
    }
}

/// 온디바이스 고정확도 STT/LLM 모델 ID 정본(`docs/13-model-selection.md` §3 · §7.2).
pub const COHERE_STT_MODEL_ID: &str = "cohere-transcribe-2.0-q8";
pub const WHISPER_TURBO_MODEL_ID: &str = "whisper-large-v3-turbo-q8";
pub const GEMMA_12B_MODEL_ID: &str = "gemma-4-12b-qat-q4";
pub const GEMMA_26B_MODEL_ID: &str = "gemma-4-26b-a4b-qat-q4";

/// macOS arm64 `llama.cpp b13678` 런타임 정본(`crates/server/src/models.rs` 동일).
pub const LLAMA_RUNTIME_ID: &str = "llama.cpp-b13678";
pub const LLAMA_RUNTIME_MACOS_ARM64: OfflineFileSpec = OfflineFileSpec {
    name: "llama-b13678-bin-macos-arm64.tar.gz",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-macos-arm64.tar.gz",
    size: 17_906_539,
    sha256: "5c14ab308d839fd1ae14aa9a81704d376faac7eb34a2a1b7e2a4e79b928332c0",
};

/// docs/13-model-selection.md §3 · §7.2 정본(SHA-256 검증 가능 공개 가중치만 수록).
pub const HIGH_ACCURACY_OFFLINE_MODELS: &[OfflineModelSpec] = &[
    OfflineModelSpec {
        id: COHERE_STT_MODEL_ID,
        role: OfflineRole::Stt,
        label: "Cohere Transcribe 2 (2B, Q8 GGUF)",
        label_en: "Cohere Transcribe 2 (2B, Q8 GGUF)",
        badge: "STT · 권장",
        badge_en: "STT · Recommended",
        description: "한국어·한영 혼용 정확도 최상위(weft-server · llama-server 공용).",
        description_en: "Highest Korean & code-switching accuracy (shared with weft-server / llama-server).",
        recommended: true,
        files: &[
            OfflineFileSpec {
                name: "cohere-transcribe-2.0-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/cohere-transcribe-2.0-GGUF/resolve/b26fe47af11efd31155c56ae45299a56840fcfb8/cohere-transcribe-2.0-Q8_0.gguf",
                size: 160_930_880,
                sha256: "5f116bff673ecc27741874ee67d1a21e81afac19ea6bdf0444a49d91dbf1077b",
            },
            OfflineFileSpec {
                name: "mmproj-cohere-transcribe-2.0-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/cohere-transcribe-2.0-GGUF/resolve/b26fe47af11efd31155c56ae45299a56840fcfb8/mmproj-cohere-transcribe-2.0-Q8_0.gguf",
                size: 2_105_130_240,
                sha256: "0e454afa0be67a1bd0b9bd9ee04ddd3edaec613a0ba709d0ef9b067000b94a7a",
            },
        ],
    },
    OfflineModelSpec {
        id: WHISPER_TURBO_MODEL_ID,
        role: OfflineRole::Stt,
        label: "Whisper large-v3-turbo (Q8)",
        label_en: "Whisper large-v3-turbo (Q8)",
        badge: "STT · 대안",
        badge_en: "STT · Alternative",
        description: "whisper.cpp 호환 경량 고정확도 대안 모델.",
        description_en: "Compact high-accuracy alternative compatible with whisper.cpp.",
        recommended: false,
        files: &[OfflineFileSpec {
            name: "ggml-large-v3-turbo-q8_0.bin",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q8_0.bin",
            size: 874_188_075,
            sha256: "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1",
        }],
    },
    OfflineModelSpec {
        id: GEMMA_12B_MODEL_ID,
        role: OfflineRole::Llm,
        label: "Gemma 4 12B (QAT Q4 GGUF)",
        label_en: "Gemma 4 12B (QAT Q4 GGUF)",
        badge: "LLM · 24GB 권장",
        badge_en: "LLM · 24GB Mac",
        description: "다른 작업과 병행하기 좋은 로컬 요약·질문 모델(llama-server 공용).",
        description_en: "Balanced local summary & chat model for 24GB Macs (shared with llama-server).",
        recommended: true,
        files: &[OfflineFileSpec {
            name: "gemma-4-12b-it-qat-q4_0.gguf",
            url: "https://huggingface.co/google/gemma-4-12B-it-qat-q4_0-gguf/resolve/29d097773436b69ff9feafd636ab4cf873786537/gemma-4-12b-it-qat-q4_0.gguf",
            size: 6_975_879_296,
            sha256: "93567e57a8fe10b23569b9d9ec38cd005deedf71e29477c421a4b83f418a538b",
        }],
    },
    OfflineModelSpec {
        id: GEMMA_26B_MODEL_ID,
        role: OfflineRole::Llm,
        label: "Gemma 4 26B-A4B (QAT Q4 GGUF)",
        label_en: "Gemma 4 26B-A4B (QAT Q4 GGUF)",
        badge: "LLM · 고정확도",
        badge_en: "LLM · Best Quality",
        description: "메모리가 넉넉할 때 쓰는 고품질 MoE 요약·질문 모델(llama-server 공용).",
        description_en: "High-quality MoE summary & chat model when memory allows (shared with llama-server).",
        recommended: true,
        files: &[OfflineFileSpec {
            name: "gemma-4-26B_q4_0-it.gguf",
            url: "https://huggingface.co/google/gemma-4-26B-A4B-it-qat-q4_0-gguf/resolve/d1c082be9cf3c8a514acf63b8761f4b41935842e/gemma-4-26B_q4_0-it.gguf",
            size: 14_439_363_584,
            sha256: "3eca3b8f6d7baf218a7dd6bba5fb59a56ee25fe2d567b6f5f589b4f697eca51d",
        }],
    },
];

pub fn format_gb(bytes: u64) -> String {
    format!("{:.2} GB", bytes as f64 / 1e9)
}

fn candidate_file_paths(models_root: &Path, model_id: &str, file_name: &str) -> [PathBuf; 2] {
    [
        models_root.join(file_name),
        models_root.join(model_id).join(file_name),
    ]
}

/// 모델의 모든 파일이 공용 모델 저장소(평면 또는 모델 ID 하위 경로)에 설치돼 있는지 확인한다.
pub fn offline_model_installed(models_root: &Path, spec: &OfflineModelSpec) -> bool {
    !spec.files.is_empty()
        && spec.files.iter().all(|f| {
            candidate_file_paths(models_root, spec.id, f.name)
                .iter()
                .any(|p| p.is_file())
        })
}

/// 일부 파일만 남아 있는 부분 설치 상태 여부를 반환한다.
pub fn offline_model_partial(models_root: &Path, spec: &OfflineModelSpec) -> bool {
    if spec.files.len() <= 1 || offline_model_installed(models_root, spec) {
        return false;
    }
    spec.files.iter().any(|f| {
        candidate_file_paths(models_root, spec.id, f.name)
            .iter()
            .any(|p| p.is_file())
    })
}

/// 공용 모델 저장소에서 해당 모델 파일(및 `.part` 임시 파일)을 삭제한다.
pub fn delete_offline_model(models_root: &Path, spec: &OfflineModelSpec) -> Result<usize, String> {
    let mut removed = 0usize;
    for f in spec.files {
        for path in candidate_file_paths(models_root, spec.id, f.name) {
            if path.is_file() || path.is_symlink() {
                fs::remove_file(&path).map_err(|e| format!("remove {}: {e}", path.display()))?;
                removed += 1;
            }
        }
        let part = models_root.join(format!("{}.part", f.name));
        if part.is_file() {
            fs::remove_file(&part).map_err(|e| format!("remove part {}: {e}", part.display()))?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// 로컬 추론 런타임(`llama-server` · `weft-server`) 감지 결과(UXD-9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalRuntimeStatus {
    pub llama_server: Option<PathBuf>,
    pub weft_server: Option<PathBuf>,
}

pub fn find_offline_model(id: &str) -> Option<&'static OfflineModelSpec> {
    HIGH_ACCURACY_OFFLINE_MODELS.iter().find(|m| m.id == id)
}

/// 카탈로그 순서(`-m`, `--mmproj` 등)에 맞춰 설치된 모델 파일 절대 경로를 반환한다.
/// 파일이 하나라도 없으면 `None`.
pub fn offline_model_paths(models_root: &Path, id: &str) -> Option<Vec<PathBuf>> {
    let spec = find_offline_model(id)?;
    if spec.files.is_empty() {
        return None;
    }
    let mut paths = Vec::with_capacity(spec.files.len());
    for file in spec.files {
        let found = candidate_file_paths(models_root, spec.id, file.name)
            .into_iter()
            .find(|p| p.is_file())?;
        paths.push(found);
    }
    Some(paths)
}

/// macOS 앱 전용 `llama.cpp b13678` 기본 설치 폴더(`~/Library/Application Support/Weft/runtime/llama.cpp-b13678`).
pub fn llama_runtime_install_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("runtime").join(LLAMA_RUNTIME_ID)
}

/// 탐색 순서: `WEFT_LLAMA_SERVER` → `Weft/runtime/llama.cpp-b13678` → `weft-server/runtime/llama.cpp-b13678` → `PATH`(Homebrew 포함).
pub fn find_llama_server() -> Option<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from);
    find_llama_server_with(
        env::var_os("WEFT_LLAMA_SERVER").as_deref(),
        home.as_deref(),
        env::var_os("PATH").as_deref(),
    )
}

pub(crate) fn find_llama_server_with(
    env_override: Option<&OsStr>,
    home: Option<&Path>,
    path_var: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(raw) = env_override.filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(raw);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(home) = home {
        for candidate in [
            home.join("Library/Application Support/Weft/runtime")
                .join(LLAMA_RUNTIME_ID)
                .join("llama-server"),
            home.join("Library/Application Support/weft-server/runtime")
                .join(LLAMA_RUNTIME_ID)
                .join("llama-server"),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let mut dirs: Vec<PathBuf> = path_var
        .map(|p| env::split_paths(p).collect())
        .unwrap_or_default();
    if let Some(home) = home {
        dirs.push(home.join(".local/bin"));
    }
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ]);
    dirs.into_iter()
        .map(|d| d.join("llama-server"))
        .find(|p| p.is_file())
}

pub fn detect_local_runtimes() -> LocalRuntimeStatus {
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join(".local/bin"));
    }
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ]);
    let mut status = detect_runtimes_in_dirs(&dirs);
    status.llama_server = find_llama_server();
    status
}

pub(crate) fn detect_runtimes_in_dirs(dirs: &[PathBuf]) -> LocalRuntimeStatus {
    let find_bin = |name: &str| dirs.iter().map(|d| d.join(name)).find(|p| p.is_file());
    LocalRuntimeStatus {
        llama_server: find_bin("llama-server"),
        weft_server: find_bin("weft-server"),
    }
}

/// 다운로드 진행률 `(완료 바이트, 전체 바이트)`.
pub type DownloadProgress = Arc<Mutex<(u64, u64)>>;

/// 사용자 명시 요청으로 공용 모델 저장소에 파일을 스트리밍 다운로드·이어받기·SHA-256 검증 후 원자 교체한다.
pub fn download_offline_model_verified(
    spec: &OfflineModelSpec,
    models_root: &Path,
    policy: EgressPolicy,
    allow_in_device_only: bool,
    cancel: &AtomicBool,
    progress: Option<&DownloadProgress>,
) -> Result<(), String> {
    if !can_download_tinyasr(policy, allow_in_device_only) {
        return Err("blocked by device-only egress policy".into());
    }
    fs::create_dir_all(models_root).map_err(|e| format!("mkdir: {e}"))?;
    let total = spec.total_bytes();
    let mut before = 0u64;
    if let Some(slot) = progress
        && let Ok(mut g) = slot.lock()
    {
        *g = (0, total);
    }
    for file in spec.files {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let already = candidate_file_paths(models_root, spec.id, file.name)
            .iter()
            .any(|p| p.is_file() && fs::metadata(p).is_ok_and(|m| m.len() == file.size));
        if !already {
            fetch_file_resumable(file, models_root, cancel, before, total, progress)?;
        }
        before = before.saturating_add(file.size);
        if let Some(slot) = progress
            && let Ok(mut g) = slot.lock()
        {
            *g = (before, total);
        }
    }
    Ok(())
}

fn fetch_file_resumable(
    file: &OfflineFileSpec,
    models_root: &Path,
    cancel: &AtomicBool,
    before: u64,
    total: u64,
    progress: Option<&DownloadProgress>,
) -> Result<(), String> {
    if file.name.contains('/') || file.name.contains("..") {
        return Err("invalid file name".into());
    }
    let part = models_root.join(format!("{}.part", file.name));
    let final_path = models_root.join(file.name);
    let mut out = OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(&part)
        .map_err(|e| format!("open part: {e}"))?;
    let mut have = out
        .metadata()
        .map_err(|e| format!("part metadata: {e}"))?
        .len();
    if have > file.size {
        out.set_len(0).map_err(|e| format!("truncate part: {e}"))?;
        have = 0;
    }
    if let Some(slot) = progress
        && let Ok(mut g) = slot.lock()
    {
        *g = (before.saturating_add(have), total);
    }

    let agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .build()
        .new_agent();

    if have < file.size {
        let mut req = agent.get(file.url).header("Accept-Encoding", "identity");
        if have > 0 {
            req = req.header("Range", format!("bytes={have}-"));
        }
        let response = req.call().map_err(|e| format!("download failed: {e}"))?;
        let status = response.status().as_u16();
        match status {
            206 => {}
            200 => {
                if have > 0 {
                    out.set_len(0).map_err(|e| format!("reset part: {e}"))?;
                    have = 0;
                }
            }
            other => return Err(format!("server rejected download ({other})")),
        }
        let mut reader = response.into_body().into_reader();
        let mut buf = vec![0u8; 256 * 1024];
        while have < file.size {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let n = reader.read(&mut buf).map_err(|e| format!("stream: {e}"))?;
            if n == 0 {
                break;
            }
            let take = (n as u64).min(file.size - have) as usize;
            out.write_all(&buf[..take])
                .map_err(|e| format!("write: {e}"))?;
            have += take as u64;
            if let Some(slot) = progress
                && let Ok(mut g) = slot.lock()
            {
                *g = (before.saturating_add(have), total);
            }
        }
        out.sync_all().map_err(|e| format!("sync: {e}"))?;
    }

    if have != file.size {
        return Err(format!("incomplete download ({have}/{} bytes)", file.size));
    }
    if !verify_file_sha256(&mut out, file.sha256, cancel)? {
        drop(out);
        let _ = fs::remove_file(&part);
        return Err("sha256 mismatch".into());
    }
    drop(out);
    fs::rename(&part, &final_path).map_err(|e| format!("rename: {e}"))
}

/// 사용자 명시 요청으로 `llama.cpp b13678` macOS arm64 런타임을 내려받아 SHA-256 검증·안전 압축 해제 후 원자 배치한다.
/// 공개 런타임이므로 `DeviceOnly` 모드에서도 `allow_in_device_only = true`일 때 허용한다.
pub fn download_llama_runtime_verified(
    app_data_dir: &Path,
    policy: EgressPolicy,
    allow_in_device_only: bool,
    cancel: &AtomicBool,
    progress: Option<&DownloadProgress>,
) -> Result<PathBuf, String> {
    let runtime_root = app_data_dir.join("runtime");
    download_llama_runtime_from_spec(
        &LLAMA_RUNTIME_MACOS_ARM64,
        &runtime_root,
        LLAMA_RUNTIME_ID,
        policy,
        allow_in_device_only,
        cancel,
        progress,
    )
}

pub(crate) fn download_llama_runtime_from_spec(
    file: &OfflineFileSpec,
    runtime_root: &Path,
    runtime_id: &str,
    policy: EgressPolicy,
    allow_in_device_only: bool,
    cancel: &AtomicBool,
    progress: Option<&DownloadProgress>,
) -> Result<PathBuf, String> {
    if !can_download_tinyasr(policy, allow_in_device_only) {
        return Err("blocked by device-only egress policy".into());
    }
    if runtime_id.is_empty()
        || runtime_id.contains('/')
        || runtime_id.contains('\\')
        || runtime_id.contains("..")
    {
        return Err("invalid runtime id".into());
    }
    fs::create_dir_all(runtime_root).map_err(|e| format!("mkdir runtime: {e}"))?;
    let archive_path = runtime_root.join(file.name);
    if archive_path.is_file() {
        let mut existing = File::open(&archive_path).map_err(|e| format!("open archive: {e}"))?;
        let valid = verify_file_sha256(&mut existing, file.sha256, cancel)?;
        drop(existing);
        if !valid {
            let _ = fs::remove_file(&archive_path);
        }
    }
    if !archive_path.is_file() {
        fetch_file_resumable(file, runtime_root, cancel, 0, file.size, progress)?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let result = extract_runtime_archive_safe(&archive_path, runtime_root, runtime_id);
    if result.is_ok() {
        let _ = fs::remove_file(&archive_path);
    }
    result
}

fn tar_program() -> &'static str {
    if Path::new("/usr/bin/tar").is_file() {
        "/usr/bin/tar"
    } else {
        "tar"
    }
}

fn is_safe_archive_path(raw: &str) -> bool {
    if raw.is_empty() || raw.starts_with('/') || raw.contains('\\') || raw.contains('\0') {
        return false;
    }
    Path::new(raw).components().all(|c| match c {
        Component::Normal(_) | Component::CurDir => true,
        Component::ParentDir | Component::RootDir | Component::Prefix(_) => false,
    })
}

fn is_safe_dylib_symlink_target(target: &str) -> bool {
    !target.is_empty()
        && target != "."
        && !target.starts_with('/')
        && !target.contains('/')
        && !target.contains('\\')
        && !target.contains('\0')
        && !target.contains("..")
        && target.ends_with(".dylib")
}

/// `tar -tzvf` 출력에서 경로 순회·절대경로·하드링크·특수 파일·탈출 심볼릭 링크를 사전 차단한다.
/// `llama.cpp` 번들의 `@rpath/lib*.1.dylib -> lib*.1.3.0.dylib` 같은 동일 디렉터리 `.dylib` 별칭만 허용한다.
pub(crate) fn validate_tar_listing(listing: &str) -> Result<Option<String>, String> {
    let mut entry_count = 0usize;
    let mut top_dir: Option<String> = None;
    let mut all_under_single_top_dir = true;

    for raw_line in listing.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        entry_count += 1;
        let kind = line
            .chars()
            .next()
            .ok_or_else(|| "invalid tar listing entry".to_owned())?;
        if !matches!(kind, '-' | 'd' | 'l') {
            return Err(format!("unsafe archive entry type: {kind}"));
        }
        // BSD/GNU `tar -tzvf` 형식: 앞 8개 메타데이터 필드 뒤가 경로(심볼릭 링크는 ` -> 대상` 포함).
        let mut rest = line;
        for _ in 0..8 {
            rest = rest.trim_start();
            let Some(pos) = rest.find(char::is_whitespace) else {
                return Err("malformed tar listing line".into());
            };
            rest = &rest[pos..];
        }
        let path_part = rest.trim_start();
        if path_part.is_empty() {
            return Err("empty archive entry path".into());
        }
        let (entry_path, link_target) = if kind == 'l' {
            let Some((lhs, rhs)) = path_part.split_once(" -> ") else {
                return Err("malformed symlink entry".into());
            };
            (lhs, Some(rhs))
        } else {
            (path_part, None)
        };
        if !is_safe_archive_path(entry_path) {
            return Err(format!("unsafe archive path: {entry_path}"));
        }
        if let Some(target) = link_target
            && !is_safe_dylib_symlink_target(target)
        {
            return Err(format!("unsafe symlink target: {entry_path}"));
        }
        let normalized = entry_path.strip_prefix("./").unwrap_or(entry_path);
        let first_comp = normalized.split('/').next().unwrap_or_default();
        if first_comp.is_empty() || first_comp == "." {
            all_under_single_top_dir = false;
        } else {
            match &top_dir {
                None => top_dir = Some(first_comp.to_owned()),
                Some(prev) if prev != first_comp => all_under_single_top_dir = false,
                Some(_) => {}
            }
        }
    }

    if entry_count == 0 {
        return Err("empty runtime archive".into());
    }
    Ok(if all_under_single_top_dir {
        top_dir
    } else {
        None
    })
}

fn verify_extracted_dir_safe(root: &Path) -> Result<(), String> {
    let canonical_root = fs::canonicalize(root).map_err(|e| format!("canonicalize root: {e}"))?;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| format!("read extracted dir: {e}"))? {
            let entry = entry.map_err(|e| format!("dir entry: {e}"))?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|e| format!("metadata: {e}"))?;
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                let target = fs::read_link(&path).map_err(|e| format!("read_link: {e}"))?;
                let target_str = target.to_string_lossy();
                if !is_safe_dylib_symlink_target(&target_str) {
                    return Err("unsafe symlink in extracted runtime".into());
                }
                let resolved = fs::canonicalize(&path)
                    .map_err(|_| "broken symlink in extracted runtime".to_owned())?;
                if !resolved.starts_with(&canonical_root) {
                    return Err("symlink escapes runtime directory".into());
                }
            } else if file_type.is_dir() {
                stack.push(path);
            } else if !file_type.is_file() {
                return Err("unsafe non-regular file in extracted runtime".into());
            } else {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if meta.nlink() > 1 {
                        return Err("unsafe hardlink in extracted runtime".into());
                    }
                }
            }
        }
    }
    Ok(())
}

fn make_staging_dir(runtime_root: &Path, prefix: &str) -> Result<PathBuf, String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = runtime_root.join(format!(".{prefix}-{}-{nonce}", std::process::id()));
    fs::create_dir(&path).map_err(|e| format!("create staging dir: {e}"))?;
    Ok(path)
}

pub(crate) fn extract_runtime_archive_safe(
    archive: &Path,
    runtime_root: &Path,
    runtime_id: &str,
) -> Result<PathBuf, String> {
    let tar = tar_program();
    let list_output = Command::new(tar)
        .arg("-tzvf")
        .arg(archive)
        .output()
        .map_err(|e| format!("tar list failed: {e}"))?;
    if !list_output.status.success() {
        return Err("failed to inspect runtime archive".into());
    }
    let listing = String::from_utf8_lossy(&list_output.stdout);
    let single_top_dir = validate_tar_listing(&listing)?;

    fs::create_dir_all(runtime_root).map_err(|e| format!("mkdir runtime: {e}"))?;
    let staging = make_staging_dir(runtime_root, "staging")?;
    let extract_result = (|| -> Result<PathBuf, String> {
        let mut cmd = Command::new(tar);
        cmd.arg("-xzf").arg(archive);
        if single_top_dir.is_some() {
            cmd.args(["--strip-components", "1"]);
        }
        cmd.arg("-C").arg(&staging);
        let status = cmd
            .status()
            .map_err(|e| format!("tar extract failed: {e}"))?;
        if !status.success() {
            return Err("failed to extract runtime archive".into());
        }
        verify_extracted_dir_safe(&staging)?;
        let binary = staging.join("llama-server");
        let meta = fs::symlink_metadata(&binary)
            .map_err(|_| "runtime archive missing llama-server binary".to_owned())?;
        if !meta.file_type().is_file() {
            return Err("llama-server entry must be a regular file".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = meta.permissions();
            let mode = perms.mode();
            if mode & 0o111 == 0 {
                perms.set_mode(mode | 0o755);
                fs::set_permissions(&binary, perms)
                    .map_err(|e| format!("chmod llama-server: {e}"))?;
            }
        }
        let target = runtime_root.join(runtime_id);
        let backup = if target.exists() {
            let bak = make_staging_dir(runtime_root, "backup")?;
            let _ = fs::remove_dir(&bak);
            fs::rename(&target, &bak).map_err(|e| format!("backup old runtime: {e}"))?;
            Some(bak)
        } else {
            None
        };
        if let Err(err) = fs::rename(&staging, &target) {
            if let Some(bak) = backup {
                let _ = fs::rename(&bak, &target);
            }
            return Err(format!("activate runtime: {err}"));
        }
        if let Some(bak) = backup {
            let _ = fs::remove_dir_all(&bak);
        }
        Ok(target.join("llama-server"))
    })();
    if extract_result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    extract_result
}

fn verify_file_sha256(
    file: &mut File,
    expected_hex: &str,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("seek: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let n = file.read(&mut buf).map_err(|e| format!("read: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let got: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(got.eq_ignore_ascii_case(expected_hex.trim()))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        thread,
    };

    use super::*;

    fn hex_sha256(data: &[u8]) -> String {
        Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn serve_once(data: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.gguf", listener.local_addr().unwrap());
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let from = BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|l| !l.is_empty())
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("range: bytes=")?
                            .trim_end_matches('-')
                            .parse::<usize>()
                            .ok()
                    })
                    .unwrap_or(0);
                let (status, body) = if from > 0 {
                    ("206 Partial Content", &data[from..])
                } else {
                    ("200 OK", &data[..])
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(body);
            }
        });
        url
    }

    #[test]
    fn catalog_specs_match_verified_sources_and_english_labels_have_no_hangul() {
        let has_hangul = |s: &str| {
            s.chars().any(|c| {
                ('\u{ac00}'..='\u{d7a3}').contains(&c) || ('\u{3130}'..='\u{318f}').contains(&c)
            })
        };
        assert_eq!(HIGH_ACCURACY_OFFLINE_MODELS.len(), 4);
        assert!(HIGH_ACCURACY_OFFLINE_MODELS.iter().any(|m| {
            m.id == "cohere-transcribe-2.0-q8" && m.role == OfflineRole::Stt && m.files.len() == 2
        }));
        assert!(
            HIGH_ACCURACY_OFFLINE_MODELS
                .iter()
                .any(|m| m.id == "whisper-large-v3-turbo-q8" && m.role == OfflineRole::Stt)
        );
        assert!(
            HIGH_ACCURACY_OFFLINE_MODELS
                .iter()
                .any(|m| m.id == "gemma-4-12b-qat-q4" && m.role == OfflineRole::Llm)
        );
        assert!(
            HIGH_ACCURACY_OFFLINE_MODELS
                .iter()
                .any(|m| m.id == "gemma-4-26b-a4b-qat-q4" && m.role == OfflineRole::Llm)
        );
        for spec in HIGH_ACCURACY_OFFLINE_MODELS {
            assert!(!has_hangul(spec.label_en));
            assert!(!has_hangul(spec.badge_en));
            assert!(!has_hangul(spec.description_en));
            assert!(spec.total_bytes() > 0);
            for f in spec.files {
                assert!(f.url.starts_with("https://huggingface.co/"));
                assert!(f.url.ends_with(f.name));
                assert_eq!(f.sha256.len(), 64);
                assert!(f.sha256.chars().all(|c| c.is_ascii_hexdigit()));
                assert!(f.size > 0);
            }
        }
    }

    #[test]
    fn detects_installed_partial_delete_and_local_runtimes() {
        let dir = std::env::temp_dir().join(format!("weft-offline-detect-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let cohere = &HIGH_ACCURACY_OFFLINE_MODELS[0];
        assert!(!offline_model_installed(&dir, cohere));
        assert!(!offline_model_partial(&dir, cohere));

        fs::write(dir.join(cohere.files[0].name), b"part1").unwrap();
        assert!(!offline_model_installed(&dir, cohere));
        assert!(offline_model_partial(&dir, cohere));

        fs::write(dir.join(cohere.files[1].name), b"part2").unwrap();
        assert!(offline_model_installed(&dir, cohere));
        assert!(!offline_model_partial(&dir, cohere));

        assert_eq!(delete_offline_model(&dir, cohere).unwrap(), 2);
        assert!(!offline_model_installed(&dir, cohere));

        let bin_dir = dir.join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::write(bin_dir.join("llama-server"), b"").unwrap();
        let status = detect_runtimes_in_dirs(std::slice::from_ref(&bin_dir));
        assert_eq!(status.llama_server, Some(bin_dir.join("llama-server")));
        assert_eq!(status.weft_server, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resumes_download_verifies_sha256_and_enforces_device_only_policy() {
        let dir = std::env::temp_dir().join(format!("weft-offline-dl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let payload: Vec<u8> = (0..10_000u32).map(|i| (i * 13 % 251) as u8).collect();
        let sha = hex_sha256(&payload);
        let url = serve_once(payload.clone());
        let file = OfflineFileSpec {
            name: "model.gguf",
            url: Box::leak(url.into_boxed_str()),
            size: payload.len() as u64,
            sha256: Box::leak(sha.into_boxed_str()),
        };
        let cancel = AtomicBool::new(false);
        let spec = OfflineModelSpec {
            id: "test-offline",
            role: OfflineRole::Stt,
            label: "test",
            label_en: "test",
            badge: "STT",
            badge_en: "STT",
            description: "test",
            description_en: "test",
            recommended: false,
            files: Box::leak(vec![file].into_boxed_slice()),
        };

        // 자동(allow_in_device_only=false) 차단은 그대로 유지
        let blocked = download_offline_model_verified(
            &spec,
            &dir,
            EgressPolicy::DeviceOnly,
            false,
            &cancel,
            None,
        );
        assert!(blocked.unwrap_err().contains("blocked"));

        // 부분 파일 이어받기 + 진행률 추적 + SHA-256 검증 성공
        let progress = Arc::new(Mutex::new((0u64, 0u64)));
        fs::write(dir.join("model.gguf.part"), &payload[..4_000]).unwrap();
        download_offline_model_verified(
            &spec,
            &dir,
            EgressPolicy::DeviceOnly,
            true,
            &cancel,
            Some(&progress),
        )
        .unwrap();
        assert_eq!(
            *progress.lock().unwrap(),
            (payload.len() as u64, payload.len() as u64)
        );
        assert_eq!(fs::read(dir.join("model.gguf")).unwrap(), payload);
        assert!(!dir.join("model.gguf.part").exists());

        // 해시 불일치 시 .part 제거 및 최종 파일 미생성
        let bad_url = serve_once(payload.clone());
        let bad_file = OfflineFileSpec {
            name: "bad.gguf",
            url: Box::leak(bad_url.into_boxed_str()),
            size: payload.len() as u64,
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        };
        let err =
            fetch_file_resumable(&bad_file, &dir, &cancel, 0, bad_file.size, None).unwrap_err();
        assert!(err.contains("sha256"));
        assert!(!dir.join("bad.gguf").exists());
        assert!(!dir.join("bad.gguf.part").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolves_model_paths_and_llama_server_search_order() {
        let dir = std::env::temp_dir().join(format!("weft-runtime-order-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let models = dir.join("models");
        let home = dir.join("home");
        let env_bin = dir.join("env/llama-server");
        let weft_bin = home
            .join("Library/Application Support/Weft/runtime")
            .join(LLAMA_RUNTIME_ID)
            .join("llama-server");
        let server_bin = home
            .join("Library/Application Support/weft-server/runtime")
            .join(LLAMA_RUNTIME_ID)
            .join("llama-server");
        let path_dir = dir.join("path-bin");
        let path_bin = path_dir.join("llama-server");
        for p in [&env_bin, &weft_bin, &server_bin, &path_bin] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"bin").unwrap();
        }

        // 탐색 순서: WEFT_LLAMA_SERVER → Weft/runtime → weft-server/runtime → PATH
        assert_eq!(
            find_llama_server_with(
                Some(env_bin.as_os_str()),
                Some(&home),
                Some(path_dir.as_os_str())
            ),
            Some(env_bin.clone())
        );
        assert_eq!(
            find_llama_server_with(None, Some(&home), Some(path_dir.as_os_str())),
            Some(weft_bin.clone())
        );
        fs::remove_file(&weft_bin).unwrap();
        assert_eq!(
            find_llama_server_with(None, Some(&home), Some(path_dir.as_os_str())),
            Some(server_bin.clone())
        );
        fs::remove_file(&server_bin).unwrap();
        assert_eq!(
            find_llama_server_with(None, Some(&home), Some(path_dir.as_os_str())),
            Some(path_bin.clone())
        );

        // 모델 파일 경로 해석은 카탈로그 순서(-m, --mmproj)를 유지한다.
        fs::create_dir_all(&models).unwrap();
        let cohere = find_offline_model(COHERE_STT_MODEL_ID).unwrap();
        assert_eq!(offline_model_paths(&models, COHERE_STT_MODEL_ID), None);
        fs::write(models.join(cohere.files[0].name), b"m").unwrap();
        assert_eq!(offline_model_paths(&models, COHERE_STT_MODEL_ID), None);
        fs::write(models.join(cohere.files[1].name), b"mm").unwrap();
        assert_eq!(
            offline_model_paths(&models, COHERE_STT_MODEL_ID),
            Some(vec![
                models.join(cohere.files[0].name),
                models.join(cohere.files[1].name),
            ])
        );
        assert_eq!(offline_model_paths(&models, "unknown-model"), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_tar_listing_and_blocks_traversal_and_unsafe_symlinks() {
        let valid = "\
drwxr-xr-x  0 root wheel     0 Dec 24 08:35 llama-b13678/\n\
-rwxr-xr-x  0 root wheel 49984 Dec 24 08:35 llama-b13678/llama-server\n\
-rw-r--r--  0 root wheel   100 Dec 24 08:35 llama-b13678/libggml-base.1.3.0.dylib\n\
lrwxr-xr-x  0 root wheel     0 Dec 24 08:35 llama-b13678/libggml-base.1.dylib -> libggml-base.1.3.0.dylib\n";
        assert_eq!(
            validate_tar_listing(valid).unwrap(),
            Some("llama-b13678".to_owned())
        );

        let traversal = "-rw-r--r--  0 root wheel 10 Dec 24 08:35 llama-b13678/../../escape.txt\n";
        assert!(
            validate_tar_listing(traversal)
                .unwrap_err()
                .contains("path")
        );

        let absolute = "-rw-r--r--  0 root wheel 10 Dec 24 08:35 /etc/evil\n";
        assert!(validate_tar_listing(absolute).unwrap_err().contains("path"));

        let abs_symlink =
            "lrwxr-xr-x  0 root wheel 0 Dec 24 08:35 llama-b13678/libfoo.dylib -> /etc/passwd\n";
        assert!(
            validate_tar_listing(abs_symlink)
                .unwrap_err()
                .contains("symlink")
        );

        let rel_escape_symlink = "lrwxr-xr-x  0 root wheel 0 Dec 24 08:35 llama-b13678/libfoo.dylib -> ../secret.dylib\n";
        assert!(
            validate_tar_listing(rel_escape_symlink)
                .unwrap_err()
                .contains("symlink")
        );

        let non_dylib_symlink =
            "lrwxr-xr-x  0 root wheel 0 Dec 24 08:35 llama-b13678/llama-server -> other\n";
        assert!(
            validate_tar_listing(non_dylib_symlink)
                .unwrap_err()
                .contains("symlink")
        );

        let hardlink =
            "hrw-r--r--  0 root wheel 0 Dec 24 08:35 llama-b13678/a link to llama-b13678/b\n";
        assert!(
            validate_tar_listing(hardlink)
                .unwrap_err()
                .contains("entry type")
        );
    }

    #[test]
    fn downloads_verifies_sha256_and_extracts_runtime_archive_atomically() {
        let dir = std::env::temp_dir().join(format!("weft-runtime-dl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let src = dir.join("src/llama-b13678");
        let runtime_root = dir.join("runtime");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("llama-server"), b"#!/bin/sh\necho ok\n").unwrap();
        fs::write(src.join("libdemo.1.0.dylib"), b"dylib").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("libdemo.1.0.dylib", src.join("libdemo.1.dylib")).unwrap();
        let archive = dir.join("llama-test.tar.gz");
        assert!(
            Command::new(tar_program())
                .args(["-czf"])
                .arg(&archive)
                .args(["-C"])
                .arg(dir.join("src"))
                .arg("llama-b13678")
                .status()
                .unwrap()
                .success()
        );
        let payload = fs::read(&archive).unwrap();
        let sha = hex_sha256(&payload);
        let url = serve_once(payload.clone());
        let file = OfflineFileSpec {
            name: "llama-test.tar.gz",
            url: Box::leak(url.into_boxed_str()),
            size: payload.len() as u64,
            sha256: Box::leak(sha.into_boxed_str()),
        };
        let cancel = AtomicBool::new(false);

        // DeviceOnly에서 자동(false)은 차단, 명시(true)는 허용.
        assert!(
            download_llama_runtime_from_spec(
                &file,
                &runtime_root,
                LLAMA_RUNTIME_ID,
                EgressPolicy::DeviceOnly,
                false,
                &cancel,
                None,
            )
            .unwrap_err()
            .contains("blocked")
        );

        let progress = Arc::new(Mutex::new((0u64, 0u64)));
        // .part 이어받기 경로를 런타임 아카이브에서도 직접 검증한다.
        fs::create_dir_all(&runtime_root).unwrap();
        let split_at = payload.len() / 2;
        fs::write(
            runtime_root.join("llama-test.tar.gz.part"),
            &payload[..split_at],
        )
        .unwrap();
        let installed_bin = download_llama_runtime_from_spec(
            &file,
            &runtime_root,
            LLAMA_RUNTIME_ID,
            EgressPolicy::DeviceOnly,
            true,
            &cancel,
            Some(&progress),
        )
        .unwrap();
        assert_eq!(
            installed_bin,
            runtime_root.join(LLAMA_RUNTIME_ID).join("llama-server")
        );
        assert!(installed_bin.is_file());
        assert!(!runtime_root.join("llama-test.tar.gz").exists());
        assert!(!runtime_root.join("llama-test.tar.gz.part").exists());
        assert_eq!(
            *progress.lock().unwrap(),
            (payload.len() as u64, payload.len() as u64)
        );

        // 실제 아카이브 내 탈출 심볼릭 링크는 압축 해제 전 차단된다.
        let evil_src = dir.join("evil-src/llama-b13678");
        fs::create_dir_all(&evil_src).unwrap();
        fs::write(evil_src.join("llama-server"), b"bin").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("../escape.dylib", evil_src.join("libevil.dylib")).unwrap();
        let evil_archive = dir.join("evil.tar.gz");
        assert!(
            Command::new(tar_program())
                .args(["-czf"])
                .arg(&evil_archive)
                .args(["-C"])
                .arg(dir.join("evil-src"))
                .arg("llama-b13678")
                .status()
                .unwrap()
                .success()
        );
        assert!(
            extract_runtime_archive_safe(&evil_archive, &runtime_root, "evil-runtime")
                .unwrap_err()
                .contains("symlink")
        );
        assert!(!runtime_root.join("evil-runtime").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn redownloads_size_mismatched_model_and_skips_matching_size() {
        let dir = std::env::temp_dir().join(format!("weft-offline-size-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let payload: Vec<u8> = (0..4_096u32).map(|i| (i * 7 % 251) as u8).collect();
        let sha = hex_sha256(&payload);
        let url = serve_once(payload.clone());
        let file = OfflineFileSpec {
            name: "sizecheck.gguf",
            url: Box::leak(url.into_boxed_str()),
            size: payload.len() as u64,
            sha256: Box::leak(sha.clone().into_boxed_str()),
        };
        let spec = OfflineModelSpec {
            id: "test-sizecheck",
            role: OfflineRole::Stt,
            label: "test",
            label_en: "test",
            badge: "STT",
            badge_en: "STT",
            description: "test",
            description_en: "test",
            recommended: false,
            files: Box::leak(vec![file].into_boxed_slice()),
        };
        let cancel = AtomicBool::new(false);

        // 크기가 다른 손상 파일은 건너뛰지 않고 재다운로드 + SHA-256 검증 후 덮어쓴다.
        fs::write(dir.join("sizecheck.gguf"), b"corrupt").unwrap();
        download_offline_model_verified(&spec, &dir, EgressPolicy::DeviceOnly, true, &cancel, None)
            .unwrap();
        assert_eq!(fs::read(dir.join("sizecheck.gguf")).unwrap(), payload);

        // 크기가 일치하면 이미 설치된 것으로 보고 네트워크 호출 없이 건너뛴다(죽은 URL).
        let skip_file = OfflineFileSpec {
            name: "sizecheck.gguf",
            url: "http://127.0.0.1:1/unreachable.gguf",
            size: payload.len() as u64,
            sha256: Box::leak(sha.into_boxed_str()),
        };
        let skip_spec = OfflineModelSpec {
            id: "test-sizecheck",
            role: OfflineRole::Stt,
            label: "test",
            label_en: "test",
            badge: "STT",
            badge_en: "STT",
            description: "test",
            description_en: "test",
            recommended: false,
            files: Box::leak(vec![skip_file].into_boxed_slice()),
        };
        download_offline_model_verified(
            &skip_spec,
            &dir,
            EgressPolicy::DeviceOnly,
            true,
            &cancel,
            None,
        )
        .unwrap();

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn verify_extracted_dir_safe_rejects_hardlinks() {
        let dir = std::env::temp_dir().join(format!("weft-offline-hlink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("llama-server"), b"bin").unwrap();
        fs::hard_link(dir.join("llama-server"), dir.join("alias")).unwrap();

        let err = verify_extracted_dir_safe(&dir).unwrap_err();
        assert!(err.contains("hardlink"), "unexpected error: {err}");

        let _ = fs::remove_dir_all(&dir);
    }
}
