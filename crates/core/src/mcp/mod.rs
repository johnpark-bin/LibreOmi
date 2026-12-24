//! 폰이 여는 읽기 전용 MCP 서버. 스펙: docs/specs/mcp.md.

mod http;
mod rpc;
mod tools;

use std::{
    io::{self, PipeWriter},
    net::{IpAddr, SocketAddr, TcpListener},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::{
    model::new_id,
    platform::{PlatformError, PlatformResult, SecretStore},
    store::{Store, StoreError},
};

/// `SecretStore`에 두는 이름. 값은 토큰이 아니라 그 SHA-256이다.
const TOKEN_HASH: &str = "mcp_token_hash";

#[derive(Debug, thiserror::Error)]
pub enum McpError {
    /// Tailscale의 주소가 아니다. 다른 망에 열지 않는다.
    #[error("not a tailnet address")]
    NotTailnet,
    /// 주소가 사라졌거나(`AddrNotAvailable`) 포트를 다른 앱이 쓴다(`AddrInUse`).
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Platform(#[from] PlatformError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpStatus {
    /// 열려 있는 주소. 꺼져 있으면 `None`.
    pub address: Option<SocketAddr>,
    pub has_token: bool,
}

/// 켜고 끄기와 토큰. 함수는 모두 동기이고 어느 스레드에서 불러도 된다.
pub struct Mcp {
    database: PathBuf,
    secrets: Arc<dyn SecretStore>,
    running: Mutex<Option<Running>>,
}

struct Running {
    address: SocketAddr,
    shared: Arc<Shared>,
    /// 닫으면 수신 스레드가 깨어나 끝난다.
    wake: PipeWriter,
    listener: thread::JoinHandle<()>,
}

/// 연결 스레드들이 함께 보는 것.
struct Shared {
    address: IpAddr,
    store: Mutex<Store>,
    secrets: Arc<dyn SecretStore>,
    stopped: AtomicBool,
}

impl Mcp {
    /// `database`는 엔진이 이미 연 `libreomi.db`다. 켤 때 읽기 전용으로 따로 연다.
    pub fn new(database: PathBuf, secrets: Arc<dyn SecretStore>) -> Self {
        Self {
            database,
            secrets,
            running: Mutex::new(None),
        }
    }

    /// tailnet 주소에 연다. 이미 그 주소에 열려 있으면 그대로 두고, 다른 주소면 옮긴다. 포트 0은
    /// 빈 포트를 고른다. loopback은 이 기기 밖에서 닿지 않아 시험용으로 받는다.
    pub fn start(&self, address: SocketAddr) -> Result<SocketAddr, McpError> {
        if !is_tailnet(address.ip()) && !address.ip().is_loopback() {
            return Err(McpError::NotTailnet);
        }
        let mut running = lock(&self.running);
        if let Some(current) = &*running
            && current.address == address
            && !current.listener.is_finished()
        {
            return Ok(address);
        }
        close(running.take());

        let shared = Arc::new(Shared {
            address: address.ip(),
            store: Mutex::new(Store::open_read_only(&self.database)?),
            secrets: self.secrets.clone(),
            stopped: AtomicBool::new(false),
        });
        let socket = TcpListener::bind(address)?;
        socket.set_nonblocking(true)?;
        let address = socket.local_addr()?;
        let (woken, wake) = io::pipe()?;
        let listener = thread::Builder::new().name("mcp".into()).spawn({
            let shared = shared.clone();
            move || http::listen(&socket, &woken, &shared)
        })?;
        *running = Some(Running {
            address,
            shared,
            wake,
            listener,
        });
        log::info!("event=mcp_started");
        Ok(address)
    }

    /// 돌아오면 포트가 닫혀 있다. 이미 받은 연결은 새 요청을 처리하지 않는다.
    pub fn stop(&self) {
        close(lock(&self.running).take());
    }

    pub fn status(&self) -> Result<McpStatus, McpError> {
        let address = lock(&self.running)
            .as_ref()
            .filter(|r| !r.listener.is_finished())
            .map(|r| r.address);
        Ok(McpStatus {
            address,
            has_token: self.secrets.get(TOKEN_HASH)?.is_some(),
        })
    }

    /// 난수 244비트. 돌려준 값은 다시 볼 수 없다. 토큰은 하나이고 앞의 것은 바로 쓸 수 없게 된다.
    pub fn issue_token(&self) -> Result<String, McpError> {
        let token = format!("{}{}", new_id(), new_id()).replace('-', "");
        self.secrets.set(TOKEN_HASH, &hash(&token))?;
        log::info!("event=mcp_token_issued");
        Ok(token)
    }

    /// 다음 요청부터 거절된다.
    pub fn revoke_token(&self) -> Result<(), McpError> {
        self.secrets.set(TOKEN_HASH, "")?;
        log::info!("event=mcp_token_revoked");
        Ok(())
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Shared {
    fn authorize(&self, token: &str) -> PlatformResult<bool> {
        let stored = self.secrets.get(TOKEN_HASH)?.unwrap_or_default();
        Ok(stored.as_bytes().ct_eq(hash(token).as_bytes()).into())
    }

    /// 망의 규칙이 어긋나 tailnet 밖의 패킷이 이 주소로 들어와도 받지 않는다.
    fn accepts_peer(&self, peer: IpAddr) -> bool {
        is_tailnet(peer) || (self.address.is_loopback() && peer.is_loopback())
    }
}

fn close(running: Option<Running>) {
    let Some(running) = running else { return };
    running.shared.stopped.store(true, Ordering::Relaxed);
    drop(running.wake);
    // 수신 스레드가 패닉했어도 소켓은 닫혔다.
    let _ = running.listener.join();
    log::info!("event=mcp_stopped");
}

/// 연결은 읽기만 하므로 잠금을 쥔 채 패닉한 스레드가 있어도 이어서 쓴다.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tailscale이 나눠 주는 범위. IPv4는 통신사도 쓰는 CGNAT 범위라서, 주소를 VPN 인터페이스에서 고르는
/// 일은 플랫폼이 한다.
fn is_tailnet(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64,
        IpAddr::V6(ip) => ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

fn hash(token: &str) -> String {
    Sha256::digest(token)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_tailscale_ranges_are_tailnet() {
        for (ip, expected) in [
            ("100.64.0.0", true),
            ("100.127.255.255", true),
            ("100.63.255.255", false),
            ("100.128.0.0", false),
            ("192.168.0.2", false),
            ("0.0.0.0", false),
            ("127.0.0.1", false),
            ("fd7a:115c:a1e0::1", true),
            ("fd7a:115c:a1e1::1", false),
            ("::", false),
        ] {
            assert_eq!(is_tailnet(ip.parse().unwrap()), expected, "{ip}");
        }
    }
}
