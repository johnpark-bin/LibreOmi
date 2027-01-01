//! 실시간 전사 연결 하나를 돌보는 스레드. 업체마다 다른 것은 [`Protocol`]에만 있다.

use std::{
    io::ErrorKind,
    net::{TcpStream, ToSocketAddrs},
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;
use tungstenite::{
    HandshakeError, Message, WebSocket,
    client::{IntoClientRequest, uri_mode},
    handshake::client::Request,
    http::HeaderValue,
    stream::{MaybeTlsStream, Mode},
};

use super::{
    AudioFormat, BackendError, BackendResult, LiveTranscriber, SttEvent, SttSink,
    http::{CONNECT_TIMEOUT, short, status_error},
    tls,
};

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

/// 받은 오디오와 시작한 유닉스 밀리초.
pub type Frame = (Vec<u8>, i64);

/// 연결 하나의 상태. 다시 이을 때마다 새로 만든다.
pub trait Protocol: Send + 'static {
    /// 연결하자마자 보낼 메시지. 없으면 바로 오디오를 받는다.
    fn opening(&mut self) -> Option<Message>;
    /// `frames`는 비어 있지 않다.
    fn audio(&mut self, frames: &[Frame]) -> Vec<Message>;
    /// 보낼 오디오가 없을 때. `silent`는 마지막으로 무언가 보낸 뒤 지난 시간이다.
    fn idle(&mut self, _silent: Duration) -> Option<Message> {
        None
    }
    fn finish(&mut self) -> Message;
    fn receive(&mut self, message: &Value) -> Vec<Incoming>;
    /// 이 코드로 닫혔을 때 다시 이어도 소용없는가.
    fn is_fatal(&self, _code: u16, _ready: bool) -> bool {
        false
    }
    /// 끝을 알리는 메시지가 없는 업체에서, `quiet` 동안 조용했으면 다 받은 것인가.
    fn is_settled(&self, _quiet: Duration) -> bool {
        false
    }
}

pub enum Incoming {
    Ready,
    Event(SttEvent),
    /// 서버가 곧 끊는다. 미리 새 연결로 옮긴다.
    Expiring,
    Done,
    Failed(BackendError),
}

/// 테스트에서 줄일 수 있게 한곳에 모은다.
#[derive(Debug, Clone)]
pub struct Timing {
    pub tick: Duration,
    pub retry_min: Duration,
    pub retry_max: Duration,
    pub ping: Duration,
    /// 이만큼 아무것도 못 받으면 끊긴 것으로 본다.
    pub dead: Duration,
    /// 연결한 뒤 준비됐다는 답을 기다리는 상한.
    pub ready: Duration,
    /// `finish` 뒤 남은 조각을 기다리는 상한. 엔진이 기다리는 10초보다 짧아야 한다.
    pub finish: Duration,
    /// 세션이 이보다 오래되면 새 연결로 옮긴다.
    pub session: Option<Duration>,
    /// 옮길 때 말이 끊기는 곳을 기다리는 상한.
    pub pause: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            tick: Duration::from_millis(100),
            retry_min: Duration::from_secs(1),
            retry_max: Duration::from_secs(30),
            ping: Duration::from_secs(5),
            dead: Duration::from_secs(15),
            ready: Duration::from_secs(60),
            finish: Duration::from_secs(8),
            session: None,
            pause: Duration::from_secs(20),
        }
    }
}

/// `url`은 `ws`, `wss`, `http`, `https`로 시작한다.
pub fn request(url: &str, headers: &[(&'static str, String)]) -> BackendResult<Request> {
    let bad = || BackendError::Permanent("invalid address".into());
    let mut request = url
        .replacen("http", "ws", 1)
        .into_client_request()
        .map_err(|_| bad())?;
    uri_mode(request.uri()).map_err(|_| bad())?;
    for (name, value) in headers {
        let value = HeaderValue::from_str(value).map_err(|_| bad())?;
        request.headers_mut().insert(*name, value);
    }
    Ok(request)
}

enum Command {
    Audio(Frame),
    Finish,
}

struct Handle {
    commands: Sender<Command>,
    format: AudioFormat,
}

impl LiveTranscriber for Handle {
    fn format(&self) -> AudioFormat {
        self.format
    }

    fn feed(&mut self, audio: &[u8], at: i64) {
        // 빈 메시지를 보내면 Deepgram이 끊는다.
        if !audio.is_empty() {
            let _ = self.commands.send(Command::Audio((audio.to_vec(), at)));
        }
    }

    fn finish(&mut self) {
        let _ = self.commands.send(Command::Finish);
    }
}

/// 스레드를 띄우고 바로 돌아온다. 돌려준 것을 버리면 연결도 끊는다.
pub fn open<P: Protocol>(
    request: Request,
    timing: Timing,
    format: AudioFormat,
    protocol: impl Fn() -> P + Send + 'static,
    sink: SttSink,
) -> Box<dyn LiveTranscriber> {
    let (commands, receiver) = mpsc::channel();
    let runner = Runner {
        request,
        retry_at: Instant::now(),
        delay: timing.retry_min,
        timing,
        protocol,
        sink,
        up: None,
        connecting: None,
        next: None,
        current: None,
        old: None,
        finishing: false,
    };
    thread::spawn(move || runner.run(&receiver));
    Box::new(Handle { commands, format })
}

struct Runner<P, F> {
    request: Request,
    timing: Timing,
    protocol: F,
    sink: SttSink,
    /// 받는 쪽에 마지막으로 알린 상태. 처음에는 없다.
    up: Option<bool>,
    retry_at: Instant,
    delay: Duration,
    connecting: Option<Receiver<BackendResult<Socket>>>,
    /// 준비되기를 기다리는 연결.
    next: Option<Connection<P>>,
    current: Option<Connection<P>>,
    /// 새 연결로 옮긴 뒤 남은 조각만 받는 연결.
    old: Option<Connection<P>>,
    finishing: bool,
}

impl<P: Protocol, F: Fn() -> P> Runner<P, F> {
    fn run(mut self, commands: &Receiver<Command>) {
        loop {
            thread::sleep(self.timing.tick);
            let mut frames = Vec::new();
            let mut finish = false;
            loop {
                match commands.try_recv() {
                    Ok(Command::Audio(frame)) if !finish && !self.finishing => frames.push(frame),
                    Ok(Command::Audio(_)) => {}
                    Ok(Command::Finish) => finish = true,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return self.close(),
                }
            }
            match self.step(frames, finish) {
                Ok(false) => {}
                Ok(true) => {
                    self.close();
                    return (self.sink)(SttEvent::Finished);
                }
                Err(error) => {
                    self.close();
                    return (self.sink)(SttEvent::Failed(error));
                }
            }
        }
    }

    fn close(&mut self) {
        for connection in [&mut self.next, &mut self.current, &mut self.old] {
            if let Some(mut connection) = connection.take() {
                let _ = connection.socket.close(None);
                let _ = connection.socket.flush();
            }
        }
    }

    /// 다 끝났으면 참.
    fn step(&mut self, mut frames: Vec<Frame>, finish: bool) -> BackendResult<bool> {
        self.poll_connecting()?;
        if let Some(next) = &mut self.next {
            let waited_too_long = !next.ready && next.opened.elapsed() > self.timing.ready;
            let result = if waited_too_long {
                Err(BackendError::Retryable("session did not start".into()))
            } else {
                next.pump(&self.timing, &self.sink)
            };
            if let Err(error) = result {
                self.next = None;
                self.connect_failed(error)?;
            }
        }
        if let Some(old) = &mut self.old {
            let result = old.pump(&self.timing, &self.sink);
            if result.is_err() || old.is_done() || old.finish_timed_out(&self.timing) {
                self.old = None;
            }
        }
        if let Some(current) = &mut self.current {
            current.paused = false;
            if let Err(error) = current.pump(&self.timing, &self.sink) {
                // 붙자마자 끊기는 서버에는 점점 천천히 붙는다.
                if current.opened.elapsed() > self.timing.retry_max {
                    self.delay = self.timing.retry_min;
                }
                self.current = None;
                if self.finishing || matches!(error, BackendError::Permanent(_)) {
                    return Err(error);
                }
                if self.next.as_ref().is_none_or(|n| !n.ready) {
                    self.retry_later(&error);
                }
            }
        }
        self.promote(&mut frames);

        if let Some(current) = &mut self.current
            && !self.finishing
        {
            current.send_audio(&frames);
            if finish {
                current.finish();
            }
        }
        if finish {
            self.finishing = true;
            self.next = None;
            self.connecting = None;
        }
        if self.finishing {
            return self.is_finished();
        }

        let expiring = |c: &Connection<P>| {
            c.expiring || self.timing.session.is_some_and(|s| c.opened.elapsed() > s)
        };
        if self.connecting.is_none()
            && self.next.is_none()
            && self.current.as_ref().is_none_or(expiring)
            && Instant::now() >= self.retry_at
        {
            let (tx, rx) = mpsc::channel();
            let request = self.request.clone();
            thread::spawn(move || {
                let _ = tx.send(connect(request));
            });
            self.connecting = Some(rx);
        }
        Ok(false)
    }

    fn poll_connecting(&mut self) -> BackendResult<()> {
        let Some(connecting) = &self.connecting else {
            return Ok(());
        };
        let result = match connecting.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => {
                Err(BackendError::Retryable("connect thread died".into()))
            }
        };
        self.connecting = None;
        match result {
            Ok(socket) => {
                self.next = Some(Connection::new(socket, (self.protocol)()));
                Ok(())
            }
            Err(error) => self.connect_failed(error),
        }
    }

    /// 쓰던 연결이 살아 있으면 새 연결의 실패를 알리지 않고 나중에 다시 해 본다.
    fn connect_failed(&mut self, error: BackendError) -> BackendResult<()> {
        if self.current.is_some() {
            if matches!(error, BackendError::Permanent(_)) {
                log::warn!(
                    "stt rollover=permanent_failed reason={}",
                    short(&tls::sanitize_error_reason(&error.to_string()))
                );
            } else {
                log::warn!("stt rollover=failed");
            }
            self.schedule_retry();
        } else if matches!(error, BackendError::Permanent(_)) {
            return Err(error);
        } else {
            self.retry_later(&error);
        }
        Ok(())
    }

    fn retry_later(&mut self, error: &BackendError) {
        self.schedule_retry();
        if self.up != Some(false) {
            self.up = Some(false);
            (self.sink)(SttEvent::Interrupted(error.to_string()));
        }
    }

    fn schedule_retry(&mut self) {
        self.retry_at = Instant::now() + self.delay;
        self.delay = (self.delay * 2).min(self.timing.retry_max);
    }

    fn promote(&mut self, frames: &mut Vec<Frame>) {
        let Some(mut next) = self.next.take_if(|n| n.ready) else {
            return;
        };
        if let Some(mut current) = self.current.take() {
            // 단어 가운데서 옮기지 않도록 발화가 끝난 틈을 기다린다.
            let since = *next.ready_since.get_or_insert_with(Instant::now);
            if !current.paused && since.elapsed() < self.timing.pause {
                self.current = Some(current);
                self.next = Some(next);
                return;
            }
            current.finish();
            self.old = Some(current);
            self.delay = self.timing.retry_min;
        }
        self.current = Some(next);
        if self.up != Some(true) {
            self.up = Some(true);
            // `Ready` 전의 오디오는 받는 쪽이 이미 보관했다.
            frames.clear();
            (self.sink)(SttEvent::Ready);
        }
    }

    fn is_finished(&mut self) -> BackendResult<bool> {
        if let Some(current) = &mut self.current {
            if current.finish_timed_out(&self.timing) {
                let message = "timed out waiting for the last results";
                return Err(BackendError::Retryable(message.into()));
            }
            if !current.is_done() {
                return Ok(false);
            }
        }
        Ok(self.old.is_none())
    }
}

struct Connection<P> {
    socket: Socket,
    protocol: P,
    opened: Instant,
    ready: bool,
    ready_since: Option<Instant>,
    expiring: bool,
    /// 이번 차례에 확정된 조각을 받았다.
    paused: bool,
    done: bool,
    finished_at: Option<Instant>,
    last_received: Instant,
    last_event: Instant,
    last_sent: Instant,
    last_ping: Instant,
}

impl<P: Protocol> Connection<P> {
    fn new(socket: Socket, mut protocol: P) -> Self {
        let now = Instant::now();
        let opening = protocol.opening();
        let mut connection = Self {
            socket,
            protocol,
            opened: now,
            ready: opening.is_none(),
            ready_since: None,
            expiring: false,
            paused: false,
            done: false,
            finished_at: None,
            last_received: now,
            last_event: now,
            last_sent: now,
            last_ping: now,
        };
        if let Some(message) = opening {
            // 쓰기 오류는 다음 읽기에서 드러난다.
            let _ = connection.write(message);
        }
        connection
    }

    /// 받은 것을 모두 처리하고 연결을 살려 둔다.
    fn pump(&mut self, timing: &Timing, sink: &SttSink) -> BackendResult<()> {
        while !self.done {
            let bytes = match self.socket.read() {
                Ok(Message::Close(frame)) => {
                    let (code, reason) = frame.map_or((1005, String::new()), |f| {
                        (f.code.into(), f.reason.to_string())
                    });
                    let message = format!("closed {code} {}", short(&reason));
                    return Err(if self.protocol.is_fatal(code, self.ready) {
                        BackendError::Permanent(message)
                    } else {
                        BackendError::Retryable(message)
                    });
                }
                Ok(message) => {
                    self.last_received = Instant::now();
                    match message {
                        // Gemini는 JSON을 바이너리로 보내기도 한다.
                        Message::Text(_) | Message::Binary(_) => message.into_data(),
                        _ => continue,
                    }
                }
                Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(classify(e)),
            };
            let Ok(json) = serde_json::from_slice(&bytes) else {
                log::warn!("stt message=unreadable bytes={}", bytes.len());
                continue;
            };
            for incoming in self.protocol.receive(&json) {
                match incoming {
                    Incoming::Ready => self.ready = true,
                    Incoming::Expiring => self.expiring = true,
                    Incoming::Done => self.done = true,
                    Incoming::Failed(error) => return Err(error),
                    Incoming::Event(event) => {
                        self.last_event = Instant::now();
                        self.paused |= matches!(event, SttEvent::Segment(_));
                        sink(event);
                    }
                }
            }
        }
        if self.done {
            return Ok(());
        }
        if self.last_received.elapsed() > timing.dead {
            return Err(BackendError::Retryable("connection went silent".into()));
        }
        if self.last_ping.elapsed() > timing.ping {
            self.last_ping = Instant::now();
            would_block_is_ok(self.socket.write(Message::Ping(Vec::new().into())))?;
        }
        if self.ready
            && self.finished_at.is_none()
            && let Some(message) = self.protocol.idle(self.last_sent.elapsed())
        {
            self.write(message)?;
        }
        would_block_is_ok(self.socket.flush())
    }

    fn write(&mut self, message: Message) -> BackendResult<()> {
        self.last_sent = Instant::now();
        would_block_is_ok(self.socket.write(message))
    }

    /// 쓰기 오류는 다음 `pump`가 끊김으로 처리한다.
    fn send_audio(&mut self, frames: &[Frame]) {
        if frames.is_empty() {
            return;
        }
        for message in self.protocol.audio(frames) {
            if self.write(message).is_err() {
                return;
            }
        }
        let _ = self.socket.flush();
    }

    fn finish(&mut self) {
        let message = self.protocol.finish();
        let _ = self.write(message);
        let _ = self.socket.flush();
        self.finished_at = Some(Instant::now());
    }

    fn is_done(&self) -> bool {
        self.done
            || self.finished_at.is_some_and(|at| {
                self.protocol
                    .is_settled(at.elapsed().min(self.last_event.elapsed()))
            })
    }

    fn finish_timed_out(&self, timing: &Timing) -> bool {
        !self.is_done()
            && self
                .finished_at
                .is_some_and(|at| at.elapsed() > timing.finish)
    }
}

/// 논블로킹 소켓이 바쁘면 메시지는 tungstenite의 버퍼에 남고 다음 `flush`가 보낸다.
fn would_block_is_ok(result: tungstenite::Result<()>) -> BackendResult<()> {
    match result {
        Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => Ok(()),
        other => other.map_err(classify),
    }
}

fn classify(error: tungstenite::Error) -> BackendError {
    match error {
        tungstenite::Error::Http(response) => {
            let body = response.body().as_deref().unwrap_or_default();
            status_error(response.status().as_u16(), &String::from_utf8_lossy(body))
        }
        tungstenite::Error::Url(_) | tungstenite::Error::HttpFormat(_) => {
            BackendError::Permanent("invalid address".into())
        }
        other => {
            let raw = other.to_string();
            let sanitized = short(&tls::sanitize_error_reason(&raw));
            let msg = tls::annotate_transport_error_raw(&raw, &sanitized);
            // 명시적 TLS 인증서 검증 실패는 무한 재연결 대신 즉시 종료해 로컬 스풀링·오류 안내로 전환한다.
            if tls::is_tls_certificate_error(&raw) {
                BackendError::Permanent(msg)
            } else {
                BackendError::Retryable(msg)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HttpProxy {
    host: String,
    port: u16,
    basic_auth: Option<String>,
}

fn env_var_ci(upper: &str, lower: &str) -> Option<String> {
    std::env::var(upper)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::env::var(lower).ok().filter(|v| !v.trim().is_empty()))
}

fn parse_http_proxy(raw: &str) -> BackendResult<HttpProxy> {
    let trimmed = raw.trim();
    if trimmed.chars().any(char::is_control) {
        return Err(BackendError::Permanent("invalid proxy address".into()));
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("http://") {
        &trimmed[7..]
    } else if trimmed.contains("://") {
        return Err(BackendError::Retryable(
            "unsupported WebSocket proxy scheme (only http:// proxy is supported)".into(),
        ));
    } else {
        trimmed
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if authority.is_empty() {
        return Err(BackendError::Permanent("invalid proxy address".into()));
    }
    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, authority),
    };
    let (host, port) = if let Some(bracketed) = hostport.strip_prefix('[') {
        let (h, tail) = bracketed
            .split_once(']')
            .ok_or_else(|| BackendError::Permanent("invalid proxy address".into()))?;
        let p = if tail.is_empty() {
            80
        } else if let Some(p) = tail.strip_prefix(':') {
            p.parse::<u16>()
                .map_err(|_| BackendError::Permanent("invalid proxy port".into()))?
        } else {
            return Err(BackendError::Permanent("invalid proxy address".into()));
        };
        (h.to_owned(), p)
    } else {
        match hostport.rsplit_once(':') {
            Some((h, p)) => (
                h.to_owned(),
                p.parse::<u16>()
                    .map_err(|_| BackendError::Permanent("invalid proxy port".into()))?,
            ),
            None => (hostport.to_owned(), 80),
        }
    };
    if host.is_empty() {
        return Err(BackendError::Permanent("invalid proxy address".into()));
    }
    let basic_auth = userinfo.map(|u| {
        use base64::{Engine, prelude::BASE64_STANDARD};
        let decoded = percent_decode(u);
        format!("Basic {}", BASE64_STANDARD.encode(decoded))
    });
    Ok(HttpProxy {
        host,
        port,
        basic_auth,
    })
}

fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn is_loopback_host(host: &str) -> bool {
    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    if normalized == "localhost" {
        return true;
    }
    normalized
        .parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.to_canonical().is_loopback())
}

fn ip_in_cidr(ip: std::net::IpAddr, cidr: &str) -> bool {
    let Some((net_str, prefix_str)) = cidr.split_once('/') else {
        return false;
    };
    let (Ok(net), Ok(prefix)) = (
        net_str.parse::<std::net::IpAddr>(),
        prefix_str.parse::<u8>(),
    ) else {
        return false;
    };
    match (ip.to_canonical(), net.to_canonical()) {
        (std::net::IpAddr::V4(ip), std::net::IpAddr::V4(net)) if prefix <= 32 => {
            if prefix == 0 {
                return true;
            }
            let mask = u32::MAX << (32 - prefix);
            (u32::from(ip) & mask) == (u32::from(net) & mask)
        }
        (std::net::IpAddr::V6(ip), std::net::IpAddr::V6(net)) if prefix <= 128 => {
            if prefix == 0 {
                return true;
            }
            let mask = u128::MAX << (128 - prefix);
            (u128::from(ip) & mask) == (u128::from(net) & mask)
        }
        _ => false,
    }
}

fn matches_no_proxy(host: &str, port: u16, no_proxy: &str) -> bool {
    let host_lower = host.trim_end_matches('.').to_ascii_lowercase();
    let host_ip = host_lower.parse::<std::net::IpAddr>().ok();
    for entry in no_proxy.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        if entry == "*" {
            return true;
        }
        if let Some(ip) = host_ip
            && ip_in_cidr(ip, entry)
        {
            return true;
        }
        let (pattern, pat_port) = if let Some(b) = entry.strip_prefix('[') {
            let Some((h, tail)) = b.split_once(']') else {
                continue;
            };
            let port = if tail.is_empty() {
                None
            } else if let Some(p) = tail.strip_prefix(':') {
                let Ok(parsed) = p.parse::<u16>() else {
                    continue;
                };
                Some(parsed)
            } else {
                continue;
            };
            (h, port)
        } else {
            match entry.rsplit_once(':') {
                Some((h, p)) if !h.contains(':') => {
                    let Ok(parsed) = p.parse::<u16>() else {
                        continue;
                    };
                    (h, Some(parsed))
                }
                _ => (entry, None),
            }
        };
        if pat_port.is_some_and(|p| p != port) {
            continue;
        }
        let pat_lower = pattern
            .trim_start_matches("*.")
            .trim_start_matches('.')
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if pat_lower.is_empty() {
            continue;
        }
        if host_lower == pat_lower || host_lower.ends_with(&format!(".{pat_lower}")) {
            return true;
        }
    }
    false
}

fn proxy_from_env(
    mode: Mode,
    host: &str,
    port: u16,
    get: impl Fn(&str, &str) -> Option<String>,
) -> BackendResult<Option<HttpProxy>> {
    if is_loopback_host(host) {
        return Ok(None);
    }
    if let Some(no_proxy) = get("NO_PROXY", "no_proxy")
        && matches_no_proxy(host, port, &no_proxy)
    {
        return Ok(None);
    }
    // HTTP CONNECT 터널은 TLS(wss://)에만 적용한다. 평문 ws://는 다수 프록시가 CONNECT :80을 차단한다.
    let raw = match mode {
        Mode::Tls => get("ALL_PROXY", "all_proxy")
            .or_else(|| get("HTTPS_PROXY", "https_proxy"))
            .or_else(|| get("HTTP_PROXY", "http_proxy")),
        Mode::Plain => return Ok(None),
    };
    match raw {
        Some(v) => Ok(Some(parse_http_proxy(&v)?)),
        None => Ok(None),
    }
}

fn connect_tcp(host: &str, port: u16) -> BackendResult<TcpStream> {
    let io = |e: std::io::Error| BackendError::Retryable(short(&e.to_string()));
    let mut result = Err(BackendError::Retryable("host has no address".into()));
    for address in (host, port).to_socket_addrs().map_err(io)? {
        result = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).map_err(io);
        if result.is_ok() {
            break;
        }
    }
    result
}

fn tunnel_via_connect(
    tcp: &mut TcpStream,
    target_host: &str,
    target_port: u16,
    basic_auth: Option<&str>,
) -> BackendResult<()> {
    use std::io::{Read, Write};

    let io = |e: std::io::Error| BackendError::Retryable(short(&e.to_string()));
    let authority = if target_host.contains(':') {
        format!("[{target_host}]:{target_port}")
    } else {
        format!("{target_host}:{target_port}")
    };
    let mut req = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if let Some(auth) = basic_auth {
        req.push_str(&format!("Proxy-Authorization: {auth}\r\n"));
    }
    req.push_str("\r\n");
    tcp.write_all(req.as_bytes()).map_err(io)?;
    tcp.flush().map_err(io)?;

    // 응답 본문(TLS ServerHello)을 미리 읽지 않도록 헤더 끝(\r\n\r\n)까지만 1바이트씩 읽되,
    // 느린 프록시(slowloris)에 묶이지 않도록 단일 전체 데드라인을 유지한다.
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut buf = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(BackendError::Retryable("proxy CONNECT timed out".into()));
        };
        if remaining.is_zero() {
            return Err(BackendError::Retryable("proxy CONNECT timed out".into()));
        }
        tcp.set_read_timeout(Some(remaining)).map_err(io)?;
        if buf.len() >= 16 * 1024 {
            return Err(BackendError::Retryable("proxy response too large".into()));
        }
        let n = tcp.read(&mut byte).map_err(io)?;
        if n == 0 {
            return Err(BackendError::Retryable(
                "proxy closed connection during CONNECT".into(),
            ));
        }
        buf.push(byte[0]);
    }
    let header_text = String::from_utf8_lossy(&buf);
    let status_line = header_text.lines().next().unwrap_or_default();
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    if !(200..300).contains(&status_code) {
        return Err(if status_code == 407 {
            BackendError::Permanent(format!(
                "proxy authentication required (HTTP {status_code})"
            ))
        } else {
            BackendError::Retryable(format!("proxy CONNECT failed (HTTP {status_code})"))
        });
    }
    Ok(())
}

fn connect(request: Request) -> BackendResult<Socket> {
    let uri = request.uri();
    let mode = uri_mode(uri).map_err(classify)?;
    let port = uri.port_u16().unwrap_or(match mode {
        Mode::Plain => 80,
        Mode::Tls => 443,
    });
    let host = uri
        .host()
        .unwrap_or_default()
        .trim_start_matches('[')
        .trim_end_matches(']');
    let proxy = proxy_from_env(mode, host, port, env_var_ci)?;
    let client_config = match mode {
        Mode::Plain => None,
        Mode::Tls => Some(tls::rustls_client_config()?),
    };
    connect_with_options(request, proxy.as_ref(), client_config)
}

fn connect_with_options(
    request: Request,
    proxy: Option<&HttpProxy>,
    client_config: Option<std::sync::Arc<rustls::ClientConfig>>,
) -> BackendResult<Socket> {
    let io = |e: std::io::Error| BackendError::Retryable(short(&e.to_string()));
    let uri = request.uri();
    let mode = uri_mode(uri).map_err(classify)?;
    let port = uri.port_u16().unwrap_or(match mode {
        Mode::Plain => 80,
        Mode::Tls => 443,
    });
    let host = uri
        .host()
        .unwrap_or_default()
        .trim_start_matches('[')
        .trim_end_matches(']');
    let mut tcp = match proxy {
        Some(p) => connect_tcp(&p.host, p.port)?,
        None => connect_tcp(host, port)?,
    };
    let control = tcp.try_clone().map_err(io)?;
    control.set_nodelay(true).map_err(io)?;
    control
        .set_read_timeout(Some(CONNECT_TIMEOUT))
        .map_err(io)?;
    control
        .set_write_timeout(Some(CONNECT_TIMEOUT))
        .map_err(io)?;
    if let Some(p) = proxy {
        tunnel_via_connect(&mut tcp, host, port, p.basic_auth.as_deref())?;
        // CONNECT 단계의 남은 데드라인으로 덮어쓴 SO_RCVTIMEO를 후속 TLS/Upgrade 핸드셰이크용으로 복원한다.
        control
            .set_read_timeout(Some(CONNECT_TIMEOUT))
            .map_err(io)?;
    }
    let connector = match mode {
        Mode::Plain => tungstenite::Connector::Plain,
        Mode::Tls => tungstenite::Connector::Rustls(match client_config {
            Some(cfg) => cfg,
            None => tls::rustls_client_config()?,
        }),
    };
    let (socket, _) = tungstenite::client_tls_with_config(request, tcp, None, Some(connector))
        .map_err(|e| match e {
            HandshakeError::Failure(e) => classify(e),
            HandshakeError::Interrupted(_) => BackendError::Retryable("handshake timed out".into()),
        })?;
    control.set_nonblocking(true).map_err(io)?;
    Ok(socket)
}

/// 테스트용 WebSocket 대역 서버와 이벤트 수집.
#[cfg(test)]
pub mod fake {
    use std::{net::TcpListener, sync::Mutex};

    use tungstenite::handshake::server::{ErrorResponse, Request, Response};

    use super::*;

    pub type Peer = WebSocket<TcpStream>;

    pub fn fast() -> Timing {
        let ms = Duration::from_millis;
        Timing {
            tick: ms(5),
            retry_min: ms(20),
            retry_max: ms(80),
            ping: ms(50),
            dead: ms(400),
            ready: ms(400),
            finish: ms(600),
            session: None,
            pause: ms(100),
        }
    }

    pub struct Server {
        pub url: String,
        /// 연결마다 요청 주소와 헤더.
        pub requests: Receiver<Request>,
    }

    /// 연결마다 스레드 하나로 `serve(번호, 소켓)`을 부른다. `status`가 101이 아니면 거부한다.
    pub fn serve(
        status: impl Fn(usize) -> u16 + Send + 'static,
        serve: impl Fn(usize, Peer) + Send + Sync + Clone + 'static,
    ) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (tx, requests) = mpsc::channel();
        thread::spawn(move || {
            for (index, stream) in listener.incoming().enumerate() {
                let status = status(index);
                let tx = tx.clone();
                let check = move |request: &Request, response: Response| {
                    let _ = tx.send(request.clone());
                    if status == 101 {
                        return Ok(response);
                    }
                    let mut refused = ErrorResponse::new(Some("{}".into()));
                    *refused.status_mut() = status.try_into().unwrap();
                    Err(refused)
                };
                if let Ok(peer) = tungstenite::accept_hdr(stream.unwrap(), check) {
                    let serve = serve.clone();
                    thread::spawn(move || serve(index, peer));
                }
            }
        });
        Server { url, requests }
    }

    pub fn send(peer: &mut Peer, json: Value) {
        peer.send(Message::text(json.to_string())).unwrap();
    }

    /// ping을 건너뛰고 다음 메시지를 읽는다. 끊기면 없다.
    pub fn next(peer: &mut Peer) -> Option<Message> {
        loop {
            match peer.read() {
                Ok(m) if m.is_text() || m.is_binary() => return Some(m),
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }

    pub fn next_json(peer: &mut Peer) -> Option<Value> {
        next(peer).map(|m| serde_json::from_slice(&m.into_data()).unwrap())
    }

    pub fn events() -> (SttSink, Receiver<SttEvent>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let sink = Box::new(move |event| {
            let _ = tx.lock().unwrap().send(event);
        });
        (sink, rx)
    }

    pub fn wait(events: &Receiver<SttEvent>) -> SttEvent {
        events.recv_timeout(Duration::from_secs(5)).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        super::http::segment,
        fake::{Peer, events, fast, next, send, serve, wait},
        *,
    };

    /// 받은 바이너리를 그대로 조각으로 돌려주는 서버와 말하는 규약.
    struct Echo;

    impl Protocol for Echo {
        fn opening(&mut self) -> Option<Message> {
            Some(Message::text("start"))
        }
        fn audio(&mut self, frames: &[Frame]) -> Vec<Message> {
            frames
                .iter()
                .map(|f| Message::binary(f.0.clone()))
                .collect()
        }
        fn finish(&mut self) -> Message {
            Message::text("finish")
        }
        fn receive(&mut self, message: &Value) -> Vec<Incoming> {
            vec![match message["t"].as_str().unwrap() {
                "ready" => Incoming::Ready,
                "expiring" => Incoming::Expiring,
                "done" => Incoming::Done,
                "fatal" => Incoming::Failed(BackendError::Permanent("no".into())),
                text => Incoming::Event(SttEvent::Segment(segment(text, 0, 0, 0))),
            }]
        }
        fn is_fatal(&self, code: u16, _ready: bool) -> bool {
            code == 1007
        }
    }

    fn echo(peer: &mut Peer, limit: usize) {
        for _ in 0..limit {
            match next(peer) {
                Some(Message::Binary(b)) => {
                    send(peer, json!({"t": String::from_utf8_lossy(&b)}));
                }
                Some(m) if m == Message::text("start") => send(peer, json!({"t": "ready"})),
                Some(_) => return send(peer, json!({"t": "done"})),
                None => return,
            }
        }
    }

    fn start(url: &str, timing: Timing) -> (Box<dyn LiveTranscriber>, Receiver<SttEvent>) {
        let (sink, rx) = events();
        let request = request(url, &[]).unwrap();
        let live = open(request, timing, AudioFormat::Pcm16, || Echo, sink);
        (live, rx)
    }

    fn text(event: SttEvent) -> String {
        match event {
            SttEvent::Segment(s) => s.text,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn echoes_then_finishes_with_the_tail() {
        let server = serve(|_| 101, |_, mut peer| echo(&mut peer, usize::MAX));
        let (mut live, rx) = start(&server.url, fast());
        assert_eq!(wait(&rx), SttEvent::Ready);
        live.feed(b"a", 0);
        assert_eq!(text(wait(&rx)), "a");
        live.feed(b"b", 0);
        live.finish();
        assert_eq!(text(wait(&rx)), "b");
        assert_eq!(wait(&rx), SttEvent::Finished);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn a_dropped_connection_is_reported_once_and_restored() {
        // 두 번째와 세 번째 연결은 거부한다.
        let server = serve(
            |i| if i == 1 || i == 2 { 503 } else { 101 },
            |i, mut peer| echo(&mut peer, if i == 0 { 2 } else { usize::MAX }),
        );
        let (mut live, rx) = start(&server.url, fast());
        assert_eq!(wait(&rx), SttEvent::Ready);
        live.feed(b"a", 0);
        assert_eq!(text(wait(&rx)), "a");
        assert!(matches!(wait(&rx), SttEvent::Interrupted(_)));
        live.feed(b"lost", 0);
        assert_eq!(wait(&rx), SttEvent::Ready);
        live.feed(b"b", 0);
        assert_eq!(text(wait(&rx)), "b");
        assert_eq!(server.requests.try_iter().count(), 4);
    }

    #[test]
    fn a_silent_connection_counts_as_dropped() {
        let server = serve(
            |_| 101,
            |i, mut peer| {
                echo(&mut peer, if i == 0 { 1 } else { usize::MAX });
                // 읽지 않으므로 ping에도 답하지 않는다.
                thread::sleep(Duration::from_secs(3));
            },
        );
        let (_live, rx) = start(&server.url, fast());
        assert_eq!(wait(&rx), SttEvent::Ready);
        assert!(matches!(wait(&rx), SttEvent::Interrupted(_)));
        assert_eq!(wait(&rx), SttEvent::Ready);
    }

    #[test]
    fn hopeless_errors_end_the_session() {
        let refused = serve(|_| 401, |_, _| {});
        let told = serve(
            |_| 101,
            |_, mut peer| send(&mut peer, json!({"t": "fatal"})),
        );
        let closed = serve(
            |_| 101,
            |_, mut peer| {
                let _ = peer.close(Some(tungstenite::protocol::CloseFrame {
                    code: 1007.into(),
                    reason: "bad".into(),
                }));
                while peer.read().is_ok() {}
            },
        );
        for server in [refused, told, closed] {
            let (_live, rx) = start(&server.url, fast());
            assert!(matches!(
                wait(&rx),
                SttEvent::Failed(BackendError::Permanent(_))
            ));
            assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
            assert_eq!(server.requests.try_iter().count(), 1);
        }
    }

    /// 옮기는 동안 보낸 오디오가 한 번씩, 알림 없이 돌아온다.
    #[test]
    fn rolling_over_is_silent_and_lossless() {
        for by_server in [false, true] {
            let server = serve(
                |_| 101,
                move |i, mut peer| {
                    if by_server && i == 0 {
                        send(&mut peer, json!({"t": "expiring"}));
                    }
                    echo(&mut peer, usize::MAX);
                },
            );
            let mut timing = fast();
            if !by_server {
                timing.session = Some(Duration::from_millis(150));
            }
            let (mut live, rx) = start(&server.url, timing);
            assert_eq!(wait(&rx), SttEvent::Ready);
            for i in 0..80 {
                live.feed(format!("{i}").as_bytes(), 0);
                thread::sleep(Duration::from_millis(5));
            }
            live.finish();
            let mut got: Vec<usize> = Vec::new();
            loop {
                match wait(&rx) {
                    SttEvent::Finished => break,
                    event => got.push(text(event).parse().unwrap()),
                }
            }
            got.sort_unstable();
            assert_eq!(got, (0..80).collect::<Vec<_>>());
            assert!(server.requests.try_iter().count() > 1);
        }
    }

    #[test]
    fn finishing_without_an_answer_fails_in_time() {
        let server = serve(
            |_| 101,
            |_, mut peer| {
                echo(&mut peer, 1);
                while peer.read().is_ok() {}
            },
        );
        let (mut live, rx) = start(&server.url, fast());
        assert_eq!(wait(&rx), SttEvent::Ready);
        live.finish();
        assert!(matches!(
            wait(&rx),
            SttEvent::Failed(BackendError::Retryable(_))
        ));
    }

    #[test]
    fn finishing_while_disconnected_ends_at_once() {
        let server = serve(|_| 503, |_, _| {});
        let (mut live, rx) = start(&server.url, fast());
        assert!(matches!(wait(&rx), SttEvent::Interrupted(_)));
        live.finish();
        assert_eq!(wait(&rx), SttEvent::Finished);
    }

    #[test]
    fn dropping_closes_the_connection() {
        let (tx, closed) = mpsc::channel();
        let server = serve(
            |_| 101,
            move |_, mut peer| {
                echo(&mut peer, usize::MAX);
                tx.send(()).unwrap();
            },
        );
        let (live, rx) = start(&server.url, fast());
        assert_eq!(wait(&rx), SttEvent::Ready);
        drop(live);
        closed.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    /// TLS 설정이 잘못되면 연결 스레드가 패닉한다.
    #[test]
    fn tls_is_available() {
        let server = serve(|_| 101, |_, _| {});
        let url = server.url.replacen("ws", "wss", 1);
        let (_live, rx) = start(&url, fast());
        match wait(&rx) {
            SttEvent::Interrupted(reason) => assert!(!reason.contains("died"), "{reason}"),
            other => panic!("{other:?}"),
        }
    }

    /// trace가 켜지면 tungstenite가 키를 로그에 남긴다. Cargo.toml에서 막는다.
    #[test]
    fn trace_logs_are_compiled_out() {
        assert!(log::STATIC_MAX_LEVEL < log::LevelFilter::Trace);
    }

    #[test]
    fn wss_rejects_untrusted_ca_and_accepts_explicit_bundle() {
        use rustls::{ServerConnection, StreamOwned};
        use std::net::TcpListener;

        let ca = super::tls::test_support::make_test_ca();
        let server_cfg = ca.server_config();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let Ok(tcp) = stream else { break };
                let cfg = server_cfg.clone();
                thread::spawn(move || {
                    let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = tcp.set_write_timeout(Some(Duration::from_secs(5)));
                    let conn = ServerConnection::new(cfg).unwrap();
                    let tls = StreamOwned::new(conn, tcp);
                    if let Ok(mut ws) = tungstenite::accept(tls) {
                        let _ = ws.send(Message::text("ok"));
                        let _ = ws.close(None);
                    }
                });
            }
        });
        let url = format!("wss://127.0.0.1:{}/", addr.port());

        let err = connect_with_options(
            request(&url, &[]).unwrap(),
            None,
            Some(tls::rustls_client_config_with_bundles(&[]).unwrap()),
        )
        .unwrap_err();
        assert!(
            matches!(err, BackendError::Permanent(_)),
            "cert failure must stop infinite retries, got: {err:?}"
        );
        assert!(
            err.to_string().contains("WEFT_CA_BUNDLE"),
            "expected TLS hint, got: {err}"
        );

        let mut ws = connect_with_options(
            request(&url, &[]).unwrap(),
            None,
            Some(
                tls::rustls_client_config_with_bundles(&[(
                    tls::ENV_WEFT_CA_BUNDLE,
                    ca.ca_cert_pem.clone(),
                )])
                .unwrap(),
            ),
        )
        .unwrap();
        let mut got = None;
        for _ in 0..50 {
            match ws.read() {
                Ok(Message::Text(text)) => {
                    got = Some(text.to_string());
                    break;
                }
                Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                other => panic!("unexpected ws read: {other:?}"),
            }
        }
        assert_eq!(got.as_deref(), Some("ok"));
    }

    #[test]
    fn wss_tunnels_through_http_connect_proxy_and_live_open_fails_fast_on_untrusted_ca() {
        use rustls::{ServerConnection, StreamOwned};
        use std::io::{Read, Write};
        use std::net::TcpListener;

        assert_eq!(
            proxy_from_env(Mode::Tls, "127.0.0.1", 443, |_, _| Some(
                "http://p:8080".into()
            ))
            .unwrap(),
            None
        );
        assert_eq!(
            proxy_from_env(Mode::Tls, "api.internal.corp", 443, |k, _| match k {
                "NO_PROXY" => Some(".internal.corp".into()),
                "HTTPS_PROXY" => Some("http://p:8080".into()),
                _ => None,
            })
            .unwrap(),
            None
        );
        let parsed = proxy_from_env(Mode::Tls, "api.example.com", 443, |k, _| match k {
            "HTTPS_PROXY" => Some("HTTP://alice:p%40ss@proxy.corp:8443?x=1".into()),
            _ => None,
        })
        .unwrap()
        .unwrap();
        assert_eq!(parsed.host, "proxy.corp");
        assert_eq!(parsed.port, 8443);
        assert!(parsed.basic_auth.as_deref().unwrap().starts_with("Basic "));
        assert!(parse_http_proxy("http://bad\r\nhost:8080").is_err());
        assert!(parse_http_proxy("http://[::1]garbage").is_err());
        assert_eq!(
            proxy_from_env(Mode::Tls, "::ffff:127.0.0.1", 443, |_, _| Some(
                "http://p:8080".into()
            ))
            .unwrap(),
            None
        );
        assert!(
            proxy_from_env(Mode::Tls, "api.corp", 443, |k, _| match k {
                "NO_PROXY" => Some("api.corp:invalid".into()),
                "HTTPS_PROXY" => Some("http://p:8080".into()),
                _ => None,
            })
            .unwrap()
            .is_some()
        );
        assert_eq!(
            proxy_from_env(Mode::Tls, "127.0.0.2", 443, |_, _| Some(
                "http://p:8080".into()
            ))
            .unwrap(),
            None
        );
        assert_eq!(
            proxy_from_env(Mode::Tls, "0:0:0:0:0:0:0:1", 443, |_, _| Some(
                "http://p:8080".into()
            ))
            .unwrap(),
            None
        );
        assert_eq!(
            proxy_from_env(Mode::Tls, "svc.internal.corp", 443, |k, _| match k {
                "NO_PROXY" => Some("*.internal.corp,10.0.0.0/8".into()),
                "HTTPS_PROXY" => Some("http://p:8080".into()),
                _ => None,
            })
            .unwrap(),
            None
        );
        assert_eq!(
            proxy_from_env(Mode::Tls, "10.20.30.40", 443, |k, _| match k {
                "NO_PROXY" => Some("10.0.0.0/8".into()),
                "HTTPS_PROXY" => Some("http://p:8080".into()),
                _ => None,
            })
            .unwrap(),
            None
        );

        let ca = super::tls::test_support::make_test_ca();
        let server_cfg = ca.server_config();
        let ws_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ws_addr = ws_listener.local_addr().unwrap();
        thread::spawn(move || {
            for stream in ws_listener.incoming().take(2) {
                let Ok(tcp) = stream else { break };
                let cfg = server_cfg.clone();
                thread::spawn(move || {
                    let conn = ServerConnection::new(cfg).unwrap();
                    let tls = StreamOwned::new(conn, tcp);
                    if let Ok(mut ws) = tungstenite::accept(tls) {
                        let _ = ws.send(Message::text("via-proxy"));
                        let _ = ws.close(None);
                    }
                });
            }
        });

        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let expected_auth = parsed.basic_auth.clone().unwrap();
        let (auth_tx, auth_rx) = mpsc::channel();
        thread::spawn(move || {
            if let Ok((mut client, _)) = proxy_listener.accept() {
                let mut req = Vec::new();
                let mut b = [0u8; 1];
                while !req.ends_with(b"\r\n\r\n") && client.read(&mut b).unwrap_or(0) == 1 {
                    req.push(b[0]);
                }
                let text = String::from_utf8_lossy(&req);
                let _ = auth_tx.send(text.contains(&expected_auth));
                let target = text
                    .lines()
                    .next()
                    .unwrap()
                    .split_whitespace()
                    .nth(1)
                    .unwrap();
                let mut upstream = TcpStream::connect(target).unwrap();
                client
                    .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                    .unwrap();
                let mut c2 = client.try_clone().unwrap();
                let mut u2 = upstream.try_clone().unwrap();
                thread::spawn(move || {
                    let _ = std::io::copy(&mut client, &mut upstream);
                });
                let _ = std::io::copy(&mut u2, &mut c2);
            }
        });

        let url = format!("wss://127.0.0.1:{}/", ws_addr.port());
        let proxy = HttpProxy {
            host: "127.0.0.1".into(),
            port: proxy_addr.port(),
            basic_auth: parsed.basic_auth,
        };
        let mut ws = connect_with_options(
            request(&url, &[]).unwrap(),
            Some(&proxy),
            Some(
                tls::rustls_client_config_with_bundles(&[(
                    tls::ENV_WEFT_CA_BUNDLE,
                    ca.ca_cert_pem.clone(),
                )])
                .unwrap(),
            ),
        )
        .unwrap();
        assert!(auth_rx.recv_timeout(Duration::from_secs(2)).unwrap());
        let mut got = None;
        for _ in 0..50 {
            match ws.read() {
                Ok(Message::Text(text)) => {
                    got = Some(text.to_string());
                    break;
                }
                Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                other => panic!("unexpected proxied ws read: {other:?}"),
            }
        }
        assert_eq!(got.as_deref(), Some("via-proxy"));

        let (_live, rx) = start(&url, fast());
        match wait(&rx) {
            SttEvent::Failed(BackendError::Permanent(msg)) => {
                assert!(msg.contains("WEFT_CA_BUNDLE"), "expected TLS hint: {msg}");
            }
            other => panic!("expected Failed(Permanent) for untrusted CA, got: {other:?}"),
        }
    }

    #[test]
    fn bad_addresses_are_rejected_before_connecting() {
        for url in ["", "ftp://a", "not a url"] {
            assert!(matches!(request(url, &[]), Err(BackendError::Permanent(_))));
        }
    }
}
