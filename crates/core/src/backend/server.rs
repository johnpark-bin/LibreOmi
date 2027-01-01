//! 자체 서버의 전사 클라이언트. 계약: docs/specs/server-protocol.md.

use std::{
    fs::File,
    io::{self, Read},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tungstenite::Message;
use ureq::SendBody;

use super::{
    BackendError, BackendResult, Cancel, LiveTranscriber, SttBackend, SttEvent, SttOptions,
    SttSink,
    http::{
        bearer, cancellable, file_error, read_json, segment, short, transport_error, try_agent,
        wait,
    },
    live::{self, Frame, Incoming, Protocol, Timing},
};
use crate::{model::Segment, recording::RecordingFile};

pub const PROTOCOL_HEADER: (&str, &str) = ("x-weft-protocol", "1");
pub const LEGACY_PROTOCOL_HEADER: (&str, &str) = ("x-libreomi-protocol", "1");
pub const LOCAL_ONLY_HEADER: (&str, &str) = ("x-weft-local-only", "1");
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// 새 서버명(`weft-server`)과 구 서버명(`libreomi-server`)을 모두 유효 서버로 인정한다.
pub fn is_supported_server_name(name: &str) -> bool {
    matches!(name, "weft-server" | "libreomi-server")
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct ModelStatus {
    /// 아직 고르지 않았으면 비어 있다.
    #[serde(deserialize_with = "null_as_empty")]
    pub model: String,
    pub ready: bool,
}

fn null_as_empty<'de, D: serde::Deserializer<'de>>(value: D) -> Result<String, D::Error> {
    Ok(<Option<String> as serde::Deserialize>::deserialize(value)?.unwrap_or_default())
}

/// `/v1/info`가 선택적으로 돌려주는 파일 전사 대기열 상태.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct QueueInfo {
    pub queued: u32,
    pub running: u32,
    pub pending_audio_ms: u64,
    pub overloaded: bool,
}

/// `/v1/info`가 선택적으로 돌려주는 외부 전송·로컬 전용 지원 상태.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct EgressInfo {
    #[serde(default)]
    pub local_only_capable: bool,
    #[serde(default)]
    pub stt_uses_external: bool,
    #[serde(default)]
    pub llm_uses_external: bool,
    #[serde(default)]
    pub llm_uses_acp: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub stt: ModelStatus,
    pub llm: ModelStatus,
    #[serde(default)]
    pub queue: Option<QueueInfo>,
    #[serde(default)]
    pub egress: Option<EgressInfo>,
}

#[derive(Clone)]
pub struct Server {
    url: String,
    token: String,
    local_only: bool,
    timing: Timing,
    request_timeout: Duration,
    poll: (Duration, Duration),
    /// 오디오 길이와 무관하게 기다리는 시간. 서버에 다른 작업이 밀려 있을 수 있다.
    patience: Duration,
}

impl Server {
    /// `url`은 `http(s)://호스트[:포트]`.
    pub fn new(url: &str, token: &str) -> Self {
        Self {
            url: url.trim().trim_end_matches('/').to_owned(),
            token: token.trim().to_owned(),
            local_only: false,
            timing: Timing {
                // server-protocol.md의 값.
                ping: Duration::from_secs(20),
                dead: Duration::from_secs(60),
                ..Timing::default()
            },
            request_timeout: REQUEST_TIMEOUT,
            poll: (Duration::from_secs(2), Duration::from_secs(30)),
            patience: Duration::from_secs(600),
        }
    }

    /// `PrivateOnly` 모드에서 모든 요청에 `X-Weft-Local-Only: 1`을 붙이고 `/v1/info` 보장을 확인한다.
    pub fn with_local_only(mut self, local_only: bool) -> Self {
        self.local_only = local_only;
        self
    }

    /// Fail-Closed: 구 버전 서버(`egress` 없음)나 `local_only_capable != true`이면 전송 전에 차단한다.
    pub fn verify_local_only(&self, cancel: &Cancel) -> BackendResult<()> {
        let info = self.info(cancel)?;
        if info.egress.as_ref().is_some_and(|e| e.local_only_capable) {
            Ok(())
        } else {
            Err(BackendError::BlockedByPolicy(
                "server does not guarantee local-only mode".into(),
            ))
        }
    }

    /// 연결 시험. 서버가 준 이름과 모델 상태를 돌려준다.
    pub fn info(&self, cancel: &Cancel) -> BackendResult<ServerInfo> {
        self.check()?;
        let mut request = try_agent(self.request_timeout)?
            .get(format!("{}/v1/info", self.url))
            .header("Authorization", bearer(&self.token))
            .header(PROTOCOL_HEADER.0, PROTOCOL_HEADER.1);
        if self.local_only {
            request = request.header(LOCAL_ONLY_HEADER.0, LOCAL_ONLY_HEADER.1);
        }
        cancellable(cancel, move || {
            let json = read_json(request.call())?;
            serde_json::from_value(json)
                .map_err(|_| BackendError::Permanent("not a Weft server".into()))
        })
    }

    /// 서버에 남은 결과와 오디오를 지운다. 결과를 저장한 뒤 부른다.
    pub fn forget(&self, recording: &RecordingFile, cancel: &Cancel) -> BackendResult<()> {
        self.check()?;
        let mut request = try_agent(self.request_timeout)?
            .delete(self.recording_url(recording)?)
            .header("Authorization", bearer(&self.token))
            .header(PROTOCOL_HEADER.0, PROTOCOL_HEADER.1);
        if self.local_only {
            request = request.header(LOCAL_ONLY_HEADER.0, LOCAL_ONLY_HEADER.1);
        }
        cancellable(cancel, move || {
            let response = request.call().map_err(transport_error)?;
            if response.status().is_success() {
                return Ok(());
            }
            read_json(Ok(response)).map(|_| ())
        })
    }

    fn check(&self) -> BackendResult<()> {
        if self.url.is_empty() {
            return Err(BackendError::NotConfigured("address"));
        }
        if self.token.is_empty() {
            return Err(BackendError::NotConfigured("token"));
        }
        Ok(())
    }

    fn recording_url(&self, recording: &RecordingFile) -> BackendResult<String> {
        let id = recording.path.file_stem().and_then(|s| s.to_str());
        let id = id
            .filter(|s| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            .ok_or_else(|| BackendError::Permanent("recording name is not an id".into()))?;
        Ok(format!("{}/v1/recordings/{id}", self.url))
    }

    /// 서버가 모르는 녹음이면 없다.
    fn status(&self, url: &str, cancel: &Cancel) -> BackendResult<Option<Value>> {
        let mut request = try_agent(self.request_timeout)?
            .get(url)
            .header("Authorization", bearer(&self.token))
            .header(PROTOCOL_HEADER.0, PROTOCOL_HEADER.1);
        if self.local_only {
            request = request.header(LOCAL_ONLY_HEADER.0, LOCAL_ONLY_HEADER.1);
        }
        cancellable(cancel, move || match request.call() {
            Ok(response) if response.status() == 404 => Ok(None),
            other => read_json(other).map(Some),
        })
    }

    fn upload(
        &self,
        url: &str,
        recording: &RecordingFile,
        language: &str,
        cancel: &Cancel,
    ) -> BackendResult<Value> {
        let file = File::open(&recording.path).map_err(|e| file_error(&e))?;
        let len = file.metadata().map_err(|e| file_error(&e))?.len();
        // 1 Mbps로 올려도 되는 시간.
        let timeout = self.request_timeout + Duration::from_secs(len / 125_000);
        let mut request = try_agent(timeout)?
            .put(url)
            .query("codec", recording.format.as_str())
            .query("started_at", recording.started_at.to_string())
            .query("language", language)
            .header("Authorization", bearer(&self.token))
            .header(PROTOCOL_HEADER.0, PROTOCOL_HEADER.1)
            .header("Content-Type", "application/octet-stream")
            .header("Content-Length", len.to_string())
            // 거절할 본문을 올리지 않는다. 없으면 401이 끊긴 연결로 보여 계속 다시 시도한다.
            .header("Expect", "100-continue");
        if self.local_only {
            request = request.header(LOCAL_ONLY_HEADER.0, LOCAL_ONLY_HEADER.1);
        }
        let mut body = Upload {
            file: file.take(len),
            cancel: cancel.clone(),
        };
        cancellable(cancel, move || {
            read_json(request.send(SendBody::from_reader(&mut body)))
        })
    }
    /// 녹음 파일을 전사하면서 서버가 알려 주는 진행률(0.0..=1.0)을 선택적 콜백으로 넘긴다.
    pub fn transcribe_with_progress(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
        on_progress: Option<&dyn Fn(f32)>,
    ) -> BackendResult<Vec<Segment>> {
        self.check()?;
        if self.local_only {
            self.verify_local_only(cancel)?;
        }
        let url = self.recording_url(recording)?;
        // 앞선 시도가 올려 둔 것이 있으면 다시 올리지 않는다.
        let mut state = self.status(&url, cancel)?;
        let mut uploads = 0;
        let mut delay = self.poll.0;
        // 오디오 1초는 Opus로 2 KB 이상이다. PCM이면 넉넉해질 뿐이다.
        let bytes = std::fs::metadata(&recording.path).map_err(|e| file_error(&e))?;
        let limit = self.patience + Duration::from_secs(bytes.len() / 2_000);
        let started = Instant::now();
        loop {
            let status = state.as_ref().and_then(|s| s["status"].as_str());
            match (&state, status) {
                (Some(state), Some("done")) => return parse_segments(&state["segments"]),
                (Some(state), Some("failed")) if uploads > 0 => {
                    return Err(reported_error(&state["error"]));
                }
                (None, _) | (_, Some("failed")) => {
                    if uploads == 2 {
                        let message = "server lost the recording";
                        return Err(BackendError::Retryable(message.into()));
                    }
                    uploads += 1;
                    state = Some(self.upload(&url, recording, &options.language, cancel)?);
                    continue;
                }
                (Some(state), Some("queued" | "running")) => {
                    if let (Some(cb), Some(progress)) = (on_progress, parse_progress(state)) {
                        cb(progress);
                    }
                }
                _ => return Err(BackendError::Permanent("unknown recording status".into())),
            }
            if started.elapsed() > limit {
                // 서버는 계속 처리하므로 다음 시도가 결과를 받는다.
                return Err(BackendError::Retryable("server is still working".into()));
            }
            wait(cancel, delay)?;
            delay = (delay * 2).min(self.poll.1);
            state = self.status(&url, cancel)?;
        }
    }
}

/// 취소하면 읽기가 실패해 올리기가 멈춘다.
struct Upload {
    file: io::Take<File>,
    cancel: Cancel,
}

impl Read for Upload {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        self.file.read(out)
    }
}

impl SttBackend for Server {
    fn open_live(
        &self,
        options: &SttOptions,
        sink: SttSink,
    ) -> BackendResult<Box<dyn LiveTranscriber>> {
        self.check()?;
        if self.local_only {
            self.verify_local_only(&Cancel::default())?;
        }
        let mut headers = vec![
            ("authorization", bearer(&self.token)),
            (PROTOCOL_HEADER.0, PROTOCOL_HEADER.1.to_owned()),
        ];
        if self.local_only {
            headers.push((LOCAL_ONLY_HEADER.0, LOCAL_ONLY_HEADER.1.to_owned()));
        }
        let request = live::request(&format!("{}/v1/stream", self.url), &headers)?;
        let start = json!({
            "type": "start",
            "codec": options.input.as_str(),
            "language": options.language,
        });
        let protocol = move || Live(start.to_string());
        let timing = self.timing.clone();
        Ok(live::open(request, timing, options.input, protocol, sink))
    }

    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        self.transcribe_with_progress(recording, options, cancel, None)
    }
}

fn parse_progress(state: &Value) -> Option<f32> {
    let value = state.get("progress")?.as_f64()?;
    if value.is_finite() {
        Some((value as f32).clamp(0.0, 1.0))
    } else {
        None
    }
}

fn parse_segment(value: &Value) -> Option<Segment> {
    Some(segment(
        value["text"].as_str()?,
        value["speaker_id"].as_i64().unwrap_or(0),
        value["start_at"].as_i64()?,
        value["end_at"].as_i64()?,
    ))
}

fn parse_segments(value: &Value) -> BackendResult<Vec<Segment>> {
    value
        .as_array()
        .and_then(|items| items.iter().map(parse_segment).collect())
        .ok_or_else(|| BackendError::Permanent("malformed segments".into()))
}

fn reported_error(error: &Value) -> BackendError {
    let field = |name: &str| error[name].as_str().unwrap_or("unknown");
    let message = short(&format!("{}: {}", field("code"), field("message")));
    if error["retryable"] == true {
        BackendError::Retryable(message)
    } else {
        BackendError::Permanent(message)
    }
}

/// `start` 메시지를 들고 있다.
struct Live(String);

impl Protocol for Live {
    fn opening(&mut self) -> Option<Message> {
        Some(Message::text(self.0.clone()))
    }

    fn audio(&mut self, frames: &[Frame]) -> Vec<Message> {
        frames
            .iter()
            .map(|(audio, at)| Message::binary([&at.to_le_bytes()[..], audio].concat()))
            .collect()
    }

    fn finish(&mut self) -> Message {
        Message::text(r#"{"type":"finish"}"#)
    }

    fn receive(&mut self, message: &Value) -> Vec<Incoming> {
        let incoming = match message["type"].as_str() {
            Some("ready") => Incoming::Ready,
            Some("done") => Incoming::Done,
            Some("error") => Incoming::Failed(reported_error(message)),
            Some("partial") => {
                let text = message["text"].as_str().unwrap_or_default();
                Incoming::Event(SttEvent::Partial(text.into()))
            }
            Some("segment") => match parse_segment(message) {
                Some(segment) => Incoming::Event(SttEvent::Segment(segment)),
                None => Incoming::Failed(BackendError::Permanent("malformed segment".into())),
            },
            _ => return Vec::new(),
        };
        vec![incoming]
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::{
        super::{
            AudioFormat,
            http::fake as http,
            live::fake::{events, fast, next, next_json, send, serve, wait as next_event},
        },
        *,
    };

    fn options() -> SttOptions {
        SttOptions {
            input: AudioFormat::Opus,
            language: "ko".into(),
            terms: Vec::new(),
        }
    }

    fn server(url: &str) -> Server {
        let ms = Duration::from_millis;
        Server {
            timing: fast(),
            poll: (ms(5), ms(20)),
            ..Server::new(url, "t")
        }
    }

    /// 요청마다 차례로 답한다. 마지막 답은 되풀이한다.
    fn script(replies: &[(u16, Value)]) -> http::Server {
        let mut replies = replies.to_vec();
        http::serve(move |_| {
            let (status, body) = if replies.len() > 1 {
                replies.remove(0)
            } else {
                replies[0].clone()
            };
            (status, String::new(), body.to_string())
        })
    }

    fn done() -> (u16, Value) {
        let segments = json!([{"text": "a", "speaker_id": 1, "start_at": 5, "end_at": 9}]);
        (200, json!({"status": "done", "segments": segments}))
    }

    #[test]
    fn uploads_polls_and_forgets() {
        let dir = tempfile::tempdir().unwrap();
        let recording = http::recording(&dir, 10);
        let fake = script(&[
            (404, json!({})),
            (202, json!({"status": "queued"})),
            (200, json!({"status": "running", "progress": 0.5})),
            done(),
        ]);
        let backend = server(&fake.url);
        let got = backend.transcribe(&recording, &options(), &Cancel::default());
        assert_eq!(got.unwrap(), [segment("a", 1, 5, 9)]);
        backend.forget(&recording, &Cancel::default()).unwrap();
        assert_eq!(
            fake.lines(),
            [
                "GET /v1/recordings/rec-1",
                "PUT /v1/recordings/rec-1?codec=pcm16&started_at=1000000&language=ko",
                "GET /v1/recordings/rec-1",
                "GET /v1/recordings/rec-1",
                "DELETE /v1/recordings/rec-1",
            ]
        );
        let sent = fake.request(1);
        assert_eq!(sent.body, std::fs::read(&recording.path).unwrap());
        assert_eq!(sent.header("authorization"), Some("Bearer t"));
        assert_eq!(sent.header("x-weft-protocol"), Some("1"));
    }

    #[test]
    fn polling_reports_clamped_progress_to_callback() {
        let dir = tempfile::tempdir().unwrap();
        let recording = http::recording(&dir, 10);
        let fake = script(&[
            (200, json!({"status": "queued"})),
            (200, json!({"status": "running", "progress": -0.2})),
            (200, json!({"status": "running", "progress": 0.42})),
            (200, json!({"status": "running", "progress": 1.5})),
            (200, json!({"status": "running", "progress": "bad"})),
            done(),
        ]);
        let seen = std::sync::Mutex::new(Vec::new());
        let cb = |p: f32| seen.lock().unwrap().push(p);
        let got = server(&fake.url).transcribe_with_progress(
            &recording,
            &options(),
            &Cancel::default(),
            Some(&cb),
        );
        assert_eq!(got.unwrap(), [segment("a", 1, 5, 9)]);
        assert_eq!(*seen.lock().unwrap(), [0.0, 0.42, 1.0]);
    }

    #[test]
    fn earlier_results_are_reused_and_earlier_failures_uploaded_again() {
        let dir = tempfile::tempdir().unwrap();
        let recording = http::recording(&dir, 1);
        let fake = script(&[done()]);
        server(&fake.url)
            .transcribe(&recording, &options(), &Cancel::default())
            .unwrap();
        assert_eq!(fake.lines().len(), 1);

        let failed = |retryable: bool| {
            let error = json!({"code": "x", "message": "y", "retryable": retryable});
            (200, json!({"status": "failed", "error": error}))
        };
        for retryable in [true, false] {
            let fake = script(&[
                failed(false),
                (202, json!({"status": "queued"})),
                failed(retryable),
            ]);
            let got = server(&fake.url).transcribe(&recording, &options(), &Cancel::default());
            let message = "x: y".to_owned();
            let expected = if retryable {
                BackendError::Retryable(message)
            } else {
                BackendError::Permanent(message)
            };
            assert_eq!(got, Err(expected));
            assert!(fake.lines()[1].starts_with("PUT"));
        }
    }

    #[test]
    fn info_tells_a_libreomi_server_from_others() {
        let body = json!({"name": "mac", "version": "0.1.0", "protocol": 1,
            "stt": {"model": "a", "ready": true}, "llm": {"model": "b", "ready": false}});
        let fake = script(&[(200, body)]);
        let info = server(&fake.url).info(&Cancel::default()).unwrap();
        assert_eq!((info.stt.ready, info.llm.ready), (true, false));
        assert_eq!(info.queue, None);
        assert_eq!(fake.lines(), ["GET /v1/info"]);

        let with_queue = json!({
            "name": "mac", "version": "0.2.0", "protocol": 1,
            "stt": {"model": "a", "ready": true},
            "llm": {"model": "b", "ready": true},
            "queue": {"queued": 2, "running": 1, "pending_audio_ms": 420_000, "overloaded": true}
        });
        let fake_q = script(&[(200, with_queue)]);
        let info_q = server(&fake_q.url).info(&Cancel::default()).unwrap();
        assert_eq!(
            info_q.queue,
            Some(QueueInfo {
                queued: 2,
                running: 1,
                pending_audio_ms: 420_000,
                overloaded: true,
            })
        );

        let other = script(&[(200, json!({"hello": 1}))]);
        assert!(matches!(
            server(&other.url).info(&Cancel::default()),
            Err(BackendError::Permanent(_))
        ));
    }

    #[test]
    fn overloaded_upload_is_classified_as_retryable() {
        let dir = tempfile::tempdir().unwrap();
        let recording = http::recording(&dir, 1);
        let fake = script(&[
            (404, json!({})),
            (
                503,
                json!({"error": {"code": "overloaded", "message": "queue full"}}),
            ),
        ]);
        assert_eq!(
            server(&fake.url).transcribe(&recording, &options(), &Cancel::default()),
            Err(BackendError::Retryable("HTTP 503 queue full".into()))
        );

        let fake_no_msg = script(&[
            (404, json!({})),
            (503, json!({"error": {"code": "overloaded"}})),
        ]);
        assert_eq!(
            server(&fake_no_msg.url).transcribe(&recording, &options(), &Cancel::default()),
            Err(BackendError::Retryable("HTTP 503 overloaded".into()))
        );
    }

    #[test]
    fn a_forgetful_server_gets_two_uploads_at_most() {
        let dir = tempfile::tempdir().unwrap();
        let fake = http::serve(|r| {
            if r.line.starts_with("PUT") {
                (202, String::new(), json!({"status": "queued"}).to_string())
            } else {
                (404, String::new(), "{}".into())
            }
        });
        let got =
            server(&fake.url).transcribe(&http::recording(&dir, 1), &options(), &Cancel::default());
        assert!(matches!(got, Err(BackendError::Retryable(_))));
        let puts = fake.lines().iter().filter(|l| l.starts_with("PUT")).count();
        assert_eq!(puts, 2);
    }

    #[test]
    fn failures_timeouts_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let recording = http::recording(&dir, 1);
        for (status, retryable) in [(503, true), (401, false), (426, false)] {
            let fake = script(&[(status, json!({"error": {"code": "c", "message": "m"}}))]);
            let got = server(&fake.url).transcribe(&recording, &options(), &Cancel::default());
            let message = format!("HTTP {status} m");
            let expected = if retryable {
                BackendError::Retryable(message)
            } else {
                BackendError::Permanent(message)
            };
            assert_eq!(got, Err(expected));
            assert_eq!(fake.lines().len(), 1);
        }

        let fake = script(&[(200, json!({"status": "running"}))]);
        let mut backend = server(&fake.url);
        backend.patience = Duration::from_millis(50);
        let got = backend.transcribe(&recording, &options(), &Cancel::default());
        assert!(matches!(got, Err(BackendError::Retryable(_))));

        let slow = http::serve(|_| {
            thread::sleep(Duration::from_secs(3));
            http::ok("{}")
        });
        let mut backend = server(&slow.url);
        backend.request_timeout = Duration::from_millis(50);
        let got = backend.transcribe(&recording, &options(), &Cancel::default());
        assert!(matches!(got, Err(BackendError::Retryable(_))));

        let cancel = Cancel::default();
        let other = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            other.cancel();
        });
        let started = Instant::now();
        let got = server(&fake.url).transcribe(&recording, &options(), &cancel);
        assert_eq!(got, Err(BackendError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn nothing_is_sent_without_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let recording = http::recording(&dir, 1);
        let fake = script(&[done()]);
        for (backend, missing) in [
            (Server::new("", "t"), "address"),
            (Server::new(&fake.url, " "), "token"),
        ] {
            let error = BackendError::NotConfigured(missing);
            let (sink, _rx) = events();
            assert_eq!(
                backend.open_live(&options(), sink).err(),
                Some(error.clone())
            );
            let cancel = Cancel::default();
            assert_eq!(
                backend.transcribe(&recording, &options(), &cancel),
                Err(error.clone())
            );
            assert_eq!(backend.forget(&recording, &cancel), Err(error));
        }
        thread::sleep(Duration::from_millis(50));
        assert!(fake.lines().is_empty());
    }

    #[test]
    fn live_session_survives_a_retryable_error() {
        let fake = serve(
            |_| 101,
            |i, mut peer| {
                let start = next_json(&mut peer).unwrap();
                assert_eq!(
                    start,
                    json!({"type": "start", "codec": "opus", "language": "ko"})
                );
                send(&mut peer, json!({"type": "ready"}));
                if i == 0 {
                    let error = json!({"type": "error", "code": "overloaded",
                                       "message": "m", "retryable": true});
                    return send(&mut peer, error);
                }
                let audio = next(&mut peer).unwrap().into_data();
                assert_eq!(audio[..], [&7_000i64.to_le_bytes()[..], &[1, 2]].concat());
                send(&mut peer, json!({"type": "partial", "text": "a"}));
                assert_eq!(next_json(&mut peer), Some(json!({"type": "finish"})));
                let segment = json!({"type": "segment", "text": "ab", "speaker_id": 0,
                                     "start_at": 7_000, "end_at": 7_020});
                send(&mut peer, segment);
                send(&mut peer, json!({"type": "done"}));
            },
        );
        let (sink, rx) = events();
        let mut live = server(&fake.url).open_live(&options(), sink).unwrap();
        assert_eq!(live.format(), AudioFormat::Opus);
        // 준비와 오류가 한꺼번에 오면 `Ready` 없이 끊김만 알린다.
        let first = next_event(&rx);
        if first == SttEvent::Ready {
            assert!(matches!(next_event(&rx), SttEvent::Interrupted(_)));
        } else {
            assert_eq!(first, SttEvent::Interrupted("overloaded: m".into()));
        }
        assert_eq!(next_event(&rx), SttEvent::Ready);
        live.feed(&[1, 2], 7_000);
        assert_eq!(next_event(&rx), SttEvent::Partial("a".into()));
        live.finish();
        assert_eq!(
            next_event(&rx),
            SttEvent::Segment(segment("ab", 0, 7_000, 7_020))
        );
        assert_eq!(next_event(&rx), SttEvent::Finished);
        let request = fake.requests.recv().unwrap();
        assert_eq!(request.uri().path(), "/v1/stream");
        assert_eq!(request.headers()["authorization"], "Bearer t");
        assert_eq!(request.headers()["x-weft-protocol"], "1");
    }

    #[test]
    fn live_stops_on_a_permanent_error() {
        let fake = serve(
            |_| 101,
            |_, mut peer| {
                let error = json!({"type": "error", "code": "c", "message": "m",
                                   "retryable": false});
                send(&mut peer, error);
            },
        );
        let (sink, rx) = events();
        let _live = server(&fake.url).open_live(&options(), sink).unwrap();
        assert_eq!(
            next_event(&rx),
            SttEvent::Failed(BackendError::Permanent("c: m".into()))
        );
    }
}
