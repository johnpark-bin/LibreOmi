//! 내려받는 파일 목록과 내려받기. 주소와 해시의 출처는 docs/13-model-selection.md §7.2다.

use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use weft_core::backend::Cancel;

use crate::{acp, config::hex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Stt,
    Llm,
}

pub struct RemoteFile<'a> {
    pub name: &'a str,
    pub url: &'a str,
    pub size: u64,
    pub sha256: &'a str,
}

pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    /// 고를 때 볼 짧은 설명.
    pub note: &'static str,
    /// 없으면 추론 런타임이다.
    pub role: Option<Role>,
    /// 비어 있으면 내려받지 않고 에이전트([`acp`])에 맡긴다.
    pub files: &'static [RemoteFile<'static>],
}

#[cfg(target_os = "macos")]
pub const RUNTIME: &str = "llama.cpp-b13678";
#[cfg(not(target_os = "macos"))]
pub const RUNTIME: &str = "llama.cpp-b13678-cuda-13.5";

pub static CATALOG: &[Model] = &[
    #[cfg(target_os = "macos")]
    Model {
        id: RUNTIME,
        name: "llama.cpp b13678",
        note: "이 컴퓨터에서 모델을 돌리는 프로그램. 내려받는 모델에 필요합니다",
        role: None,
        files: &[RemoteFile {
            name: "llama-b13678-bin-macos-arm64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-macos-arm64.tar.gz",
            size: 17_906_539,
            sha256: "5c14ab308d839fd1ae14aa9a81704d376faac7eb34a2a1b7e2a4e79b928332c0",
        }],
    },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    Model {
        id: "llama.cpp-b13678-cuda-13.5",
        name: "llama.cpp b13678 (CUDA 13.5)",
        note: "NVIDIA GPU용 (드라이버 CUDA 13.5 이상). 내려받는 모델에 필요합니다",
        role: None,
        files: &[
            RemoteFile {
                name: "llama-b13678-bin-ubuntu-cuda-13.5-x64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-cuda-13.5-x64.tar.gz",
                size: 239_080_738,
                sha256: "275a0d459a6e61d3241ce6fa173b57aecd1e51ed94c7f949192011d9be1562e1",
            },
            RemoteFile {
                name: "cudart-llama-b13678-bin-ubuntu-cuda-13.5-x64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/cudart-llama-b13678-bin-ubuntu-cuda-13.5-x64.tar.gz",
                size: 444_080_170,
                sha256: "14c06bd8be8966d059a74d9f9a841de2d20d89b8d8a4f15c37a356818190214d",
            },
        ],
    },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    Model {
        id: "llama.cpp-b13678-cuda-12.8",
        name: "llama.cpp b13678 (CUDA 12.8)",
        note: "NVIDIA GPU용 (드라이버 CUDA 12.8 이상). 내려받는 모델에 필요합니다",
        role: None,
        files: &[
            RemoteFile {
                name: "llama-b13678-bin-ubuntu-cuda-12.8-x64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-cuda-12.8-x64.tar.gz",
                size: 255_020_723,
                sha256: "acfbe9ca73460c745743c13c8198fde579be4a53fcda75280e1f81b747de52a9",
            },
            RemoteFile {
                name: "cudart-llama-b13678-bin-ubuntu-cuda-12.8-x64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/cudart-llama-b13678-bin-ubuntu-cuda-12.8-x64.tar.gz",
                size: 594_379_589,
                sha256: "9d0f275d7e84fb08d458937f2c365a01836c5335de4173eff15d2312a510f41e",
            },
        ],
    },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    Model {
        id: "llama.cpp-b13678-vulkan",
        name: "llama.cpp b13678 (Vulkan)",
        note: "AMD·Intel·NVIDIA GPU용. 내려받는 모델에 필요합니다",
        role: None,
        files: &[RemoteFile {
            name: "llama-b13678-bin-ubuntu-vulkan-x64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-vulkan-x64.tar.gz",
            size: 29_505_234,
            sha256: "d1caeddb217eef49d30442334af04de4fafbb40440ec94963c6e2779c47d8125",
        }],
    },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    Model {
        id: "llama.cpp-b13678-cpu",
        name: "llama.cpp b13678 (CPU)",
        note: "GPU 없이 CPU로 돌립니다. 내려받는 모델에 필요합니다",
        role: None,
        files: &[RemoteFile {
            name: "llama-b13678-bin-ubuntu-x64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-x64.tar.gz",
            size: 24_821_060,
            sha256: "8b2d4ac1c4d03bf7b31e847bc091919c155cc63f5ec5f1d0d744651b6c680316",
        }],
    },
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    Model {
        id: "llama.cpp-b13678-cuda-13.5",
        name: "llama.cpp b13678 (CUDA 13.5)",
        note: "NVIDIA GPU용 (드라이버 CUDA 13.5 이상). 내려받는 모델에 필요합니다",
        role: None,
        files: &[
            RemoteFile {
                name: "llama-b13678-bin-ubuntu-cuda-13.5-arm64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-cuda-13.5-arm64.tar.gz",
                size: 234_121_104,
                sha256: "caf7d8116ebb8d40a534cacb3dd0e2184901239a57bc1c3dd94a16593eb23197",
            },
            RemoteFile {
                name: "cudart-llama-b13678-bin-ubuntu-cuda-13.5-arm64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/cudart-llama-b13678-bin-ubuntu-cuda-13.5-arm64.tar.gz",
                size: 559_873_894,
                sha256: "2ed2cab18b0ce79dd93223b9e881e3225b3044bf53f8774f63d60f3a34698f15",
            },
        ],
    },
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    Model {
        id: "llama.cpp-b13678-vulkan",
        name: "llama.cpp b13678 (Vulkan)",
        note: "GPU용 (Vulkan). 내려받는 모델에 필요합니다",
        role: None,
        files: &[RemoteFile {
            name: "llama-b13678-bin-ubuntu-vulkan-arm64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-vulkan-arm64.tar.gz",
            size: 24_939_198,
            sha256: "5a99a380ac1d01a4f54c650a0667c6e6dfe9d2911f83a029d2a9ce7b0220fbd6",
        }],
    },
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    Model {
        id: "llama.cpp-b13678-cpu",
        name: "llama.cpp b13678 (CPU)",
        note: "GPU 없이 CPU로 돌립니다. 내려받는 모델에 필요합니다",
        role: None,
        files: &[RemoteFile {
            name: "llama-b13678-bin-ubuntu-arm64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-arm64.tar.gz",
            size: 20_252_495,
            sha256: "f04a32b42b7b561d39693649dc4280f7bf71db24e29fae363d5093ad43d1fedd",
        }],
    },
    Model {
        id: "cohere-transcribe-2.0-q8",
        name: "Cohere Transcribe 2",
        note: "기본",
        role: Some(Role::Stt),
        files: &[
            RemoteFile {
                name: "cohere-transcribe-2.0-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/cohere-transcribe-2.0-GGUF/resolve/b26fe47af11efd31155c56ae45299a56840fcfb8/cohere-transcribe-2.0-Q8_0.gguf",
                size: 160_930_880,
                sha256: "5f116bff673ecc27741874ee67d1a21e81afac19ea6bdf0444a49d91dbf1077b",
            },
            RemoteFile {
                name: "mmproj-cohere-transcribe-2.0-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/cohere-transcribe-2.0-GGUF/resolve/b26fe47af11efd31155c56ae45299a56840fcfb8/mmproj-cohere-transcribe-2.0-Q8_0.gguf",
                size: 2_105_130_240,
                sha256: "0e454afa0be67a1bd0b9bd9ee04ddd3edaec613a0ba709d0ef9b067000b94a7a",
            },
        ],
    },
    Model {
        id: "gemma-4-26b-a4b-qat-q4",
        name: "Gemma 4 26B-A4B",
        note: "글이 이 컴퓨터 밖으로 나가지 않습니다",
        role: Some(Role::Llm),
        files: &[RemoteFile {
            name: "gemma-4-26B_q4_0-it.gguf",
            url: "https://huggingface.co/google/gemma-4-26B-A4B-it-qat-q4_0-gguf/resolve/d1c082be9cf3c8a514acf63b8761f4b41935842e/gemma-4-26B_q4_0-it.gguf",
            size: 14_439_363_584,
            sha256: "3eca3b8f6d7baf218a7dd6bba5fb59a56ee25fe2d567b6f5f589b4f697eca51d",
        }],
    },
    Model {
        id: "gemma-4-12b-qat-q4",
        name: "Gemma 4 12B",
        note: "글이 이 컴퓨터 밖으로 나가지 않습니다. 메모리가 모자랄 때 씁니다",
        role: Some(Role::Llm),
        files: &[RemoteFile {
            name: "gemma-4-12b-it-qat-q4_0.gguf",
            url: "https://huggingface.co/google/gemma-4-12B-it-qat-q4_0-gguf/resolve/29d097773436b69ff9feafd636ab4cf873786537/gemma-4-12b-it-qat-q4_0.gguf",
            size: 6_975_879_296,
            sha256: "93567e57a8fe10b23569b9d9ec38cd005deedf71e29477c421a4b83f418a538b",
        }],
    },
    Model {
        id: "claude-haiku",
        name: "Claude Haiku",
        note: "이 컴퓨터의 Claude Code에 맡깁니다. 글을 Anthropic으로 보냅니다",
        role: Some(Role::Llm),
        files: &[],
    },
    Model {
        id: "claude-sonnet",
        name: "Claude Sonnet",
        note: "이 컴퓨터의 Claude Code에 맡깁니다. 글을 Anthropic으로 보냅니다",
        role: Some(Role::Llm),
        files: &[],
    },
    Model {
        id: "codex",
        name: "OpenAI GPT-6 Luna",
        note: "이 컴퓨터의 Codex에 맡깁니다. 글을 OpenAI로 보냅니다",
        role: Some(Role::Llm),
        files: &[],
    },
    Model {
        id: "antigravity",
        name: "Gemini Helium",
        note: "이 컴퓨터의 Antigravity에 맡깁니다. 글을 Google로 보냅니다",
        role: Some(Role::Llm),
        files: &[],
    },
];

pub fn find(id: &str) -> Option<&'static Model> {
    CATALOG.iter().find(|m| m.id == id)
}

/// 특정 런타임 ID의 실행 파일 자리.
pub fn runtime_program_for(dir: &Path, id: &str) -> PathBuf {
    dir.join("runtime").join(id).join("llama-server")
}

/// 기본 런타임의 실행 파일 자리.
pub fn runtime_program(dir: &Path) -> PathBuf {
    runtime_program_for(dir, RUNTIME)
}

/// 고른 런타임이 설치돼 있으면 먼저 쓰고, 없으면 카탈로그 순서로 설치된 런타임을 고른다.
pub fn active_runtime_id(dir: &Path, preferred: Option<&str>) -> Option<&'static str> {
    if let Some(id) = preferred
        && let Some(model) = CATALOG.iter().find(|m| m.role.is_none() && m.id == id)
        && runtime_program_for(dir, model.id).is_file()
    {
        return Some(model.id);
    }
    CATALOG
        .iter()
        .filter(|m| m.role.is_none())
        .find(|m| runtime_program_for(dir, m.id).is_file())
        .map(|m| m.id)
}

/// 받아 둔 런타임이 먼저다. launchd/systemd의 `PATH`는 짧으므로 흔한 설치 자리를 함께 본다.
pub fn llama_server(dir: &Path, preferred: Option<&str>) -> Option<PathBuf> {
    if let Some(id) = active_runtime_id(dir, preferred) {
        return Some(runtime_program_for(dir, id));
    }
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = env::home_dir() {
        dirs.push(home.join(".local/bin"));
    }
    dirs.extend([
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        "/usr/bin".into(),
    ]);
    dirs.into_iter()
        .map(|d| d.join("llama-server"))
        .find(|p| p.is_file())
}

/// 머신 전체 공용 모델 저장 디렉터리: `WEFT_MODELS_DIR` → `$XDG_DATA_HOME/weft/models` → `~/.local/share/weft/models`.
pub fn shared_models_dir() -> Option<PathBuf> {
    shared_models_dir_with(
        env::var_os("WEFT_MODELS_DIR").as_deref(),
        env::var_os("XDG_DATA_HOME").as_deref(),
        env::home_dir(),
    )
}

pub(crate) fn shared_models_dir_with(
    override_dir: Option<&std::ffi::OsStr>,
    xdg_data_home: Option<&std::ffi::OsStr>,
    home_dir: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(dir) = override_dir.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    if let Some(xdg) = xdg_data_home.filter(|v| !v.is_empty()) {
        let p = PathBuf::from(xdg);
        if p.is_absolute() {
            return Some(p.join("weft").join("models"));
        }
    }
    home_dir.map(|h| h.join(".local/share/weft/models"))
}

impl RemoteFile<'_> {
    pub fn path(&self, dir: &Path) -> PathBuf {
        dir.join("models").join(self.name)
    }

    /// 서버 전용 `models/`를 먼저 확인하고, 없으면 머신 공용 모델 디렉터리를 참조한다.
    pub fn resolve_path(&self, dir: &Path) -> PathBuf {
        self.resolve_path_with_shared(dir, shared_models_dir().as_deref())
    }

    pub(crate) fn resolve_path_with_shared(&self, dir: &Path, shared: Option<&Path>) -> PathBuf {
        let local = self.path(dir);
        if local.is_file() {
            return local;
        }
        if let Some(shared_dir) = shared {
            let shared_file = shared_dir.join(self.name);
            if shared_file.is_file() {
                return shared_file;
            }
        }
        local
    }
}

impl Model {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// 검증이 끝난 파일만 제 이름을 얻으므로 있는지만 본다.
    pub fn installed(&self, dir: &Path) -> bool {
        if let Some(agent) = acp::find(self.id) {
            return agent.is_installed();
        }
        match self.role {
            None => runtime_program_for(dir, self.id).is_file(),
            Some(_) => self.files.iter().all(|f| f.resolve_path(dir).is_file()),
        }
    }
}

// --- 내려받기 -----------------------------------------------------------------

/// 요청 하나의 상한. 멈춘 연결은 이 시간이 지나면 끊고 받은 데서 이어 간다.
const REQUEST_LIMIT: Duration = Duration::from_secs(60);
/// 한 바이트도 못 받은 실패가 이만큼 이어지면 그만둔다.
const MAX_FAILURES: u32 = 5;
/// 받고 나서도 남겨 둘 디스크 공간.
const RESERVE: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub id: String,
    pub done: u64,
    pub total: u64,
    pub active: bool,
    pub detail: String,
}

/// 한 번에 하나만 받는다.
#[derive(Default)]
pub struct Downloads {
    state: Mutex<Option<(Progress, Cancel)>>,
}

impl Downloads {
    pub fn progress(&self) -> Option<Progress> {
        self.state.lock().unwrap().as_ref().map(|s| s.0.clone())
    }

    pub fn cancel(&self) {
        if let Some((_, cancel)) = &*self.state.lock().unwrap() {
            cancel.cancel();
        }
    }

    fn set(&self, change: impl FnOnce(&mut Progress)) {
        if let Some((progress, _)) = &mut *self.state.lock().unwrap() {
            change(progress);
        }
    }

    /// 이미 받는 중이면 `None`.
    pub fn begin(&self, model: &Model) -> Option<Cancel> {
        let mut state = self.state.lock().unwrap();
        if state.as_ref().is_some_and(|s| s.0.active) {
            return None;
        }
        let cancel = Cancel::default();
        let progress = Progress {
            id: model.id.into(),
            done: 0,
            total: model.size(),
            active: true,
            detail: "받는 중".into(),
        };
        *state = Some((progress, cancel.clone()));
        Some(cancel)
    }

    /// 블로킹이다. 다 받고 검증했으면 참.
    pub fn run(&self, model: &Model, dir: &Path, cancel: &Cancel) -> bool {
        log::info!("event=download_started item={}", model.id);
        let result = self.install(model, dir, cancel);
        let detail = match &result {
            Ok(()) => "완료".to_owned(),
            Err(_) if cancel.is_cancelled() => "취소함. 다시 받으면 이어집니다".to_owned(),
            Err(e) => format!("실패: {e}"),
        };
        log::info!(
            "event=download_finished item={} ok={} cancelled={}",
            model.id,
            result.is_ok(),
            cancel.is_cancelled()
        );
        self.set(|p| {
            p.active = false;
            p.detail = detail;
        });
        result.is_ok()
    }

    fn install(&self, model: &Model, dir: &Path, cancel: &Cancel) -> io::Result<()> {
        fs::create_dir_all(dir.join("models"))?;
        let mut before = 0;
        for file in model.files {
            if !file.resolve_path(dir).is_file() {
                fetch(file, dir, RESERVE, cancel, |done| {
                    self.set(|p| {
                        p.done = before + done;
                        p.detail = if done < file.size {
                            "받는 중"
                        } else {
                            "검사 중"
                        }
                        .into();
                    });
                })?;
            }
            before += file.size;
            self.set(|p| p.done = before);
        }
        if model.role.is_none() {
            let archives: Vec<PathBuf> = model.files.iter().map(|f| f.path(dir)).collect();
            unpack_runtime(model.id, &archives, dir)?;
        }
        Ok(())
    }
}

/// `.part`에 이어 받고, 크기와 해시가 맞을 때만 제 이름으로 바꾼다.
fn fetch(
    file: &RemoteFile,
    dir: &Path,
    reserve: u64,
    cancel: &Cancel,
    mut progress: impl FnMut(u64),
) -> io::Result<()> {
    let part = dir.join("models").join(format!("{}.part", file.name));
    let mut out = OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(&part)?;
    let mut have = out.metadata()?.len();
    if have > file.size {
        out.set_len(0)?;
        have = 0;
    }
    let space = rustix::fs::statvfs(dir)?;
    let free = space.f_bavail * space.f_frsize;
    let need = file.size - have + reserve;
    if free < need {
        return Err(io::Error::other(format!(
            "디스크 공간 부족 (필요 {}, 여유 {})",
            gb(need),
            gb(free)
        )));
    }
    let mut failures = 0;
    while have < file.size {
        progress(have);
        match receive(file, &mut out, &mut have, cancel, &mut progress) {
            Ok(true) => failures = 0,
            Ok(false) => failures += 1,
            Err(e) => return Err(e),
        }
        cancelled(cancel)?;
        if failures == MAX_FAILURES {
            return Err(io::Error::other(
                "서버에서 받지 못했습니다. 네트워크를 확인하세요",
            ));
        }
        for _ in 0..failures * 10 {
            cancelled(cancel)?;
            thread::sleep(Duration::from_millis(100));
        }
    }
    out.sync_all()?;
    progress(have);
    // 이어 받은 앞부분까지 확인해야 하므로 처음부터 다시 읽는다.
    if sha256(&mut out, cancel)? != file.sha256 {
        fs::remove_file(&part)?;
        return Err(io::Error::other(
            "받은 파일이 원본과 달라 지웠습니다. 다시 받으세요",
        ));
    }
    fs::rename(&part, file.path(dir))
}

/// 요청 한 번. 받은 것이 있으면 참. 디스크 오류와 다시 해도 소용없는 응답만 오류다.
fn receive(
    file: &RemoteFile,
    out: &mut File,
    have: &mut u64,
    cancel: &Cancel,
    progress: &mut impl FnMut(u64),
) -> io::Result<bool> {
    let agent = weft_core::backend::http::agent(REQUEST_LIMIT);
    let request = agent
        .get(file.url)
        .header("Accept-Encoding", "identity")
        .header("Range", format!("bytes={have}-"));
    let Ok(mut response) = request.call() else {
        return Ok(false);
    };
    match response.status().as_u16() {
        206 => {}
        // 범위를 무시한 서버는 처음부터 보낸다.
        200 => {
            out.set_len(0)?;
            *have = 0;
        }
        408 | 429 | 500..=599 => return Ok(false),
        status => return Err(io::Error::other(format!("서버가 거부했습니다 ({status})"))),
    }
    let from = *have;
    let mut body = response
        .body_mut()
        .with_config()
        .limit(file.size - from)
        .reader();
    let mut chunk = vec![0; 256 * 1024];
    while *have < file.size && !cancel.is_cancelled() {
        match body.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                out.write_all(&chunk[..n])?;
                *have += n as u64;
                progress(*have);
            }
        }
    }
    Ok(*have > from)
}

fn sha256(file: &mut File, cancel: &Cancel) -> io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut hasher = Sha256::new();
    let mut chunk = vec![0; 1024 * 1024];
    loop {
        cancelled(cancel)?;
        match file.read(&mut chunk)? {
            0 => return Ok(hex(&hasher.finalize())),
            n => hasher.update(&chunk[..n]),
        }
    }
}

fn cancelled(cancel: &Cancel) -> io::Result<()> {
    cancel.check().map_err(io::Error::other)
}

fn tar_program() -> &'static str {
    if Path::new("/usr/bin/tar").is_file() {
        "/usr/bin/tar"
    } else {
        "tar"
    }
}

fn unpack_runtime(id: &str, archives: &[PathBuf], dir: &Path) -> io::Result<()> {
    let target = dir.join("runtime").join(id);
    fs::create_dir_all(dir.join("runtime"))?;
    let temp = tempfile::tempdir_in(dir.join("runtime"))?;
    for archive in archives {
        let status = Command::new(tar_program())
            .arg("-xzf")
            .arg(archive)
            .args(["--strip-components", "1", "-C"])
            .arg(temp.path())
            .status()?;
        if !status.success() {
            return Err(io::Error::other("압축을 풀지 못했습니다"));
        }
    }
    if !temp.path().join("llama-server").is_file() {
        return Err(io::Error::other("압축을 풀지 못했습니다"));
    }
    if target.exists() {
        fs::remove_dir_all(&target)?;
    }
    fs::rename(temp.keep(), &target)?;
    for archive in archives {
        fs::remove_file(archive)?;
    }
    Ok(())
}

pub fn gb(bytes: u64) -> String {
    format!("{:.2} GB", bytes as f64 / 1e9)
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    use super::*;

    /// 받은 `Range`를 기록하고, 한 번에 `limit`바이트까지만 보내고 끊는 서버.
    fn serve(data: Vec<u8>, limit: usize, ranges: bool) -> (String, Arc<Mutex<Vec<usize>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let from = BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|l| !l.is_empty())
                    .find_map(|l| {
                        let l = l.to_lowercase();
                        l.strip_prefix("range: bytes=")?
                            .trim_end_matches('-')
                            .parse::<usize>()
                            .ok()
                    })
                    .unwrap();
                log.lock().unwrap().push(from);
                let (status, body) = if ranges {
                    ("206 Partial Content", &data[from..])
                } else {
                    ("200 OK", &data[..])
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body[..body.len().min(limit)]);
            }
        });
        (url, seen)
    }

    fn setup() -> (tempfile::TempDir, Vec<u8>, String) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("models")).unwrap();
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let hash = hex(&Sha256::digest(&data));
        (dir, data, hash)
    }

    #[test]
    fn resumes_after_a_drop_and_verifies() {
        let (dir, data, sha256) = setup();
        fs::write(dir.path().join("models/m.part"), &data[..300_000]).unwrap();
        let (url, seen) = serve(data.clone(), 400_000, true);
        let file = RemoteFile {
            name: "m",
            url: &url,
            size: data.len() as u64,
            sha256: &sha256,
        };
        fetch(&file, dir.path(), 0, &Cancel::default(), |_| {}).unwrap();
        assert_eq!(fs::read(file.path(dir.path())).unwrap(), data);
        assert_eq!(*seen.lock().unwrap(), [300_000, 700_000]);
        assert!(!dir.path().join("models/m.part").exists());
    }

    #[test]
    fn restarts_when_the_server_ignores_ranges() {
        let (dir, data, sha256) = setup();
        fs::write(dir.path().join("models/m.part"), [9; 10]).unwrap();
        let (url, _) = serve(data.clone(), usize::MAX, false);
        let file = RemoteFile {
            name: "m",
            url: &url,
            size: data.len() as u64,
            sha256: &sha256,
        };
        fetch(&file, dir.path(), 0, &Cancel::default(), |_| {}).unwrap();
        assert_eq!(fs::read(file.path(dir.path())).unwrap(), data);
    }

    #[test]
    fn wrong_hash_never_gets_the_final_name() {
        let (dir, data, _) = setup();
        let (url, _) = serve(data.clone(), usize::MAX, true);
        let file = RemoteFile {
            name: "m",
            url: &url,
            size: data.len() as u64,
            sha256: "00",
        };
        assert!(fetch(&file, dir.path(), 0, &Cancel::default(), |_| {}).is_err());
        assert_eq!(fs::read_dir(dir.path().join("models")).unwrap().count(), 0);
    }

    #[test]
    fn cancel_keeps_the_part_and_full_disk_sends_nothing() {
        let (dir, data, sha256) = setup();
        let (url, seen) = serve(data.clone(), usize::MAX, true);
        let file = RemoteFile {
            name: "m",
            url: &url,
            size: data.len() as u64,
            sha256: &sha256,
        };
        assert!(fetch(&file, dir.path(), u64::MAX / 2, &Cancel::default(), |_| {}).is_err());
        assert!(seen.lock().unwrap().is_empty());

        let cancel = Cancel::default();
        let stop = cancel.clone();
        let result = fetch(&file, dir.path(), 0, &cancel, move |done| {
            if done > 0 {
                stop.cancel();
            }
        });
        assert!(result.is_err());
        assert!(!file.path(dir.path()).exists());
        assert!(
            fs::metadata(dir.path().join("models/m.part"))
                .unwrap()
                .len()
                > 0
        );
    }

    #[test]
    fn catalog_is_well_formed() {
        for model in CATALOG {
            assert!(std::ptr::eq(find(model.id).unwrap(), model));
            for file in model.files {
                assert!(file.url.starts_with("https://") && file.url.ends_with(file.name));
                assert_eq!(file.sha256.len(), 64);
            }
        }
    }

    #[test]
    fn unpack_runtime_merges_multiple_archives_and_prefers_catalog_order() {
        let dir = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let models_dir = dir.path().join("models");
        fs::create_dir_all(&models_dir).unwrap();

        // 두 아카이브(본체 + CUDA 런타임 라이브러리)가 한 폴더로 합쳐지는지 확인한다.
        fs::create_dir_all(src.path().join("llama-b13678")).unwrap();
        fs::write(src.path().join("llama-b13678/llama-server"), "bin").unwrap();
        fs::create_dir_all(src.path().join("cudart-b13678")).unwrap();
        fs::write(src.path().join("cudart-b13678/libcudart.so.13"), "so").unwrap();

        let tar = tar_program();
        let a1 = models_dir.join("llama.tar.gz");
        let a2 = models_dir.join("cudart.tar.gz");
        assert!(
            Command::new(tar)
                .args(["-czf"])
                .arg(&a1)
                .args(["-C"])
                .arg(src.path())
                .arg("llama-b13678")
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new(tar)
                .args(["-czf"])
                .arg(&a2)
                .args(["-C"])
                .arg(src.path())
                .arg("cudart-b13678")
                .status()
                .unwrap()
                .success()
        );

        let runtimes: Vec<_> = CATALOG.iter().filter(|m| m.role.is_none()).collect();
        let first = runtimes[0];
        unpack_runtime(first.id, &[a1.clone(), a2.clone()], dir.path()).unwrap();
        assert!(!a1.exists() && !a2.exists());
        assert!(first.installed(dir.path()));
        assert!(
            dir.path()
                .join("runtime")
                .join(first.id)
                .join("libcudart.so.13")
                .is_file()
        );
        assert_eq!(
            llama_server(dir.path(), None),
            Some(runtime_program_for(dir.path(), first.id))
        );
        assert_eq!(active_runtime_id(dir.path(), None), Some(first.id));

        // 다른 런타임이 함께 있어도 기본은 카탈로그 앞쪽이 우선하고, 직접 고르면 그쪽을 쓴다.
        if let Some(second) = runtimes.get(1) {
            let other = runtime_program_for(dir.path(), second.id);
            fs::create_dir_all(other.parent().unwrap()).unwrap();
            fs::write(&other, "bin").unwrap();
            assert!(second.installed(dir.path()));
            assert_eq!(
                llama_server(dir.path(), None),
                Some(runtime_program_for(dir.path(), first.id))
            );
            assert_eq!(
                llama_server(dir.path(), Some(second.id)),
                Some(other.clone())
            );
            assert_eq!(
                active_runtime_id(dir.path(), Some(second.id)),
                Some(second.id)
            );
            fs::remove_dir_all(dir.path().join("runtime").join(first.id)).unwrap();
            assert!(!first.installed(dir.path()));
            assert_eq!(llama_server(dir.path(), None), Some(other));
        }
    }

    #[test]
    fn shared_models_dir_follows_precedence_and_validates_xdg() {
        use std::ffi::OsStr;
        let home = Some(PathBuf::from("/home/alice"));
        assert_eq!(
            shared_models_dir_with(
                Some(OsStr::new("/custom/models")),
                Some(OsStr::new("/xdg")),
                home.clone()
            ),
            Some(PathBuf::from("/custom/models"))
        );
        // 빈 WEFT_MODELS_DIR은 무시하고 절대 경로 XDG_DATA_HOME으로 내려간다.
        assert_eq!(
            shared_models_dir_with(Some(OsStr::new("")), Some(OsStr::new("/xdg")), home.clone()),
            Some(PathBuf::from("/xdg/weft/models"))
        );
        // 상대 경로 XDG_DATA_HOME은 사양상 무시하고 HOME 기본 경로를 쓴다.
        assert_eq!(
            shared_models_dir_with(None, Some(OsStr::new("relative/xdg")), home.clone()),
            Some(PathBuf::from("/home/alice/.local/share/weft/models"))
        );
        assert_eq!(
            shared_models_dir_with(None, Some(OsStr::new("")), home),
            Some(PathBuf::from("/home/alice/.local/share/weft/models"))
        );
        assert_eq!(shared_models_dir_with(None, None, None), None);
    }

    #[test]
    fn resolve_path_uses_shared_models_dir_when_local_missing() {
        let local_dir = tempfile::tempdir().unwrap();
        let shared_dir = tempfile::tempdir().unwrap();
        let file = RemoteFile {
            name: "shared-demo.gguf",
            url: "",
            size: 1,
            sha256: "",
        };
        let target = shared_dir.path().join(file.name);
        fs::write(&target, b"g").unwrap();
        assert_eq!(
            file.resolve_path_with_shared(local_dir.path(), Some(shared_dir.path())),
            target
        );
        let local_file = file.path(local_dir.path());
        fs::create_dir_all(local_file.parent().unwrap()).unwrap();
        fs::write(&local_file, b"l").unwrap();
        assert_eq!(
            file.resolve_path_with_shared(local_dir.path(), Some(shared_dir.path())),
            local_file
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_path_follows_symlink_in_shared_models_dir() {
        let local_dir = tempfile::tempdir().unwrap();
        let shared_dir = tempfile::tempdir().unwrap();
        let legacy_dir = tempfile::tempdir().unwrap();
        let file = RemoteFile {
            name: "cohere-demo.gguf",
            url: "",
            size: 1,
            sha256: "",
        };
        let legacy_file = legacy_dir.path().join(file.name);
        fs::write(&legacy_file, b"legacy").unwrap();
        let link = shared_dir.path().join(file.name);
        std::os::unix::fs::symlink(&legacy_file, &link).unwrap();
        assert_eq!(
            file.resolve_path_with_shared(local_dir.path(), Some(shared_dir.path())),
            link
        );
        assert_eq!(fs::read(&link).unwrap(), b"legacy");
    }
}
