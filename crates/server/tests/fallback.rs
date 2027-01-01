//! OP-32 통합 테스트: 과부하 신호(`/v1/info` `queue`, `503 overloaded`),
//! 로컬↔클라우드 STT/LLM Fallback, 실시간 `/v1/stream` 클라우드 중계·전환,
//! `secrets.json`(0600)·무노출·웹 `SetSecret` 403, OpenAI↔`LlmRequest` 실 HTTP 왕복.

mod speech;

use std::{
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tungstenite::{Message, WebSocket, client::IntoClientRequest, stream::MaybeTlsStream};
use weft_core::{
    backend::{
        AudioFormat, BackendError, BackendResult, Cancel, LiveTranscriber, LlmBackend, LlmReply,
        LlmRequest, SttBackend, SttEvent, SttOptions, SttSink, openai::OpenAi,
    },
    model::Segment,
    recording::RecordingFile,
};
use weft_server::{
    MAX_UPLOAD, Service,
    admin::{Command, request},
    api,
    cloud::CloudFactory,
    config::{Config, LlmProvider, SecretKey, Store, SttProvider},
    infer::{InferError, Inference, RoleStatus},
    logs,
    models::Role,
};

const ID_1: &str = "11111111-2222-4333-8444-555555555501";
const ID_2: &str = "11111111-2222-4333-8444-555555555502";
const ID_3: &str = "11111111-2222-4333-8444-555555555503";
const AT: i64 = 1_790_000_000_000;

#[derive(Default)]
struct FakeInfer {
    stt_ready: AtomicBool,
    llm_ready: AtomicBool,
    stt_fail: AtomicBool,
    llm_fail: AtomicBool,
    stt_calls: AtomicU32,
    llm_calls: AtomicU32,
}

impl FakeInfer {
    fn ready() -> Self {
        Self {
            stt_ready: AtomicBool::new(true),
            llm_ready: AtomicBool::new(true),
            ..Default::default()
        }
    }
}

impl Inference for FakeInfer {
    fn status(&self, role: Role) -> RoleStatus {
        let ready = match role {
            Role::Stt => self.stt_ready.load(SeqCst),
            Role::Llm => self.llm_ready.load(SeqCst),
        };
        RoleStatus {
            model: Some("local-fake".into()),
            ready,
            detail: if ready { "준비됨" } else { "꺼짐" }.into(),
        }
    }

    fn transcribe(&self, _pcm: &[i16], language: &str) -> Result<String, InferError> {
        self.stt_calls.fetch_add(1, SeqCst);
        if self.stt_fail.load(SeqCst) {
            return Err(InferError::Unavailable);
        }
        Ok(format!("로컬 {language}"))
    }

    fn complete(&self, _body: &Value) -> Result<Value, InferError> {
        self.llm_calls.fetch_add(1, SeqCst);
        if self.llm_fail.load(SeqCst) {
            return Err(InferError::Unavailable);
        }
        Ok(json!({
            "choices": [{"message": {"content": "로컬 답변"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 2, "completion_tokens": 3},
        }))
    }
}

#[derive(Clone, Copy)]
enum CloudMode {
    Ok,
    Retryable,
    Permanent,
    LiveNeedsPcm,
    LiveFailOpen,
    LiveFailBeforeReady,
}

struct FakeCloudStt {
    label: &'static str,
    mode: CloudMode,
    calls: Arc<AtomicU32>,
    fed_bytes: Arc<Mutex<Vec<usize>>>,
}

impl SttBackend for FakeCloudStt {
    fn open_live(
        &self,
        _options: &SttOptions,
        sink: SttSink,
    ) -> BackendResult<Box<dyn LiveTranscriber>> {
        self.calls.fetch_add(1, SeqCst);
        match self.mode {
            CloudMode::LiveFailOpen => Err(BackendError::Retryable("open failed".into())),
            CloudMode::LiveFailBeforeReady => {
                sink(SttEvent::Failed(BackendError::Retryable(
                    "early fail".into(),
                )));
                Ok(Box::new(FakeLive {
                    format: AudioFormat::Opus,
                    sink,
                    fed_bytes: self.fed_bytes.clone(),
                    auto_ready: false,
                }))
            }
            CloudMode::LiveNeedsPcm => {
                sink(SttEvent::Ready);
                Ok(Box::new(FakeLive {
                    format: AudioFormat::Pcm16,
                    sink,
                    fed_bytes: self.fed_bytes.clone(),
                    auto_ready: true,
                }))
            }
            _ => {
                sink(SttEvent::Ready);
                Ok(Box::new(FakeLive {
                    format: AudioFormat::Opus,
                    sink,
                    fed_bytes: self.fed_bytes.clone(),
                    auto_ready: true,
                }))
            }
        }
    }

    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        _cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        self.calls.fetch_add(1, SeqCst);
        match self.mode {
            CloudMode::Retryable => Err(BackendError::Retryable("HTTP 503 busy".into())),
            CloudMode::Permanent => Err(BackendError::Permanent("HTTP 400 bad audio".into())),
            _ => Ok(vec![Segment {
                text: format!("{} {}", self.label, options.language),
                speaker_id: 2,
                start: 0.0,
                end: 1.0,
                is_user: false,
                start_at: Some(recording.started_at),
                end_at: Some(recording.started_at + 1_000),
                raw_text: None,
                user_edited: false,
            }]),
        }
    }
}

struct FakeLive {
    format: AudioFormat,
    sink: SttSink,
    fed_bytes: Arc<Mutex<Vec<usize>>>,
    auto_ready: bool,
}

impl LiveTranscriber for FakeLive {
    fn format(&self) -> AudioFormat {
        self.format
    }

    fn feed(&mut self, audio: &[u8], at: i64) {
        self.fed_bytes.lock().unwrap().push(audio.len());
        if self.auto_ready && self.fed_bytes.lock().unwrap().len() == 1 {
            (self.sink)(SttEvent::Partial("중간".into()));
            (self.sink)(SttEvent::Segment(Segment {
                text: "실시간 클라우드".into(),
                speaker_id: 1,
                start: 0.0,
                end: 0.5,
                is_user: false,
                start_at: Some(at),
                end_at: Some(at + 500),
                raw_text: None,
                user_edited: false,
            }));
        }
    }

    fn finish(&mut self) {
        (self.sink)(SttEvent::Finished);
    }
}

struct FakeCloudFactory {
    gemini_mode: Mutex<CloudMode>,
    deepgram_mode: Mutex<CloudMode>,
    gemini_calls: Arc<AtomicU32>,
    deepgram_calls: Arc<AtomicU32>,
    acp_calls: Arc<AtomicU32>,
    fed_bytes: Arc<Mutex<Vec<usize>>>,
}

impl Default for FakeCloudFactory {
    fn default() -> Self {
        Self {
            gemini_mode: Mutex::new(CloudMode::Ok),
            deepgram_mode: Mutex::new(CloudMode::Ok),
            gemini_calls: Arc::default(),
            deepgram_calls: Arc::default(),
            acp_calls: Arc::default(),
            fed_bytes: Arc::default(),
        }
    }
}

impl CloudFactory for FakeCloudFactory {
    fn stt(
        &self,
        provider: SttProvider,
        _config: &Config,
        store: &Store,
        _live: bool,
    ) -> Option<(String, Box<dyn SttBackend>)> {
        match provider {
            SttProvider::Local => None,
            SttProvider::Gemini => {
                store.secret(SecretKey::Gemini)?;
                Some((
                    "gemini-fake".into(),
                    Box::new(FakeCloudStt {
                        label: "gemini",
                        mode: *self.gemini_mode.lock().unwrap(),
                        calls: self.gemini_calls.clone(),
                        fed_bytes: self.fed_bytes.clone(),
                    }),
                ))
            }
            SttProvider::Deepgram => {
                store.secret(SecretKey::Deepgram)?;
                Some((
                    "nova-fake".into(),
                    Box::new(FakeCloudStt {
                        label: "deepgram",
                        mode: *self.deepgram_mode.lock().unwrap(),
                        calls: self.deepgram_calls.clone(),
                        fed_bytes: self.fed_bytes.clone(),
                    }),
                ))
            }
        }
    }

    fn llm(
        &self,
        provider: LlmProvider,
        config: &Config,
        store: &Store,
    ) -> Option<(String, Box<dyn LlmBackend>)> {
        match provider {
            LlmProvider::Custom => {
                let url = config.custom_llm_url.as_deref()?;
                let model = config.custom_llm_model.as_deref()?;
                let key = store.secret(SecretKey::CustomLlm).unwrap_or_default();
                let client = OpenAi::custom(url, &key, model);
                let name = client.model().to_owned();
                Some((name, Box::new(client)))
            }
            LlmProvider::Openai => {
                store.secret(SecretKey::Openai)?;
                Some((
                    "openai-fake".into(),
                    Box::new(StaticLlm(Err(BackendError::Retryable("HTTP 503".into())))),
                ))
            }
            _ => None,
        }
    }

    fn acp_complete(
        &self,
        config: &Config,
        _store: &Store,
        _body: &Value,
    ) -> Result<(String, Value), InferError> {
        self.acp_calls.fetch_add(1, SeqCst);
        let model = config
            .effective_acp_model()
            .unwrap_or("claude-haiku")
            .to_owned();
        Ok((
            model,
            json!({
                "choices": [{"message": {"content": "acp 답변"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 4, "completion_tokens": 5},
            }),
        ))
    }
}

struct StaticLlm(Result<LlmReply, BackendError>);

impl LlmBackend for StaticLlm {
    fn complete(&self, _request: &LlmRequest, _cancel: &Cancel) -> BackendResult<LlmReply> {
        self.0.clone()
    }

    fn max_input_chars(&self) -> usize {
        10_000
    }
}

struct Harness {
    infer: Arc<FakeInfer>,
    cloud: Arc<FakeCloudFactory>,
    service: Arc<Service>,
    addr: SocketAddr,
    token: String,
    _runtime: tokio::runtime::Runtime,
}

impl Harness {
    fn start(dir: &Path, infer: FakeInfer) -> Self {
        let infer = Arc::new(infer);
        let cloud = Arc::new(FakeCloudFactory::default());
        let store = Arc::new(Store::open(dir.into()).unwrap());
        let token = store.issue_token("시험").unwrap();
        let service =
            Service::open_with_cloud(store, infer.clone(), cloud.clone(), MAX_UPLOAD).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let addr = listener.local_addr().unwrap();
        runtime.spawn(axum::serve(listener, api::router(service.clone())).into_future());
        Self {
            infer,
            cloud,
            service,
            addr,
            token,
            _runtime: runtime,
        }
    }

    fn call(&self, method: &str, path: &str, body: &[u8]) -> (u16, Value) {
        self.call_with_headers(method, path, body, &[])
    }

    fn call_with_headers(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        extra: &[(&str, &str)],
    ) -> (u16, Value) {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        let url = format!("http://{}{path}", self.addr);
        let auth = format!("Bearer {}", self.token);
        let mut req = ureq::http::Request::builder()
            .method(method)
            .uri(&url)
            .header("Authorization", &auth)
            .header("X-LibreOmi-Protocol", "1");
        if method == "PUT" {
            req = req.header("Content-Type", "application/octet-stream");
        } else if method == "POST" {
            req = req.header("Content-Type", "application/json");
        }
        for (name, value) in extra {
            req = req.header(*name, *value);
        }
        let send_body = match method {
            "GET" | "DELETE" => ureq::SendBody::none(),
            _ => ureq::SendBody::from_owned_reader(std::io::Cursor::new(body.to_vec())),
        };
        let mut resp = agent.run(req.body(send_body).unwrap()).unwrap();
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        let json = serde_json::from_str(&text).unwrap_or(Value::Null);
        (status, json)
    }

    fn put(&self, id: &str, pcm_samples: usize) -> (u16, Value) {
        let pcm = vec![0u8; pcm_samples * 2];
        let mut rec = Vec::with_capacity(4 + pcm.len());
        rec.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        rec.extend_from_slice(&pcm);
        self.call(
            "PUT",
            &format!("/v1/recordings/{id}?codec=pcm16&started_at={AT}&language=ko"),
            &rec,
        )
    }

    fn ws(&self) -> WebSocket<MaybeTlsStream<TcpStream>> {
        self.ws_with_headers(&[])
    }

    fn ws_with_headers(&self, extra: &[(&str, &str)]) -> WebSocket<MaybeTlsStream<TcpStream>> {
        let mut req = format!("ws://{}/v1/stream", self.addr)
            .into_client_request()
            .unwrap();
        let h = req.headers_mut();
        h.insert(
            "Authorization",
            format!("Bearer {}", self.token).parse().unwrap(),
        );
        h.insert("X-LibreOmi-Protocol", "1".parse().unwrap());
        for (name, value) in extra {
            h.insert(
                tungstenite::http::header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        let (socket, _) = tungstenite::connect(req).unwrap();
        socket
    }
}

fn until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !check() {
        assert!(Instant::now() < deadline, "timeout: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn speech_pcm() -> Vec<u8> {
    let mut pcm = speech::fake_speech(1_500);
    pcm.resize(pcm.len() + 16_000, 0);
    let mut bytes = Vec::new();
    for chunk in pcm.chunks(320) {
        let len = (chunk.len() * 2) as u32;
        bytes.extend_from_slice(&len.to_le_bytes());
        for s in chunk {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
    }
    bytes
}

fn read_json_msg(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>) -> Option<Value> {
    loop {
        match ws.read().ok()? {
            Message::Text(text) => return serde_json::from_str(&text).ok(),
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => return None,
        }
    }
}

struct FakeOpenAiServer {
    url: String,
    seen: Arc<Mutex<Vec<Value>>>,
    _handle: thread::JoinHandle<()>,
}

fn spawn_fake_openai(status: u16, reply: Value) -> FakeOpenAiServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_bg = seen.clone();
    let handle = thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let header_end = loop {
                let n = stream.read(&mut tmp).unwrap_or(0);
                if n == 0 {
                    break None;
                }
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break Some(pos + 4);
                }
            };
            let Some(start) = header_end else {
                continue;
            };
            let head = String::from_utf8_lossy(&buf[..start]);
            let len: usize = head
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse().ok())?
                })
                .unwrap_or(0);
            while buf.len() < start + len {
                let n = stream.read(&mut tmp).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
            }
            if let Ok(json) = serde_json::from_slice::<Value>(&buf[start..start + len]) {
                seen_bg.lock().unwrap().push(json);
            }
            let body = reply.to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    FakeOpenAiServer {
        url: format!("http://{addr}/v1"),
        seen,
        _handle: handle,
    }
}

#[test]
fn info_reports_queue_and_overload_rejects_expect_100_continue_before_body() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::start(dir.path(), FakeInfer::default());

    let (status, info) = h.call("GET", "/v1/info", b"");
    assert_eq!(status, 200);
    assert_eq!(
        info["queue"],
        json!({"queued": 0, "running": 0, "pending_audio_ms": 0, "overloaded": false})
    );

    // 대기 건수 상한 1건 설정
    h.service.execute(Command::SetOverloadLimits {
        max_queued_jobs: Some(1),
        max_pending_audio_minutes: None,
    });
    assert_eq!(h.put(ID_1, 16_000).0, 202);
    let (_, info) = h.call("GET", "/v1/info", b"");
    assert_eq!(
        info["queue"],
        json!({"queued": 1, "running": 0, "pending_audio_ms": 1_000, "overloaded": true})
    );

    // Expect: 100-continue로 새 id를 올리면 본문을 받기 전에 503 overloaded로 거절한다.
    let mut raw = TcpStream::connect(h.addr).unwrap();
    raw.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    write!(
        raw,
        "PUT /v1/recordings/{ID_2}?codec=pcm16&started_at={AT}&language=ko HTTP/1.1\r\n\
         Host: localhost\r\n\
         Authorization: Bearer {}\r\n\
         X-LibreOmi-Protocol: 1\r\n\
         Expect: 100-continue\r\n\
         Content-Length: 1024\r\n\
         Connection: close\r\n\r\n",
        h.token
    )
    .unwrap();
    let mut resp = String::new();
    raw.read_to_string(&mut resp).unwrap();
    assert!(!resp.contains("100 Continue"), "{resp}");
    assert!(resp.starts_with("HTTP/1.1 503"), "{resp}");
    let body: Value = serde_json::from_str(resp.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["error"]["code"], "overloaded");

    // 이미 수락된 id는 과부하 중에도 200 OK를 돌려주고 GET·DELETE도 동작한다.
    assert_eq!(h.put(ID_1, 16_000).0, 200);
    assert_eq!(h.call("GET", &format!("/v1/recordings/{ID_1}"), b"").0, 200);
    assert_eq!(
        h.call("DELETE", &format!("/v1/recordings/{ID_1}"), b"").0,
        204
    );

    let (_, info) = h.call("GET", "/v1/info", b"");
    assert_eq!(info["queue"]["overloaded"], false);
    assert_eq!(h.put(ID_3, 16_000).0, 202);
}

#[test]
fn file_stt_falls_back_both_ways_and_stops_on_permanent_error() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::start(dir.path(), FakeInfer::default());
    h.service
        .store
        .set_secret(SecretKey::Gemini, Some("g-key"))
        .unwrap();
    h.service
        .store
        .set_secret(SecretKey::Deepgram, Some("d-key"))
        .unwrap();

    // 로컬 미준비 -> 클라우드 Gemini Fallback
    h.service.execute(Command::SetSttRouting {
        primary: SttProvider::Local,
        fallbacks: vec![SttProvider::Gemini],
        gemini_model: None,
        deepgram_model: None,
    });
    assert_eq!(h.call("GET", "/v1/info", b"").1["stt"]["ready"], true);
    assert_eq!(h.put(ID_1, 16_000).0, 202);
    until("gemini fallback done", || {
        h.call("GET", &format!("/v1/recordings/{ID_1}"), b"").1["status"] == "done"
    });
    let view = h.call("GET", &format!("/v1/recordings/{ID_1}"), b"").1;
    assert_eq!(view["segments"][0]["text"], "gemini ko");
    assert_eq!(h.cloud.gemini_calls.load(SeqCst), 1);

    // 클라우드 Gemini(Retryable) -> Deepgram(Ok)
    *h.cloud.gemini_mode.lock().unwrap() = CloudMode::Retryable;
    h.service.execute(Command::SetSttRouting {
        primary: SttProvider::Gemini,
        fallbacks: vec![SttProvider::Deepgram, SttProvider::Local],
        gemini_model: None,
        deepgram_model: None,
    });
    assert_eq!(h.put(ID_2, 16_000).0, 202);
    until("deepgram fallback done", || {
        h.call("GET", &format!("/v1/recordings/{ID_2}"), b"").1["status"] == "done"
    });
    let view = h.call("GET", &format!("/v1/recordings/{ID_2}"), b"").1;
    assert_eq!(view["segments"][0]["text"], "deepgram ko");

    // 클라우드 Permanent 오류는 Fallback을 부르지 않고 즉시 실패한다.
    let dg_before = h.cloud.deepgram_calls.load(SeqCst);
    *h.cloud.gemini_mode.lock().unwrap() = CloudMode::Permanent;
    assert_eq!(h.put(ID_3, 16_000).0, 202);
    until("permanent failed", || {
        h.call("GET", &format!("/v1/recordings/{ID_3}"), b"").1["status"] == "failed"
    });
    let view = h.call("GET", &format!("/v1/recordings/{ID_3}"), b"").1;
    assert_eq!(view["error"]["retryable"], false);
    assert_eq!(h.cloud.deepgram_calls.load(SeqCst), dg_before);

    // 클라우드 실패 -> 로컬 Fallback (발화 단위)
    *h.cloud.gemini_mode.lock().unwrap() = CloudMode::Retryable;
    h.infer.stt_ready.store(true, SeqCst);
    h.service.execute(Command::SetSttRouting {
        primary: SttProvider::Gemini,
        fallbacks: vec![SttProvider::Local],
        gemini_model: None,
        deepgram_model: None,
    });
    let id_local = "11111111-2222-4333-8444-555555555504";
    let rec = speech_pcm();
    assert_eq!(
        h.call(
            "PUT",
            &format!("/v1/recordings/{id_local}?codec=pcm16&started_at={AT}&language=ko"),
            &rec
        )
        .0,
        202
    );
    until("local fallback done", || {
        h.call("GET", &format!("/v1/recordings/{id_local}"), b"").1["status"] == "done"
    });
    let view = h.call("GET", &format!("/v1/recordings/{id_local}"), b"").1;
    assert_eq!(view["segments"][0]["text"], "로컬 ko");
}

#[test]
fn stream_relays_cloud_live_decodes_opus_and_falls_back_to_local() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::start(dir.path(), FakeInfer::ready());
    h.service
        .store
        .set_secret(SecretKey::Gemini, Some("g-key"))
        .unwrap();
    h.service.execute(Command::SetSttRouting {
        primary: SttProvider::Gemini,
        fallbacks: vec![SttProvider::Local],
        gemini_model: None,
        deepgram_model: None,
    });

    // 클라우드 1순위가 PCM16만 받으면 Opus를 디코드해 넘기고 Ready/Partial/Segment/Done을 중계한다.
    *h.cloud.gemini_mode.lock().unwrap() = CloudMode::LiveNeedsPcm;
    let mut enc =
        opus::Encoder::new(16_000, opus::Channels::Mono, opus::Application::Voip).unwrap();
    let opus_frame = enc.encode_vec(&[0i16; 320], 400).unwrap();
    let mut ws = h.ws();
    ws.send(Message::Text(
        json!({"type": "start", "codec": "opus", "language": "ko"})
            .to_string()
            .into(),
    ))
    .unwrap();
    let ready = read_json_msg(&mut ws).unwrap();
    assert_eq!(ready["type"], "ready");

    let mut msg = AT.to_le_bytes().to_vec();
    msg.extend_from_slice(&opus_frame);
    ws.send(Message::Binary(msg.into())).unwrap();
    ws.send(Message::Text(json!({"type": "finish"}).to_string().into()))
        .unwrap();
    let mut saw_partial = false;
    let mut saw_segment = false;
    let mut saw_done = false;
    while let Some(v) = read_json_msg(&mut ws) {
        match v["type"].as_str() {
            Some("partial") => saw_partial = true,
            Some("segment") => {
                assert_eq!(v["text"], "실시간 클라우드");
                saw_segment = true;
            }
            Some("done") => {
                saw_done = true;
                break;
            }
            _ => {}
        }
    }
    assert!(saw_partial && saw_segment && saw_done);
    // 320 샘플 PCM16 = 640 바이트로 디코드되어 전달됐는지 확인한다.
    assert_eq!(h.cloud.fed_bytes.lock().unwrap()[0], 640);

    // open_live 실패 시 로컬 발화 단위로 이어받는다.
    *h.cloud.gemini_mode.lock().unwrap() = CloudMode::LiveFailOpen;
    let mut ws = h.ws();
    ws.send(Message::Text(
        json!({"type": "start", "codec": "pcm16", "language": "ko"})
            .to_string()
            .into(),
    ))
    .unwrap();
    let ready = read_json_msg(&mut ws).unwrap();
    assert_eq!(ready["type"], "ready");
    ws.send(Message::Text(json!({"type": "finish"}).to_string().into()))
        .unwrap();
    let done = read_json_msg(&mut ws).unwrap();
    assert_eq!(done["type"], "done");

    // Ready 수신 전 Failed 시에도 로컬로 전환한다.
    *h.cloud.gemini_mode.lock().unwrap() = CloudMode::LiveFailBeforeReady;
    let mut ws = h.ws();
    ws.send(Message::Text(
        json!({"type": "start", "codec": "pcm16", "language": "ko"})
            .to_string()
            .into(),
    ))
    .unwrap();
    let ready = read_json_msg(&mut ws).unwrap();
    assert_eq!(ready["type"], "ready");
    ws.send(Message::Text(json!({"type": "finish"}).to_string().into()))
        .unwrap();
    let done = read_json_msg(&mut ws).unwrap();
    assert_eq!(done["type"], "done");

    // 로컬 1순위 + 클라우드 Fallback: 로컬이 실패하면 발화 단위로 클라우드가 처리한다.
    *h.cloud.gemini_mode.lock().unwrap() = CloudMode::Ok;
    h.infer.stt_fail.store(true, SeqCst);
    h.service.execute(Command::SetSttRouting {
        primary: SttProvider::Local,
        fallbacks: vec![SttProvider::Gemini],
        gemini_model: None,
        deepgram_model: None,
    });
    let mut ws = h.ws();
    ws.send(Message::Text(
        json!({"type": "start", "codec": "pcm16", "language": "ko"})
            .to_string()
            .into(),
    ))
    .unwrap();
    assert_eq!(read_json_msg(&mut ws).unwrap()["type"], "ready");
    let mut pcm = speech::fake_speech(1_500);
    pcm.resize(pcm.len() + 16_000, 0);
    for (idx, chunk) in pcm.chunks(320).enumerate() {
        let mut frame = (AT + (idx as i64) * 20).to_le_bytes().to_vec();
        for s in chunk {
            frame.extend_from_slice(&s.to_le_bytes());
        }
        ws.send(Message::Binary(frame.into())).unwrap();
    }
    ws.send(Message::Text(json!({"type": "finish"}).to_string().into()))
        .unwrap();
    let mut saw_cloud_segment = false;
    let mut saw_done = false;
    while let Some(v) = read_json_msg(&mut ws) {
        match v["type"].as_str() {
            Some("segment") => {
                assert_eq!(v["text"], "gemini ko");
                saw_cloud_segment = true;
            }
            Some("done") => {
                saw_done = true;
                break;
            }
            _ => {}
        }
    }
    assert!(saw_cloud_segment && saw_done);

    // 모든 경로가 준비되지 않았으면 503 model_not_ready로 업그레이드를 거절한다.
    h.infer.stt_ready.store(false, SeqCst);
    h.service.store.set_secret(SecretKey::Gemini, None).unwrap();
    let mut raw = TcpStream::connect(h.addr).unwrap();
    raw.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    write!(
        raw,
        "GET /v1/stream HTTP/1.1\r\n\
         Host: localhost\r\n\
         Authorization: Bearer {}\r\n\
         X-LibreOmi-Protocol: 1\r\n\
         Connection: Upgrade\r\n\
         Upgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        h.token
    )
    .unwrap();
    let mut buf = [0u8; 4096];
    let n = raw.read(&mut buf).unwrap();
    let resp = String::from_utf8_lossy(&buf[..n]);
    assert!(resp.starts_with("HTTP/1.1 503"), "{resp}");
    let body: Value = serde_json::from_str(resp.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["error"]["code"], "model_not_ready");
}

#[test]
fn llm_fallback_and_openai_adapter_over_real_http() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::start(dir.path(), FakeInfer::default());
    let custom = spawn_fake_openai(
        200,
        json!({
            "choices": [{"message": {"content": "클라우드 요약"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 11, "completion_tokens": 7}
        }),
    );

    // 로컬 미준비 -> Custom OpenAI 호환 HTTP로 Fallback
    h.service.execute(Command::SetLlmRouting {
        primary: LlmProvider::Local,
        fallbacks: vec![LlmProvider::Custom],
        openai_model: None,
        gemini_model: None,
        anthropic_model: None,
        custom_url: Some(custom.url.clone()),
        custom_model: Some("custom-v1".into()),
        custom_headers: None,
        acp_model: None,
    });
    let schema = json!({"type": "object", "properties": {"ok": {"type": "boolean"}}});
    let body = json!({
        "model": "ignored",
        "messages": [
            {"role": "system", "content": "지시 1"},
            {"role": "system", "content": "지시 2"},
            {"role": "user", "content": "안녕"},
        ],
        "response_format": {"type": "json_schema", "json_schema": {"name": "s", "schema": schema}},
    });
    let (status, reply) = h.call("POST", "/v1/chat/completions", body.to_string().as_bytes());
    assert_eq!(status, 200);
    assert_eq!(reply["object"], "chat.completion");
    assert_eq!(reply["model"], "custom-v1");
    assert_eq!(reply["choices"][0]["message"]["content"], "클라우드 요약");
    assert_eq!(reply["choices"][0]["finish_reason"], "stop");
    assert_eq!(
        reply["usage"],
        json!({"prompt_tokens": 11, "completion_tokens": 7, "total_tokens": 18})
    );
    let sent = custom.seen.lock().unwrap()[0].clone();
    assert_eq!(sent["messages"][0]["role"], "system");
    assert_eq!(sent["messages"][0]["content"], "지시 1\n지시 2");
    assert_eq!(sent["max_tokens"], 4_096);

    // 잘못된 요청 형식은 400 bad_request
    let bad = json!({"messages": [{"role": "tool", "content": "x"}]});
    let (status, err) = h.call("POST", "/v1/chat/completions", bad.to_string().as_bytes());
    assert_eq!(
        (status, &err["error"]["code"]),
        (400, &json!("bad_request"))
    );

    // OpenAI 503 실패 -> 로컬 Fallback
    h.service
        .store
        .set_secret(SecretKey::Openai, Some("oa-key"))
        .unwrap();
    h.infer.llm_ready.store(true, SeqCst);
    h.service.execute(Command::SetLlmRouting {
        primary: LlmProvider::Openai,
        fallbacks: vec![LlmProvider::Local],
        openai_model: None,
        gemini_model: None,
        anthropic_model: None,
        custom_url: None,
        custom_model: None,
        custom_headers: None,
        acp_model: None,
    });
    let req = json!({"messages": [{"role": "user", "content": "질문"}]});
    let (status, reply) = h.call("POST", "/v1/chat/completions", req.to_string().as_bytes());
    assert_eq!(status, 200);
    assert_eq!(reply["choices"][0]["message"]["content"], "로컬 답변");

    // 문맥 초과(Permanent)는 Fallback하지 않고 400 context_too_long
    let overflow = spawn_fake_openai(
        400,
        json!({"error": {"message": "maximum context length exceeded sk-secret-leak"}}),
    );
    h.service.execute(Command::SetLlmRouting {
        primary: LlmProvider::Custom,
        fallbacks: vec![LlmProvider::Local],
        openai_model: None,
        gemini_model: None,
        anthropic_model: None,
        custom_url: Some(overflow.url.clone()),
        custom_model: Some("custom-v1".into()),
        custom_headers: None,
        acp_model: None,
    });
    let (status, err) = h.call("POST", "/v1/chat/completions", req.to_string().as_bytes());
    assert_eq!(
        (status, &err["error"]["code"]),
        (400, &json!("context_too_long"))
    );
    assert!(!err.to_string().contains("sk-secret-leak"));
}

#[test]
fn secrets_stay_in_0600_file_and_web_admin_rejects_secret_changes() {
    logs::init(false);
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::start(dir.path(), FakeInfer::ready());
    h.service.open_admin().unwrap();
    let secret = "sk-never-expose-987654";

    let reply = request(
        dir.path(),
        &Command::SetSecret {
            key: SecretKey::Gemini,
            value: Some(secret.into()),
        },
    )
    .unwrap();
    assert!(reply.error.is_none());
    let snap = reply.snapshot.unwrap();
    assert!(snap.secrets.gemini);
    assert!(!serde_json::to_string(&snap).unwrap().contains(secret));
    let mode = fs::metadata(dir.path().join("secrets.json"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    assert!(
        !fs::read_to_string(dir.path().join("config.json"))
            .unwrap()
            .contains(secret)
    );
    assert!(logs::recent().iter().all(|line| !line.contains(secret)));

    // 웹 관리 화면은 SetSecret을 403으로 거절하고 라우팅/상한 명령은 허용한다.
    h.service
        .execute(Command::Users(vec!["me@example.com".into()]));
    h.service.execute(Command::Web(true));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    let post = |cmd: &Command| {
        let mut resp = agent
            .post(format!("http://{}/admin/api", h.addr))
            .header("tailscale-user-login", "me@example.com")
            .header("host", "mac.example.ts.net:8443")
            .header("x-libreomi-admin", "1")
            .header("content-type", "application/json")
            .send(serde_json::to_string(cmd).unwrap().as_bytes())
            .unwrap();
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        (status, body)
    };
    let (status, _) = post(&Command::SetSecret {
        key: SecretKey::Openai,
        value: Some("oa-blocked".into()),
    });
    assert_eq!(status, 403);
    assert!(!h.service.store.secrets_status().openai);

    let (status, body) = post(&Command::SetOverloadLimits {
        max_queued_jobs: Some(4),
        max_pending_audio_minutes: Some(15),
    });
    assert_eq!(status, 200);
    assert!(!body.contains(secret));
    assert_eq!(
        h.service.store.get().overload_limits(),
        (Some(4), Some(15 * 60_000))
    );
}

#[test]
fn info_reports_egress_flags_for_cloud_and_acp() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::start(dir.path(), FakeInfer::ready());

    // 기본값: 로컬 전용, local_only_capable=true
    let (status, info) = h.call("GET", "/v1/info", b"");
    assert_eq!(status, 200);
    assert_eq!(
        info["egress"],
        json!({
            "local_only_capable": true,
            "stt_uses_external": false,
            "llm_uses_external": false,
            "llm_uses_acp": false,
        })
    );

    // Fallback에 클라우드 STT + 클라우드 LLM + ACP 포함
    h.service.execute(Command::SetSttRouting {
        primary: SttProvider::Local,
        fallbacks: vec![SttProvider::Gemini],
        gemini_model: None,
        deepgram_model: None,
    });
    h.service.execute(Command::SetLlmRouting {
        primary: LlmProvider::Local,
        fallbacks: vec![LlmProvider::Openai, LlmProvider::Acp],
        openai_model: None,
        gemini_model: None,
        anthropic_model: None,
        custom_url: None,
        custom_model: None,
        custom_headers: None,
        acp_model: Some("claude-haiku".into()),
    });
    let (_, info) = h.call("GET", "/v1/info", b"");
    assert_eq!(
        info["egress"],
        json!({
            "local_only_capable": true,
            "stt_uses_external": true,
            "llm_uses_external": true,
            "llm_uses_acp": true,
        })
    );

    // 구 ACP 설정(llm_primary=Local, llm_model=claude-haiku)도 llm_uses_acp=true로 보고한다.
    h.service.execute(Command::SetLlmRouting {
        primary: LlmProvider::Local,
        fallbacks: vec![],
        openai_model: None,
        gemini_model: None,
        anthropic_model: None,
        custom_url: None,
        custom_model: None,
        custom_headers: None,
        acp_model: None,
    });
    h.service
        .store
        .update(|c| c.llm_model = Some("claude-haiku".into()))
        .unwrap();
    let (_, info) = h.call("GET", "/v1/info", b"");
    assert_eq!(
        info["egress"],
        json!({
            "local_only_capable": true,
            "stt_uses_external": true,
            "llm_uses_external": false,
            "llm_uses_acp": true,
        })
    );
}

#[test]
fn local_only_blocks_cloud_stt_for_file_and_stream() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::start(dir.path(), FakeInfer::ready());
    h.service
        .store
        .set_secret(SecretKey::Gemini, Some("g-key"))
        .unwrap();
    h.service
        .store
        .set_secret(SecretKey::Deepgram, Some("d-key"))
        .unwrap();

    // 1) 클라우드 1순위 + 로컬 Fallback: 두 헤더 모두 로컬만 사용하고 클라우드는 0회 호출한다.
    h.service.execute(Command::SetSttRouting {
        primary: SttProvider::Gemini,
        fallbacks: vec![SttProvider::Deepgram, SttProvider::Local],
        gemini_model: None,
        deepgram_model: None,
    });
    let rec = speech_pcm();
    for (idx, (header, value)) in [
        ("X-Weft-Local-Only", "1"),
        ("X-LibreOmi-Local-Only", " TRUE "),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("22222222-2222-4333-8444-55555555550{idx}");
        let (status, _) = h.call_with_headers(
            "PUT",
            &format!("/v1/recordings/{id}?codec=pcm16&started_at={AT}&language=ko"),
            &rec,
            &[(header, value)],
        );
        assert_eq!(status, 202);
        until("local-only file done", || {
            h.call("GET", &format!("/v1/recordings/{id}"), b"").1["status"] == "done"
        });
        let view = h.call("GET", &format!("/v1/recordings/{id}"), b"").1;
        assert_eq!(view["segments"][0]["text"], "로컬 ko");
        assert_eq!(h.cloud.gemini_calls.load(SeqCst), 0);
        assert_eq!(h.cloud.deepgram_calls.load(SeqCst), 0);

        // 실시간 스트림도 클라우드 open_live를 열지 않고 로컬 발화 세션만 사용한다.
        let mut ws = h.ws_with_headers(&[(header, value)]);
        ws.send(Message::Text(
            json!({"type": "start", "codec": "pcm16", "language": "ko"})
                .to_string()
                .into(),
        ))
        .unwrap();
        assert_eq!(read_json_msg(&mut ws).unwrap()["type"], "ready");
        let mut pcm = speech::fake_speech(1_500);
        pcm.resize(pcm.len() + 16_000, 0);
        for (frame_idx, chunk) in pcm.chunks(320).enumerate() {
            let mut frame = (AT + (frame_idx as i64) * 20).to_le_bytes().to_vec();
            for s in chunk {
                frame.extend_from_slice(&s.to_le_bytes());
            }
            ws.send(Message::Binary(frame.into())).unwrap();
        }
        ws.send(Message::Text(json!({"type": "finish"}).to_string().into()))
            .unwrap();
        let mut saw_local = false;
        let mut saw_done = false;
        while let Some(v) = read_json_msg(&mut ws) {
            match v["type"].as_str() {
                Some("segment") => {
                    assert_eq!(v["text"], "로컬 ko");
                    saw_local = true;
                }
                Some("done") => {
                    saw_done = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(saw_local && saw_done);
        assert_eq!(h.cloud.gemini_calls.load(SeqCst), 0);
        assert_eq!(h.cloud.deepgram_calls.load(SeqCst), 0);
    }

    // 2) 로컬 1순위 + 클라우드 Fallback에서 로컬이 실패해도 클라우드 Fallback을 부르지 않는다.
    h.infer.stt_fail.store(true, SeqCst);
    h.service.execute(Command::SetSttRouting {
        primary: SttProvider::Local,
        fallbacks: vec![SttProvider::Gemini],
        gemini_model: None,
        deepgram_model: None,
    });
    let id_fail = "22222222-2222-4333-8444-555555555510";
    let (status, _) = h.call_with_headers(
        "PUT",
        &format!("/v1/recordings/{id_fail}?codec=pcm16&started_at={AT}&language=ko"),
        &rec,
        &[("X-Weft-Local-Only", "1")],
    );
    assert_eq!(status, 202);
    until("local-only file failed without cloud", || {
        h.call("GET", &format!("/v1/recordings/{id_fail}"), b"").1["status"] == "failed"
    });
    assert_eq!(h.cloud.gemini_calls.load(SeqCst), 0);

    // 3) 로컬 미준비 상태면 503 model_not_ready, 클라우드는 0회 호출한다.
    h.infer.stt_ready.store(false, SeqCst);
    let (status, err) = h.call_with_headers(
        "PUT",
        &format!(
            "/v1/recordings/22222222-2222-4333-8444-555555555511?codec=pcm16&started_at={AT}&language=ko"
        ),
        &rec,
        &[("X-Weft-Local-Only", "1")],
    );
    assert_eq!(
        (status, &err["error"]["code"]),
        (503, &json!("model_not_ready"))
    );
    let mut raw = TcpStream::connect(h.addr).unwrap();
    raw.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    write!(
        raw,
        "GET /v1/stream HTTP/1.1\r\n\
         Host: localhost\r\n\
         Authorization: Bearer {}\r\n\
         X-Weft-Protocol: 1\r\n\
         X-LibreOmi-Local-Only: 1\r\n\
         Connection: Upgrade\r\n\
         Upgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        h.token
    )
    .unwrap();
    let mut buf = [0u8; 4096];
    let n = raw.read(&mut buf).unwrap();
    let resp = String::from_utf8_lossy(&buf[..n]);
    assert!(resp.starts_with("HTTP/1.1 503"), "{resp}");
    let body: Value = serde_json::from_str(resp.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["error"]["code"], "model_not_ready");
    assert_eq!(h.cloud.gemini_calls.load(SeqCst), 0);

    // 4) 클라우드 전용(로컬 미구성) + Expect: 100-continue -> 본문 수신 전 403 local_only_required.
    h.service.execute(Command::SetSttRouting {
        primary: SttProvider::Gemini,
        fallbacks: vec![],
        gemini_model: None,
        deepgram_model: None,
    });
    let mut raw = TcpStream::connect(h.addr).unwrap();
    raw.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    write!(
        raw,
        "PUT /v1/recordings/22222222-2222-4333-8444-555555555512?codec=pcm16&started_at={AT}&language=ko HTTP/1.1\r\n\
         Host: localhost\r\n\
         Authorization: Bearer {}\r\n\
         X-Weft-Protocol: 1\r\n\
         X-Weft-Local-Only: 1\r\n\
         Expect: 100-continue\r\n\
         Content-Length: 1024\r\n\
         Connection: close\r\n\r\n",
        h.token
    )
    .unwrap();
    let mut resp = String::new();
    raw.read_to_string(&mut resp).unwrap();
    assert!(!resp.contains("100 Continue"), "{resp}");
    assert!(resp.starts_with("HTTP/1.1 403"), "{resp}");
    let body: Value = serde_json::from_str(resp.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["error"]["code"], "local_only_required");
    let mut raw = TcpStream::connect(h.addr).unwrap();
    raw.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    write!(
        raw,
        "GET /v1/stream HTTP/1.1\r\n\
         Host: localhost\r\n\
         Authorization: Bearer {}\r\n\
         X-Weft-Protocol: 1\r\n\
         X-LibreOmi-Local-Only: 1\r\n\
         Connection: Upgrade\r\n\
         Upgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        h.token
    )
    .unwrap();
    let mut buf = [0u8; 4096];
    let n = raw.read(&mut buf).unwrap();
    let resp = String::from_utf8_lossy(&buf[..n]);
    assert!(resp.starts_with("HTTP/1.1 403"), "{resp}");
    let body: Value = serde_json::from_str(resp.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["error"]["code"], "local_only_required");
    assert_eq!(h.cloud.gemini_calls.load(SeqCst), 0);
}

#[test]
fn local_only_blocks_cloud_llm_and_acp() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::start(dir.path(), FakeInfer::ready());
    let custom = spawn_fake_openai(
        200,
        json!({
            "choices": [{"message": {"content": "클라우드 요약"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 5, "completion_tokens": 5}
        }),
    );
    let req = json!({"messages": [{"role": "user", "content": "비밀 회의 요약"}]});
    let req_bytes = req.to_string();

    // 1) 클라우드(Custom) 1순위 + ACP + 로컬 Fallback: 헤더가 없으면 클라우드가 호출되고, 헤더가 있으면 로컬만 호출된다.
    h.service.execute(Command::SetLlmRouting {
        primary: LlmProvider::Custom,
        fallbacks: vec![LlmProvider::Acp, LlmProvider::Local],
        openai_model: None,
        gemini_model: None,
        anthropic_model: None,
        custom_url: Some(custom.url.clone()),
        custom_model: Some("custom-v1".into()),
        custom_headers: None,
        acp_model: Some("claude-haiku".into()),
    });
    for (header, value) in [
        ("X-Weft-Local-Only", "1"),
        ("X-LibreOmi-Local-Only", "1"),
        ("X-Weft-Local-Only", "true"),
    ] {
        let (status, reply) = h.call_with_headers(
            "POST",
            "/v1/chat/completions",
            req_bytes.as_bytes(),
            &[(header, value)],
        );
        assert_eq!(status, 200);
        assert_eq!(reply["choices"][0]["message"]["content"], "로컬 답변");
        assert!(custom.seen.lock().unwrap().is_empty());
        assert_eq!(h.cloud.acp_calls.load(SeqCst), 0);
    }

    // 헤더 없이 호출하면 실제로 클라우드가 호출됨을 대조 확인한다.
    let (status, reply) = h.call("POST", "/v1/chat/completions", req_bytes.as_bytes());
    assert_eq!(status, 200);
    assert_eq!(reply["choices"][0]["message"]["content"], "클라우드 요약");
    assert_eq!(custom.seen.lock().unwrap().len(), 1);

    // 2) ACP 1순위 + 로컬 Fallback: 로컬 전용 헤더는 ACP를 부르지 않는다.
    h.service.execute(Command::SetLlmRouting {
        primary: LlmProvider::Acp,
        fallbacks: vec![LlmProvider::Local],
        openai_model: None,
        gemini_model: None,
        anthropic_model: None,
        custom_url: None,
        custom_model: None,
        custom_headers: None,
        acp_model: Some("claude-haiku".into()),
    });
    let (status, reply) = h.call_with_headers(
        "POST",
        "/v1/chat/completions",
        req_bytes.as_bytes(),
        &[("X-Weft-Local-Only", "1")],
    );
    assert_eq!(status, 200);
    assert_eq!(reply["choices"][0]["message"]["content"], "로컬 답변");
    assert_eq!(h.cloud.acp_calls.load(SeqCst), 0);

    // 대조: 헤더가 없으면 ACP가 호출된다.
    let (status, reply) = h.call("POST", "/v1/chat/completions", req_bytes.as_bytes());
    assert_eq!(status, 200);
    assert_eq!(reply["choices"][0]["message"]["content"], "acp 답변");
    assert_eq!(h.cloud.acp_calls.load(SeqCst), 1);

    // 3) 로컬 1순위 + 클라우드/ACP Fallback에서 로컬 실패 -> 503 model_not_ready, 외부 호출 증가 없음.
    h.infer.llm_fail.store(true, SeqCst);
    h.service.execute(Command::SetLlmRouting {
        primary: LlmProvider::Local,
        fallbacks: vec![LlmProvider::Custom, LlmProvider::Acp],
        openai_model: None,
        gemini_model: None,
        anthropic_model: None,
        custom_url: Some(custom.url.clone()),
        custom_model: Some("custom-v1".into()),
        custom_headers: None,
        acp_model: Some("claude-haiku".into()),
    });
    let (status, err) = h.call_with_headers(
        "POST",
        "/v1/chat/completions",
        req_bytes.as_bytes(),
        &[("X-LibreOmi-Local-Only", "1")],
    );
    assert_eq!(
        (status, &err["error"]["code"]),
        (503, &json!("model_not_ready"))
    );
    assert_eq!(custom.seen.lock().unwrap().len(), 1);
    assert_eq!(h.cloud.acp_calls.load(SeqCst), 1);

    // 4) 로컬 미준비 상태 -> 503 model_not_ready, 외부 호출 증가 없음.
    h.infer.llm_fail.store(false, SeqCst);
    h.infer.llm_ready.store(false, SeqCst);
    let (status, err) = h.call_with_headers(
        "POST",
        "/v1/chat/completions",
        req_bytes.as_bytes(),
        &[("X-Weft-Local-Only", "1")],
    );
    assert_eq!(
        (status, &err["error"]["code"]),
        (503, &json!("model_not_ready"))
    );
    assert_eq!(custom.seen.lock().unwrap().len(), 1);
    assert_eq!(h.cloud.acp_calls.load(SeqCst), 1);

    // 5) 클라우드/ACP 전용(로컬 미구성) -> 403 local_only_required.
    h.infer.llm_ready.store(true, SeqCst);
    h.service.execute(Command::SetLlmRouting {
        primary: LlmProvider::Acp,
        fallbacks: vec![LlmProvider::Custom],
        openai_model: None,
        gemini_model: None,
        anthropic_model: None,
        custom_url: Some(custom.url.clone()),
        custom_model: Some("custom-v1".into()),
        custom_headers: None,
        acp_model: Some("claude-haiku".into()),
    });
    let (status, err) = h.call_with_headers(
        "POST",
        "/v1/chat/completions",
        req_bytes.as_bytes(),
        &[("X-Weft-Local-Only", "1")],
    );
    assert_eq!(
        (status, &err["error"]["code"]),
        (403, &json!("local_only_required"))
    );
    assert_eq!(custom.seen.lock().unwrap().len(), 1);
    assert_eq!(h.cloud.acp_calls.load(SeqCst), 1);

    // 6) 구 ACP 설정(llm_primary=Local, llm_model=claude-haiku) -> 403 local_only_required.
    h.service.execute(Command::SetLlmRouting {
        primary: LlmProvider::Local,
        fallbacks: vec![],
        openai_model: None,
        gemini_model: None,
        anthropic_model: None,
        custom_url: None,
        custom_model: None,
        custom_headers: None,
        acp_model: None,
    });
    h.service
        .store
        .update(|c| c.llm_model = Some("claude-haiku".into()))
        .unwrap();
    let (status, err) = h.call_with_headers(
        "POST",
        "/v1/chat/completions",
        req_bytes.as_bytes(),
        &[("X-LibreOmi-Local-Only", "1")],
    );
    assert_eq!(
        (status, &err["error"]["code"]),
        (403, &json!("local_only_required"))
    );
    assert_eq!(custom.seen.lock().unwrap().len(), 1);
    assert_eq!(h.cloud.acp_calls.load(SeqCst), 1);
}
