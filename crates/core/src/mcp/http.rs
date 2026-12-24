//! 수신과 HTTP. 헤더 해석은 `httparse`에 맡기고, 요청 하나를 받아 답하고 닫는 것만 한다.

use std::{
    io::{self, PipeReader, Read, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Weak, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};

use rustix::{
    event::{PollFd, PollFlags, poll},
    io::Errno,
};
use serde_json::Value;

use super::{Shared, lock, rpc};

const MAX_CONNECTIONS: usize = 36;
/// 상대 주소 하나가 쥘 수 있는 연결. 토큰 없는 기기 하나가 자리를 다 차지하지 못하게 한다. 클라이언트가
/// 도구 여럿을 나란히 부를 만큼은 남긴다.
const MAX_PER_PEER: usize = 12;
pub(super) const PATH: &str = "/mcp";
const MAX_HEAD: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_BODY: usize = 64 * 1024;
/// 헤더와 본문을 다 받을 때까지. 한 바이트씩 보내도 늘어나지 않는다.
const READ_TIME: Duration = Duration::from_secs(10);
const WRITE_TIME: Duration = Duration::from_secs(30);

/// 상태 코드와 본문. 본문이 없는 답은 HTTP 단계에서 거절했거나 알림을 받은 것이다.
pub(super) struct Reply(pub u16, pub Option<Value>);

/// `woken`의 반대쪽이 닫힐 때까지 받는다. 돌아오면 부른 쪽이 `socket`을 닫는다.
pub(super) fn listen(socket: &TcpListener, woken: &PipeReader, shared: &Arc<Shared>) {
    let mut open = Vec::new();
    loop {
        // 주기적으로 깨어나 확인하면 폰이 잠들지 못한다. 연결이나 종료가 올 때까지 잔다.
        let mut fds = [
            PollFd::new(socket, PollFlags::IN),
            PollFd::new(woken, PollFlags::IN),
        ];
        match poll(&mut fds, None) {
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(_) => return,
        }
        if !fds[1].revents().is_empty() {
            return;
        }
        let (stream, peer) = match socket.accept() {
            Ok(accepted) => accepted,
            Err(e) => {
                match Errno::from_io_error(&e) {
                    Some(Errno::AGAIN | Errno::INTR | Errno::CONNABORTED) => {}
                    // 연결이 대기열에 남아 `poll`이 바로 돌아온다. 헛돌지 않게 쉰다.
                    Some(Errno::MFILE | Errno::NFILE | Errno::NOBUFS | Errno::NOMEM) => {
                        thread::sleep(Duration::from_millis(100));
                    }
                    // Android는 주소가 사라지면 수신 소켓을 닫는다. 끝내야 꺼진 것으로 보이고 다시 켤 수 있다.
                    _ => {
                        log::warn!("event=mcp_listener_failed kind={:?}", e.kind());
                        return;
                    }
                }
                continue;
            }
        };
        if !shared.accepts_peer(peer.ip()) {
            continue;
        }
        let Some(slot) = take_slot(&mut open, peer.ip()) else {
            continue;
        };
        let shared = shared.clone();
        // 스레드를 만들지 못하면 연결이 닫힌다. 클라이언트가 다시 시도한다.
        let _ = thread::Builder::new()
            .name("mcp-request".into())
            .spawn(move || {
                let _slot = slot;
                // 끊긴 연결에는 답할 곳이 없다.
                let _ = serve(stream, &shared);
            });
    }
}

/// 연결 스레드가 쥐고 있는 동안만 자리로 센다. 자리가 없으면 `None`.
fn take_slot(open: &mut Vec<(IpAddr, Weak<()>)>, peer: IpAddr) -> Option<Arc<()>> {
    open.retain(|(_, slot)| slot.strong_count() > 0);
    let same = open.iter().filter(|(ip, _)| *ip == peer).count();
    if open.len() >= MAX_CONNECTIONS || same >= MAX_PER_PEER {
        return None;
    }
    let slot = Arc::new(());
    open.push((peer, Arc::downgrade(&slot)));
    Some(slot)
}

fn serve(stream: TcpStream, shared: &Shared) -> io::Result<()> {
    // macOS에서는 받은 소켓이 수신 소켓의 논블로킹을 물려받는다.
    stream.set_nonblocking(false)?;
    let mut input = Timed::new(&stream, READ_TIME);
    let reply = match read_request(&mut input, shared).and_then(|r| answer(&r, shared)) {
        Ok(reply) => reply,
        Err(Refused::Status(status)) => Reply(status, None),
        Err(Refused::Io(e)) if e.kind() == io::ErrorKind::TimedOut => Reply(408, None),
        Err(Refused::Io(e)) => return Err(e),
    };
    write_reply(&mut Timed::new(&stream, WRITE_TIME), &reply)?;
    // 읽지 않은 본문이 남은 채 닫으면 RST가 나가 답이 사라질 수 있다.
    stream.shutdown(Shutdown::Write)?;
    let rest = Timed::new(&stream, Duration::from_secs(1));
    io::copy(&mut rest.take(1024 * 1024), &mut io::sink())?;
    Ok(())
}

/// 본문이나 저장소를 기다리는 사이에 꺼지거나 토큰이 폐기됐을 수 있다. 읽기 전과 내보내기 직전에 다시 본다.
fn answer(request: &Request, shared: &Shared) -> Result<Reply, Refused> {
    let store = lock(&shared.store);
    check_access(&request.token, shared)?;
    *lock(&shared.limits.deadline) = Some(Instant::now() + shared.query_time);
    let reply = rpc::handle(&store, request);
    drop(store);
    check_access(&request.token, shared)?;
    Ok(reply)
}

/// 꺼졌으면 답 없이 닫는다.
fn check_access(token: &str, shared: &Shared) -> Result<(), Refused> {
    if shared.limits.stopped.load(Ordering::Relaxed) {
        return Err(Refused::Io(io::ErrorKind::ConnectionAborted.into()));
    }
    match shared.authorize(token) {
        Ok(true) => Ok(()),
        Ok(false) => Err(Refused::Status(401)),
        Err(_) => {
            log::warn!("event=mcp_secret_unavailable");
            Err(Refused::Status(503))
        }
    }
}

/// 읽기와 쓰기마다 남은 시간만큼만 기다린다. 소켓의 시간 제한은 호출마다 새로 시작하기 때문이다.
struct Timed<'a> {
    stream: &'a TcpStream,
    deadline: Instant,
}

impl<'a> Timed<'a> {
    fn new(stream: &'a TcpStream, limit: Duration) -> Self {
        Self {
            stream,
            deadline: Instant::now() + limit,
        }
    }

    fn left(&self) -> io::Result<Duration> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        // 0은 "제한 없음"이라 소켓이 받지 않는다.
        if left.is_zero() {
            Err(io::ErrorKind::TimedOut.into())
        } else {
            Ok(left)
        }
    }
}

/// 시간이 다 된 소켓은 유닉스에서 `WouldBlock`을 낸다.
fn timed_out(e: io::Error) -> io::Error {
    match e.kind() {
        io::ErrorKind::WouldBlock => io::ErrorKind::TimedOut.into(),
        _ => e,
    }
}

impl Read for Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(self.left()?))?;
        self.stream.read(buf).map_err(timed_out)
    }
}

impl Write for Timed<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.left()?))?;
        self.stream.write(buf).map_err(timed_out)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

enum Refused {
    Status(u16),
    Io(io::Error),
}

impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// 인증을 통과한 POST 하나.
pub(super) struct Request {
    token: String,
    pub version: Option<String>,
    pub method: Option<String>,
    pub name: Option<String>,
    pub body: Vec<u8>,
}

/// 헤더만 보고 거절할 수 있는 것은 본문을 읽기 전에 거절한다.
fn read_request(input: &mut impl Read, shared: &Shared) -> Result<Request, Refused> {
    let mut buffer = Vec::new();
    let (mut request, length, body_at) = loop {
        let mut chunk = [0; 4096];
        let read = match input.read(&mut chunk) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            read => read?,
        };
        if read == 0 {
            return Err(Refused::Io(io::ErrorKind::UnexpectedEof.into()));
        }
        buffer.extend_from_slice(&chunk[..read]);
        let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
        let mut head = httparse::Request::new(&mut headers);
        match head.parse(&buffer) {
            Ok(httparse::Status::Complete(at)) if at <= MAX_HEAD => {
                let (request, length) = check_head(&head, shared)?;
                break (request, length, at);
            }
            Ok(httparse::Status::Partial) if buffer.len() <= MAX_HEAD => {}
            Ok(_) | Err(httparse::Error::TooManyHeaders) => return Err(Refused::Status(431)),
            Err(_) => return Err(Refused::Status(400)),
        }
    };
    request.body = buffer.split_off(body_at);
    // 한 연결에 요청 하나다. 뒤에 이어 보낸 것은 버린다.
    request.body.truncate(length);
    let missing = length - request.body.len();
    if input.take(missing as u64).read_to_end(&mut request.body)? < missing {
        return Err(Refused::Io(io::ErrorKind::UnexpectedEof.into()));
    }
    Ok(request)
}

fn check_head(head: &httparse::Request, shared: &Shared) -> Result<(Request, usize), Refused> {
    let refuse = |status| Err(Refused::Status(status));
    // 같은 헤더가 둘이면 앞뒤 어느 쪽을 믿을지 정할 수 없다.
    let header = |name: &str| -> Result<Option<&str>, Refused> {
        let mut found = head
            .headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case(name));
        match (found.next(), found.next()) {
            (None, _) => Ok(None),
            (Some(h), None) => std::str::from_utf8(h.value)
                .map(Some)
                .map_err(|_| Refused::Status(400)),
            _ => Err(Refused::Status(400)),
        }
    };
    // 클라이언트는 OAuth 정보를 `/.well-known/`에서 찾기도 한다. 인증보다 먼저 없다고 답해야 그만둔다.
    if head.path != Some(PATH) {
        return refuse(404);
    }
    // 브라우저의 페이지는 클라이언트가 아니다. DNS rebinding은 Host로 드러난다.
    if header("origin")?.is_some() || !is_our_host(header("host")?.unwrap_or(""), shared.address) {
        return refuse(403);
    }
    let token = header("authorization")?
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map_or("", |(_, token)| token.trim());
    check_access(token, shared)?;
    if head.method != Some("POST") {
        return refuse(405);
    }
    let media = header("content-type")?.unwrap_or("");
    let media = media.split(';').next().unwrap_or("").trim();
    if !media.eq_ignore_ascii_case("application/json") {
        return refuse(415);
    }
    if header("transfer-encoding")?.is_some() {
        return refuse(411);
    }
    let Some(length) = header("content-length")? else {
        return refuse(411);
    };
    if length.is_empty() || !length.bytes().all(|b| b.is_ascii_digit()) {
        return refuse(400);
    }
    // 자릿수가 넘치는 값도 너무 큰 본문이다.
    let length = length.parse().unwrap_or(usize::MAX);
    if length > MAX_BODY {
        return refuse(413);
    }
    let owned = |name| header(name).map(|v| v.map(str::to_owned));
    let request = Request {
        token: token.to_owned(),
        version: owned("mcp-protocol-version")?,
        method: owned("mcp-method")?,
        name: owned("mcp-name")?,
        body: Vec::new(),
    };
    Ok((request, length))
}

/// 연 주소 그대로이거나 MagicDNS의 전체 이름이어야 한다.
fn is_our_host(host: &str, ours: IpAddr) -> bool {
    if let Ok(address) = host.parse::<SocketAddr>() {
        return address.ip() == ours;
    }
    let name = host.split_once(':').map_or(host, |(name, _)| name);
    name.parse() == Ok(ours) || name.to_ascii_lowercase().ends_with(".ts.net")
}

fn write_reply(out: &mut impl Write, Reply(status, body): &Reply) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        _ => "Service Unavailable",
    };
    let extra = match status {
        401 => "WWW-Authenticate: Bearer\r\n",
        405 => "Allow: POST\r\n",
        _ => "",
    };
    let body = body.as_ref().map(Value::to_string).unwrap_or_default();
    let media = if body.is_empty() {
        ""
    } else {
        "Content-Type: application/json\r\n"
    };
    let length = body.len();
    write!(
        out,
        "HTTP/1.1 {status} {reason}\r\n{extra}{media}Content-Length: {length}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n{body}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_peer_cannot_take_every_connection() {
        let peer = |n: u8| IpAddr::from([100, 64, 0, n]);
        let mut open = Vec::new();
        let mut held = Vec::new();
        for _ in 0..100 {
            held.extend(take_slot(&mut open, peer(1)));
        }
        assert_eq!(held.len(), MAX_PER_PEER);
        assert!(take_slot(&mut open, peer(2)).is_some());
        for n in 3..100 {
            held.extend(take_slot(&mut open, peer(n)));
        }
        assert_eq!(held.len(), MAX_CONNECTIONS);
        held.clear();
        assert!(take_slot(&mut open, peer(1)).is_some());
    }

    /// 신호에 끊긴 읽기는 다시 한다. 첫 읽기와 본문 모두.
    #[test]
    fn interrupted_reads_are_retried() {
        struct Interrupted(Vec<&'static [u8]>, bool);
        impl Read for Interrupted {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.1 = !self.1;
                if self.1 {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                let part = self.0.remove(0);
                buf[..part.len()].copy_from_slice(part);
                Ok(part.len())
            }
        }
        struct Token;
        impl crate::platform::SecretStore for Token {
            fn get(&self, _: &str) -> crate::platform::PlatformResult<Option<String>> {
                Ok(Some(super::super::hash("t")))
            }
            fn set(&self, _: &str, _: &str) -> crate::platform::PlatformResult<()> {
                Ok(())
            }
        }
        let store = crate::store::Store::open_in_memory().unwrap();
        let ip = "127.0.0.1".parse().unwrap();
        let shared = Shared::new(ip, store, Arc::new(Token), READ_TIME).unwrap();
        let mut input = Interrupted(
            vec![
                b"POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n",
                b"Authorization: Bearer t\r\nContent-Type: application/json\r\n",
                b"Content-Length: 4\r\n\r\n{",
                b" }",
                b"\n",
            ],
            false,
        );
        let Ok(request) = read_request(&mut input, &shared) else {
            panic!("the request was refused");
        };
        assert_eq!(request.body, b"{ }\n");
    }

    #[test]
    fn host_must_name_this_server() {
        let v4 = "100.64.0.7".parse().unwrap();
        for (host, expected) in [
            ("100.64.0.7:7444", true),
            ("100.64.0.7", true),
            ("pixel.tail1234.ts.net:7444", true),
            ("Pixel.Tail1234.TS.NET", true),
            ("100.64.0.8:7444", false),
            ("evil.example:7444", false),
            ("ts.net.evil.example", false),
            ("", false),
        ] {
            assert_eq!(is_our_host(host, v4), expected, "{host}");
        }
        let v6 = "fd7a:115c:a1e0::7".parse().unwrap();
        assert!(is_our_host("[fd7a:115c:a1e0::7]:7444", v6));
        assert!(!is_our_host("[fd7a:115c:a1e0::8]:7444", v6));
    }
}
