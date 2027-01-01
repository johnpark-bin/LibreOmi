//! docs/specs/server-protocol.md의 수용 기준. 추론은 대역이고 폰 쪽은 프로토콜을 직접 말한다.

mod speech;

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use speech::fake_speech;
use tungstenite::{Message, WebSocket, client::IntoClientRequest, stream::MaybeTlsStream};
use weft_server::{
    MAX_UPLOAD, Service,
    admin::{Command, request},
    api,
    config::Store,
    infer::{InferError, Inference, RoleStatus},
    models::Role,
};

const ID: &str = "11111111-2222-4333-8444-555555555555";
const AT: i64 = 1_790_000_000_000;

/// 발화마다 "발화<번호> <언어>"라고 답한다.
#[derive(Default)]
struct Fake {
    not_ready: AtomicBool,
    no_model: AtomicBool,
    /// 참인 동안 전사가 끝나지 않는다.
    hold: AtomicBool,
    /// 앞으로 이만큼 실패한다.
    failures: AtomicU32,
    calls: AtomicU32,
    chat: Mutex<Option<Value>>,
}

impl Inference for Fake {
    fn status(&self, _: Role) -> RoleStatus {
        RoleStatus {
            model: (!self.no_model.load(SeqCst)).then(|| "fake".into()),
            ready: !self.not_ready.load(SeqCst),
            detail: String::new(),
        }
    }

    fn transcribe(&self, pcm: &[i16], language: &str) -> Result<String, InferError> {
        assert!(!pcm.is_empty() && pcm.len() <= 30 * 16_000);
        let call = self.calls.fetch_add(1, SeqCst) + 1;
        while self.hold.load(SeqCst) {
            thread::sleep(Duration::from_millis(5));
        }
        let fail = |n: u32| n.checked_sub(1);
        if self.failures.try_update(SeqCst, SeqCst, fail).is_ok() {
            return Err(InferError::Unavailable);
        }
        Ok(format!("발화{call} {language}"))
    }

    fn complete(&self, body: &Value) -> Result<Value, InferError> {
        if self.not_ready.load(SeqCst) {
            return Err(InferError::Unavailable);
        }
        *self.chat.lock().unwrap() = Some(body.clone());
        if body["max_tokens"] == 0 {
            return Err(InferError::Rejected("context_too_long"));
        }
        Ok(json!({
            "choices": [{"message": {"content": "답", "extra": 1}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 3, "completion_tokens": 1},
        }))
    }
}

struct Server {
    infer: Arc<Fake>,
    service: Arc<Service>,
    addr: SocketAddr,
    token: String,
    _runtime: tokio::runtime::Runtime,
}

fn start(dir: &Path) -> Server {
    start_with(dir, Fake::default(), MAX_UPLOAD)
}

fn start_with(dir: &Path, infer: Fake, max_upload: u64) -> Server {
    let infer = Arc::new(infer);
    let store = Arc::new(Store::open(dir.into()).unwrap());
    let token = store.issue_token("시험").unwrap();
    let service = Service::open(store, infer.clone(), max_upload).unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let addr = listener.local_addr().unwrap();
    runtime.spawn(axum::serve(listener, api::router(service.clone())).into_future());
    Server {
        infer,
        service,
        addr,
        token,
        _runtime: runtime,
    }
}

type Answer = (u16, Value);

fn call(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: ureq::SendBody,
) -> Answer {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .allow_non_standard_methods(true)
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into();
    let mut request = ureq::http::Request::builder()
        .method(method)
        .uri(format!("http://{addr}{path}"));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut response = agent.run(request.body(body).unwrap()).unwrap();
    let text = response.body_mut().read_to_string().unwrap();
    let value = if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap()
    };
    (response.status().as_u16(), value)
}

impl Server {
    fn call(&self, method: &str, path: &str, body: &[u8]) -> Answer {
        self.send(
            method,
            path,
            ureq::SendBody::from_owned_reader(std::io::Cursor::new(body.to_vec())),
        )
    }

    fn send(&self, method: &str, path: &str, body: ureq::SendBody) -> Answer {
        let auth = format!("Bearer {}", self.token);
        let headers = [("authorization", &*auth), ("x-libreomi-protocol", "1")];
        call(self.addr, method, path, &headers, body)
    }

    fn put(&self, id: &str, codec: &str, body: &[u8]) -> Answer {
        let path = format!("/v1/recordings/{id}?codec={codec}&started_at={AT}&language=ko");
        self.call("PUT", &path, body)
    }

    fn get(&self, id: &str) -> Answer {
        self.call("GET", &format!("/v1/recordings/{id}"), b"")
    }

    fn delete(&self, id: &str) -> u16 {
        self.call("DELETE", &format!("/v1/recordings/{id}"), b"").0
    }

    fn finished(&self, id: &str) -> Value {
        let mut last = Value::Null;
        until("작업이 끝난다", || {
            last = self.get(id).1;
            last["status"] == "done" || last["status"] == "failed"
        });
        last
    }

    fn stream(&self) -> Phone {
        let mut request = format!("ws://{}/v1/stream", self.addr)
            .into_client_request()
            .unwrap();
        let headers = request.headers_mut();
        let auth = format!("Bearer {}", self.token);
        headers.insert("authorization", auth.parse().unwrap());
        headers.insert("x-libreomi-protocol", "1".parse().unwrap());
        let (socket, _) = tungstenite::connect(request).unwrap();
        if let MaybeTlsStream::Plain(s) = socket.get_ref() {
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        }
        Phone(socket)
    }

    fn files(&self) -> Vec<String> {
        std::fs::read_dir(&self.service.queue.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }
}

struct Phone(WebSocket<MaybeTlsStream<TcpStream>>);

impl Phone {
    fn text(&mut self, value: Value) {
        self.0.send(Message::text(value.to_string())).unwrap();
    }

    fn start(&mut self, codec: &str) {
        self.text(json!({"type": "start", "codec": codec, "language": "ko"}));
    }

    fn audio(&mut self, at: i64, pcm: &[i16]) {
        for (i, frame) in pcm.chunks(320).enumerate() {
            self.frame(at + i as i64 * 20, &bytes(frame));
        }
    }

    fn frame(&mut self, at: i64, frame: &[u8]) {
        let message = [&at.to_le_bytes(), frame].concat();
        self.0.send(Message::binary(message)).unwrap();
    }

    /// 다음 JSON 메시지. 닫혔으면 `None`.
    fn next(&mut self) -> Option<Value> {
        loop {
            match self.0.read() {
                Ok(Message::Text(text)) => return Some(serde_json::from_str(&text).unwrap()),
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }
}

fn until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !check() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn bytes(pcm: &[i16]) -> Vec<u8> {
    pcm.iter().flat_map(|s| s.to_le_bytes()).collect()
}

fn recording<'a>(frames: impl IntoIterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    for frame in frames {
        out.extend((frame.len() as u32).to_le_bytes());
        out.extend(frame);
    }
    out
}

fn silence(ms: usize) -> Vec<i16> {
    vec![0; ms * 16]
}

/// 1초 쉬고 2초 말하고 1.5초 쉬고 1초 말한다.
fn two_utterances() -> Vec<i16> {
    [
        silence(1_000),
        fake_speech(2_000),
        silence(1_500),
        fake_speech(1_000),
    ]
    .concat()
}

fn pcm_recording(pcm: &[i16]) -> Vec<u8> {
    recording(bytes(pcm).chunks(640))
}

fn assert_two_segments(segments: &[Value]) {
    assert_eq!(segments.len(), 2, "{segments:?}");
    for (segment, (start, end)) in segments.iter().zip([(1_000, 3_000), (4_500, 5_500)]) {
        assert_eq!(segment["speaker_id"], 0);
        let near = |key: &str, want: i64| {
            let got = segment[key].as_i64().unwrap() - AT;
            assert!((got - want).abs() <= 500, "{key} {got} {want}");
        };
        near("start_at", start);
        near("end_at", end);
    }
}

// --- 공통 ---------------------------------------------------------------------

#[test]
fn every_path_needs_a_token_and_the_right_version() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    let auth = format!("Bearer {}", s.token);
    let version = ("x-libreomi-protocol", "1");
    for path in ["/v1/info", "/v1/stream", "/v1/recordings/x", "/nothing"] {
        let get =
            |headers: &[(&str, &str)]| call(s.addr, "GET", path, headers, ureq::SendBody::none());
        for headers in [
            &[version][..],
            &[version, ("authorization", "Bearer wrong")],
            &[version, ("authorization", &s.token)],
        ] {
            let (status, body) = get(headers);
            assert_eq!(
                (status, &body["error"]["code"]),
                (401, &json!("unauthorized"))
            );
        }
        assert_eq!(get(&[("authorization", &auth)]).0, 426);
        let v2 = ("x-libreomi-protocol", "2");
        assert_eq!(get(&[("authorization", &auth), v2]).0, 426);
    }
    let (status, body) = s.call("GET", "/nothing", b"");
    assert_eq!((status, &body["error"]["code"]), (404, &json!("not_found")));

    let (status, info) = s.call("GET", "/v1/info", b"");
    assert_eq!((status, &info["protocol"]), (200, &json!(1)));
    assert_eq!(info["name"], json!("weft-server"));
    assert_eq!(info["stt"], json!({"model": "fake", "ready": true}));
    assert_eq!(info["llm"], json!({"model": "fake", "ready": true}));

    // 새 헤더(`x-weft-protocol`)와 구 헤더(`x-libreomi-protocol`)를 모두 수락한다.
    let (weft_status, _) = call(
        s.addr,
        "GET",
        "/v1/info",
        &[("authorization", &auth), ("x-weft-protocol", "1")],
        ureq::SendBody::none(),
    );
    assert_eq!(weft_status, 200);
    let (bad_weft_status, _) = call(
        s.addr,
        "GET",
        "/v1/info",
        &[("authorization", &auth), ("x-weft-protocol", "2")],
        ureq::SendBody::none(),
    );
    assert_eq!(bad_weft_status, 426);

    let hash = s.service.store.authorize(&s.token).unwrap();
    s.service.store.revoke_token(&hash).unwrap();
    assert_eq!(s.call("GET", "/v1/info", b"").0, 401);
}

// --- 파일 전사 ----------------------------------------------------------------

#[test]
fn only_listed_tailscale_users_pass_and_only_through_loopback() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    let bearer = format!("Bearer {}", s.token);
    let info = |login: Option<&str>, bearer: &str| {
        let mut headers = vec![("authorization", bearer), ("x-libreomi-protocol", "1")];
        headers.extend(login.map(|l| ("tailscale-user-login", l)));
        let body = ureq::SendBody::none();
        let (status, answer) = call(s.addr, "GET", "/v1/info", &headers, body);
        (status, answer["error"]["code"].as_str().map(str::to_owned))
    };
    let refused = (403, Some("forbidden_user".to_owned()));
    assert_eq!(info(None, &bearer).0, 200);
    let error = |command| s.service.execute(command).error;
    assert_eq!(error(Command::Users(vec!["me@example.com".into()])), None);
    assert_eq!(info(None, &bearer), refused);
    assert_eq!(info(Some("you@example.com"), &bearer), refused);
    assert_eq!(info(Some("Me@example.com"), &bearer).0, 200);
    assert_eq!(info(Some("me@example.com"), "Bearer x").0, 401);

    let open = Command::Listen("0.0.0.0:7443".parse().unwrap());
    assert!(error(open.clone()).is_some());
    assert!(s.service.store.get().listen.ip().is_loopback());
    // 설정 파일을 손으로 고쳐 다른 기기에 열어도 헤더를 믿지 않는다.
    s.service
        .store
        .update(|c| c.listen = "0.0.0.0:7443".parse().unwrap())
        .unwrap();
    assert_eq!(info(Some("me@example.com"), &bearer), refused);
    assert_eq!(error(Command::Users(Vec::new())), None);
    assert_eq!(error(open), None);
}

#[test]
fn recording_is_transcribed_once_and_then_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    assert_eq!(s.get(ID).0, 404);
    let body = pcm_recording(&two_utterances());
    let (status, view) = s.put(ID, "pcm16", &body);
    assert_eq!((status, &view["id"]), (202, &json!(ID)));
    let done = s.finished(ID);
    assert_eq!(
        (&done["status"], &done["progress"]),
        (&json!("done"), &json!(1.0))
    );
    assert!(done.get("error").is_none());
    let segments = done["segments"].as_array().unwrap();
    assert_two_segments(segments);
    assert_eq!(segments[0]["text"], "발화1 ko");
    assert_eq!(segments[0].as_object().unwrap().len(), 4);
    assert_eq!(s.files(), [format!("{ID}.json")], "오디오를 지운다");

    // 같은 녹음을 다시 올리면 본문을 보지 않는다. 표기가 달라도 같은 id다.
    let again = s.put(&ID.to_uppercase(), "pcm16", b"\x01\0\0\0x");
    assert_eq!(again, (200, done));
    assert_eq!(s.infer.calls.load(SeqCst), 2);

    assert_eq!((s.delete(ID), s.get(ID).0, s.delete(ID)), (204, 404, 204));
    assert!(s.files().is_empty());
}

#[test]
fn opus_recording_and_silence() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    let mut encoder =
        opus::Encoder::new(16_000, opus::Channels::Mono, opus::Application::Voip).unwrap();
    let packets: Vec<Vec<u8>> = two_utterances()
        .chunks(320)
        .map(|f| encoder.encode_vec(f, 400).unwrap())
        .collect();
    s.put(ID, "opus", &recording(packets.iter().map(Vec::as_slice)));
    assert_two_segments(s.finished(ID)["segments"].as_array().unwrap());

    let quiet = ID.replace('1', "2");
    s.put(&quiet, "pcm16", &pcm_recording(&silence(3_000)));
    assert_eq!(s.finished(&quiet)["segments"], json!([]));
}

#[test]
fn bad_and_oversized_uploads_leave_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = start_with(dir.path(), Fake::default(), 1_000);
    let query = |q: &str| format!("/v1/recordings/{ID}?{q}");
    for path in [
        "/v1/recordings/..%2Fconfig?codec=opus&started_at=0".to_owned(),
        query("codec=mp3&started_at=0"),
        query("codec=opus"),
        query("codec=opus&started_at=-1"),
        query("codec=opus&started_at=0&language=xx"),
    ] {
        assert_eq!(s.call("PUT", &path, b"").0, 400, "{path}");
    }
    let path = query("codec=pcm16&started_at=0");
    let sized = [0; 1_001];
    let mut sized = &sized[..];
    // 길이를 밝힌 본문은 읽기 전에, 밝히지 않은 본문은 넘는 순간 거절한다.
    let mut raw = s.raw_put(&path, 1_001);
    assert!(read_head(&mut raw).starts_with("HTTP/1.1 413"));
    let (status, body) = s.send("PUT", &path, ureq::SendBody::from_reader(&mut sized));
    assert_eq!((status, &body["error"]["code"]), (413, &json!("too_large")));
    assert_eq!(s.get(ID).0, 404);
    assert!(s.files().is_empty());
}

#[test]
fn interrupted_upload_is_discarded() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    let path = format!("/v1/recordings/{ID}?codec=pcm16&started_at=0");
    let mut raw = s.raw_put(&path, 1_000);
    raw.write_all(&[0; 500]).unwrap();
    until("받는 중", || s.files().len() == 1);
    drop(raw);
    until("지운다", || s.files().is_empty());
    assert_eq!(s.get(ID).0, 404);
    assert_eq!(s.put(ID, "pcm16", b"").0, 202);
}

#[test]
fn queue_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let second = ID.replace('1', "2");
    let fake = Fake::default();
    fake.hold.store(true, SeqCst);
    let old = start_with(dir.path(), fake, MAX_UPLOAD);
    old.put(ID, "pcm16", &pcm_recording(&two_utterances()));
    until("실행 중", || old.get(ID).1["status"] == "running");
    old.put(&second, "pcm16", &pcm_recording(&two_utterances()));
    assert_eq!(old.get(&second).1["status"], "queued");

    // 옛 서버의 전사 스레드는 붙잡힌 채로 남아 더 쓰지 않는다. 프로세스가 죽은 것과 같다.
    let new = start(dir.path());
    for id in [ID, &second] {
        let done = new.finished(id);
        assert_eq!(done["status"], "done");
        assert_two_segments(done["segments"].as_array().unwrap());
    }
    assert_eq!(new.get(ID).1["segments"][0]["text"], "발화1 ko", "순서");
    let newer = start(dir.path());
    assert_eq!(newer.get(ID), new.get(ID), "결과도 남는다");
}

#[test]
fn deleting_a_running_job_cancels_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    s.infer.hold.store(true, SeqCst);
    s.put(ID, "pcm16", &pcm_recording(&two_utterances()));
    until("전사 중", || s.infer.calls.load(SeqCst) == 1);
    assert_eq!((s.delete(ID), s.get(ID).0), (204, 404));
    assert!(s.files().is_empty());
    // 같은 id를 다시 올려도 취소한 실행의 결과가 섞이지 않는다.
    s.put(ID, "pcm16", &pcm_recording(&silence(1_000)));
    s.infer.hold.store(false, SeqCst);
    assert_eq!(s.finished(ID)["segments"], json!([]));
    assert_eq!(s.infer.calls.load(SeqCst), 1);
}

#[test]
fn failures_are_classified_and_can_be_uploaded_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    let body = pcm_recording(&fake_speech(1_000));
    s.infer.failures.store(1, SeqCst);
    s.put(ID, "pcm16", &body);
    assert_eq!(
        s.finished(ID)["status"],
        "done",
        "추론이 한 번 죽은 것은 넘긴다"
    );

    let second = ID.replace('1', "2");
    s.infer.failures.store(3, SeqCst);
    s.put(&second, "pcm16", &body);
    let failed = s.finished(&second);
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["error"]["code"], "inference_failed");
    assert_eq!(failed["error"]["retryable"], true);
    assert!(failed.get("segments").is_none());
    assert_eq!(s.put(&second, "pcm16", &body).0, 202);
    assert_eq!(s.finished(&second)["status"], "done");

    let third = ID.replace('1', "3");
    s.put(&third, "pcm16", &[0xFF; 100]);
    let failed = s.finished(&third);
    assert_eq!(failed["error"]["code"], "bad_recording");
    assert_eq!(failed["error"]["retryable"], false);
}

#[test]
fn uploads_wait_for_the_model() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    s.infer.not_ready.store(true, SeqCst);
    assert_eq!(
        s.put(ID, "pcm16", &pcm_recording(&fake_speech(1_000))).0,
        202
    );
    thread::sleep(Duration::from_millis(300));
    assert_eq!(s.get(ID).1["status"], "queued");
    s.infer.not_ready.store(false, SeqCst);
    assert_eq!(s.finished(ID)["status"], "done");
}

impl Server {
    /// 헤더만 보낸 연결.
    fn raw_put(&self, path: &str, length: usize) -> TcpStream {
        let mut raw = TcpStream::connect(self.addr).unwrap();
        raw.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(
            raw,
            "PUT {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nX-LibreOmi-Protocol: 1\r\nContent-Length: {length}\r\n\r\n",
            self.token
        )
        .unwrap();
        raw
    }
}

fn read_head(raw: &mut TcpStream) -> String {
    let mut head = [0; 64];
    let n = raw.read(&mut head).unwrap();
    String::from_utf8_lossy(&head[..n]).into_owned()
}

// --- 실시간 -------------------------------------------------------------------

#[test]
fn stream_sends_a_segment_per_utterance() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    let mut phone = s.stream();
    phone.start("pcm16");
    assert_eq!(phone.next().unwrap(), json!({"type": "ready"}));
    phone.audio(AT, &two_utterances());
    // 두 번째 발화 전에 첫 조각이 온다.
    let first = phone.next().unwrap();
    assert_eq!(
        (&first["type"], &first["text"]),
        (&json!("segment"), &json!("발화1 ko"))
    );
    phone.text(json!({"type": "finish"}));
    let second = phone.next().unwrap();
    assert_two_segments(&[first, second]);
    assert_eq!(phone.next().unwrap(), json!({"type": "done"}));
    assert_eq!(phone.next(), None);
}

#[test]
fn stream_reads_opus_and_cuts_at_time_jumps() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    let mut phone = s.stream();
    phone.start("opus");
    phone.next();
    let mut encoder =
        opus::Encoder::new(16_000, opus::Channels::Mono, opus::Application::Voip).unwrap();
    for (i, frame) in fake_speech(4_000).chunks(320).enumerate() {
        let jump = if i < 100 { 0 } else { 60_000 };
        let packet = encoder.encode_vec(frame, 400).unwrap();
        phone.frame(AT + i as i64 * 20 + jump, &packet);
    }
    let first = phone.next().unwrap();
    assert!(first["end_at"].as_i64().unwrap() <= AT + 2_100, "{first}");
    phone.text(json!({"type": "finish"}));
    let second = phone.next().unwrap();
    assert!(
        second["start_at"].as_i64().unwrap() >= AT + 62_000,
        "{second}"
    );
}

#[test]
fn slow_transcription_closes_the_stream() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    s.infer.hold.store(true, SeqCst);
    let mut phone = s.stream();
    phone.start("pcm16");
    phone.next();
    phone.audio(AT, &fake_speech(95_000));
    let error = phone.next().unwrap();
    assert_eq!(
        (&error["type"], &error["code"]),
        (&json!("error"), &json!("overloaded"))
    );
    assert_eq!(error["retryable"], true);
    assert_eq!(phone.next(), None);
    s.infer.hold.store(false, SeqCst);
}

#[test]
fn stream_rejects_what_it_cannot_use() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    let send: [fn(&mut Phone); 4] = [
        |p| p.start("mp3"),
        |p| p.frame(AT, &[0; 640]),
        |p| p.text(json!({"type": "finish"})),
        |p| {
            p.start("pcm16");
            p.next();
            p.0.send(Message::binary(vec![1, 2, 3])).unwrap();
        },
    ];
    for bad in send {
        let mut phone = s.stream();
        bad(&mut phone);
        let error = phone.next().unwrap();
        assert_eq!(
            (&error["type"], &error["retryable"]),
            (&json!("error"), &json!(false))
        );
        assert_eq!(phone.next(), None);
    }
    s.infer.failures.store(1, SeqCst);
    let mut phone = s.stream();
    phone.start("pcm16");
    phone.next();
    phone.audio(AT, &two_utterances());
    let error = phone.next().unwrap();
    assert_eq!(
        (&error["type"], &error["retryable"]),
        (&json!("error"), &json!(true))
    );

    s.infer.not_ready.store(true, SeqCst);
    let (status, body) = s.upgrade();
    assert_eq!(
        (status, &body["error"]["code"]),
        (503, &json!("model_not_ready"))
    );
}

impl Server {
    /// WebSocket 업그레이드가 거절됐을 때의 HTTP 응답.
    fn upgrade(&self) -> Answer {
        let auth = format!("Bearer {}", self.token);
        let headers = [
            ("authorization", &*auth),
            ("x-libreomi-protocol", "1"),
            ("connection", "upgrade"),
            ("upgrade", "websocket"),
            ("sec-websocket-version", "13"),
            ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
        ];
        call(
            self.addr,
            "GET",
            "/v1/stream",
            &headers,
            ureq::SendBody::none(),
        )
    }
}

/// 멈춘 시계에서는 할 일이 없을 때 시간이 바로 흐르므로 60초를 기다리지 않는다.
#[test]
fn silent_stream_is_pinged_and_closed() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = start(dir.path());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    s.addr = listener.local_addr().unwrap();
    let router = api::router(s.service.clone());
    thread::spawn(move || {
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, router).await
        })
    });
    // 폰이 pong을 보내지 않는 것처럼 받은 바이트만 읽는다.
    let mut phone = s.stream();
    let mut raw = Vec::new();
    let MaybeTlsStream::Plain(socket) = phone.0.get_mut() else {
        unreachable!()
    };
    let _ = socket.read_to_end(&mut raw);
    let ping = [0x89, 0];
    assert!(
        raw.windows(2).filter(|w| *w == ping).count() >= 2,
        "{raw:?}"
    );
    assert!(String::from_utf8_lossy(&raw).contains("\"idle\""));
}

// --- LLM ----------------------------------------------------------------------

#[test]
fn chat_forwards_only_the_agreed_fields() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    let chat = |body: Value| s.call("POST", "/v1/chat/completions", body.to_string().as_bytes());
    let messages = json!([{"role": "user", "content": "안녕"}]);
    let format = json!({"type": "json_schema", "json_schema": {"name": "a", "schema": {}}});
    let (status, reply) = chat(json!({
        "model": "x", "messages": messages, "max_tokens": 5, "response_format": format,
        "slot_id": 1, "stream": false,
    }));
    assert_eq!(status, 200);
    assert_eq!(reply["choices"][0]["message"]["content"], "답");
    assert_eq!(reply["usage"]["prompt_tokens"], 3);
    assert_eq!(
        s.infer.chat.lock().unwrap().take().unwrap(),
        json!({"messages": messages, "max_tokens": 5, "response_format": format})
    );

    assert_eq!(chat(json!({"messages": messages, "stream": true})).0, 400);
    assert_eq!(chat(json!({})).0, 400);
    assert_eq!(chat(json!("x".repeat(4 * 1024 * 1024))).0, 413);
    let (status, body) = chat(json!({"messages": messages, "max_tokens": 0}));
    assert_eq!(
        (status, &body["error"]["code"]),
        (400, &json!("context_too_long"))
    );
    s.infer.not_ready.store(true, SeqCst);
    assert_eq!(chat(json!({"messages": messages})).0, 503);
}

// --- 관리 소켓 ----------------------------------------------------------------

#[test]
fn admin_socket_changes_the_running_server() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let mut s = start(dir.path());
    s.service.open_admin().unwrap();
    let mode = std::fs::metadata(dir.path().join("admin.sock")).unwrap();
    assert_eq!(mode.permissions().mode() & 0o777, 0o600);
    let send = |command| request(dir.path(), &command).unwrap();

    s.token = send(Command::IssueToken("폰".into())).token.unwrap();
    let free = || {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };
    let (first, second) = (free(), free());
    send(Command::Listen(first));
    s._runtime.spawn(s.service.clone().listen_forever());
    for addr in [first, second] {
        send(Command::Listen(addr));
        until("새 주소를 연다", || TcpStream::connect(addr).is_ok());
        s.addr = addr;
        assert_eq!(s.call("GET", "/v1/info", b"").0, 200);
    }
    until("옛 주소를 닫는다", || {
        TcpStream::connect(first).is_err()
    });

    let snapshot = send(Command::Status).snapshot.unwrap();
    assert!(snapshot.last_seen[1].is_some());
    assert!(send(Command::ToggleModel("없음".into())).error.is_some());
    s.infer.not_ready.store(true, SeqCst);
    s.put(ID, "pcm16", b"");
    assert_eq!(send(Command::Status).snapshot.unwrap().jobs.len(), 1);
    assert!(
        send(Command::RemoveJob(ID.into()))
            .snapshot
            .unwrap()
            .jobs
            .is_empty()
    );
    send(Command::RevokeToken(snapshot.config.tokens[1].hash.clone()));
    assert_eq!(s.call("GET", "/v1/info", b"").0, 401);
}

#[test]
fn web_admin_is_off_by_default_and_only_for_listed_users() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    const ME: (&str, &str) = ("tailscale-user-login", "me@example.com");
    const HOST: (&str, &str) = ("host", "mac.example.ts.net:8443");
    const ADMIN: (&str, &str) = ("x-libreomi-admin", "1");
    const TYPE: (&str, &str) = ("content-type", "application/json");
    let post = |headers: &[(&str, &str)], command: &Command| {
        // 거절은 JSON이 아닐 수 있어 상태 줄만 읽는다.
        let body = serde_json::to_string(command).unwrap();
        let mut raw = TcpStream::connect(s.addr).unwrap();
        let mut head = "POST /admin/api HTTP/1.1\r\nconnection: close\r\n".to_owned();
        for (name, value) in headers {
            head += &format!("{name}: {value}\r\n");
        }
        write!(raw, "{head}content-length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut answer = String::new();
        raw.read_to_string(&mut answer).unwrap();
        let status: u16 = answer[9..12].parse().unwrap();
        (status, answer)
    };
    let all = [ME, HOST, ADMIN, TYPE];
    let error = |command| s.service.execute(command).error;
    assert_eq!(post(&all, &Command::Status).0, 404);
    assert!(error(Command::Web(true)).is_some(), "사용자가 없다");
    assert_eq!(error(Command::Users(vec![ME.1.into()])), None);
    assert_eq!(post(&all, &Command::Status).0, 404);
    assert_eq!(error(Command::Web(true)), None);

    let (status, answer) = post(&all, &Command::IssueToken("웹".into()));
    assert_eq!(status, 200);
    assert!(answer.contains("frame-ancestors 'none'"));
    assert_eq!(s.service.store.get().tokens.len(), 2);

    let you = ("tailscale-user-login", "you@example.com");
    let rebound = ("host", "evil.example:7443");
    for headers in [
        &[HOST, ADMIN, TYPE][..],
        &[you, HOST, ADMIN, TYPE],
        &[ME, rebound, ADMIN, TYPE],
        &[ME, HOST, TYPE],
    ] {
        let status = post(headers, &Command::IssueToken("침입".into())).0;
        assert_eq!(status, 403, "{headers:?}");
    }
    for command in [
        Command::Web(false),
        Command::Users(Vec::new()),
        Command::Listen("0.0.0.0:1".parse().unwrap()),
    ] {
        assert_eq!(post(&all, &command).0, 403);
    }
    let config = s.service.store.get();
    assert_eq!((config.tokens.len(), config.web), (2, true));
    assert_eq!(error(Command::Users(Vec::new())), None);
    assert!(!s.service.store.get().web);
}

// --- 코어의 클라이언트 ---------------------------------------------------------

mod core_client {
    use std::sync::mpsc;

    use weft_core::{
        backend::{
            AudioFormat, BackendError, Cancel, LlmBackend, LlmMessage, LlmRequest, SttBackend,
            SttEvent, SttOptions, openai::OpenAi, server::Server as Client,
        },
        recording::{RecordingFile, RecordingWriter},
    };

    use super::*;

    const OPTIONS: SttOptions = SttOptions {
        input: AudioFormat::Pcm16,
        language: String::new(),
        terms: Vec::new(),
    };

    fn client(s: &Server) -> Client {
        Client::new(&format!("http://{}", s.addr), &s.token)
    }

    fn recorded(dir: &Path, repeat: usize) -> RecordingFile {
        let path = dir.join(format!("{ID}.rec"));
        let mut writer = RecordingWriter::create(&path).unwrap();
        for _ in 0..repeat {
            for frame in bytes(&two_utterances()).chunks(640) {
                writer.write(frame).unwrap();
            }
        }
        writer.finish().unwrap();
        RecordingFile {
            path,
            format: AudioFormat::Pcm16,
            started_at: AT,
        }
    }

    #[test]
    fn info_reads_a_server_without_models() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::default();
        fake.not_ready.store(true, SeqCst);
        fake.no_model.store(true, SeqCst);
        let s = start_with(dir.path(), fake, MAX_UPLOAD);
        let info = client(&s).info(&Cancel::default()).unwrap();
        assert_eq!((info.stt.model.as_str(), info.stt.ready), ("", false));
    }

    #[test]
    fn a_recording_is_transcribed_and_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let s = start(&dir.path().join("server"));
        let recording = recorded(dir.path(), 1);
        let cancel = Cancel::default();
        let got = client(&s)
            .transcribe(&recording, &OPTIONS, &cancel)
            .unwrap();
        assert_eq!(got.len(), 2);
        assert!((got[0].start_at.unwrap() - AT - 1_000).abs() <= 500);
        client(&s).forget(&recording, &cancel).unwrap();
        assert!(s.files().is_empty());
    }

    /// 소켓 버퍼보다 큰 본문이어야 거절이 끊긴 연결로 보일 수 있다.
    #[test]
    fn a_refused_upload_is_not_retried() {
        let dir = tempfile::tempdir().unwrap();
        let s = start_with(&dir.path().join("server"), Fake::default(), 1_000);
        let recording = recorded(dir.path(), 60);
        assert!(std::fs::metadata(&recording.path).unwrap().len() > 8_000_000);
        for _ in 0..5 {
            let got = client(&s).transcribe(&recording, &OPTIONS, &Cancel::default());
            assert!(matches!(got, Err(BackendError::Permanent(_))), "{got:?}");
        }
    }

    #[test]
    fn live_waits_for_the_model_and_then_transcribes() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::default();
        fake.not_ready.store(true, SeqCst);
        let s = start_with(dir.path(), fake, MAX_UPLOAD);
        let (tx, rx) = mpsc::channel();
        let sink = Box::new(move |event| drop(tx.send(event)));
        let mut live = client(&s).open_live(&OPTIONS, sink).unwrap();
        let next = || rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(next(), SttEvent::Interrupted(_)));
        s.infer.not_ready.store(false, SeqCst);
        while next() != SttEvent::Ready {}
        for (i, frame) in bytes(&two_utterances()).chunks(640).enumerate() {
            live.feed(frame, AT + i as i64 * 20);
        }
        live.finish();
        let mut segments = Vec::new();
        loop {
            match next() {
                SttEvent::Segment(segment) => segments.push(segment),
                SttEvent::Finished => break,
                SttEvent::Partial(_) => {}
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(segments.len(), 2);
        assert!((segments[1].start_at.unwrap() - AT - 4_500).abs() <= 500);
    }

    #[test]
    fn chat_and_its_errors() {
        let dir = tempfile::tempdir().unwrap();
        let s = start(dir.path());
        let llm = OpenAi::server(&format!("http://{}", s.addr), &s.token);
        let mut request = LlmRequest {
            system: "요약".into(),
            messages: vec![LlmMessage {
                from_user: true,
                text: "안녕".into(),
            }],
            max_tokens: 100,
            json_schema: None,
            session_id: None,
        };
        let cancel = Cancel::default();
        assert_eq!(llm.complete(&request, &cancel).unwrap().text, "답");
        request.max_tokens = 0;
        let got = llm.complete(&request, &cancel);
        assert!(matches!(got, Err(BackendError::Permanent(_))), "{got:?}");
        s.infer.not_ready.store(true, SeqCst);
        let got = llm.complete(&request, &cancel);
        assert!(matches!(got, Err(BackendError::Retryable(_))), "{got:?}");
    }
}
