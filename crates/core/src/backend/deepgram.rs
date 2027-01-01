//! Deepgram 실시간·파일 전사.
//! 형식 확인(2026-12-24): <https://developers.deepgram.com/reference/speech-to-text/listen-streaming>,
//! <https://developers.deepgram.com/reference/speech-to-text/listen-pre-recorded>,
//! <https://developers.deepgram.com/docs/audio-keep-alive>,
//! <https://developers.deepgram.com/docs/models-languages-overview>
//! 용어 확인(2026-12-25): <https://developers.deepgram.com/docs/keyterm>,
//! <https://developers.deepgram.com/docs/redact-usage>

use std::time::Duration;

use serde_json::{Value, json};
use tungstenite::Message;
use ureq::SendBody;

use super::{
    AudioFormat, BackendError, BackendResult, Cancel, LiveTranscriber, SttBackend, SttEvent,
    SttOptions, SttSink,
    http::{
        WavBody, Word, cancellable, file_error, group_words, read_json, samples_to_duration, split,
        try_agent,
    },
    live::{self, Frame, Incoming, Protocol, Timing},
};
use crate::{audio::SAMPLE_RATE, model::Segment, recording::RecordingFile};

pub const MODEL: &str = "nova-3";
const URL: &str = "https://api.deepgram.com";
/// 용어를 모두 합쳐 500토큰을 넘으면 요청이 거절된다. 토큰은 1바이트보다 짧을 수 없으므로 바이트로 세면
/// 언제나 한도 안이다.
// ponytail: 한글은 160자쯤에서 끊긴다. 더 넣어야 하면 실제 토큰 수를 재서 늘린다.
const KEYTERM_MAX_BYTES: usize = 500;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// 오디오가 이만큼 어긋나면 중간이 빠진 것으로 보고 시각을 다시 맞춘다.
const DRIFT_MS: i64 = 200;

#[derive(Clone)]
pub struct Deepgram {
    url: String,
    key: String,
    model: String,
    timing: Timing,
    request_timeout: Duration,
}

impl Deepgram {
    /// `model`이 비어 있으면 [`MODEL`].
    pub fn new(key: &str, model: &str) -> Self {
        let model = model.trim();
        Self {
            url: URL.into(),
            key: key.trim().to_owned(),
            model: if model.is_empty() { MODEL } else { model }.to_owned(),
            timing: Timing::default(),
            request_timeout: REQUEST_TIMEOUT,
        }
    }

    /// 사용량을 셀 때 쓰는 이름.
    pub fn model(&self) -> &str {
        &self.model
    }

    fn listen_url(&self, options: &SttOptions) -> BackendResult<String> {
        if self.key.is_empty() {
            return Err(BackendError::NotConfigured("key"));
        }
        // `multi`는 여러 언어를 섞어 받는다. 한국어도 들어 있다.
        let language = match options.language.as_str() {
            "" => "multi",
            language => language,
        };
        let mut url = format!(
            "{}/v1/listen?model={}&language={language}&punctuate=true&diarize_model=latest",
            self.url, self.model
        );
        // 용어 기능은 Nova-3에만 있다. 이전 모델의 `keywords`는 문법이 다르다.
        if self.model == MODEL || self.model.starts_with("nova-3-") {
            let mut left = KEYTERM_MAX_BYTES;
            for term in &options.terms {
                let Some(rest) = left.checked_sub(term.len()) else {
                    break;
                };
                left = rest;
                url += &format!("&keyterm={}", percent_encode(term));
            }
            if left < KEYTERM_MAX_BYTES {
                // 사용 기록에 사람 이름이 남지 않게 한다.
                url += "&redact_usage=true";
            }
        }
        Ok(url)
    }

    fn authorization(&self) -> String {
        format!("Token {}", self.key)
    }
}

impl SttBackend for Deepgram {
    fn open_live(
        &self,
        options: &SttOptions,
        sink: SttSink,
    ) -> BackendResult<Box<dyn LiveTranscriber>> {
        let format = options.input;
        let encoding = match format {
            AudioFormat::Opus => "opus",
            AudioFormat::Pcm16 => "linear16",
        };
        let url = format!(
            "{}&interim_results=true&encoding={encoding}&sample_rate={SAMPLE_RATE}&channels=1",
            self.listen_url(options)?
        );
        let request = live::request(&url, &[("authorization", self.authorization())])?;
        let protocol = move || Live {
            format,
            sent: 0,
            anchors: Vec::new(),
            flushed: true,
            finishing: false,
        };
        let timing = self.timing.clone();
        Ok(live::open(request, timing, format, protocol, sink))
    }

    // ponytail: WAV로 풀어 보내 한 시간에 115 MB를 올린다. 데이터가 아까우면 Ogg Opus로 싼다.
    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        let url = self.listen_url(options)?;
        let (authorization, recording) = (self.authorization(), recording.clone());
        let (timeout, inner) = (self.request_timeout, cancel.clone());
        cancellable(cancel, move || {
            let samples = split(&recording, u64::MAX, &inner)?.iter().sum();
            if samples == 0 {
                return Ok(Vec::new());
            }
            let mut pcm = recording.pcm().map_err(|e| file_error(&e))?;
            let mut body = WavBody::new(&mut pcm, samples, &inner)?;
            let reply = read_json(
                try_agent(timeout + samples_to_duration(samples))?
                    .post(url)
                    .header("Authorization", authorization)
                    .header("Content-Type", "audio/wav")
                    .header("Content-Length", body.len.to_string())
                    .send(SendBody::from_reader(&mut body)),
            )?;
            let words = reply
                .pointer("/results/channels/0/alternatives/0/words")
                .ok_or_else(|| BackendError::Permanent("reply has no results".into()))?;
            Ok(group_words(parse_words(words, |ms, _| {
                recording.started_at + ms
            })))
        })
    }
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `at`은 스트림의 밀리초와 그것이 끝 시각인지를 받아 유닉스 밀리초로 바꾼다.
fn parse_words(words: &Value, at: impl Fn(i64, bool) -> i64) -> Vec<Word> {
    let ms = |v: &Value| (v.as_f64().unwrap_or(0.0) * 1_000.0).round() as i64;
    words
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| {
            let text = w["punctuated_word"].as_str().or(w["word"].as_str())?;
            Some(Word {
                text: format!(" {text}"),
                speaker: w["speaker"].as_i64().unwrap_or(0),
                start: at(ms(&w["start"]), false),
                end: at(ms(&w["end"]), true),
            })
        })
        .collect()
}

struct Live {
    format: AudioFormat,
    /// 이 연결로 보낸 샘플 수. Deepgram의 시각은 여기에 맞춰져 있다.
    sent: i64,
    /// (스트림 밀리초, 유닉스 밀리초). BLE가 끊기면 둘의 차이가 달라진다.
    anchors: Vec<(i64, i64)>,
    /// 마지막 오디오 뒤에 `Finalize`를 보냈다.
    flushed: bool,
    finishing: bool,
}

impl Live {
    fn wall_clock(&self, ms: i64, is_end: bool) -> i64 {
        // 빈틈 바로 앞에서 끝난 단어가 빈틈 뒤로 밀리지 않게 한다.
        let count = self
            .anchors
            .partition_point(|a| a.0 < ms || (a.0 == ms && !is_end));
        let anchor = self.anchors.get(count.saturating_sub(1));
        anchor.map_or(ms, |(stream, unix)| unix + ms - stream)
    }
}

impl Protocol for Live {
    fn opening(&mut self) -> Option<Message> {
        None
    }

    fn audio(&mut self, frames: &[Frame]) -> Vec<Message> {
        self.flushed = false;
        let rate = i64::from(SAMPLE_RATE) / 1_000;
        for (audio, at) in frames {
            let stream = self.sent / rate;
            if (self.wall_clock(stream, false) - at).abs() > DRIFT_MS || self.anchors.is_empty() {
                self.anchors.push((stream, *at));
            }
            self.sent += match self.format {
                AudioFormat::Opus => {
                    opus::packet::get_nb_samples(audio, SAMPLE_RATE).unwrap_or(0) as i64
                }
                AudioFormat::Pcm16 => audio.len() as i64 / 2,
            };
        }
        frames
            .iter()
            .map(|f| Message::binary(f.0.clone()))
            .collect()
    }

    fn idle(&mut self, silent: Duration) -> Option<Message> {
        if silent < Duration::from_secs(4) {
            return None;
        }
        // 오디오가 멈추면 서버가 무음을 듣지 못해 남은 말을 확정하지 않는다.
        let kind = if self.flushed {
            "KeepAlive"
        } else {
            "Finalize"
        };
        self.flushed = true;
        Some(Message::text(json!({"type": kind}).to_string()))
    }

    fn finish(&mut self) -> Message {
        self.finishing = true;
        Message::text(r#"{"type":"CloseStream"}"#)
    }

    fn receive(&mut self, message: &Value) -> Vec<Incoming> {
        match message["type"].as_str() {
            Some("Results") => {
                let best = &message["channel"]["alternatives"][0];
                if message["is_final"] == true {
                    let words = parse_words(&best["words"], |ms, end| self.wall_clock(ms, end));
                    return group_words(words)
                        .into_iter()
                        .map(|s| Incoming::Event(SttEvent::Segment(s)))
                        .collect();
                }
                let text = best["transcript"].as_str().unwrap_or_default().trim();
                if text.is_empty() {
                    return Vec::new();
                }
                vec![Incoming::Event(SttEvent::Partial(text.into()))]
            }
            // 닫기 직전의 요약이다.
            Some("Metadata") if self.finishing => vec![Incoming::Done],
            Some("Error") => {
                // 스트림은 이전 설정으로 이어진다.
                log::warn!("stt deepgram=error");
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// 1008은 오디오를 풀 수 없다는 뜻이다. 다시 이어도 같다.
    fn is_fatal(&self, code: u16, _ready: bool) -> bool {
        code == 1008
    }
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Instant};

    use super::{
        super::{
            http::{fake as http, segment},
            live::fake::{events, fast, next, send, serve, wait},
        },
        *,
    };

    fn options(input: AudioFormat) -> SttOptions {
        SttOptions {
            input,
            language: "ko".into(),
            terms: Vec::new(),
        }
    }

    fn deepgram(url: &str) -> Deepgram {
        Deepgram {
            url: url.to_owned(),
            timing: fast(),
            ..Deepgram::new("k", "")
        }
    }

    fn words() -> Value {
        json!([
            {"word": "안녕", "punctuated_word": "안녕,", "start": 0.0, "end": 0.02, "speaker": 0},
            {"word": "네", "start": 0.02, "end": 0.04, "speaker": 1},
        ])
    }

    #[test]
    fn file_words_become_segments_with_wall_clock_times() {
        let dir = tempfile::tempdir().unwrap();
        let server = http::serve(|_| {
            http::ok(json!({"results": {"channels": [{"alternatives": [{"words": words()}]}]}}))
        });
        let got = deepgram(&server.url)
            .transcribe(
                &http::recording(&dir, 50),
                &options(AudioFormat::Opus),
                &Cancel::default(),
            )
            .unwrap();
        assert_eq!(
            got,
            [
                segment("안녕,", 0, 1_000_000, 1_000_020),
                segment("네", 1, 1_000_020, 1_000_040),
            ]
        );
        let sent = server.request(0);
        assert_eq!(
            sent.line,
            "POST /v1/listen?model=nova-3&language=ko&punctuate=true&diarize_model=latest"
        );
        assert_eq!(sent.header("authorization"), Some("Token k"));
        assert_eq!(sent.body.len(), 44 + 50 * 640);
    }

    #[test]
    fn terms_go_only_to_nova_3_within_its_limit() {
        let url = |model: &str, terms: &[&str]| {
            let options = SttOptions {
                terms: terms.iter().map(|t| (*t).to_owned()).collect(),
                ..options(AudioFormat::Opus)
            };
            Deepgram::new("k", model).listen_url(&options).unwrap()
        };
        let plain = url("", &[]);
        assert_eq!(
            url("", &["민서 A", "R&D=1#+%"]),
            format!(
                "{plain}&keyterm=%EB%AF%BC%EC%84%9C%20A&keyterm=R%26D%3D1%23%2B%25&redact_usage=true"
            )
        );
        assert!(url("nova-3-medical", &["a"]).contains("&keyterm=a&"));
        assert_eq!(url("nova-2", &["a"]), url("nova-2", &[]));

        // 앞에 적은 것부터 한도까지만 간다.
        let long = "가".repeat(50);
        let sent = url("", &[&long, &long, &long, "나", &long, "다"]);
        assert_eq!(sent.matches("&keyterm=").count(), 4);
    }

    #[test]
    fn file_failures_timeout_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let recording = http::recording(&dir, 5);
        let options = options(AudioFormat::Opus);
        for (status, retryable) in [(500, true), (429, true), (402, false)] {
            let server = http::serve(move |_| (status, String::new(), "{}".into()));
            let got = deepgram(&server.url).transcribe(&recording, &options, &Cancel::default());
            assert_eq!(matches!(got, Err(BackendError::Retryable(_))), retryable);
        }
        let server = http::serve(|_| http::ok("{}"));
        let got = deepgram(&server.url).transcribe(&recording, &options, &Cancel::default());
        assert!(matches!(got, Err(BackendError::Permanent(_))));

        let slow = || {
            http::serve(|_| {
                thread::sleep(Duration::from_secs(3));
                http::ok("{}")
            })
        };
        let server = slow();
        let mut backend = deepgram(&server.url);
        backend.request_timeout = Duration::from_millis(50);
        let got = backend.transcribe(&recording, &options, &Cancel::default());
        assert!(matches!(got, Err(BackendError::Retryable(_))));

        let server = slow();
        let cancel = Cancel::default();
        let other = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            other.cancel();
        });
        let started = Instant::now();
        let got = deepgram(&server.url).transcribe(&recording, &options, &cancel);
        assert_eq!(got, Err(BackendError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn nothing_is_sent_without_a_key() {
        let dir = tempfile::tempdir().unwrap();
        let server = http::serve(|_| http::ok("{}"));
        let mut backend = deepgram(&server.url);
        backend.key.clear();
        let options = options(AudioFormat::Opus);
        let (sink, _rx) = events();
        assert_eq!(
            backend.open_live(&options, sink).err(),
            Some(BackendError::NotConfigured("key"))
        );
        assert_eq!(
            backend.transcribe(&http::recording(&dir, 1), &options, &Cancel::default()),
            Err(BackendError::NotConfigured("key"))
        );
        thread::sleep(Duration::from_millis(50));
        assert!(server.lines().is_empty());
    }

    #[test]
    fn live_session_reconnects_and_finishes() {
        let server = serve(
            |_| 101,
            |i, mut peer| {
                assert!(next(&mut peer).unwrap().is_binary());
                let result = |is_final: bool| {
                    json!({"type": "Results", "is_final": is_final, "channel": {
                        "alternatives": [{"transcript": "안녕", "words": words()}]}})
                };
                send(&mut peer, result(false));
                if i == 0 {
                    return;
                }
                while let Some(message) = next(&mut peer) {
                    if message.is_text() {
                        send(&mut peer, result(true));
                        send(&mut peer, json!({"type": "Metadata"}));
                    }
                }
            },
        );
        let (sink, rx) = events();
        let mut live = deepgram(&server.url)
            .open_live(&options(AudioFormat::Pcm16), sink)
            .unwrap();
        assert_eq!(wait(&rx), SttEvent::Ready);
        live.feed(&[0; 640], 1_000);
        assert_eq!(wait(&rx), SttEvent::Partial("안녕".into()));
        assert!(matches!(wait(&rx), SttEvent::Interrupted(_)));
        assert_eq!(wait(&rx), SttEvent::Ready);
        live.feed(&[0; 640], 7_000);
        assert_eq!(wait(&rx), SttEvent::Partial("안녕".into()));
        live.feed(&[0; 640], 9_000);
        live.finish();
        // 두 프레임 사이의 2초 빈틈이 시각에 반영된다.
        assert_eq!(
            wait(&rx),
            SttEvent::Segment(segment("안녕,", 0, 7_000, 7_020))
        );
        assert_eq!(wait(&rx), SttEvent::Segment(segment("네", 1, 9_000, 9_020)));
        assert_eq!(wait(&rx), SttEvent::Finished);
    }

    #[test]
    fn live_requests_the_input_format_and_rejects_a_bad_key() {
        let server = serve(|_| 401, |_, _| {});
        let (sink, rx) = events();
        let live = deepgram(&server.url)
            .open_live(&options(AudioFormat::Opus), sink)
            .unwrap();
        assert_eq!(live.format(), AudioFormat::Opus);
        assert!(matches!(
            wait(&rx),
            SttEvent::Failed(BackendError::Permanent(_))
        ));
        let request = server.requests.recv().unwrap();
        let uri = request.uri().to_string();
        assert!(uri.ends_with("&encoding=opus&sample_rate=16000&channels=1"));
        assert_eq!(request.headers()["authorization"], "Token k");
    }

    #[test]
    fn pauses_flush_then_keep_the_stream_open() {
        let mut live = Live {
            format: AudioFormat::Pcm16,
            sent: 0,
            anchors: Vec::new(),
            flushed: true,
            finishing: false,
        };
        live.audio(&[(vec![0; 640], 0)]);
        let seconds = Duration::from_secs;
        assert_eq!(live.idle(seconds(1)), None);
        let mut kind = || live.idle(seconds(5)).unwrap().to_text().unwrap().to_owned();
        assert_eq!(kind(), r#"{"type":"Finalize"}"#);
        assert_eq!(kind(), r#"{"type":"KeepAlive"}"#);
        assert!(live.receive(&json!({"type": "Metadata"})).is_empty());
    }
}
