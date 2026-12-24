//! 내려받는 파일 목록과 내려받기. 주소와 해시의 출처는 docs/13-model-selection.md §7.2다.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    thread,
    time::Duration,
};

use libreomi_core::backend::Cancel;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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

pub const RUNTIME: &str = "llama.cpp-b13678";

pub static CATALOG: &[Model] = &[
    Model {
        id: RUNTIME,
        name: "llama.cpp b13678",
        note: "이 Mac에서 모델을 돌리는 프로그램. 내려받는 모델에 필요합니다",
        role: None,
        files: &[RemoteFile {
            name: "llama-b13678-bin-macos-arm64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-macos-arm64.tar.gz",
            size: 17_906_539,
            sha256: "5c14ab308d839fd1ae14aa9a81704d376faac7eb34a2a1b7e2a4e79b928332c0",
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
        note: "글이 이 Mac 밖으로 나가지 않습니다",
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
        note: "글이 이 Mac 밖으로 나가지 않습니다. 메모리가 모자랄 때 씁니다",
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
        note: "이 Mac의 Claude Code에 맡깁니다. 글을 Anthropic으로 보냅니다",
        role: Some(Role::Llm),
        files: &[],
    },
    Model {
        id: "claude-sonnet",
        name: "Claude Sonnet",
        note: "이 Mac의 Claude Code에 맡깁니다. 글을 Anthropic으로 보냅니다",
        role: Some(Role::Llm),
        files: &[],
    },
    Model {
        id: "codex",
        name: "OpenAI GPT-6 Luna",
        note: "이 Mac의 Codex에 맡깁니다. 글을 OpenAI로 보냅니다",
        role: Some(Role::Llm),
        files: &[],
    },
    Model {
        id: "antigravity",
        name: "Gemini Helium",
        note: "이 Mac의 Antigravity에 맡깁니다. 글을 Google로 보냅니다",
        role: Some(Role::Llm),
        files: &[],
    },
];

pub fn find(id: &str) -> Option<&'static Model> {
    CATALOG.iter().find(|m| m.id == id)
}

/// 받아 둔 런타임의 실행 파일 자리.
pub fn runtime_program(dir: &Path) -> PathBuf {
    dir.join("runtime").join(RUNTIME).join("llama-server")
}

/// 받아 둔 런타임이 먼저다. launchd의 `PATH`에는 Homebrew가 없어 위치를 직접 본다.
pub fn llama_server(dir: &Path) -> Option<PathBuf> {
    [
        runtime_program(dir),
        "/opt/homebrew/bin/llama-server".into(),
        "/usr/local/bin/llama-server".into(),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

impl RemoteFile<'_> {
    pub fn path(&self, dir: &Path) -> PathBuf {
        dir.join("models").join(self.name)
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
            None => runtime_program(dir).is_file(),
            Some(_) => self.files.iter().all(|f| f.path(dir).is_file()),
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
            if !file.path(dir).is_file() {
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
            unpack_runtime(&model.files[0].path(dir), dir)?;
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
    let agent = libreomi_core::backend::http::agent(REQUEST_LIMIT);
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

fn unpack_runtime(archive: &Path, dir: &Path) -> io::Result<()> {
    let target = dir.join("runtime").join(RUNTIME);
    fs::create_dir_all(dir.join("runtime"))?;
    let temp = tempfile::tempdir_in(dir.join("runtime"))?;
    let status = Command::new("/usr/bin/tar")
        .arg("-xzf")
        .arg(archive)
        .args(["--strip-components", "1", "-C"])
        .arg(temp.path())
        .status()?;
    if !status.success() || !temp.path().join("llama-server").is_file() {
        return Err(io::Error::other("압축을 풀지 못했습니다"));
    }
    if target.exists() {
        fs::remove_dir_all(&target)?;
    }
    fs::rename(temp.keep(), &target)?;
    fs::remove_file(archive)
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
}
