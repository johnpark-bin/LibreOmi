//! 백엔드들이 함께 쓰는 HTTP와 실패 분류.

use std::{
    io::{self, Read},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

use super::{BackendError, BackendResult, Cancel, tls};
use crate::{
    audio::{SAMPLE_RATE, WAV_HEADER_LEN, pcm_to_bytes, wav_header},
    model::Segment,
    recording::{PcmFrames, RecordingFile},
};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const CANCEL_POLL: Duration = Duration::from_millis(200);
const MAX_REASON_CHARS: usize = 200;
/// 여러 시간짜리 녹음의 단어 목록은 ureq의 기본 한도 10 MB를 넘는다.
const MAX_BODY: u64 = 256 * 1024 * 1024;
/// 말이 이만큼 끊기면 조각을 나눈다. 자체 서버의 발화 기준과 같다.
const SEGMENT_GAP_MS: i64 = 1_000;
/// 긴 녹음을 자를 때 끝에서 이만큼 안의 가장 조용한 곳을 고른다.
const CUT_WINDOW: u64 = 60 * SAMPLE_RATE as u64;

fn build_agent(
    total: Option<Duration>,
    recv_response: Option<Duration>,
    no_proxy: bool,
    client_config: std::sync::Arc<rustls::ClientConfig>,
) -> ureq::Agent {
    let mut builder = ureq::config::Config::builder()
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(total)
        .timeout_recv_response(recv_response)
        .timeout_recv_body(recv_response)
        .user_agent("Weft");
    if no_proxy {
        builder = builder.proxy(None);
    }
    tls::build_ureq_agent(builder.build(), client_config)
}

/// 상태 코드를 오류로 바꾸지 않고 OS 시스템 인증서(+추가 CA 번들)를 쓰는 에이전트.
/// `total`은 연결부터 응답 본문까지의 상한이다.
pub fn try_agent(total: Duration) -> BackendResult<ureq::Agent> {
    Ok(build_agent(
        Some(total),
        None,
        false,
        tls::rustls_client_config()?,
    ))
}

/// 대용량 파일 다운로드처럼 전체 시간 제한 없이 응답 헤더/수신 타임아웃과 시스템 인증서를 적용하는 에이전트.
pub fn try_agent_recv_timeout(recv_response: Duration) -> BackendResult<ureq::Agent> {
    Ok(build_agent(
        None,
        Some(recv_response),
        false,
        tls::rustls_client_config()?,
    ))
}

/// 환경변수 프록시(`HTTP_PROXY`/`ALL_PROXY`)를 무시하는 loopback 전용 에이전트.
/// `DeviceOnly` 모드에서 로컬 `127.0.0.1` 추론 요청이 외부 프록시로 우회하는 것을 막는다.
pub fn try_agent_no_proxy(total: Duration) -> BackendResult<ureq::Agent> {
    Ok(build_agent(
        Some(total),
        None,
        true,
        tls::rustls_client_config()?,
    ))
}

/// 상태 코드를 오류로 바꾸지 않는 에이전트. `total`은 연결부터 응답 본문까지의 상한이다.
/// `WEFT_CA_BUNDLE`/`SSL_CERT_FILE`이 잘못된 경우에도 검증을 끄지 않고 OS 기본 검증기로 폴백하며 오류 로그를 남긴다.
pub fn agent(total: Duration) -> ureq::Agent {
    try_agent(total).unwrap_or_else(|e| {
        log::error!(
            "tls_config=error reason={}",
            short(&tls::sanitize_error_reason(&e.to_string()))
        );
        build_agent(Some(total), None, false, tls::fallback_os_client_config())
    })
}

/// 환경변수 프록시(`HTTP_PROXY`/`ALL_PROXY`)를 무시하는 loopback 전용 에이전트.
/// `DeviceOnly` 모드에서 로컬 `127.0.0.1` 추론 요청이 외부 프록시로 우회하는 것을 막는다.
pub fn agent_no_proxy(total: Duration) -> ureq::Agent {
    try_agent_no_proxy(total).unwrap_or_else(|e| {
        log::error!(
            "tls_config=error reason={}",
            short(&tls::sanitize_error_reason(&e.to_string()))
        );
        build_agent(Some(total), None, true, tls::fallback_os_client_config())
    })
}

/// 블로킹 호출을 따로 돌리고 취소되면 바로 돌아온다.
/// 버려진 호출은 자기 시간 제한이 지나면 끝난다.
pub fn cancellable<T: Send + 'static>(
    cancel: &Cancel,
    call: impl FnOnce() -> BackendResult<T> + Send + 'static,
) -> BackendResult<T> {
    cancel.check()?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        // 받는 쪽이 취소로 떠났으면 결과를 버린다.
        let _ = tx.send(call());
    });
    loop {
        match rx.recv_timeout(CANCEL_POLL) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => cancel.check()?,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(BackendError::Retryable("request thread died".into()));
            }
        }
    }
}

/// 응답을 받지 못한 실패. 주소 오류와 명시적 TLS 인증서 검증 실패는 다시 해도 소용없어 `Permanent`다.
pub fn transport_error(error: ureq::Error) -> BackendError {
    match error {
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => {
            BackendError::Permanent("invalid address".into())
        }
        other => {
            let raw = other.to_string();
            let sanitized = short(&tls::sanitize_error_reason(&raw));
            let msg = tls::annotate_transport_error_raw(&raw, &sanitized);
            if tls::is_tls_certificate_error(&raw) {
                BackendError::Permanent(msg)
            } else {
                BackendError::Retryable(msg)
            }
        }
    }
}

/// HTTP 206 `Content-Range` 헤더가 요청한 `bytes {have}-{end}/{total}` 형식과 정확히 일치하는지 검증한다.
pub fn is_valid_content_range_206(header: Option<&str>, have: u64, total: u64) -> bool {
    let Some(raw) = header else {
        return false;
    };
    let trimmed = raw.trim();
    let Some(prefix) = trimmed.get(..6) else {
        return false;
    };
    if !prefix.eq_ignore_ascii_case("bytes ") {
        return false;
    }
    let rest = &trimmed[6..];
    let Some((range_part, size_part)) = rest.split_once('/') else {
        return false;
    };
    let Some((start_s, end_s)) = range_part.split_once('-') else {
        return false;
    };
    let is_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !is_digits(start_s) || !is_digits(end_s) || !is_digits(size_part) {
        return false;
    }
    let (Ok(start), Ok(end), Ok(reported_total)) = (
        start_s.parse::<u64>(),
        end_s.parse::<u64>(),
        size_part.parse::<u64>(),
    ) else {
        return false;
    };
    start == have && reported_total == total && start <= end && end < total
}

/// 2xx가 아닌 응답을 분류한다. 본문에서는 오류 설명만 짧게 꺼낸다.
pub fn status_error(status: u16, body: &str) -> BackendError {
    let json: Option<Value> = serde_json::from_str(body).ok();
    let reason = json
        .as_ref()
        .and_then(|v| {
            [
                "/error/message",
                "/0/error/message",
                "/message",
                "/err_msg",
                "/error",
                "/error/code",
            ]
            .iter()
            .find_map(|path| v.pointer(path)?.as_str().filter(|s| !s.is_empty()))
        })
        .unwrap_or_default();
    let message = format!("HTTP {status} {}", short(reason))
        .trim_end()
        .to_owned();
    if is_retryable(status) {
        BackendError::Retryable(message)
    } else {
        BackendError::Permanent(message)
    }
}

pub fn is_retryable(status: u16) -> bool {
    matches!(status, 408 | 429 | 500..=599)
}

pub fn short(text: &str) -> String {
    text.chars().take(MAX_REASON_CHARS).collect()
}

/// 본문을 읽고 2xx면 JSON으로 해석한다.
pub fn read_json(
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> BackendResult<Value> {
    let mut response = response.map_err(transport_error)?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_string()
        .map_err(transport_error)?;
    if !(200..300).contains(&status) {
        return Err(status_error(status, &body));
    }
    serde_json::from_str(&body)
        .map_err(|_| BackendError::Retryable("response is not valid JSON".into()))
}

/// 요청의 모양을 거부한 응답인가. 스키마 없이 다시 보낼 가치가 있을 때만 참이다.
pub fn is_rejected_shape(error: &BackendError) -> bool {
    matches!(error, BackendError::Permanent(m)
        if ["HTTP 400", "HTTP 404", "HTTP 415", "HTTP 422"].iter().any(|s| m.starts_with(s)))
}

pub fn bearer(key: &str) -> String {
    format!("Bearer {key}")
}

/// 취소를 살피며 기다린다.
pub fn wait(cancel: &Cancel, duration: Duration) -> BackendResult<()> {
    let until = Instant::now() + duration;
    loop {
        cancel.check()?;
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        thread::sleep(left.min(CANCEL_POLL));
    }
}

// --- 녹음 올리기 ---------------------------------------------------------------

/// 메시지에 경로를 넣지 않는다.
pub fn file_error(error: &io::Error) -> BackendError {
    BackendError::Permanent(format!("cannot read the recording: {}", error.kind()))
}

pub fn samples_to_duration(samples: u64) -> Duration {
    Duration::from_millis(samples * 1_000 / u64::from(SAMPLE_RATE))
}

/// 녹음을 `max` 샘플 이하로 자른 길이들. 말 중간을 자르지 않도록 조용한 프레임 뒤에서 자른다.
// ponytail: 길이를 먼저 알아야 해서 Opus를 두 번 푼다. 느리면 패킷 길이만 읽는다.
pub fn split(recording: &RecordingFile, max: u64, cancel: &Cancel) -> BackendResult<Vec<u64>> {
    let mut chunks = Vec::new();
    let (mut len, mut level, mut quietest) = (0u64, 0f64, (f64::MAX, 0u64));
    for pcm in recording.pcm().map_err(|e| file_error(&e))? {
        cancel.check()?;
        let pcm = pcm.map_err(|e| file_error(&e))?;
        if pcm.is_empty() {
            continue;
        }
        if len + pcm.len() as u64 > max && quietest.1 > 0 {
            chunks.push(quietest.1);
            len -= quietest.1;
            quietest = (f64::MAX, 0);
        }
        len += pcm.len() as u64;
        let energy = pcm.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / pcm.len() as f64;
        // 프레임 하나는 파열음 사이의 짧은 틈에도 조용하므로 앞의 200 ms쯤을 함께 본다.
        level = level * 0.9 + energy * 0.1;
        if len.saturating_add(CUT_WINDOW) > max && level <= quietest.0 {
            quietest = (level, len);
        }
    }
    if len > 0 {
        chunks.push(len);
    }
    Ok(chunks)
}

/// 녹음의 다음 `samples`개를 WAV로 흘려보낸다. 취소하면 읽기가 실패해 올리기가 멈춘다.
pub struct WavBody<'a> {
    pcm: &'a mut PcmFrames,
    cancel: Cancel,
    buffer: Vec<u8>,
    at: usize,
    /// 아직 `buffer`에 넣지 않은 PCM 바이트.
    left: usize,
    pub len: usize,
}

impl<'a> WavBody<'a> {
    pub fn new(pcm: &'a mut PcmFrames, samples: u64, cancel: &Cancel) -> BackendResult<Self> {
        let bytes = u32::try_from(samples * 2)
            .map_err(|_| BackendError::Permanent("recording is too long".into()))?;
        Ok(Self {
            pcm,
            cancel: cancel.clone(),
            buffer: wav_header(bytes).to_vec(),
            at: 0,
            left: bytes as usize,
            len: WAV_HEADER_LEN + bytes as usize,
        })
    }
}

impl Read for WavBody<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.at == self.buffer.len() && self.left > 0 {
            if self.cancel.is_cancelled() {
                return Err(io::Error::other("cancelled"));
            }
            let pcm = self.pcm.next().ok_or(io::ErrorKind::UnexpectedEof)??;
            self.buffer = pcm_to_bytes(&pcm);
            self.at = 0;
            self.left = self
                .left
                .checked_sub(self.buffer.len())
                .ok_or(io::ErrorKind::InvalidData)?;
        }
        let n = out.len().min(self.buffer.len() - self.at);
        out[..n].copy_from_slice(&self.buffer[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

// --- 단어를 조각으로 -----------------------------------------------------------

/// `text`는 앞의 띄어쓰기까지 담는다. 시각은 유닉스 밀리초다.
pub struct Word {
    pub text: String,
    pub speaker: i64,
    pub start: i64,
    pub end: i64,
}

pub fn segment(text: &str, speaker_id: i64, start: i64, end: i64) -> Segment {
    Segment {
        text: text.trim().to_owned(),
        speaker_id,
        start: 0.0,
        end: 0.0,
        is_user: false,
        start_at: Some(start),
        end_at: Some(end.max(start)),
        raw_text: None,
        user_edited: false,
    }
}

/// 화자가 바뀌거나 말이 끊기면 나눈다.
pub fn group_words(words: impl IntoIterator<Item = Word>) -> Vec<Segment> {
    let mut groups: Vec<Word> = Vec::new();
    for word in words {
        match groups.last_mut() {
            Some(last)
                if last.speaker == word.speaker && word.start - last.end < SEGMENT_GAP_MS =>
            {
                last.text += &word.text;
                last.end = word.end;
            }
            _ => groups.push(word),
        }
    }
    groups
        .iter()
        .filter(|g| !g.text.trim().is_empty())
        .map(|g| segment(&g.text, g.speaker, g.start, g.end))
        .collect()
}

/// 테스트용 HTTP 대역 서버와 녹음.
#[cfg(test)]
pub mod fake {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
        thread,
    };

    use crate::{
        backend::AudioFormat,
        recording::{RecordingFile, RecordingWriter},
    };

    #[derive(Debug, Clone)]
    pub struct Request {
        /// `POST /path`
        pub line: String,
        /// 이름은 소문자.
        pub headers: String,
        pub body: Vec<u8>,
    }

    impl Request {
        pub fn json(&self) -> serde_json::Value {
            serde_json::from_slice(&self.body).unwrap()
        }

        pub fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .lines()
                .find_map(|l| l.strip_prefix(name)?.strip_prefix(": "))
        }
    }

    pub struct Server {
        pub url: String,
        pub requests: Arc<Mutex<Vec<Request>>>,
    }

    impl Server {
        pub fn lines(&self) -> Vec<String> {
            let requests = self.requests.lock().unwrap();
            requests.iter().map(|r| r.line.clone()).collect()
        }

        pub fn request(&self, index: usize) -> Request {
            self.requests.lock().unwrap()[index].clone()
        }
    }

    /// `reply`는 (상태, 추가 헤더 줄, 본문)을 돌려준다.
    pub fn serve(
        mut reply: impl FnMut(&Request) -> (u16, String, String) + Send + 'static,
    ) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut reader = BufReader::new(stream.unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let mut headers = String::new();
                while reader.read_line(&mut headers).unwrap() > 2 {}
                let headers: String = headers
                    .lines()
                    .filter_map(|l| l.split_once(": "))
                    .map(|(k, v)| format!("{}: {v}\n", k.to_lowercase()))
                    .collect();
                let mut request = Request {
                    line: line.rsplit_once(' ').unwrap().0.to_owned(),
                    headers,
                    body: Vec::new(),
                };
                let len = request
                    .header("content-length")
                    .map_or(0, |v| v.parse().unwrap());
                request.body.resize(len, 0);
                if reader.read_exact(&mut request.body).is_err() {
                    continue;
                }
                seen.lock().unwrap().push(request.clone());
                let (status, extra, body) = reply(&request);
                // 취소한 쪽은 이미 떠났을 수 있다.
                let _ = write!(
                    reader.get_mut(),
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}",
                    body.len()
                );
            }
        });
        Server { url, requests }
    }

    pub fn ok(body: impl ToString) -> (u16, String, String) {
        (200, String::new(), body.to_string())
    }

    /// `frames`개의 20 ms PCM 프레임.
    pub fn recording(dir: &tempfile::TempDir, frames: usize) -> RecordingFile {
        let path = dir.path().join("rec-1.rec");
        let mut writer = RecordingWriter::create(&path).unwrap();
        for _ in 0..frames {
            writer.write(&[1; 640]).unwrap();
        }
        writer.finish().unwrap();
        RecordingFile {
            path,
            format: AudioFormat::Pcm16,
            started_at: 1_000_000,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::parse_wav;

    #[test]
    fn long_recordings_are_cut_at_the_quietest_place_and_nothing_is_lost() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.rec");
        let mut writer = crate::recording::RecordingWriter::create(&path).unwrap();
        // 100초 중 70~71초만 조용하다.
        for i in 0..1_000 {
            let sample: i16 = if (700..710).contains(&i) { 0 } else { 9_000 };
            writer.write(&pcm_to_bytes(&[sample; 1_600])).unwrap();
        }
        writer.finish().unwrap();
        let recording = RecordingFile {
            path,
            format: super::super::AudioFormat::Pcm16,
            started_at: 0,
        };
        let cancel = Cancel::default();
        let rate = u64::from(SAMPLE_RATE);
        assert_eq!(
            split(&recording, 90 * rate, &cancel).unwrap(),
            [71 * rate, 29 * rate]
        );
        assert_eq!(split(&recording, u64::MAX, &cancel).unwrap(), [100 * rate]);

        let mut pcm = recording.pcm().unwrap();
        for seconds in [71, 29] {
            let mut body = WavBody::new(&mut pcm, seconds * rate, &cancel).unwrap();
            let mut bytes = Vec::new();
            body.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes.len(), body.len);
            assert_eq!(
                parse_wav(&bytes).unwrap().duration_seconds(),
                seconds as f64
            );
        }
        assert!(pcm.next().is_none());

        let mut pcm = recording.pcm().unwrap();
        let mut body = WavBody::new(&mut pcm, rate, &cancel).unwrap();
        cancel.cancel();
        assert!(body.read_to_end(&mut Vec::new()).is_err());
    }

    #[test]
    fn words_split_on_speaker_change_and_silence() {
        let word = |text: &str, speaker, start, end| Word {
            text: text.into(),
            speaker,
            start,
            end,
        };
        let segments = group_words([
            word(" a", 0, 0, 100),
            word(" b.", 0, 200, 300),
            word(" c", 1, 300, 400),
            word(" d", 1, 1_400, 1_500),
        ]);
        let got: Vec<_> = segments
            .iter()
            .map(|s| (s.text.as_str(), s.speaker_id, s.start_at, s.end_at))
            .collect();
        assert_eq!(
            got,
            [
                ("a b.", 0, Some(0), Some(300)),
                ("c", 1, Some(300), Some(400)),
                ("d", 1, Some(1_400), Some(1_500)),
            ]
        );
    }

    #[test]
    fn statuses_are_split_by_whether_retrying_helps() {
        for status in [408, 429, 500, 503, 529] {
            assert!(
                matches!(status_error(status, ""), BackendError::Retryable(_)),
                "{status}"
            );
        }
        for status in [400, 401, 403, 404, 413, 422, 426] {
            assert!(
                matches!(status_error(status, ""), BackendError::Permanent(_)),
                "{status}"
            );
        }
    }

    #[test]
    fn messages_quote_only_a_short_reason() {
        let body = format!(r#"{{"error": {{"message": "{}"}}}}"#, "가".repeat(500));
        let message = status_error(401, &body).to_string();
        assert_eq!(message.chars().count(), "HTTP 401 ".len() + 200);
        // 모르는 모양의 본문은 옮기지 않는다. 입력이 되돌아왔을 수 있다.
        assert_eq!(status_error(400, "secret text").to_string(), "HTTP 400");
        assert_eq!(
            status_error(400, r#"[{"error":{"message":"bad key"}}]"#).to_string(),
            "HTTP 400 bad key"
        );
    }

    #[test]
    fn cancelling_returns_without_waiting_for_the_call() {
        let cancel = Cancel::default();
        let from_other_thread = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            from_other_thread.cancel();
        });
        let started = Instant::now();
        let result = cancellable(&cancel, || {
            thread::sleep(Duration::from_secs(5));
            Ok(())
        });
        assert_eq!(result, Err(BackendError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(cancellable(&Cancel::default(), || Ok(7)), Ok(7));
    }

    #[test]
    fn an_unreachable_host_is_retryable_and_a_bad_address_is_not() {
        let get = |url: &str| read_json(agent(Duration::from_secs(2)).get(url).call());
        assert!(matches!(
            get("http://127.0.0.1:9/"),
            Err(BackendError::Retryable(_))
        ));
        assert!(matches!(get("not a url"), Err(BackendError::Permanent(_))));
    }

    #[test]
    fn transport_error_annotates_untrusted_https_certificate() {
        use rustls::{ServerConnection, StreamOwned};
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let ca = super::tls::test_support::make_test_ca();
        let server_cfg = ca.server_config();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            if let Ok((tcp, _)) = listener.accept() {
                let conn = ServerConnection::new(server_cfg).unwrap();
                let mut stream = StreamOwned::new(conn, tcp);
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
            }
        });
        let url = format!("https://127.0.0.1:{}/", addr.port());
        let err =
            read_json(try_agent(Duration::from_secs(2)).unwrap().get(&url).call()).unwrap_err();
        assert!(matches!(err, BackendError::Permanent(_)), "got: {err:?}");
        let msg = err.to_string();
        assert!(
            msg.contains("WEFT_CA_BUNDLE"),
            "expected TLS hint, got: {msg}"
        );
    }

    #[test]
    fn content_range_206_validation_rejects_garbage_and_offsets() {
        assert!(is_valid_content_range_206(
            Some("bytes 100-999/1000"),
            100,
            1000
        ));
        assert!(is_valid_content_range_206(Some("bytes 0-0/1"), 0, 1));
        assert!(is_valid_content_range_206(Some("Bytes 0-0/1"), 0, 1));
        assert!(!is_valid_content_range_206(Some("bytes +0-0/1"), 0, 1));
        assert!(!is_valid_content_range_206(None, 0, 10));
        assert!(!is_valid_content_range_206(
            Some("bytes 100-garbage/1000"),
            100,
            1000
        ));
        assert!(!is_valid_content_range_206(
            Some("bytes 0-999/1000"),
            100,
            1000
        ));
        assert!(!is_valid_content_range_206(
            Some("bytes 100-1000/1000"),
            100,
            1000
        ));
        assert!(!is_valid_content_range_206(
            Some("bytes 100-999/*"),
            100,
            1000
        ));
        assert!(!is_valid_content_range_206(
            Some("bytes 500-400/1000"),
            500,
            1000
        ));
    }
}
