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
    time::{Duration, Instant},
};

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::{
    model::new_id,
    platform::{PlatformResult, SecretStore},
    store::{Store, StoreError},
};

/// 클라이언트의 설정에 적히므로 고정한다. 자체 서버의 7443과 겹치지 않는다.
pub const PORT: u16 = 7444;

/// `SecretStore`에 두는 이름. 값은 토큰이 아니라 그 SHA-256이다.
const TOKEN_HASH: &str = "mcp_token_hash";

/// 도구 호출 하나가 저장소를 읽는 시한. 다른 호출은 그동안 줄을 선다.
const QUERY_TIME: Duration = Duration::from_secs(10);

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpStatus {
    /// 열려 있는 주소. 꺼져 있으면 `None`.
    pub address: Option<SocketAddr>,
    pub has_token: bool,
}

impl McpStatus {
    /// 클라이언트에 넣을 주소.
    pub fn url(&self) -> Option<String> {
        self.address.map(|at| format!("http://{at}{}", http::PATH))
    }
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
    limits: Arc<Limits>,
    query_time: Duration,
}

/// 저장소가 쿼리를 하는 동안 들여다보는 것.
#[derive(Default)]
struct Limits {
    stopped: AtomicBool,
    deadline: Mutex<Option<Instant>>,
}

impl Limits {
    fn exceeded(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
            || lock(&self.deadline).is_some_and(|at| Instant::now() >= at)
    }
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

        let store = Store::open_read_only(&self.database)?;
        let shared = Shared::new(address.ip(), store, self.secrets.clone(), QUERY_TIME)?;
        let socket = TcpListener::bind(address)?;
        socket.set_nonblocking(true)?;
        let address = socket.local_addr()?;
        *running = Some(Running::spawn(address, socket, shared)?);
        log::info!("event=mcp_started");
        Ok(address)
    }

    /// 돌아오면 포트가 닫혀 있다. 이미 받은 연결은 새 요청을 처리하지 않는다.
    pub fn stop(&self) {
        close(lock(&self.running).take());
    }

    pub fn status(&self) -> PlatformResult<McpStatus> {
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
    pub fn issue_token(&self) -> PlatformResult<String> {
        let token = format!("{}{}", new_id(), new_id()).replace('-', "");
        self.secrets.set(TOKEN_HASH, &hash(&token))?;
        log::info!("event=mcp_token_issued");
        Ok(token)
    }

    /// 다음 요청부터 거절된다.
    pub fn revoke_token(&self) -> PlatformResult<()> {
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

impl Running {
    fn spawn(address: SocketAddr, socket: TcpListener, shared: Arc<Shared>) -> io::Result<Self> {
        let (woken, wake) = io::pipe()?;
        let listener = thread::Builder::new().name("mcp".into()).spawn({
            let shared = shared.clone();
            move || http::listen(&socket, &woken, &shared)
        })?;
        Ok(Self {
            address,
            shared,
            wake,
            listener,
        })
    }
}

impl Shared {
    fn new(
        address: IpAddr,
        mut store: Store,
        secrets: Arc<dyn SecretStore>,
        query_time: Duration,
    ) -> Result<Arc<Self>, StoreError> {
        let limits = Arc::new(Limits::default());
        store.interrupt_when({
            let limits = limits.clone();
            move || limits.exceeded()
        })?;
        Ok(Arc::new(Self {
            address,
            store: Mutex::new(store),
            secrets,
            limits,
            query_time,
        }))
    }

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
    running.shared.limits.stopped.store(true, Ordering::Relaxed);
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
    use std::{
        io::{Read, Write},
        net::{TcpStream, UdpSocket},
        os::fd::OwnedFd,
    };

    use serde_json::json;

    use super::*;
    use crate::model::{Conversation, Segment};

    /// 정한 횟수만큼 읽힌 뒤 토큰이 폐기된 것처럼 군다.
    struct Secrets {
        hash: Mutex<Option<String>>,
        reads_left: Mutex<usize>,
    }

    impl SecretStore for Secrets {
        fn get(&self, _: &str) -> PlatformResult<Option<String>> {
            let mut left = lock(&self.reads_left);
            if *left == 0 {
                return Ok(None);
            }
            *left -= 1;
            Ok(lock(&self.hash).clone())
        }
        fn set(&self, _: &str, value: &str) -> PlatformResult<()> {
            *lock(&self.hash) = (!value.is_empty()).then(|| value.to_owned());
            Ok(())
        }
    }

    fn conversation(id: usize) -> Conversation {
        let segment = Segment {
            text: "비밀 이야기".into(),
            speaker_id: 0,
            start: 0.0,
            end: 1.0,
            is_user: false,
            start_at: None,
            end_at: None,
            raw_text: None,
            user_edited: false,
        };
        Conversation {
            id: id.to_string(),
            created_at: id as i64,
            title: String::new(),
            summary: String::new(),
            segments: vec![segment; 20],
            source: None,
            stt_backend: None,
            llm_backend: None,
            topics: vec![],
            fragment: false,
            speaker_names: Default::default(),
        }
    }

    fn mcp(reads: usize) -> (Mcp, String, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("a.db");
        let mut store = Store::open(&database).unwrap();
        store
            .transaction(|s| (0..500).try_for_each(|i| s.save_conversation(&conversation(i))))
            .unwrap();
        let secrets = Arc::new(Secrets {
            hash: Mutex::new(None),
            reads_left: Mutex::new(reads),
        });
        let mcp = Mcp::new(database, secrets);
        let token = mcp.issue_token().unwrap();
        mcp.start(loopback()).unwrap();
        (mcp, token, dir)
    }

    fn loopback() -> SocketAddr {
        "127.0.0.1:0".parse().unwrap()
    }

    fn address(mcp: &Mcp) -> SocketAddr {
        lock(&mcp.running).as_ref().unwrap().address
    }

    /// 답 전체. 답 없이 닫히면 비어 있다.
    fn search(address: SocketAddr, token: &str, query: &str) -> String {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "search_conversations", "arguments": { "query": query } } })
        .to_string();
        let mut stream = TcpStream::connect(address).unwrap();
        write!(
            stream,
            "POST /mcp HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nMCP-Protocol-Version: 2025-06-18\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
        reply
    }

    /// OS가 수신 소켓을 닫은 것처럼, 받을 수 없는 소켓으로 바꿔 놓는다. Linux는 소켓을 강제로 닫을 때 자고
    /// 있는 `poll`을 깨우므로(`tcp_abort`) 여기서도 깨어나는 경우만 본다.
    #[test]
    fn a_dead_listener_reads_as_off_and_can_be_started_again() {
        let (mcp, token, _dir) = mcp(usize::MAX);
        let at = address(&mcp);
        let old = lock(&mcp.running).take().unwrap();
        let shared = old.shared.clone();
        close(Some(old));
        let broken = UdpSocket::bind(loopback()).unwrap();
        broken.send_to(b"x", broken.local_addr().unwrap()).unwrap();
        let broken = TcpListener::from(OwnedFd::from(broken));
        *lock(&mcp.running) = Some(Running::spawn(at, broken, shared).unwrap());

        let deadline = Instant::now() + Duration::from_secs(5);
        while mcp.status().unwrap().address.is_some() {
            assert!(Instant::now() < deadline, "the listener never gave up");
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(mcp.start(at).unwrap(), at);
        assert!(search(at, &token, "비밀").starts_with("HTTP/1.1 200"));
    }

    /// 헤더에서, 저장소를 얻은 뒤, 답을 쓰기 직전에 본다. 어느 사이에 폐기돼도 내보내지 않는다.
    #[test]
    fn a_token_revoked_midway_gets_no_data() {
        for reads in 0..3 {
            let (mcp, token, _dir) = mcp(reads);
            let reply = search(address(&mcp), &token, "비밀");
            assert!(reply.starts_with("HTTP/1.1 401"), "{reads}: {reply}");
            assert!(!reply.contains("비밀"), "{reads}: {reply}");
        }
        let (mcp, token, _dir) = mcp(3);
        assert!(search(address(&mcp), &token, "비밀").contains("비밀"));
    }

    #[test]
    fn requests_waiting_for_the_store_do_not_outlive_stop_or_revoke() {
        for stop in [true, false] {
            let (mcp, token, _dir) = mcp(usize::MAX);
            let at = address(&mcp);
            let shared = lock(&mcp.running).as_ref().unwrap().shared.clone();
            let busy = lock(&shared.store);
            let waiting = thread::spawn(move || search(at, &token, "비밀"));
            thread::sleep(Duration::from_millis(300));
            if stop {
                mcp.stop();
            } else {
                mcp.revoke_token().unwrap();
            }
            drop(busy);
            let reply = waiting.join().unwrap();
            let expected = if stop { "" } else { "HTTP/1.1 401" };
            assert!(reply.starts_with(expected), "{reply}");
            assert!(!stop || reply.is_empty(), "{reply}");
        }
    }

    #[test]
    fn a_slow_search_is_cut_short_with_advice() {
        let (mcp, token, _dir) = mcp(usize::MAX);
        let old = lock(&mcp.running).take().unwrap();
        close(Some(old));
        let store = Store::open_read_only(&mcp.database).unwrap();
        let ip = loopback().ip();
        let shared = Shared::new(ip, store, mcp.secrets.clone(), Duration::ZERO).unwrap();
        let socket = TcpListener::bind(loopback()).unwrap();
        socket.set_nonblocking(true).unwrap();
        let at = socket.local_addr().unwrap();
        *lock(&mcp.running) = Some(Running::spawn(at, socket, shared).unwrap());
        let reply = search(at, &token, "없는말");
        assert!(reply.contains("took too long"), "{reply}");
        assert!(reply.contains(r#""isError":true"#), "{reply}");
    }

    #[test]
    fn stopping_interrupts_a_running_query() {
        let (mcp, _, _dir) = mcp(usize::MAX);
        let shared = lock(&mcp.running).as_ref().unwrap().shared.clone();
        let find = || {
            lock(&shared.store).find_conversations(&["없는말".into()], 0, (i64::MAX, ""), 9, None)
        };
        assert!(find().is_ok());
        mcp.stop();
        assert!(find().unwrap_err().is_interrupted());
    }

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
