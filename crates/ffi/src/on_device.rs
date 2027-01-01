//! 플랫폼의 온디바이스 추론을 코어의 백엔드로 바꾼다.

use std::{
    sync::{
        Arc, Mutex,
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
    diarization::SpeakerTurn,
    engine::PostDiarizer as CorePostDiarizer,
    model::Segment,
    platform as core,
    recording::{RecordingFile, frame_ms},
};

pub(crate) type PostDiarizerSlot = Arc<Mutex<Option<CorePostDiarizer>>>;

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
    /// `diarize_live`가 `false`(배치 파일 전사)면 발화별 실시간 화자 구분을 건너뛰고 완료 후 `PostDiarizer` 1회만 실행한다.
    fn open_stt(
        &self,
        model: String,
        language: String,
        sink: Arc<SttSinkHandle>,
        diarize_live: bool,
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

/// 배치 파일 전사(`TinyASR`, `SD 카드`, 스풀 폴백) 종료 후 실행하는 공용 화자 구분 콜백.
/// `wav_path`는 16 kHz 모노 PCM16 WAV이며 반환 시각은 파일 시작 기준 상대 ms(`0..duration_ms`)다.
#[uniffi::export(with_foreign)]
pub trait PostDiarizer: Send + Sync {
    /// 임시 WAV 생성·디코딩 전에 현재 설정과 모델 설치 상태로 실행 가능한지 반환한다.
    fn is_ready(&self, model_id: String) -> bool;

    fn diarize(
        &self,
        wav_path: String,
        model_id: String,
        segments: Vec<Segment>,
        cancel: Arc<CancelHandle>,
    ) -> Vec<SpeakerTurn>;
}

/// 화자 구분 콜백을 위한 `Cancel` 핸들 생성 도우미.
pub(crate) fn wrap_post_diarizer(cb: Arc<dyn PostDiarizer>) -> CorePostDiarizer {
    use std::io::{Seek, SeekFrom, Write};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempWavGuard(std::path::PathBuf);
    impl Drop for TempWavGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    Arc::new(move |recording, model_id, segments, cancel| {
        if segments.is_empty() || cancel.is_cancelled() || !cb.is_ready(model_id.to_owned()) {
            return Vec::new();
        }
        let is_ready_wav = recording
            .path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
            && weft_core::audio::read_wav_info(&recording.path).is_some_and(|info| {
                info.sample_rate == 16_000
                    && info.channels == 1
                    && info.bits_per_sample == 16
                    && info.data_len >= 2
            });
        let mut _temp_guard = None;
        let wav_path = if is_ready_wav {
            recording.path.clone()
        } else {
            let Some(parent) = recording.path.parent() else {
                return Vec::new();
            };
            let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let tmp_path = parent.join(format!(".diarize-ffi-{}-{seq}.wav", std::process::id()));
            let guard = TempWavGuard(tmp_path.clone());
            let Ok(mut file) = std::fs::File::create(&tmp_path) else {
                return Vec::new();
            };
            if file.write_all(&weft_core::audio::wav_header(0)).is_err() {
                return Vec::new();
            }
            let Ok(iter) = recording.pcm() else {
                return Vec::new();
            };
            let mut data_len: u64 = 0;
            for chunk in iter {
                if cancel.is_cancelled() {
                    return Vec::new();
                }
                let Ok(samples) = chunk else {
                    return Vec::new();
                };
                if samples.is_empty() {
                    continue;
                }
                let bytes = pcm_to_bytes(&samples);
                data_len = data_len.saturating_add(bytes.len() as u64);
                if data_len > u64::from(u32::MAX - 36) || file.write_all(&bytes).is_err() {
                    return Vec::new();
                }
            }
            if data_len < 2
                || file.seek(SeekFrom::Start(0)).is_err()
                || file
                    .write_all(&weft_core::audio::wav_header(data_len as u32))
                    .is_err()
                || file.flush().is_err()
            {
                return Vec::new();
            }
            drop(file);
            _temp_guard = Some(guard);
            tmp_path
        };
        if cancel.is_cancelled() {
            return Vec::new();
        }
        cb.diarize(
            wav_path.to_string_lossy().into_owned(),
            model_id.to_owned(),
            segments.to_vec(),
            Arc::new(CancelHandle(cancel.clone())),
        )
    })
}

pub(crate) struct OnDeviceAdapter(pub Arc<dyn OnDevice>, pub PostDiarizerSlot);

impl core::OnDevice for OnDeviceAdapter {
    fn stt(&self, model: &str) -> BackendResult<Box<dyn SttBackend>> {
        Ok(Box::new(LocalStt {
            platform: self.0.clone(),
            post_diarizer: self.1.clone(),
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
    post_diarizer: PostDiarizerSlot,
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
    fn open(&self, options: &SttOptions, sink: SttSink, diarize_live: bool) -> BackendResult<Live> {
        self.platform
            .open_stt(
                self.model.clone(),
                options.language.clone(),
                Arc::new(SttSinkHandle(sink)),
                diarize_live,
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
        Ok(Box::new(self.open(options, sink, true)?))
    }

    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        let io = |e: std::io::Error| BackendError::Retryable(format!("recording: {}", e.kind()));
        let (tx, events) = mpsc::channel();
        let stream = self.open(options, Box::new(move |e| drop(tx.send(e))), false)?;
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
                Ok(SttEvent::Finished) => {
                    cancel.check()?;
                    let diarizer = self
                        .post_diarizer
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    if let Some(diarizer) = diarizer
                        && !segments.is_empty()
                    {
                        let turns = diarizer(recording, &self.model, &segments, cancel);
                        cancel.check()?;
                        weft_core::diarization::apply_relative_turns_preserving_user(
                            &mut segments,
                            &turns,
                            recording.started_at,
                        );
                    }
                    return Ok(segments);
                }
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
            diarize_live: bool,
        ) -> Result<Arc<dyn SttStream>, InferenceFailure> {
            let _ = diarize_live;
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
            post_diarizer: Arc::new(Mutex::new(None)),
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

    #[test]
    fn wrap_post_diarizer_writes_cleans_temp_wav_and_respects_cancel() {
        struct FakeDiarizer {
            ready: std::sync::atomic::AtomicBool,
            seen_paths: Mutex<Vec<String>>,
            seen_valid_header: Mutex<Vec<bool>>,
        }
        impl PostDiarizer for FakeDiarizer {
            fn is_ready(&self, _model_id: String) -> bool {
                self.ready.load(std::sync::atomic::Ordering::SeqCst)
            }
            fn diarize(
                &self,
                wav_path: String,
                _model_id: String,
                _segments: Vec<Segment>,
                _cancel: Arc<CancelHandle>,
            ) -> Vec<SpeakerTurn> {
                let valid = weft_core::audio::read_wav_info(std::path::Path::new(&wav_path))
                    .is_some_and(|info| {
                        info.sample_rate == 16_000
                            && info.channels == 1
                            && info.bits_per_sample == 16
                            && info.data_len == 32_000
                    });
                self.seen_paths.lock().unwrap().push(wav_path);
                self.seen_valid_header.lock().unwrap().push(valid);
                vec![SpeakerTurn {
                    start_ms: 0,
                    end_ms: 1_000,
                    speaker_id: 5,
                }]
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let rec_path = dir.path().join("batch.rec");
        let mut writer = RecordingWriter::create(&rec_path).unwrap();
        for _ in 0..100 {
            writer.write(&[0; 320]).unwrap();
        }
        writer.finish().unwrap();
        let rec = RecordingFile {
            path: rec_path,
            format: AudioFormat::Pcm16,
            started_at: 5_000,
        };
        let segs = vec![Segment {
            text: "hi".into(),
            speaker_id: 0,
            start: 0.0,
            end: 1.0,
            is_user: false,
            start_at: Some(5_000),
            end_at: Some(6_000),
            raw_text: None,
            user_edited: false,
        }];
        let fake = Arc::new(FakeDiarizer {
            ready: std::sync::atomic::AtomicBool::new(false),
            seen_paths: Mutex::new(Vec::new()),
            seen_valid_header: Mutex::new(Vec::new()),
        });
        let wrapped = wrap_post_diarizer(fake.clone());

        // 비활성/미설치(is_ready=false) 시 임시 WAV 변환 없이 즉시 건너뛴다.
        assert!(wrapped(&rec, "sense-voice-small-int8", &segs, &Cancel::default()).is_empty());
        assert!(fake.seen_paths.lock().unwrap().is_empty());

        // 취소 상태에서는 임시 파일을 만들거나 콜백을 부르지 않는다.
        fake.ready.store(true, std::sync::atomic::Ordering::SeqCst);
        let cancelled = Cancel::default();
        cancelled.cancel();
        assert!(wrapped(&rec, "sense-voice-small-int8", &segs, &cancelled).is_empty());
        assert!(fake.seen_paths.lock().unwrap().is_empty());

        // 비-WAV(.rec)은 임시 16kHz 모노 PCM16 WAV로 변환 후 콜백 종료 시 즉시 삭제한다.
        let turns = wrapped(&rec, "sense-voice-small-int8", &segs, &Cancel::default());
        assert_eq!(turns.len(), 1);
        assert_eq!(*fake.seen_valid_header.lock().unwrap(), vec![true]);
        let used_path = fake.seen_paths.lock().unwrap()[0].clone();
        assert!(
            !std::path::Path::new(&used_path).exists(),
            "temp wav must be removed"
        );
    }
}
