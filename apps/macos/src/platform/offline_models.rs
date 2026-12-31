#![allow(dead_code)]
//! macOS 고정확도 오프라인 STT/LLM 모델 카탈로그, 공용 저장소 설치·검증·삭제 및
//! 로컬 추론 런타임(`llama-server`·`weft-server`) 감지(UX-03, UXD-9).
//!
//! URL·크기·SHA-256 정본은 `docs/13-model-selection.md` §7.2와 `crates/server/src/models.rs`다.

use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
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

/// docs/13-model-selection.md §3 · §7.2 정본(SHA-256 검증 가능 공개 가중치만 수록).
pub const HIGH_ACCURACY_OFFLINE_MODELS: &[OfflineModelSpec] = &[
    OfflineModelSpec {
        id: "cohere-transcribe-2.0-q8",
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
        id: "whisper-large-v3-turbo-q8",
        role: OfflineRole::Stt,
        label: "Whisper large-v3-turbo (Q8)",
        label_en: "Whisper large-v3-turbo (Q8)",
        badge: "STT · 대안",
        badge_en: "STT · Alternative",
        description: "whisper.cpp 호환 경량 고정확도 대안 모델입니다.",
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
        id: "gemma-4-12b-qat-q4",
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
        id: "gemma-4-26b-a4b-qat-q4",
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

pub fn detect_local_runtimes() -> LocalRuntimeStatus {
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join(".local/bin"));
        let runtime_root = home.join("Library/Application Support/weft-server/runtime");
        if let Ok(entries) = fs::read_dir(&runtime_root) {
            let mut runtime_dirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            runtime_dirs.sort();
            dirs.extend(runtime_dirs);
        }
    }
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ]);
    detect_runtimes_in_dirs(&dirs)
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
            .any(|p| p.is_file());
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
}
