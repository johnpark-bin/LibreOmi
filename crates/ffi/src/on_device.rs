//! 플랫폼의 온디바이스 추론을 코어의 백엔드로 바꾼다.

use std::{
    sync::{
        Arc,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use weft_core::{
    audio::pcm_to_bytes,
    backend::{
        AudioFormat, BackendError, BackendResult, Cancel, LiveTranscriber, LlmBackend, LlmReply,
        LlmRequest, SttBackend, SttEvent, SttOptions, SttSink,
    },
    model::Segment,
    platform as core,
    recording::{RecordingFile, frame_ms},
};

/// 파일을 전사할 때 인식기에 미리 넣어 두는 양. 파일 전체를 메모리에 올리지 않는다.
const MAX_BACKLOG_MS: u32 = 30_000;
/// 이만큼 아무 진전이 없으면 멈춘 것으로 본다.
const STALL: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum InferenceFailure {
    /// 받은 모델이 없다. `what`은 `stt model`이나 `llm model`.
    #[error("model missing")]
    ModelMissing,
    /// 메모리 부족처럼 다시 하면 될 수 있다.
    #[error("{reason}")]
    Retryable { reason: String },
    #[error("{reason}")]
    Permanent { reason: String },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for InferenceFailure {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Retryable { reason: e.reason }
    }
}

impl InferenceFailure {
    fn into_backend(self, what: &'static str) -> BackendError {
        match self {
            Self::ModelMissing => BackendError::NotConfigured(what),
            Self::Retryable { reason } => BackendError::Retryable(reason),
            Self::Permanent { reason } => BackendError::Permanent(reason),
        }
    }
}

/// 온디바이스 추론. `model`이 비어 있으면 플랫폼의 기본 모델이다. 작업 스레드에서 불리므로 막아도 된다.
#[uniffi::export(with_foreign)]
pub trait OnDevice: Send + Sync {
    /// 모델을 읽고 스트림을 연다. 오디오를 받을 수 있으면 `sink.ready()`를 부른다.
    fn open_stt(
        &self,
        model: String,
        language: String,
        sink: Arc<SttSinkHandle>,
    ) -> Result<Arc<dyn SttStream>, InferenceFailure>;

    /// 취소되면 되도록 빨리 돌아온다.
    fn complete(
        &self,
        model: String,
        request: LocalLlmRequest,
        cancel: Arc<CancelHandle>,
    ) -> Result<LocalLlmReply, InferenceFailure>;

    /// 입력에 넣을 수 있는 대략적인 글자 수.
    fn max_input_chars(&self, model: String) -> u32;

    /// 모델 파일이 있는지. 없으면 요청을 만들지 않고 작업을 멈춘다.
    fn has_llm(&self, model: String) -> bool;
}

/// 스트림 하나. 16 kHz 모노 PCM16을 받는다.
#[uniffi::export(with_foreign)]
pub trait SttStream: Send + Sync {
    /// 큐에 넣고 바로 돌아온다. 아직 처리하지 않은 오디오의 길이(ms)를 돌려준다.
    /// `at`은 이 청크가 시작한 유닉스 밀리초.
    fn feed(&self, pcm: Vec<u8>, at: i64) -> u32;
    /// 남은 것을 처리한 뒤 `sink.finished()`를 부른다. 막지 않는다.
    fn finish(&self);
    /// 남은 것을 버리고 끝낸다. 여러 번 불릴 수 있다.
    fn abort(&self);
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct LocalLlmMessage {
    pub from_user: bool,
    pub text: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct LocalLlmRequest {
    pub system: String,
    pub messages: Vec<LocalLlmMessage>,
    pub max_tokens: u32,
    /// 있으면 이 스키마에 맞는 JSON을 요청한다. 지원하지 않으면 무시한다.
    pub json_schema: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct LocalLlmReply {
    pub text: String,
}

/// 스트림의 결과를 받는 곳. 아무 스레드에서나 부른다.
#[derive(uniffi::Object)]
pub struct SttSinkHandle(SttSink);

#[uniffi::export]
impl SttSinkHandle {
    pub fn ready(&self) {
        (self.0)(SttEvent::Ready);
    }

    /// 처리가 실시간보다 많이 밀렸다. 따라잡아 `ready`를 부를 때까지 오디오가 오지 않는다.
    pub fn overloaded(&self) {
        (self.0)(SttEvent::Interrupted("recognizer is behind".into()));
    }

    /// 시각은 유닉스 밀리초.
    pub fn segment(&self, text: String, start_at: i64, end_at: i64) {
        self.segment_with_speaker(text, start_at, end_at, 0);
    }

    /// 화자 ID를 포함해 전사 조각을 전달한다. 시각은 유닉스 밀리초.
    pub fn segment_with_speaker(&self, text: String, start_at: i64, end_at: i64, speaker_id: i64) {
        (self.0)(SttEvent::Segment(Segment {
            text,
            speaker_id: speaker_id.max(0),
            start: 0.0,
            end: 0.0,
            is_user: false,
            start_at: Some(start_at),
            end_at: Some(end_at),
            raw_text: None,
            user_edited: false,
        }));
    }

    pub fn partial(&self, text: String) {
        (self.0)(SttEvent::Partial(text));
    }

    pub fn finished(&self) {
        (self.0)(SttEvent::Finished);
    }

    pub fn failed(&self, reason: String) {
        (self.0)(SttEvent::Failed(BackendError::Retryable(reason)));
    }
}

#[derive(uniffi::Object)]
pub struct CancelHandle(Cancel);

#[uniffi::export]
impl CancelHandle {
    pub fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }
}

pub(crate) struct OnDeviceAdapter(pub Arc<dyn OnDevice>);

impl core::OnDevice for OnDeviceAdapter {
    fn stt(&self, model: &str) -> BackendResult<Box<dyn SttBackend>> {
        Ok(Box::new(LocalStt {
            platform: self.0.clone(),
            model: model.into(),
            stall: STALL,
        }))
    }

    fn llm(&self, model: &str) -> BackendResult<Box<dyn LlmBackend>> {
        if !self.0.has_llm(model.into()) {
            return Err(BackendError::NotConfigured("llm model"));
        }
        Ok(Box::new(LocalLlm {
            platform: self.0.clone(),
            model: model.into(),
        }))
    }
}

struct LocalStt {
    platform: Arc<dyn OnDevice>,
    model: String,
    stall: Duration,
}

struct Live(Arc<dyn SttStream>);

impl Drop for Live {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl LiveTranscriber for Live {
    fn format(&self) -> AudioFormat {
        AudioFormat::Pcm16
    }

    fn feed(&mut self, audio: &[u8], at: i64) {
        self.0.feed(audio.to_vec(), at);
    }

    fn finish(&mut self) {
        self.0.finish();
    }
}

impl LocalStt {
    fn open(&self, options: &SttOptions, sink: SttSink) -> BackendResult<Live> {
        self.platform
            .open_stt(
                self.model.clone(),
                options.language.clone(),
                Arc::new(SttSinkHandle(sink)),
            )
            .map(Live)
            .map_err(|e| e.into_backend("stt model"))
    }
}

impl SttBackend for LocalStt {
    fn open_live(
        &self,
        options: &SttOptions,
        sink: SttSink,
    ) -> BackendResult<Box<dyn LiveTranscriber>> {
        Ok(Box::new(self.open(options, sink)?))
    }

    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        let io = |e: std::io::Error| BackendError::Retryable(format!("recording: {}", e.kind()));
        let (tx, events) = mpsc::channel();
        let stream = self.open(options, Box::new(move |e| drop(tx.send(e))))?;
        let mut at = recording.started_at;
        let mut samples = Vec::new();
        for pcm in recording.pcm().map_err(io)? {
            samples.extend(pcm.map_err(io)?);
            // 0.1초보다 잘게 넘기면 경계를 오가는 비용이 더 크다.
            if samples.len() >= 1_600 {
                cancel.check()?;
                self.push(&stream, &mut samples, &mut at, cancel)?;
            }
        }
        self.push(&stream, &mut samples, &mut at, cancel)?;
        stream.0.finish();

        let mut segments = Vec::new();
        let mut last = Instant::now();
        loop {
            match events.recv_timeout(POLL) {
                Ok(SttEvent::Segment(segment)) => segments.push(segment),
                Ok(SttEvent::Finished) => return Ok(segments),
                Ok(SttEvent::Failed(e)) => return Err(e),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    cancel.check()?;
                    if last.elapsed() > self.stall {
                        return Err(BackendError::Retryable("recognizer stalled".into()));
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(BackendError::Retryable("recognizer went away".into()));
                }
            }
            last = Instant::now();
        }
    }
}

impl LocalStt {
    /// 밀린 양이 줄 때까지 기다린다.
    fn push(
        &self,
        stream: &Live,
        samples: &mut Vec<i16>,
        at: &mut i64,
        cancel: &Cancel,
    ) -> BackendResult<()> {
        let bytes = pcm_to_bytes(samples);
        samples.clear();
        if bytes.is_empty() {
            return Ok(());
        }
        let start = *at;
        *at += frame_ms(AudioFormat::Pcm16, &bytes);
        let mut backlog = stream.0.feed(bytes, start);
        let mut last = (Instant::now(), backlog);
        while backlog > MAX_BACKLOG_MS {
            cancel.check()?;
            if backlog < last.1 {
                last = (Instant::now(), backlog);
            } else if last.0.elapsed() > self.stall {
                return Err(BackendError::Retryable("recognizer stalled".into()));
            }
            thread::sleep(POLL);
            backlog = stream.0.feed(Vec::new(), *at);
        }
        Ok(())
    }
}

struct LocalLlm {
    platform: Arc<dyn OnDevice>,
    model: String,
}

impl LlmBackend for LocalLlm {
    fn complete(&self, request: &LlmRequest, cancel: &Cancel) -> BackendResult<LlmReply> {
        cancel.check()?;
        let request = LocalLlmRequest {
            system: request.system.clone(),
            messages: request
                .messages
                .iter()
                .map(|m| LocalLlmMessage {
                    from_user: m.from_user,
                    text: m.text.clone(),
                })
                .collect(),
            max_tokens: request.max_tokens,
            json_schema: request.json_schema.as_ref().map(ToString::to_string),
        };
        let handle = Arc::new(CancelHandle(cancel.clone()));
        let reply = self
            .platform
            .complete(self.model.clone(), request, handle)
            .map_err(|e| e.into_backend("llm model"))?;
        cancel.check()?;
        Ok(LlmReply {
            text: reply.text,
            ..LlmReply::default()
        })
    }

    fn max_input_chars(&self) -> usize {
        self.platform.max_input_chars(self.model.clone()) as usize
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, atomic::AtomicU32, atomic::Ordering::Relaxed};

    use weft_core::recording::RecordingWriter;

    use super::*;

    /// 청크마다 조각 하나를 내다가 `ending`대로 끝나는 인식기.
    struct Recognizer {
        ending: Ending,
        sink: Mutex<Option<Arc<SttSinkHandle>>>,
        chunks: AtomicU32,
        aborted: AtomicU32,
    }

    #[derive(PartialEq)]
    enum Ending {
        Finishes,
        /// 조각을 낸 뒤 실패한다.
        Fails,
        /// `finish`에 답하지 않는다.
        Hangs,
        /// 받은 것이 줄지 않는다.
        NeverCatchesUp,
        NoModel,
    }

    struct Platform(Arc<Recognizer>);
    struct Stream(Arc<Recognizer>);

    impl OnDevice for Platform {
        fn open_stt(
            &self,
            _: String,
            _: String,
            sink: Arc<SttSinkHandle>,
        ) -> Result<Arc<dyn SttStream>, InferenceFailure> {
            if self.0.ending == Ending::NoModel {
                return Err(InferenceFailure::ModelMissing);
            }
            *self.0.sink.lock().unwrap() = Some(sink);
            Ok(Arc::new(Stream(self.0.clone())))
        }
        fn complete(
            &self,
            _: String,
            _: LocalLlmRequest,
            _: Arc<CancelHandle>,
        ) -> Result<LocalLlmReply, InferenceFailure> {
            unreachable!()
        }
        fn max_input_chars(&self, _: String) -> u32 {
            0
        }
        fn has_llm(&self, _: String) -> bool {
            false
        }
    }

    impl SttStream for Stream {
        fn feed(&self, pcm: Vec<u8>, at: i64) -> u32 {
            if !pcm.is_empty() {
                let n = self.0.chunks.fetch_add(1, Relaxed);
                let sink = self.0.sink.lock().unwrap().clone().unwrap();
                sink.segment(format!("{n}"), at, at + 100);
            }
            if self.0.ending == Ending::NeverCatchesUp {
                MAX_BACKLOG_MS + 1
            } else {
                0
            }
        }
        fn finish(&self) {
            let sink = self.0.sink.lock().unwrap().clone().unwrap();
            match self.0.ending {
                Ending::Fails => sink.failed("out of memory".into()),
                Ending::Hangs => {}
                _ => sink.finished(),
            }
        }
        fn abort(&self) {
            self.0.aborted.fetch_add(1, Relaxed);
        }
    }

    /// 1초짜리 녹음을 전사한다.
    fn transcribe(ending: Ending, cancel: &Cancel) -> (BackendResult<Vec<Segment>>, u32, u32) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.rec");
        let mut writer = RecordingWriter::create(&path).unwrap();
        for _ in 0..100 {
            writer.write(&[0; 320]).unwrap();
        }
        writer.finish().unwrap();
        let recognizer = Arc::new(Recognizer {
            ending,
            sink: Mutex::new(None),
            chunks: AtomicU32::new(0),
            aborted: AtomicU32::new(0),
        });
        let stt = LocalStt {
            platform: Arc::new(Platform(recognizer.clone())),
            model: String::new(),
            stall: Duration::from_millis(250),
        };
        let recording = RecordingFile {
            path,
            format: AudioFormat::Pcm16,
            started_at: 5_000,
        };
        let options = SttOptions {
            input: AudioFormat::Pcm16,
            language: "ko".into(),
            terms: Vec::new(),
        };
        let result = stt.transcribe(&recording, &options, cancel);
        let count = |n: &AtomicU32| n.load(Relaxed);
        (
            result,
            count(&recognizer.chunks),
            count(&recognizer.aborted),
        )
    }

    #[test]
    fn a_recording_is_fed_in_small_timed_chunks() {
        let (result, chunks, _) = transcribe(Ending::Finishes, &Cancel::default());
        let starts: Vec<_> = result.unwrap().iter().map(|s| s.start_at).collect();
        assert_eq!(chunks, 10);
        assert_eq!(starts[..2], [Some(5_000), Some(5_100)]);
    }

    /// 앞부분만 전사된 것을 다 된 것으로 치면 나머지 녹음이 지워진다(DF-C05).
    #[test]
    fn a_partly_transcribed_recording_is_a_failure() {
        let (result, chunks, aborted) = transcribe(Ending::Fails, &Cancel::default());
        assert_eq!(
            result,
            Err(BackendError::Retryable("out of memory".into())),
            "{chunks}"
        );
        assert_eq!(aborted, 1, "인식기를 놓아준다");
    }

    #[test]
    fn a_recognizer_that_stops_moving_is_given_up_and_released() {
        let stalled = Err(BackendError::Retryable("recognizer stalled".into()));
        for (ending, fed) in [(Ending::Hangs, 10), (Ending::NeverCatchesUp, 1)] {
            let (result, chunks, aborted) = transcribe(ending, &Cancel::default());
            assert_eq!((result, chunks, aborted), (stalled.clone(), fed, 1));
        }
    }

    #[test]
    fn a_missing_model_and_a_cancelled_job_are_told_apart() {
        let (result, ..) = transcribe(Ending::NoModel, &Cancel::default());
        assert_eq!(result, Err(BackendError::NotConfigured("stt model")));
        let cancel = Cancel::default();
        cancel.cancel();
        let (result, chunks, aborted) = transcribe(Ending::Finishes, &cancel);
        assert_eq!((result, chunks), (Err(BackendError::Cancelled), 0));
        assert_eq!(aborted, 1);
    }

    #[test]
    fn segment_with_speaker_preserves_speaker_id_and_clamps_negative() {
        let received = Arc::new(Mutex::new(Vec::new()));
        let out = received.clone();
        let sink = SttSinkHandle(Box::new(move |event| {
            if let SttEvent::Segment(seg) = event {
                out.lock()
                    .unwrap()
                    .push((seg.text, seg.speaker_id, seg.start_at, seg.end_at));
            }
        }));
        sink.segment("기본".into(), 100, 200);
        sink.segment_with_speaker("화자2".into(), 300, 400, 2);
        sink.segment_with_speaker("음수보정".into(), 500, 600, -3);
        let items = received.lock().unwrap().clone();
        assert_eq!(
            items,
            vec![
                ("기본".into(), 0, Some(100), Some(200)),
                ("화자2".into(), 2, Some(300), Some(400)),
                ("음수보정".into(), 0, Some(500), Some(600)),
            ]
        );
    }
}
