//! Gemini 실시간·파일 전사.
//! 형식 확인(2026-12-24): <https://aistudio.google.com/docs/live-api/live-transcribe>,
//! <https://aistudio.google.com/docs/live-api/session-management>,
//! <https://aistudio.google.com/api-reference/live>, <https://aistudio.google.com/docs/transcribe>,
//! <https://aistudio.google.com/docs/files>, <https://aistudio.google.com/docs/interactions-overview>
//! 용어 확인(2026-12-25): 앞의 live-transcribe와 transcribe의 "Custom vocabulary"

use std::time::Duration;

use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Value, json};
use tungstenite::Message;
use ureq::SendBody;

use super::{
    AudioFormat, BackendError, BackendResult, Cancel, LiveTranscriber, SttBackend, SttEvent,
    SttOptions, SttSink,
    http::{
        WavBody, Word, cancellable, file_error, group_words, read_json, samples_to_duration,
        segment, split, status_error, transport_error, try_agent, wait,
    },
    live::{self, Frame, Incoming, Protocol, Timing},
};
use crate::{audio::SAMPLE_RATE, model::Segment, recording::RecordingFile};

pub const LIVE_MODEL: &str = "gemini-transcribe-live-1";
pub const FILE_MODEL: &str = "gemini-transcribe-1";
const URL: &str = "https://generativelanguage.googleapis.com";
const LIVE_PATH: &str =
    "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
/// 세션은 10분까지다. 새 연결을 준비하고 말이 끊기기를 기다릴 시간을 남긴다.
const SESSION: Duration = Duration::from_secs(9 * 60);
/// 마지막 조각 뒤에 이만큼 조용하면 다 받은 것으로 본다. 끝을 알리는 메시지가 없다.
const QUIET: Duration = Duration::from_millis(2_500);
/// 문서는 한 시간부터 백그라운드 실행을 권하지만 그러려면 전사문을 Google에 저장해야 한다.
const MAX_CHUNK: u64 = 55 * 60 * SAMPLE_RATE as u64;
/// 화자 분리는 15분까지만 된다.
const MAX_DIARIZED: u64 = 15 * 60 * SAMPLE_RATE as u64;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone)]
pub struct Gemini {
    url: String,
    key: String,
    live_model: String,
    file_model: String,
    max_chunk: u64,
    timing: Timing,
    quiet: Duration,
    file_poll: Duration,
    request_timeout: Duration,
}

impl Gemini {
    /// `model`이 비어 있으면 [`LIVE_MODEL`]과 [`FILE_MODEL`]. 이름에 `live`가 있으면 실시간에만,
    /// 없으면 파일에만 쓴다.
    pub fn new(key: &str, model: &str) -> Self {
        let model = model.trim();
        let pick = |live: bool, default: &str| {
            let chosen = !model.is_empty() && model.contains("live") == live;
            if chosen { model } else { default }.to_owned()
        };
        Self {
            url: URL.into(),
            key: key.trim().to_owned(),
            live_model: pick(true, LIVE_MODEL),
            file_model: pick(false, FILE_MODEL),
            max_chunk: MAX_CHUNK,
            timing: Timing {
                session: Some(SESSION),
                ..Timing::default()
            },
            quiet: QUIET,
            file_poll: Duration::from_secs(2),
            request_timeout: REQUEST_TIMEOUT,
        }
    }

    /// 사용량을 셀 때 쓰는 이름.
    pub fn live_model(&self) -> &str {
        &self.live_model
    }

    pub fn file_model(&self) -> &str {
        &self.file_model
    }

    fn check(&self) -> BackendResult<()> {
        if self.key.is_empty() {
            return Err(BackendError::NotConfigured("key"));
        }
        Ok(())
    }

    fn transcribe_all(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        let chunks = split(recording, self.max_chunk, cancel)?;
        let mut pcm = recording.pcm().map_err(|e| file_error(&e))?;
        // 조각마다 화자 번호가 새로 매겨지므로 나눈 녹음에는 화자를 쓰지 않는다.
        let diarize = chunks.len() == 1 && chunks[0] <= MAX_DIARIZED;
        let mut segments = Vec::new();
        let mut done = 0;
        for samples in chunks {
            let body = WavBody::new(&mut pcm, samples, cancel)?;
            let length = samples_to_duration(samples);
            let file = self.upload(body, self.request_timeout + length)?;
            let at = recording.started_at + samples_to_duration(done).as_millis() as i64;
            let result = self.wait_until_active(&file, cancel).and_then(|()| {
                let reply = self.interact(&file, options, diarize, length)?;
                parse_file(&reply, at, length.as_millis() as i64)
            });
            // 두면 48시간 뒤에 지워진다. 실패해도 전사 결과는 그대로 쓴다.
            let name = file["name"].as_str().unwrap_or_default();
            let deleted = try_agent(self.request_timeout)?
                .delete(format!("{}/v1beta/{name}", self.url))
                .header("x-goog-api-key", &self.key)
                .call();
            if !deleted.is_ok_and(|r| r.status().is_success()) {
                log::warn!("stt upload=not_deleted");
            }
            segments.extend(result?);
            done += samples;
        }
        Ok(segments)
    }

    /// 올린 파일의 `File` 리소스를 돌려준다.
    fn upload(&self, mut body: WavBody, timeout: Duration) -> BackendResult<Value> {
        let len = body.len.to_string();
        let mut response = try_agent(self.request_timeout)?
            .post(format!("{}/upload/v1beta/files", self.url))
            .header("x-goog-api-key", &self.key)
            .header("X-Goog-Upload-Protocol", "resumable")
            .header("X-Goog-Upload-Command", "start")
            .header("X-Goog-Upload-Header-Content-Length", &len)
            .header("X-Goog-Upload-Header-Content-Type", "audio/wav")
            .send_json(json!({"file": {"display_name": "recording"}}))
            .map_err(transport_error)?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            let text = response.body_mut().read_to_string().unwrap_or_default();
            return Err(status_error(status, &text));
        }
        let url = response
            .headers()
            .get("x-goog-upload-url")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| BackendError::Permanent("no upload address in reply".into()))?;
        let reply = read_json(
            try_agent(timeout)?
                .post(url)
                .header("Content-Length", &len)
                .header("X-Goog-Upload-Offset", "0")
                .header("X-Goog-Upload-Command", "upload, finalize")
                .send(SendBody::from_reader(&mut body)),
        )?;
        let file = &reply["file"];
        if !file["name"].is_string() || !file["uri"].is_string() {
            return Err(BackendError::Permanent("no file in upload reply".into()));
        }
        Ok(file.clone())
    }

    fn wait_until_active(&self, file: &Value, cancel: &Cancel) -> BackendResult<()> {
        let name = file["name"].as_str().unwrap_or_default();
        let mut state = file["state"].clone();
        // 오디오는 보통 올리자마자 쓸 수 있다.
        for _ in 0..60 {
            cancel.check()?;
            match state.as_str() {
                Some("PROCESSING") => {}
                Some("FAILED") => {
                    return Err(BackendError::Retryable("file processing failed".into()));
                }
                _ => return Ok(()),
            }
            wait(cancel, self.file_poll)?;
            let reply = read_json(
                try_agent(self.request_timeout)?
                    .get(format!("{}/v1beta/{name}", self.url))
                    .header("x-goog-api-key", &self.key)
                    .call(),
            )?;
            state = reply["state"].clone();
        }
        Err(BackendError::Retryable("file is still processing".into()))
    }

    fn interact(
        &self,
        file: &Value,
        options: &SttOptions,
        diarize: bool,
        length: Duration,
    ) -> BackendResult<Value> {
        let mut mode = json!({"type": "verbatim", "timestamp_granularities": ["word"]});
        if diarize {
            mode["diarization_mode"] = json!("speaker");
        }
        let mut config = json!({"language_codes": language_codes(&options.language), "mode": mode});
        if self.file_model == FILE_MODEL && !options.terms.is_empty() {
            config["custom_vocabulary"] = json!(options.terms);
        }
        let body = json!({
            "model": self.file_model,
            "input": [{"type": "audio", "uri": file["uri"], "mime_type": "audio/wav"}],
            // 기본값은 요청과 전사문을 55일 동안 저장한다.
            "store": false,
            "generation_config": {"transcription_config": config},
        });
        read_json(
            try_agent(self.request_timeout + length)?
                .post(format!("{}/v1beta/interactions", self.url))
                .header("x-goog-api-key", &self.key)
                .send_json(body),
        )
    }
}

impl SttBackend for Gemini {
    fn open_live(
        &self,
        options: &SttOptions,
        sink: SttSink,
    ) -> BackendResult<Box<dyn LiveTranscriber>> {
        self.check()?;
        let request = live::request(&format!("{}{LIVE_PATH}?key={}", self.url, self.key), &[])?;
        let mut config = json!({"languageCodes": language_codes(&options.language)});
        // 1,000개까지 받는다. 확인하지 않은 모델에는 넘기지 않는다.
        if self.live_model == LIVE_MODEL && !options.terms.is_empty() {
            config["customVocabulary"] = json!(options.terms);
        }
        let setup = json!({"setup": {
            "model": format!("models/{}", self.live_model),
            "generationConfig": {"responseModalities": ["TEXT"]},
            "inputAudioTranscription": config,
        }});
        let quiet = self.quiet;
        let protocol = move || Live {
            setup: setup.clone(),
            quiet,
            started: None,
            clock: 0,
            last_end: i64::MIN,
            closed_stream: true,
        };
        let timing = self.timing.clone();
        Ok(live::open(
            request,
            timing,
            AudioFormat::Pcm16,
            protocol,
            sink,
        ))
    }

    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        self.check()?;
        let (this, recording, options) = (self.clone(), recording.clone(), options.clone());
        let inner = cancel.clone();
        cancellable(cancel, move || {
            this.transcribe_all(&recording, &options, &inner)
        })
    }
}

/// 지원 표에 지역까지 적혀 있다. 모르는 언어는 거부당하지 않도록 자동 감지에 맡긴다.
fn language_codes(language: &str) -> Vec<&str> {
    match language {
        "ko" => vec!["ko-KR"],
        "en" => vec!["en-US"],
        "ja" => vec!["ja-JP"],
        other if other.contains('-') => vec![other],
        _ => vec![],
    }
}

fn parse_file(reply: &Value, at: i64, length: i64) -> BackendResult<Vec<Segment>> {
    let status = reply["status"].as_str().unwrap_or("missing");
    if status != "completed" {
        return Err(BackendError::Retryable(format!("transcription {status}")));
    }
    let contents = reply["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["type"] == "model_output")
        .flat_map(|s| s["content"].as_array().into_iter().flatten());
    let mut segments = Vec::new();
    for content in contents {
        let text = content["text"].as_str().unwrap_or_default();
        let words = file_words(text, &content["annotations"], at);
        if words.is_empty() && !text.trim().is_empty() {
            // 시각이 없어도 전사문은 잃지 않는다.
            segments.push(segment(text, 0, at, at + length));
        }
        segments.extend(group_words(words));
    }
    Ok(segments)
}

/// 단어 사이의 띄어쓰기와 구두점은 `text`에서 가져온다. 언어마다 띄어쓰기가 다르다.
fn file_words(text: &str, annotations: &Value, at: i64) -> Vec<Word> {
    let mut rest = text;
    let mut words: Vec<Word> = Vec::new();
    for info in annotations.as_array().into_iter().flatten() {
        let (Some(word), Some(start), Some(end)) = (
            info["text"].as_str(),
            offset_ms(&info["start_offset"]),
            offset_ms(&info["end_offset"]),
        ) else {
            continue;
        };
        let found = rest
            .find(word)
            .filter(|i| !rest[..*i].contains(char::is_alphanumeric));
        let text = match found {
            Some(i) => {
                // 붙어 있는 구두점은 앞 단어의 것이다. 화자가 바뀌어도 앞 조각에 남는다.
                let glued = rest[..i].find(char::is_whitespace).unwrap_or(i);
                let glued = words.last_mut().map_or(0, |last| {
                    last.text += &rest[..glued];
                    glued
                });
                let taken = rest[glued..i + word.len()].to_owned();
                rest = &rest[i + word.len()..];
                taken
            }
            None => format!(" {word}"),
        };
        let speaker = info["speaker"]
            .as_str()
            .and_then(|s| s.rsplit(':').next()?.parse().ok());
        words.push(Word {
            text,
            speaker: speaker.unwrap_or(0),
            start: at + start,
            end: at + end,
        });
    }
    if let Some(last) = words.last_mut()
        && !rest.contains(char::is_alphanumeric)
    {
        last.text += rest;
    }
    words
}

/// `"1.250s"`
fn offset_ms(value: &Value) -> Option<i64> {
    let seconds: f64 = value.as_str()?.strip_suffix('s')?.parse().ok()?;
    Some((seconds * 1_000.0).round() as i64)
}

struct Live {
    setup: Value,
    quiet: Duration,
    /// 아직 확정되지 않은 발화가 시작한 시각.
    started: Option<i64>,
    /// 보낸 오디오의 끝.
    clock: i64,
    last_end: i64,
    /// 마지막 오디오 뒤에 `audioStreamEnd`를 보냈다.
    closed_stream: bool,
}

impl Live {
    fn audio_message(pcm: &[u8]) -> Message {
        let data = BASE64_STANDARD.encode(pcm);
        let audio = json!({"data": data, "mimeType": "audio/pcm;rate=16000"});
        Message::text(json!({"realtimeInput": {"audio": audio}}).to_string())
    }
}

impl Protocol for Live {
    fn opening(&mut self) -> Option<Message> {
        Some(Message::text(self.setup.to_string()))
    }

    fn audio(&mut self, frames: &[Frame]) -> Vec<Message> {
        self.closed_stream = false;
        if let Some((pcm, at)) = frames.last() {
            self.clock = at + pcm.len() as i64 / 32;
        }
        let pcm: Vec<u8> = frames.iter().flat_map(|f| f.0.iter().copied()).collect();
        vec![Self::audio_message(&pcm)]
    }

    fn idle(&mut self, silent: Duration) -> Option<Message> {
        if !self.closed_stream && silent > Duration::from_secs(2) {
            // 오디오가 멈추면 서버가 무음을 듣지 못해 발화를 확정하지 않는다.
            return Some(self.finish());
        }
        // 120초 동안 입력이 없으면 서버가 끊는다. ping은 입력으로 치지 않는다.
        (silent > Duration::from_secs(60)).then(|| Self::audio_message(&[0; 3_200]))
    }

    fn finish(&mut self) -> Message {
        self.closed_stream = true;
        Message::text(json!({"realtimeInput": {"audioStreamEnd": true}}).to_string())
    }

    // ponytail: 이 모델은 시각을 주지 않아 첫 중간 자막과 확정이 온 때로 어림한다. 1초쯤 늦을 수
    // 있다. 더 정확해야 하면 로컬 VAD나 `voiceActivity`를 쓴다.
    fn receive(&mut self, message: &Value) -> Vec<Incoming> {
        let mut incoming = Vec::new();
        if message.get("setupComplete").is_some() {
            incoming.push(Incoming::Ready);
        }
        if message.get("goAway").is_some() {
            incoming.push(Incoming::Expiring);
        }
        let text = |field: &str| message["serverContent"][field]["text"].as_str();
        if let Some(interim) = text("interimInputTranscription").filter(|t| !t.trim().is_empty()) {
            self.started.get_or_insert(self.clock);
            incoming.push(Incoming::Event(SttEvent::Partial(interim.trim().into())));
        }
        if let Some(text) = text("inputTranscription") {
            let end = self.clock;
            let start = self.started.take().unwrap_or(end - 1_000);
            if !text.trim().is_empty() {
                let start = start.max(self.last_end).min(end);
                self.last_end = end;
                let segment = segment(text, 0, start, end);
                incoming.push(Incoming::Event(SttEvent::Segment(segment)));
            }
        }
        incoming
    }

    /// 1007은 잘못된 설정이다. 1008은 인증 실패와 입력 없음에 함께 쓰여 준비 전에만 포기한다.
    fn is_fatal(&self, code: u16, ready: bool) -> bool {
        code == 1007 || (code == 1008 && !ready)
    }

    fn is_settled(&self, quiet: Duration) -> bool {
        self.started.is_none() && quiet > self.quiet
    }
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Instant};

    use super::{
        super::{
            http::fake as http,
            live::fake::{events, fast, next_json, send, serve, wait as next_event},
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

    fn gemini(url: &str) -> Gemini {
        Gemini {
            url: url.to_owned(),
            timing: fast(),
            quiet: Duration::from_millis(50),
            file_poll: Duration::from_millis(5),
            ..Gemini::new("k", "")
        }
    }

    fn word(text: &str, speaker: &str, start: &str, end: &str) -> Value {
        json!({"type": "word_info", "text": text, "speaker": speaker,
               "start_offset": start, "end_offset": end})
    }

    /// 올리기, 처리 중, 전사, 삭제를 흉내 낸다.
    fn file_api(status: &'static str) -> http::Server {
        http::serve(move |r| {
            let host = r.header("host").unwrap();
            let file = |state| json!({"name": "files/f", "uri": "u", "state": state});
            match r.line.as_str() {
                "POST /upload/v1beta/files" => {
                    let extra = format!("x-goog-upload-url: http://{host}/up\r\n");
                    (200, extra, String::new())
                }
                "POST /up" => http::ok(json!({"file": file("PROCESSING")})),
                "GET /v1beta/files/f" => http::ok(file("ACTIVE")),
                "POST /v1beta/interactions" => http::ok(json!({
                    "status": status,
                    "steps": [{"type": "model_output", "content": [{
                        "type": "text",
                        "text": "안녕, 세계. 네?",
                        "annotations": [
                            word("안녕", "spk:0", "0.100s", "0.400s"),
                            word("세계", "spk:0", "0.5s", "0.8s"),
                            word("네", "spk:1", "0.9s", "1s"),
                        ],
                    }]}],
                })),
                _ => http::ok("{}"),
            }
        })
    }

    #[test]
    fn file_is_uploaded_transcribed_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let server = file_api("completed");
        let recording = http::recording(&dir, 100);
        let segments = gemini(&server.url)
            .transcribe(&recording, &options(), &Cancel::default())
            .unwrap();
        let got: Vec<_> = segments
            .iter()
            .map(|s| (s.text.as_str(), s.speaker_id, s.start_at, s.end_at))
            .collect();
        assert_eq!(
            got,
            [
                ("안녕, 세계.", 0, Some(1_000_100), Some(1_000_800)),
                ("네?", 1, Some(1_000_900), Some(1_001_000)),
            ]
        );
        assert_eq!(
            server.lines(),
            [
                "POST /upload/v1beta/files",
                "POST /up",
                "GET /v1beta/files/f",
                "POST /v1beta/interactions",
                "DELETE /v1beta/files/f",
            ]
        );
        let uploaded = server.request(1);
        assert_eq!(uploaded.body.len(), 44 + 100 * 640);
        assert_eq!(uploaded.header("transfer-encoding"), None);
        let asked = server.request(3).json();
        assert_eq!(asked["store"], false);
        let config = &asked["generation_config"]["transcription_config"];
        assert_eq!(config["language_codes"], json!(["ko-KR"]));
        assert_eq!(config["mode"]["diarization_mode"], "speaker");
        assert_eq!(config.get("custom_vocabulary"), None);

        let options = SttOptions {
            terms: vec!["민서".into()],
            ..options()
        };
        let mut backend = gemini(&server.url);
        for (n, expected) in [(8, json!(["민서"])), (13, Value::Null)] {
            backend
                .transcribe(&recording, &options, &Cancel::default())
                .unwrap();
            let asked = server.request(n).json();
            let config = &asked["generation_config"]["transcription_config"];
            assert_eq!(config["custom_vocabulary"], expected);
            backend.file_model = "other".into();
        }
    }

    #[test]
    fn long_files_go_in_parts_with_shifted_times() {
        let dir = tempfile::tempdir().unwrap();
        let server = file_api("completed");
        let mut backend = gemini(&server.url);
        backend.max_chunk = 16_000;
        let recording = http::recording(&dir, 100);
        let first = split(&recording, 16_000, &Cancel::default()).unwrap()[0];
        let segments = backend
            .transcribe(&recording, &options(), &Cancel::default())
            .unwrap();
        // 부분마다 대역 서버가 조각 둘을 준다.
        let shift = first as i64 / 16;
        assert_eq!(segments[2].start_at, Some(1_000_100 + shift));
        let asked = server.request(3).json();
        let mode = &asked["generation_config"]["transcription_config"]["mode"];
        assert_eq!(mode.get("diarization_mode"), None);
    }

    #[test]
    fn a_partial_result_is_a_failure_and_silence_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let recording = http::recording(&dir, 5);
        let server = file_api("incomplete");
        let got = gemini(&server.url).transcribe(&recording, &options(), &Cancel::default());
        assert!(matches!(got, Err(BackendError::Retryable(_))));
        assert_eq!(server.lines().last().unwrap(), "DELETE /v1beta/files/f");
        let silent = json!({"status": "completed", "steps": []});
        assert_eq!(parse_file(&silent, 0, 0), Ok(vec![]));
        let no_times = json!({"status": "completed", "steps": [
            {"type": "model_output", "content": [{"type": "text", "text": "a"}]}]});
        assert_eq!(
            parse_file(&no_times, 5, 10).unwrap(),
            [segment("a", 0, 5, 15)]
        );
    }

    #[test]
    fn file_failures_timeouts_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let recording = http::recording(&dir, 5);
        for (status, retryable) in [(503, true), (400, false)] {
            let server = http::serve(move |_| (status, String::new(), "{}".into()));
            let got = gemini(&server.url).transcribe(&recording, &options(), &Cancel::default());
            assert_eq!(matches!(got, Err(BackendError::Retryable(_))), retryable);
            assert_eq!(server.lines().len(), 1);
        }
        let slow = || {
            http::serve(|_| {
                thread::sleep(Duration::from_secs(3));
                http::ok("{}")
            })
        };
        let server = slow();
        let mut backend = gemini(&server.url);
        backend.request_timeout = Duration::from_millis(100);
        let got = backend.transcribe(&recording, &options(), &Cancel::default());
        assert!(matches!(got, Err(BackendError::Retryable(_))));

        let server = slow();
        let cancel = Cancel::default();
        let other = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            other.cancel();
        });
        let started = Instant::now();
        let got = gemini(&server.url).transcribe(&recording, &options(), &cancel);
        assert_eq!(got, Err(BackendError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn nothing_is_sent_without_a_key() {
        let dir = tempfile::tempdir().unwrap();
        let server = http::serve(|_| http::ok("{}"));
        let mut backend = gemini(&server.url);
        backend.key.clear();
        let (sink, _rx) = events();
        assert_eq!(
            backend.open_live(&options(), sink).err(),
            Some(BackendError::NotConfigured("key"))
        );
        assert_eq!(
            backend.transcribe(&http::recording(&dir, 1), &options(), &Cancel::default()),
            Err(BackendError::NotConfigured("key"))
        );
        thread::sleep(Duration::from_millis(50));
        assert!(server.lines().is_empty());
    }

    #[test]
    fn live_session_from_setup_to_the_last_word() {
        let server = serve(
            |_| 101,
            |_, mut peer| {
                let setup = next_json(&mut peer).unwrap();
                assert_eq!(setup["setup"]["model"], "models/gemini-transcribe-live-1");
                assert_eq!(
                    setup["setup"]["inputAudioTranscription"],
                    json!({"languageCodes": ["ko-KR"], "customVocabulary": ["민서"]})
                );
                send(&mut peer, json!({"setupComplete": {}}));
                let audio = next_json(&mut peer).unwrap();
                let data = audio["realtimeInput"]["audio"]["data"].as_str().unwrap();
                assert_eq!(BASE64_STANDARD.decode(data).unwrap(), [1; 3_200]);
                let content =
                    |field: &str, text: &str| json!({"serverContent": {field: {"text": text}}});
                send(&mut peer, content("interimInputTranscription", "안"));
                while let Some(message) = next_json(&mut peer) {
                    if message["realtimeInput"]["audioStreamEnd"] == true {
                        send(&mut peer, content("inputTranscription", " 안녕."));
                    }
                }
            },
        );
        let (sink, rx) = events();
        let options = SttOptions {
            terms: vec!["민서".into()],
            ..options()
        };
        let mut live = gemini(&server.url).open_live(&options, sink).unwrap();
        assert_eq!(live.format(), AudioFormat::Pcm16);
        assert_eq!(next_event(&rx), SttEvent::Ready);
        live.feed(&[1; 3_200], 5_000);
        assert_eq!(next_event(&rx), SttEvent::Partial("안".into()));
        live.feed(&[1; 3_200], 5_100);
        live.finish();
        assert_eq!(
            next_event(&rx),
            SttEvent::Segment(segment("안녕.", 0, 5_100, 5_200))
        );
        assert_eq!(next_event(&rx), SttEvent::Finished);
        let uri = server.requests.recv().unwrap().uri().to_string();
        assert_eq!(uri, format!("{LIVE_PATH}?key=k"));
    }

    #[test]
    fn live_moves_on_before_the_server_hangs_up() {
        let server = serve(
            |_| 101,
            |i, mut peer| {
                let setup = next_json(&mut peer).unwrap();
                assert_eq!(
                    setup["setup"]["inputAudioTranscription"],
                    json!({"languageCodes": ["ko-KR"]})
                );
                send(&mut peer, json!({"setupComplete": {}}));
                if i == 0 {
                    send(&mut peer, json!({"goAway": {"timeLeft": "50s"}}));
                }
                while let Some(message) = next_json(&mut peer) {
                    if message["realtimeInput"]["audioStreamEnd"] == true {
                        let text = format!("{i}");
                        send(
                            &mut peer,
                            json!({"serverContent": {"inputTranscription": {"text": text}}}),
                        );
                    }
                }
            },
        );
        let (sink, rx) = events();
        let mut live = gemini(&server.url).open_live(&options(), sink).unwrap();
        assert_eq!(next_event(&rx), SttEvent::Ready);
        live.feed(&[1; 3_200], 0);
        // 첫 연결이 남은 조각을 내고, 끊김 알림은 없다.
        assert!(matches!(next_event(&rx), SttEvent::Segment(s) if s.text == "0"));
        live.feed(&[1; 3_200], 100);
        live.finish();
        assert!(matches!(next_event(&rx), SttEvent::Segment(s) if s.text == "1"));
        assert_eq!(next_event(&rx), SttEvent::Finished);
    }

    #[test]
    fn live_goes_quiet_without_losing_the_session() {
        let mut live = Live {
            setup: json!({}),
            quiet: QUIET,
            started: None,
            clock: 0,
            last_end: i64::MIN,
            closed_stream: true,
        };
        let seconds = Duration::from_secs;
        assert_eq!(live.idle(seconds(3)), None);
        live.audio(&[(vec![0; 640], 0)]);
        let ended = live.idle(seconds(3)).unwrap();
        assert!(ended.to_text().unwrap().contains("audioStreamEnd"));
        assert_eq!(live.idle(seconds(3)), None);
        assert!(live.idle(seconds(61)).is_some());
        assert!(live.is_fatal(1008, false) && !live.is_fatal(1008, true));
    }
}
