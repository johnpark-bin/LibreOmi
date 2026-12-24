//! TUI가 서비스에 붙는 길. 0700 폴더 안의 유닉스 소켓에 JSON 한 줄씩 주고받는다.
//! 파일 권한이 인증이므로 네트워크에는 열지 않는다.

use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    net::SocketAddr,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::{Arc, atomic::Ordering},
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{
    Service, acp,
    config::Config,
    infer::RoleStatus,
    logs,
    models::{self, CATALOG, Progress, Role},
    queue::Status,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Status,
    Listen(SocketAddr),
    /// 받아 줄 Tailscale 로그인. 비우면 확인하지 않는다.
    Users(Vec<String>),
    /// 브라우저 관리 화면을 열거나 닫는다.
    Web(bool),
    Download(String),
    CancelDownload,
    /// 고른 모델을 다시 고르면 끈다.
    ToggleModel(String),
    IssueToken(String),
    RevokeToken(String),
    RemoveJob(String),
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Reply {
    pub snapshot: Option<Snapshot>,
    /// 방금 만든 토큰. 여기서 한 번만 나간다.
    pub token: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: String,
    pub config: Config,
    pub listen_error: Option<String>,
    pub runtime: Option<String>,
    pub stt: RoleStatus,
    pub llm: RoleStatus,
    pub live: usize,
    pub models: Vec<ModelRow>,
    pub download: Option<Progress>,
    /// `config.tokens`와 같은 순서의 마지막 요청 시각.
    pub last_seen: Vec<Option<i64>>,
    pub jobs: Vec<JobRow>,
    pub logs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRow {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub role: Option<Role>,
    pub installed: bool,
}

/// 전사 내용은 싣지 않는다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRow {
    pub id: String,
    pub status: Status,
    pub progress: f32,
    pub created_at: i64,
    pub error: Option<String>,
}

impl Service {
    pub fn snapshot(&self) -> Snapshot {
        let config = self.store.get();
        let dir = &self.store.dir;
        let last_seen = self.last_seen.lock().unwrap();
        Snapshot {
            version: env!("CARGO_PKG_VERSION").into(),
            listen_error: self.listen_error.lock().unwrap().clone(),
            runtime: models::llama_server(dir).map(|p| p.display().to_string()),
            stt: self.infer.status(Role::Stt),
            llm: self.infer.status(Role::Llm),
            live: self.live.load(Ordering::Relaxed),
            models: CATALOG
                .iter()
                .map(|m| ModelRow {
                    id: m.id.into(),
                    name: m.name.into(),
                    size: m.size(),
                    role: m.role,
                    installed: m.installed(dir),
                })
                .collect(),
            download: self.downloads.progress(),
            last_seen: config
                .tokens
                .iter()
                .map(|t| last_seen.get(&t.hash).copied())
                .collect(),
            jobs: self
                .queue
                .list()
                .into_iter()
                .map(|j| JobRow {
                    id: j.id,
                    status: j.status,
                    progress: j.progress,
                    created_at: j.created_at,
                    error: j.error.map(|e| e.code),
                })
                .collect(),
            logs: logs::recent(),
            config,
        }
    }

    pub fn execute(self: &Arc<Self>, command: Command) -> Reply {
        let mut token = None;
        let result = match command {
            Command::Status => Ok(()),
            Command::Listen(addr) => self.reach(|c| c.listen = addr),
            Command::Users(users) => self.reach(|c| {
                c.web &= !users.is_empty();
                c.users = users;
            }),
            Command::Web(on) => self.reach(|c| c.web = on),
            Command::Download(id) => self.download(&id),
            Command::CancelDownload => {
                self.downloads.cancel();
                Ok(())
            }
            Command::ToggleModel(id) => self.toggle(&id),
            Command::IssueToken(name) => self.store.issue_token(&name).map(|t| token = Some(t)),
            Command::RevokeToken(hash) => self.store.revoke_token(&hash),
            Command::RemoveJob(id) => self.queue.remove(&id),
        };
        Reply {
            snapshot: Some(self.snapshot()),
            token,
            error: result.err().map(|e| e.to_string()),
        }
    }

    /// 사용자 확인을 켠 채 다른 기기에 여는 조합은 모든 요청을 막으므로 저장하지 않는다.
    fn reach(&self, change: impl FnOnce(&mut Config)) -> io::Result<()> {
        let mut next = self.store.get();
        change(&mut next);
        if !next.users.is_empty() && !next.listen.ip().is_loopback() {
            return Err(io::Error::other(
                "Tailscale 사용자를 확인하려면 주소가 127.0.0.1이어야 한다",
            ));
        }
        if next.web && next.users.is_empty() {
            return Err(io::Error::other("먼저 u로 Tailscale 사용자를 적는다"));
        }
        self.store.update(|c| {
            c.listen = next.listen;
            c.users = next.users;
            c.web = next.web;
        })
    }

    fn toggle(&self, id: &str) -> io::Result<()> {
        let model = models::find(id).ok_or(io::Error::other("모르는 모델"))?;
        if !model.installed(&self.store.dir) {
            return Err(io::Error::other("먼저 내려받는다"));
        }
        let Some(role) = model.role else {
            return Ok(());
        };
        self.store.update(|c| {
            let slot = selected(c, role);
            *slot = if slot.as_deref() == Some(id) {
                None
            } else {
                Some(id.into())
            };
        })
    }

    fn download(self: &Arc<Self>, id: &str) -> io::Result<()> {
        let model = models::find(id).ok_or(io::Error::other("모르는 모델"))?;
        if let Some(agent) = acp::find(id) {
            let todo = agent.missing(&self.store.dir);
            return Err(io::Error::other(todo.unwrap_or("이미 설치됨".into())));
        }
        let cancel = self
            .downloads
            .begin(model)
            .ok_or(io::Error::other("다른 것을 받는 중이다"))?;
        let service = self.clone();
        thread::spawn(move || {
            if !service.downloads.run(model, &service.store.dir, &cancel) {
                return;
            }
            // 처음 받은 모델은 바로 쓴다. 이미 고른 것이 있으면 바꾸지 않는다.
            if let Some(role) = model.role
                && let Err(e) = service.store.update(|c| {
                    selected(c, role).get_or_insert_with(|| model.id.into());
                })
            {
                log::error!("event=config_save_failed error=\"{e}\"");
            }
        });
        Ok(())
    }

    /// 관리 소켓을 연다. 같은 폴더의 다른 서비스가 없다는 것은 잠금 파일로 확인한 뒤다.
    pub fn open_admin(self: &Arc<Self>) -> io::Result<()> {
        let path = self.store.dir.join(SOCKET);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let service = self.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let service = service.clone();
                thread::spawn(move || {
                    let _ = service.answer(stream);
                });
            }
        });
        Ok(())
    }

    fn answer(self: &Arc<Self>, mut stream: UnixStream) -> io::Result<()> {
        for line in BufReader::new(stream.try_clone()?).lines() {
            let reply = match serde_json::from_str(&line?) {
                Ok(command) => self.execute(command),
                Err(e) => Reply {
                    error: Some(format!("서비스가 모르는 명령: {e}")),
                    ..Reply::default()
                },
            };
            writeln!(stream, "{}", serde_json::to_string(&reply)?)?;
        }
        Ok(())
    }
}

const SOCKET: &str = "admin.sock";

fn selected(config: &mut Config, role: Role) -> &mut Option<String> {
    match role {
        Role::Stt => &mut config.stt_model,
        Role::Llm => &mut config.llm_model,
    }
}

/// 요청마다 새로 연결한다. 서비스가 다시 떠도 따로 이을 것이 없다.
pub fn request(dir: &Path, command: &Command) -> io::Result<Reply> {
    let mut stream = UnixStream::connect(dir.join(SOCKET))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    writeln!(stream, "{}", serde_json::to_string(command)?)?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}
