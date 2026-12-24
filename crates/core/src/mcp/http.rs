//! 수신과 HTTP. 헤더 해석은 `httparse`에 맡기고, 요청 하나를 받아 답하고 닫는 것만 한다.

use std::{
    io::{self, PipeReader, Read, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{Arc, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};

use rustix::{
    event::{PollFd, PollFlags, poll},
    io::Errno,
};
use serde_json::Value;

use super::{Shared, lock, rpc};

const MAX_CONNECTIONS: usize = 16;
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
    // 살아 있는 연결 스레드마다 하나씩 쥔다.
    let slots = Arc::new(());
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
                // 파일 번호가 모자라면 연결이 대기열에 남아 `poll`이 바로 돌아온다. 헛돌지 않게 쉰다.
                if e.kind() != io::ErrorKind::WouldBlock {
                    thread::sleep(Duration::from_millis(100));
                }
                continue;
            }
        };
        if !shared.accepts_peer(peer.ip()) || Arc::strong_count(&slots) > MAX_CONNECTIONS {
            continue;
        }
        let (shared, slot) = (shared.clone(), slots.clone());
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

fn serve(stream: TcpStream, shared: &Shared) -> io::Result<()> {
    // macOS에서는 받은 소켓이 수신 소켓의 논블로킹을 물려받는다.
    stream.set_nonblocking(false)?;
    let mut input = Timed::new(&stream, READ_TIME);
    let reply = match read_request(&mut input, shared) {
        Ok(request) => {
            if shared.stopped.load(Ordering::Relaxed) {
                return Ok(());
            }
            rpc::handle(&lock(&shared.store), &request)
        }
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
        let read = input.read(&mut chunk)?;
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
    if head.path != Some("/mcp") {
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
    match shared.authorize(token) {
        Ok(true) => {}
        Ok(false) => return refuse(401),
        Err(_) => {
            log::warn!("event=mcp_secret_unavailable");
            return refuse(503);
        }
    }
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
