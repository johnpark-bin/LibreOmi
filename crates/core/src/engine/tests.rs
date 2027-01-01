use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::Instant,
};

use super::*;
use crate::{
    backend::{LlmBackend, LlmReply, LlmRequest, SttBackend, SttSink},
    platform::PlatformError,
    platform::PlatformResult,
    protocol::StorageCommand,
    recording::RecordingFile,
    settings::ButtonAction,
};

/// 켜고 끌 수 있는 온디바이스 추론. 먹인 오디오마다 조각 하나를 낸다.
#[derive(Default)]
struct Fake {
    /// 전사기가 `Ready`를 보내지 않는다.
    offline: AtomicBool,
    no_llm: AtomicBool,
    /// LLM이 다시 해 볼 만한 오류로 실패한다.
    llm_fails: AtomicBool,
    asked: AtomicBool,
    /// 짧은 대화를 토막이라고 판정하고 아무것도 뽑지 않는다.
    fragment: AtomicBool,
    /// 잡고 있는 동안 LLM이 답하지 않는다.
    llm_gate: Mutex<()>,
    /// 전사기가 오디오를 받기만 하고 조각을 내지 않는다.
    slow: AtomicBool,
    /// 녹음 파일에서 말을 찾지 못한다.
    silent: AtomicBool,
    /// 잡고 있는 동안 녹음 파일을 전사하지 않는다.
    file_gate: Mutex<()>,
    sink: Mutex<Option<Arc<SttSink>>>,
    transcribed: Mutex<Vec<RecordingFile>>,
    live_terms: Mutex<Vec<Vec<String>>>,
    file_terms: Mutex<Vec<Vec<String>>>,
    /// 녹음 파일에서 더 찾는 말. 녹음이 시작한 때부터의 밀리초.
    also_at: Mutex<Vec<i64>>,
}

struct Live {
    sink: Arc<SttSink>,
    slow: bool,
}

fn segment(text: &str, at: i64) -> Segment {
    Segment {
        text: text.into(),
        speaker_id: 0,
        start: 0.0,
        end: 0.0,
        is_user: false,
        start_at: Some(at),
        end_at: Some(at + 500),
        raw_text: None,
        user_edited: false,
    }
}

impl LiveTranscriber for Live {
    fn format(&self) -> AudioFormat {
        AudioFormat::Pcm16
    }
    fn feed(&mut self, audio: &[u8], at: i64) {
        if self.slow {
            return;
        }
        (self.sink)(SttEvent::Segment(segment(
            &format!("{}바이트", audio.len()),
            at,
        )));
    }
    fn finish(&mut self) {
        if self.slow {
            return;
        }
        (self.sink)(SttEvent::Segment(segment("꼬리", now_ms())));
        (self.sink)(SttEvent::Finished);
    }
}

impl SttBackend for Arc<Fake> {
    fn open_live(
        &self,
        options: &SttOptions,
        sink: SttSink,
    ) -> BackendResult<Box<dyn LiveTranscriber>> {
        lock(&self.live_terms).push(options.terms.clone());
        let sink = Arc::new(sink);
        *lock(&self.sink) = Some(sink.clone());
        if !self.offline.load(Relaxed) {
            sink(SttEvent::Ready);
        }
        Ok(Box::new(Live {
            sink,
            slow: self.slow.load(Relaxed),
        }))
    }
    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        _: &Cancel,
    ) -> BackendResult<Vec<Segment>> {
        lock(&self.transcribed).push(recording.clone());
        lock(&self.file_terms).push(options.terms.clone());
        drop(lock(&self.file_gate));
        if self.silent.load(Relaxed) {
            return Ok(Vec::new());
        }
        let also = lock(&self.also_at).clone();
        Ok([0]
            .iter()
            .chain(&also)
            .map(|after| segment("녹음", recording.started_at + after))
            .collect())
    }
}

impl LlmBackend for Arc<Fake> {
    fn complete(&self, request: &LlmRequest, _: &Cancel) -> BackendResult<LlmReply> {
        self.asked.store(true, Relaxed);
        drop(lock(&self.llm_gate));
        if self.llm_fails.load(Relaxed) {
            return Err(BackendError::Retryable("busy".into()));
        }
        let text = if request.json_schema.is_some() && self.fragment.load(Relaxed) {
            r#"{"title": "맞장구", "summary": "요약", "fragment": true}"#
        } else if request.json_schema.is_some() {
            r#"{"title": "제목", "summary": "요약", "memories": ["차를 좋아함"],
                "tasks": [{"title": "전화하기", "due_date": null}]}"#
        } else {
            "세 시예요"
        };
        Ok(LlmReply {
            text: text.into(),
            ..LlmReply::default()
        })
    }
    fn max_input_chars(&self) -> usize {
        100_000
    }
}

struct FakeDevice(Arc<Fake>);

impl OnDevice for FakeDevice {
    fn stt(&self, _: &str) -> BackendResult<Box<dyn SttBackend>> {
        Ok(Box::new(self.0.clone()))
    }
    fn llm(&self, _: &str) -> BackendResult<Box<dyn LlmBackend>> {
        if self.0.no_llm.load(Relaxed) {
            return Err(BackendError::NotConfigured("llm model"));
        }
        Ok(Box::new(self.0.clone()))
    }
}

#[derive(Default)]
struct Secrets(Mutex<HashMap<String, String>>);

impl SecretStore for Secrets {
    fn get(&self, key: &str) -> PlatformResult<Option<String>> {
        Ok(lock(&self.0).get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> PlatformResult<()> {
        lock(&self.0).insert(key.into(), value.into());
        Ok(())
    }
}

struct Folder(PathBuf);

impl VaultFolder for Folder {
    fn read(&self, path: &str) -> PlatformResult<Option<Vec<u8>>> {
        Ok(fs::read(self.0.join(path)).ok())
    }
    fn write(&self, path: &str, bytes: &[u8]) -> PlatformResult<()> {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap())
            .and_then(|()| fs::write(path, bytes))
            .map_err(|e| PlatformError::Failed(e.to_string()))
    }
    fn delete(&self, path: &str) -> PlatformResult<()> {
        fs::remove_file(self.0.join(path)).map_err(|e| PlatformError::Failed(e.to_string()))
    }
}

struct Rig {
    dir: tempfile::TempDir,
    fake: Arc<Fake>,
    events: Arc<Mutex<Vec<Event>>>,
    engine: Engine,
}

fn open(dir: &Path, fake: &Arc<Fake>, events: &Arc<Mutex<Vec<Event>>>) -> Engine {
    let events = events.clone();
    let platform = Platform {
        secrets: Box::new(Secrets::default()),
        vault: Box::new(Folder(dir.join("vault"))),
        on_device: Box::new(FakeDevice(fake.clone())),
        listener: Box::new(move |e| lock(&events).push(e)),
    };
    Engine::open(&dir.join("app"), platform).unwrap()
}

/// 요약까지 대역이 맡는 구성. 날짜 노트를 끄면 예전과 똑같이 대화 노트만 쓴다.
fn on_device() -> Settings {
    Settings {
        llm: Backend::OnDevice,
        daily_notes: false,
        ..Settings::default()
    }
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (fake, events) = (Arc::default(), Arc::default());
        let engine = open(dir.path(), &fake, &events);
        engine.save_settings(&on_device()).unwrap();
        Self {
            dir,
            fake,
            events,
            engine,
        }
    }

    fn restart(&mut self) {
        self.engine.shutdown();
        self.engine = open(self.dir.path(), &self.fake, &self.events);
    }

    fn wait(&self, what: &str, done: impl Fn(&Self) -> bool) {
        let started = Instant::now();
        while !done(self) {
            assert!(started.elapsed() < Duration::from_secs(5), "{what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_state(&self, state: State) {
        self.wait(&format!("{state:?}"), |r| {
            r.engine.snapshot().state == state
        });
    }

    fn wait_event(&self, event: &Event) {
        self.wait(&format!("{event:?}"), |r| lock(&r.events).contains(event));
    }

    fn wait_jobs_done(&self) {
        self.wait("jobs", |r| {
            r.engine.with_store(|s| s.jobs()).unwrap().is_empty()
        });
    }

    fn conversations(&self) -> Vec<Conversation> {
        self.engine
            .with_store(|s| {
                s.conversation_ids()?
                    .iter()
                    .map(|id| Ok(s.conversation(id)?.unwrap()))
                    .collect()
            })
            .unwrap()
    }

    fn recording_files(&self) -> usize {
        fs::read_dir(self.dir.path().join("app/recordings"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| !e.file_name().to_string_lossy().starts_with(".live-"))
            .count()
    }

    fn all_recording_entries(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.dir.path().join("app/recordings"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

fn texts(c: &Conversation) -> Vec<&str> {
    c.segments.iter().map(|s| s.text.as_str()).collect()
}

#[test]
fn a_session_becomes_a_summarized_conversation_with_a_note() {
    let rig = Rig::new();
    rig.engine
        .save_settings(&Settings {
            vault_folder: "v".into(),
            ..on_device()
        })
        .unwrap();
    rig.engine.start(Source::PhoneMic, None).unwrap();
    assert!(matches!(
        rig.engine.start(Source::PhoneMic, None),
        Err(EngineError::Busy)
    ));
    rig.wait_state(State::Listening);
    rig.engine.mic_pcm(&[0; 3_200]);
    rig.wait("segment", |r| r.engine.snapshot().segments.len() == 1);
    rig.engine.stop();
    rig.wait_state(State::Idle);
    rig.wait("saved", |r| !r.conversations().is_empty());
    rig.wait_jobs_done();

    let [c] = &rig.conversations()[..] else {
        panic!()
    };
    assert_eq!(texts(c), ["3200바이트", "꼬리"]);
    assert_eq!((c.title.as_str(), c.summary.as_str()), ("제목", "요약"));
    assert_eq!(c.source, Some(Source::PhoneMic));
    assert_eq!(Some(c.created_at), c.segments[0].start_at);
    assert_eq!(c.segments[0].end, 0.5);
    let (memories, tasks) = rig
        .engine
        .with_store(|s| Ok((s.memories()?, s.tasks()?)))
        .unwrap();
    assert_eq!((memories.len(), tasks.len()), (1, 1));
    let notes: Vec<_> = walk(&rig.dir.path().join("vault"));
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].to_string_lossy().ends_with("제목.md"));
}

#[test]
fn an_edit_beats_a_waiting_summary_and_reprocessing_replaces_it() {
    let rig = Rig::new();
    let no_llm = &rig.fake.no_llm;
    no_llm.store(true, Relaxed);
    rig.engine
        .save_settings(&Settings {
            vault_folder: "v".into(),
            ..on_device()
        })
        .unwrap();
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    rig.engine.mic_pcm(&[0; 3_200]);
    rig.engine.stop();
    rig.wait("saved", |r| !r.conversations().is_empty());
    rig.wait("held", |r| {
        let jobs = r.engine.with_store(|s| s.jobs()).unwrap();
        jobs.len() == 1 && jobs[0].held
    });
    let id = rig.conversations()[0].id.clone();

    rig.engine
        .edit_conversation(&id, "고친 제목", "고친 요약")
        .unwrap();
    no_llm.store(false, Relaxed);
    rig.engine.retry_jobs().unwrap();
    rig.wait_jobs_done();
    assert_eq!(rig.conversations()[0].title, "고친 제목");
    let notes = walk(&rig.dir.path().join("vault"));
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].to_string_lossy().ends_with("고친 제목.md"));

    rig.engine.reprocess(&id).unwrap();
    rig.wait_jobs_done();
    let c = &rig.conversations()[0];
    assert_eq!((c.title.as_str(), c.summary.as_str()), ("제목", "요약"));
}

#[test]
fn an_edit_beats_a_running_summary() {
    let rig = Rig::new();
    let gate = lock(&rig.fake.llm_gate);
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    rig.engine.mic_pcm(&[0; 3_200]);
    rig.engine.stop();
    rig.wait("summarizing", |r| r.fake.asked.load(Relaxed));
    let id = rig.conversations()[0].id.clone();
    rig.engine
        .edit_conversation(&id, "고친 제목", "고친 요약")
        .unwrap();
    // 새 작업이 끝나면 앞선 요약도 끝난 것이다. 작업 스레드가 하나다.
    drop(gate);
    rig.engine
        .shared
        .store()
        .put_job("summarize", "없는 대화", "", now_ms())
        .unwrap();
    rig.engine.shared.wake();
    rig.wait_jobs_done();
    assert_eq!(rig.conversations()[0].title, "고친 제목");
}

#[test]
fn a_job_that_kills_the_app_is_not_repeated_at_once() {
    let rig = Rig::new();
    let gate = lock(&rig.fake.llm_gate);
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    rig.engine.mic_pcm(&[0; 3_200]);
    rig.engine.stop();
    rig.wait("summarizing", |r| r.fake.asked.load(Relaxed));
    // 여기서 죽으면 다음 실행이 보는 대기열이다.
    let jobs = rig.engine.with_store(|s| s.jobs()).unwrap();
    assert_eq!((jobs.len(), jobs[0].attempts), (1, 1));
    assert!(jobs[0].next_attempt_at > now_ms() + 30_000);
    drop(gate);
    rig.wait_jobs_done();
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.path().is_dir() {
            out.extend(walk(&entry.path()));
        } else {
            out.push(entry.path());
        }
    }
    out
}

#[test]
fn a_short_gap_is_replayed_and_a_long_one_is_transcribed_later() {
    let rig = Rig::new();
    // 즉시 삭제 정책에서는 전사 후 녹음 파일이 남지 않음을 검증한다.
    let mut settings = rig.engine.settings().unwrap();
    settings.audio_retention = crate::settings::AudioRetention::DeleteAfterTranscribe;
    rig.engine.save_settings(&settings).unwrap();
    rig.fake.offline.store(true, Relaxed);
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    rig.engine.mic_pcm(&[0; 320]);
    rig.engine.mic_pcm(&[0; 640]);
    let sink = lock(&rig.fake.sink).clone().unwrap();
    sink(SttEvent::Ready);
    rig.wait("replayed", |r| r.engine.snapshot().segments.len() == 2);
    assert_eq!(rig.recording_files(), 0);

    sink(SttEvent::Interrupted("test".into()));
    rig.wait("down", |r| r.engine.snapshot().link == Link::Down);
    // 12초. 도착 시각은 거의 같지만 한 청크가 6초다.
    for _ in 0..3 {
        rig.engine.mic_pcm(&vec![0; 6 * 32_000]);
    }
    rig.wait("spilled", |r| r.recording_files() == 1);
    sink(SttEvent::Ready);
    rig.wait("transcribed", |r| r.engine.snapshot().segments.len() == 3);
    assert_eq!(rig.conversations().len(), 0, "진행 중인 대화에 들어간다");
    rig.wait("file removed", |r| r.recording_files() == 0);
    assert_eq!(lock(&rig.fake.transcribed).len(), 1);

    // 끊긴 채 멈춰도 남은 오디오로 대화가 만들어진다.
    sink(SttEvent::Interrupted("test".into()));
    rig.wait("down", |r| r.engine.snapshot().link == Link::Down);
    rig.engine.save_now().unwrap();
    rig.engine.mic_pcm(&[0; 32_000]);
    rig.engine.stop();
    rig.wait("both saved", |r| r.conversations().len() == 2);
    rig.wait_jobs_done();
    let all = rig.conversations();
    assert!(all.iter().any(|c| texts(c) == ["녹음"]));
}

#[test]
fn audio_sent_into_a_dead_connection_is_not_lost() {
    let rig = Rig::new();
    let mut audio = AudioPath::new(rig.dir.path().into());
    audio.reset(AudioFormat::Pcm16);
    let sink: Arc<SttSink> = Arc::new(Box::new(|_| {}));
    let mut dead = Live { sink, slow: false };
    for second in 0..5 {
        audio.feed(&mut dead, &[second; 32_000], i64::from(second) * 1_000);
    }
    audio.transcribed_until(2_000);
    let store = Mutex::new(Store::open_in_memory().unwrap());
    let closed = audio.reclaim("c1", Source::Omi, &store).unwrap();
    assert_eq!(closed, None);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let out = seen.clone();
    let sink: Arc<SttSink> = Arc::new(Box::new(move |e| {
        if let SttEvent::Segment(s) = e {
            lock(&out).push(s.start_at.unwrap());
        }
    }));
    audio.replay(&mut Live { sink, slow: false });
    assert_eq!(*lock(&seen), [2_000, 3_000, 4_000]);
}

#[test]
fn an_interrupted_run_is_recovered() {
    let mut rig = Rig::new();
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    rig.engine.mic_pcm(&[0; 320]);
    rig.wait("segment", |r| r.engine.snapshot().segments.len() == 1);
    fs::write(rig.dir.path().join("app/recordings/x.part"), "x").unwrap();
    rig.restart();
    assert_eq!(rig.engine.snapshot().state, State::Idle);
    let [c] = &rig.conversations()[..] else {
        panic!()
    };
    assert_eq!(texts(c), ["320바이트"]);
    assert_eq!(c.source, Some(Source::PhoneMic));
    assert_eq!(rig.recording_files(), 0);
    rig.wait_jobs_done();
}

#[test]
fn a_missing_model_holds_the_summary_until_retried() {
    let rig = Rig::new();
    rig.fake.no_llm.store(true, Relaxed);
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    rig.engine.stop();
    rig.wait("held", |r| {
        r.engine
            .with_store(|s| s.jobs())
            .unwrap()
            .iter()
            .any(|j| j.held)
    });
    assert_eq!(rig.conversations()[0].title, "");
    rig.fake.no_llm.store(false, Relaxed);
    rig.engine.retry_jobs().unwrap();
    rig.wait_jobs_done();
    assert_eq!(rig.conversations()[0].title, "제목");
}

#[test]
fn a_spoken_question_is_answered_and_kept_in_chat() {
    let rig = Rig::new();
    rig.engine.button(&[1, 0, 0, 0]);
    rig.wait_event(&Event::StartRequested);
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Asking);
    rig.engine.mic_pcm(&[0; 320]);
    rig.engine.button(&[1, 0, 0, 0]);
    rig.wait_event(&Event::Answer {
        question: "320바이트".into(),
        answer: "세 시예요".into(),
    });
    rig.wait_state(State::Listening);
    let chat = rig.engine.with_store(|s| s.chat(10)).unwrap();
    let chat: Vec<_> = chat.iter().map(|m| (m.is_user, m.text.as_str())).collect();
    assert_eq!(chat, [(true, "320바이트"), (false, "세 시예요")]);
}

#[test]
fn a_question_that_failed_stays_and_can_be_asked_again() {
    let rig = Rig::new();
    let chat = || {
        let chat = rig.engine.with_store(|s| s.chat(10)).unwrap();
        chat.into_iter()
            .map(|m| (m.is_user, m.text))
            .collect::<Vec<_>>()
    };
    let question = (true, "몇 시야".to_owned());
    rig.fake.llm_fails.store(true, Relaxed);
    rig.engine.ask("몇 시야").unwrap();
    rig.wait_event(&Event::AnswerFailed(BackendError::Retryable("busy".into())));
    assert_eq!(
        chat(),
        std::slice::from_ref(&question),
        "오류 문구를 답으로 남기지 않는다"
    );

    // 모델이 없으면 다른 이유로 실패한다.
    rig.fake.no_llm.store(true, Relaxed);
    rig.engine.ask("몇 시야").unwrap();
    rig.wait_event(&Event::AnswerFailed(BackendError::NotConfigured(
        "llm model",
    )));

    rig.fake.no_llm.store(false, Relaxed);
    rig.fake.llm_fails.store(false, Relaxed);
    rig.engine.ask("몇 시야").unwrap();
    rig.wait_event(&Event::Answer {
        question: question.1.clone(),
        answer: "세 시예요".into(),
    });
    assert_eq!(chat().last().unwrap(), &(false, "세 시예요".to_owned()));
}

#[test]
fn unknown_codecs_are_refused_and_opus_is_decoded() {
    let rig = Rig::new();
    for codec in [None, Some(1), Some(99)] {
        assert!(matches!(
            rig.engine.start(Source::Omi, codec),
            Err(EngineError::UnsupportedCodec)
        ));
    }
    rig.engine.start(Source::Omi, Some(20)).unwrap();
    rig.wait_state(State::Listening);
    let mut encoder =
        opus::Encoder::new(16_000, opus::Channels::Mono, opus::Application::Voip).unwrap();
    let frame = encoder.encode_vec(&[0; 160], 400).unwrap();
    for index in [1u8, 2, 5] {
        rig.engine
            .audio_packet(&[&[index, 0, 0][..], &frame].concat());
    }
    rig.wait("segments", |r| r.engine.snapshot().segments.len() == 3);
    let snapshot = rig.engine.snapshot();
    assert_eq!(snapshot.segments[0].text, "320바이트");
    assert_eq!(snapshot.packet_gaps, 1);
}

#[test]
fn an_sd_transfer_becomes_a_conversation_once() {
    let rig = Rig::new();
    let list: Vec<u8> = [88_000i32, 0]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    let pending = Engine::sd_pending(&list, Some(20)).unwrap();
    assert!(matches!(
        Engine::sd_pending(&list, None),
        Err(EngineError::UnsupportedCodec)
    ));
    rig.engine.sd_start(pending).unwrap();
    let read = StorageCommand::Read { file: 1, offset: 0 }.encode();
    rig.wait_event(&Event::SdCommand(read));
    let mut packet = vec![0u8; 440];
    packet[0] = 80;
    for _ in 0..200 {
        rig.engine.sd_packet(&packet);
    }
    rig.engine.sd_packet(&[100]);
    let clear = Event::SdClear(StorageCommand::Clear { file: 1 }.encode());
    rig.wait_event(&clear);
    rig.wait("conversation", |r| r.conversations().len() == 1);
    assert_eq!(rig.conversations()[0].source, Some(Source::Sdcard));

    // 지우기를 쓰지 못했다. 같은 데이터를 다시 받지 않고 지우기만 한다.
    rig.engine.sd_cleared(false);
    lock(&rig.events).clear();
    rig.engine.sd_start(pending).unwrap();
    rig.wait_event(&clear);
    assert!(
        !lock(&rig.events)
            .iter()
            .any(|e| matches!(e, Event::SdCommand(_)))
    );
    // 지운 뒤에는 크기가 같아도 새 녹음이다.
    rig.engine.sd_cleared(true);
    rig.engine.sd_start(pending).unwrap();
    rig.wait("read again", |r| {
        lock(&r.events)
            .iter()
            .any(|e| matches!(e, Event::SdCommand(_)))
    });
    assert_eq!(rig.conversations().len(), 1);
}

fn ring_record(seconds: u32) -> Vec<u8> {
    let mut raw = vec![3];
    raw.extend(seconds.to_be_bytes());
    raw.push(80);
    raw.resize(445, 0);
    raw
}

#[test]
fn a_ring_transfer_keeps_what_arrived_when_cancelled() {
    let rig = Rig::new();
    let list: Vec<u8> = [444_000i32, 1_000, 0, 1]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    let pending = Engine::sd_pending(&list, Some(20)).unwrap();
    rig.engine.sd_start(pending).unwrap();
    rig.wait_event(&Event::SdCommand(vec![0x10]));
    let mut info = vec![2];
    info.extend(0u64.to_be_bytes());
    info.extend(1_000u64.to_be_bytes());
    rig.engine.sd_packet(&info);
    rig.engine.sd_packet(&[5, 0, 0, 0, 0, 0, 0, 0, 0]);
    // 두 녹음 사이가 비면 대화가 나뉜다. 두 번째는 받다가 취소한다.
    for at in [1_790_000_000, 1_790_000_001, 1_790_001_000] {
        rig.engine.sd_packet(&ring_record(at));
    }
    rig.engine.sd_cancel();
    rig.wait_event(&Event::SdCommand(vec![3]));
    rig.wait("conversations", |r| r.conversations().len() == 2);
    let mut created: Vec<_> = rig.conversations().iter().map(|c| c.created_at).collect();
    created.sort_unstable();
    assert_eq!(created, [1_790_000_000_000, 1_790_001_000_000]);
    assert!(
        !lock(&rig.events)
            .iter()
            .any(|e| matches!(e, Event::SdClear(_)))
    );
}

#[test]
fn a_ring_part_left_by_a_crash_is_recovered() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("a.db")).unwrap();
    let recordings = dir.path().join("recordings");
    fs::create_dir(&recordings).unwrap();
    fs::write(
        recordings.join("ring-1790000000000-x.part"),
        [1, 0, 0, 0, 9],
    )
    .unwrap();
    fs::write(recordings.join("old.part"), [0]).unwrap();
    recover(&mut store, &recordings).unwrap();
    let saved = store.recordings().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].started_at, 1_790_000_000_000);
    assert_eq!(store.jobs().unwrap().len(), 1);
    assert_eq!(fs::read_dir(&recordings).unwrap().count(), 1);
}

#[test]
fn a_failed_sd_transfer_tells_the_device_to_stop() {
    let rig = Rig::new();
    let list: Vec<u8> = [88_000i32, 0]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    let pending = Engine::sd_pending(&list, Some(20)).unwrap();
    rig.engine.sd_start(pending).unwrap();
    rig.engine.sd_packet(&[9]);
    rig.wait_event(&Event::SdFailed(SdError::Device(9)));
    let events = lock(&rig.events);
    let stop = Event::SdCommand(StorageCommand::Stop.encode());
    assert!(events.contains(&stop));
    assert!(!events.iter().any(|e| matches!(e, Event::SdClear(_))));
}

#[test]
fn an_audio_test_without_a_session_reads_the_source_format() {
    let rig = Rig::new();
    rig.engine.audio_test_start(Source::PhoneMic);
    rig.engine.mic_pcm(&[1; 320]);
    assert_eq!(rig.engine.audio_test_stop().unwrap(), [257; 160]);
}

fn kept_ms(rig: &Rig) -> i64 {
    lock(&rig.fake.transcribed)
        .iter()
        .map(|r| r.duration_ms().unwrap())
        .sum()
}

/// 인식기가 밀린 온디바이스 세션. 0.1초씩 `seconds`초를 보냈다.
fn behind(seconds: usize) -> Rig {
    let rig = Rig::new();
    rig.fake.slow.store(true, Relaxed);
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    for _ in 0..seconds * 10 {
        rig.engine.mic_pcm(&[0; 3_200]);
    }
    rig
}

fn interrupt(rig: &Rig) {
    let sink = lock(&rig.fake.sink).clone().unwrap();
    sink(SttEvent::Interrupted("behind".into()));
    rig.wait("down", |r| r.engine.snapshot().link == Link::Down);
}

#[test]
fn stopping_a_recognizer_that_is_behind_keeps_its_audio() {
    let rig = behind(24);
    interrupt(&rig);
    let gate = lock(&rig.fake.file_gate);
    rig.engine.stop();
    rig.wait("job", |r| lock(&r.fake.transcribed).len() == 1);
    assert_eq!(kept_ms(&rig), 24_000);
    drop(gate);
    rig.wait("conversation", |r| r.conversations().len() == 1);
}

#[test]
fn a_recognizer_that_fails_while_audio_is_spilled_loses_nothing() {
    let rig = behind(24);
    interrupt(&rig);
    let gate = lock(&rig.fake.file_gate);
    for _ in 0..120 {
        rig.engine.mic_pcm(&[0; 3_200]);
    }
    rig.wait("spilled", |r| r.recording_files() == 1);
    let sink = lock(&rig.fake.sink).clone().unwrap();
    sink(SttEvent::Failed(BackendError::Retryable("oom".into())));
    rig.engine.stop();
    rig.wait_state(State::Idle);
    let recordings = rig.engine.with_store(|s| s.recordings()).unwrap();
    assert_eq!(recordings.len(), 2);
    assert_eq!(recordings[0].conversation_id, recordings[1].conversation_id);
    let ms: i64 = recordings
        .iter()
        .map(|r| {
            RecordingFile {
                path: rig.dir.path().join("app/recordings").join(&r.path),
                format: AudioFormat::Pcm16,
                started_at: r.started_at,
            }
            .duration_ms()
            .unwrap()
        })
        .sum();
    assert_eq!(ms, 36_000);
    drop(gate);
    rig.wait("conversation", |r| r.conversations().len() == 1);
    rig.wait_jobs_done();
    assert_eq!(texts(&rig.conversations()[0]), ["녹음", "녹음"]);
}

/// 서버가 오래 닿지 않은 동안의 말도 침묵에서 나뉜다.
#[test]
fn a_long_offline_recording_is_split_at_silences() {
    let minute = 60_000;
    let sizes = |rig: &Rig| {
        let mut all = rig.conversations();
        all.sort_by_key(|c| c.created_at);
        all.iter().map(|c| c.segments.len()).collect::<Vec<_>>()
    };
    let offline = |also: &[i64]| {
        let rig = Rig::new();
        rig.fake.offline.store(true, Relaxed);
        *lock(&rig.fake.also_at) = also.to_vec();
        rig.engine.start(Source::PhoneMic, None).unwrap();
        rig.wait_state(State::Listening);
        for _ in 0..3 {
            rig.engine.mic_pcm(&[0; 6 * 32_000]);
        }
        rig.wait("spilled", |r| {
            r.recording_files() == 1
                && r.engine
                    .with_store(|s| s.recordings())
                    .is_ok_and(|rows| !rows.is_empty())
        });
        rig
    };

    // 멈춘 뒤에 전사된다.
    let rig = offline(&[minute, 10 * minute, 11 * minute, 30 * minute]);
    rig.engine.stop();
    rig.wait("saved", |r| r.conversations().len() == 3);
    rig.wait_jobs_done();
    assert_eq!(sizes(&rig), [2, 2, 1]);
    assert!(rig.conversations().iter().all(|c| c.title == "제목"));

    // 듣는 중이면 방금까지 이어진 말만 진행 중인 대화에 남는다.
    let rig = offline(&[-30 * minute, -29 * minute, -10 * minute]);
    let sink = lock(&rig.fake.sink).clone().unwrap();
    sink(SttEvent::Ready);
    rig.wait("live", |r| r.engine.snapshot().segments.len() == 1);
    assert_eq!(sizes(&rig), [2, 1]);
    rig.engine.stop();
    rig.wait("last", |r| r.conversations().len() == 3);
    rig.wait_jobs_done();
    assert_eq!(sizes(&rig), [2, 1, 2], "꼬리 조각이 더해진다");

    // 진행 중인 대화와 떨어진 말은 모두 따로 저장된다.
    let rig = offline(&[]);
    rig.engine
        .with_store(|s| {
            let recordings = s.recordings()?;
            let id = &recordings[0].conversation_id;
            let hour_ago = recordings[0].started_at - 60 * minute;
            merge_conversation(
                s,
                id,
                vec![segment("앞", hour_ago)],
                Source::Omi,
                Backend::OnDevice,
            )
        })
        .unwrap();
    rig.engine.stop();
    rig.wait("apart", |r| r.conversations().len() == 2);
}

#[test]
fn a_late_recording_is_not_doubled_after_a_restart() {
    let mut rig = Rig::new();
    rig.fake.offline.store(true, Relaxed);
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    for _ in 0..3 {
        rig.engine.mic_pcm(&[0; 6 * 32_000]);
    }
    let sink = lock(&rig.fake.sink).clone().unwrap();
    sink(SttEvent::Ready);
    rig.wait("late", |r| r.engine.snapshot().segments.len() == 1);
    rig.restart();
    assert_eq!(texts(&rig.conversations()[0]), ["녹음"]);
}

#[test]
fn a_late_recording_does_not_replace_an_edited_title() {
    let rig = Rig::new();
    let id = "c1";
    let add = |text, at| {
        rig.engine
            .with_store(|s| {
                let segments = vec![segment(text, at)];
                merge_conversation(s, id, segments, Source::Omi, Backend::OnDevice)
            })
            .unwrap();
        rig.engine.jobs_changed();
        rig.wait_jobs_done();
    };
    add("앞", 1_000);
    rig.engine
        .edit_conversation(id, "고친 제목", "고친 요약")
        .unwrap();
    add("뒤", 5_000);
    let c = rig.conversations().remove(0);
    assert_eq!(texts(&c), ["앞", "뒤"]);
    assert_eq!(
        (c.title.as_str(), c.summary.as_str()),
        ("고친 제목", "고친 요약")
    );
    // 다시 요약하라고 하면 바뀐다.
    rig.engine.reprocess(id).unwrap();
    rig.wait("resummarized", |r| r.conversations()[0].title == "제목");
}

#[test]
fn merging_keeps_segments_an_earlier_save_left_behind() {
    let rig = Rig::new();
    rig.engine
        .with_store(|s| {
            s.append_live_segment("c1", &segment("앞말", 1_000))?;
            let late = vec![segment("녹음", 5_000)];
            merge_conversation(s, "c1", late, Source::Omi, Backend::OnDevice)
        })
        .unwrap();
    assert_eq!(texts(&rig.conversations()[0]), ["앞말", "녹음"]);
}

#[test]
fn an_sd_recording_without_speech_is_kept() {
    let rig = Rig::new();
    rig.fake.silent.store(true, Relaxed);
    let list: Vec<u8> = [88_000i32, 0]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    let pending = Engine::sd_pending(&list, Some(20)).unwrap();
    rig.engine.sd_start(pending).unwrap();
    let mut packet = vec![0u8; 440];
    packet[0] = 80;
    for _ in 0..200 {
        rig.engine.sd_packet(&packet);
    }
    rig.engine.sd_packet(&[100]);
    rig.wait("held", |r| {
        let jobs = r.engine.with_store(|s| s.jobs()).unwrap();
        jobs.len() == 1 && jobs[0].held && jobs[0].last_error.is_some()
    });
    assert_eq!(rig.recording_files(), 1);
}

#[test]
fn retrying_a_silent_recording_makes_the_server_transcribe_it_again() {
    use crate::backend::http::fake::{ok, serve};
    let mut stored = true;
    let server = serve(move |r| match r.line.split(' ').next() {
        Some("DELETE") => {
            stored = false;
            (204, String::new(), String::new())
        }
        Some("GET") if !stored => (404, String::new(), "{}".into()),
        _ => {
            stored = true;
            ok(serde_json::json!({"status": "done", "segments": []}))
        }
    });
    let rig = Rig::new();
    rig.engine
        .save_settings(&Settings {
            stt: Backend::Server,
            server_url: server.url.clone(),
            ..on_device()
        })
        .unwrap();
    rig.engine.secrets().set("server_token", "t").unwrap();
    let pending = Pending {
        codec: Codec::Opus,
        offset: 0,
        total: 88_000,
        seconds: 11,
        ring: false,
    };
    rig.engine.sd_start(pending).unwrap();
    let mut packet = vec![0u8; 440];
    packet[0] = 80;
    for _ in 0..200 {
        rig.engine.sd_packet(&packet);
    }
    rig.engine.sd_packet(&[100]);
    let methods = || -> Vec<String> {
        let lines = server.lines();
        lines
            .iter()
            .map(|l| l.split(' ').next().unwrap().to_owned())
            .collect()
    };
    let held = |r: &Rig| {
        let jobs = r.engine.with_store(|s| s.jobs()).unwrap();
        jobs.len() == 1 && jobs[0].held
    };
    rig.wait("held", held);
    assert_eq!(methods(), ["GET"]);
    rig.engine.retry_jobs().unwrap();
    rig.wait("held again", |r| methods().len() == 4 && held(r));
    assert_eq!(methods(), ["GET", "DELETE", "GET", "PUT"]);
    assert_eq!(rig.recording_files(), 1);
}

#[test]
fn a_kept_recording_can_be_deleted_by_the_user() {
    let rig = Rig::new();
    rig.fake.silent.store(true, Relaxed);
    let pending = Pending {
        codec: Codec::Opus,
        offset: 0,
        total: 88_000,
        seconds: 11,
        ring: false,
    };
    rig.engine.sd_start(pending).unwrap();
    let mut packet = vec![0u8; 440];
    packet[0] = 80;
    for _ in 0..200 {
        rig.engine.sd_packet(&packet);
    }
    rig.engine.sd_packet(&[100]);
    rig.wait("held", |r| {
        let jobs = r.engine.with_store(|s| s.jobs()).unwrap();
        jobs.iter().any(|j| j.held)
    });
    let id = rig.engine.with_store(|s| s.recordings()).unwrap()[0]
        .id
        .clone();
    rig.engine.delete_recording(&id).unwrap();
    rig.wait_jobs_done();
    assert_eq!(rig.recording_files(), 0);
    assert!(rig.conversations().is_empty());
}

#[test]
fn default_retention_keeps_audio_and_deduplicates_exact_segments() {
    let rig = Rig::new();
    rig.fake.offline.store(true, Relaxed);
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    for _ in 0..3 {
        rig.engine.mic_pcm(&vec![0; 6 * 32_000]);
    }
    rig.wait("spilled", |r| r.recording_files() == 1);
    let conv_id = rig.engine.snapshot().conversation_id;
    rig.engine.stop();
    rig.wait("saved", |r| r.conversations().len() == 1);
    rig.wait_jobs_done();
    assert_eq!(rig.recording_files(), 1);
    let kept = rig
        .engine
        .retained_audio_path(&conv_id)
        .unwrap()
        .expect("retained audio path must exist");
    assert!(kept.is_file());
    assert_eq!(
        kept.extension().and_then(|e| e.to_str()),
        Some("wav"),
        "spilled .rec must be converted to playable .wav when retained"
    );
    let header = fs::read(&kept).unwrap();
    assert!(header.starts_with(b"RIFF") && &header[8..12] == b"WAVE");
    rig.engine.delete_conversation(&conv_id).unwrap();
    assert_eq!(rig.recording_files(), 0);

    // 중복 조각(같은 start_at, end_at, text)은 저장·병합 시 1건으로 정리된다.
    let dup = segment("중복 테스트", 5_000);
    rig.engine
        .with_store(|s| {
            s.transaction(|s| {
                merge_conversation(
                    s,
                    "dup-conv",
                    vec![dup.clone(), dup.clone()],
                    Source::PhoneMic,
                    Backend::OnDevice,
                )
            })
        })
        .unwrap();
    let conv = rig
        .engine
        .with_store(|s| s.conversation("dup-conv"))
        .unwrap()
        .unwrap();
    assert_eq!(conv.segments.len(), 1);
}

#[test]
fn recover_preserves_retained_audio_and_recovery_dotfiles() {
    let dir = tempfile::tempdir().unwrap();
    let recordings = dir.path().join("recordings");
    fs::create_dir(&recordings).unwrap();
    let retained_wav = recordings.join("conv-123.wav");
    let recovery_pcm = recordings.join(".recovery_session.pcm");
    let recovery_meta = recordings.join(".recovery_session.meta");
    let pending_wav = recordings.join(".pending-123.wav");
    let orphan_part = recordings.join("stale.part");
    fs::write(&retained_wav, b"wav").unwrap();
    fs::write(&recovery_pcm, b"pcm").unwrap();
    fs::write(&recovery_meta, b"{}").unwrap();
    fs::write(&pending_wav, b"wav").unwrap();
    fs::write(&orphan_part, b"part").unwrap();

    let mut store = Store::open(&dir.path().join("weft.db")).unwrap();
    recover(&mut store, &recordings).unwrap();
    assert!(retained_wav.exists(), "retained WAV must survive restart");
    assert!(recovery_pcm.exists(), "crash recovery PCM must survive");
    assert!(recovery_meta.exists(), "crash recovery meta must survive");
    assert!(pending_wav.exists(), "pending WAV must survive restart");
    assert!(!orphan_part.exists(), "orphan .part should be cleaned");
}

#[test]
fn testing_the_llm_sends_one_question_with_the_saved_settings() {
    use crate::{
        backend::http::fake::{ok, serve},
        settings::{CloudLlm, Usage},
    };
    let server = serve(|r| match r.json()["model"].as_str() {
        Some("m") => ok(serde_json::json!({
            "choices": [{"message": {"content": "OK"}}],
            "usage": {"prompt_tokens": 5, "completion_tokens": 1},
        })),
        _ => (404, String::new(), "{}".into()),
    });
    let rig = Rig::new();
    let mut settings = Settings {
        llm: Backend::Cloud,
        cloud_llm: CloudLlm::Custom,
        custom_llm_url: server.url.clone(),
        custom_llm_model: "m".into(),
        ..Settings::default()
    };
    rig.engine.save_settings(&settings).unwrap();
    rig.engine.test_llm().unwrap();
    // 시험도 요금이 나오므로 센다.
    let usage = rig.engine.with_store(|s| Usage::load(s)).unwrap();
    assert_eq!(usage.llm_tokens["m"], (5, 1));

    settings.custom_llm_model = "nope".into();
    rig.engine.save_settings(&settings).unwrap();
    assert!(matches!(
        rig.engine.test_llm(),
        Err(EngineError::Backend(BackendError::Permanent(_)))
    ));
    assert_eq!(server.lines().len(), 2);
}

#[test]
fn daily_notes_follow_late_recordings_deletions_and_new_rules() {
    const DAY: i64 = 24 * 3_600_000;
    let rig = Rig::new();
    let mut settings = Settings {
        vault_folder: "v".into(),
        daily_notes: true,
        ..on_device()
    };
    rig.engine.save_settings(&settings).unwrap();
    let tz = TimeZone::system();
    let date = |at: i64| vault::day_of(&vault::day_target(at, &tz)).unwrap();
    let merge = |id: &str, at: i64| {
        let segments = vec![segment(id, at)];
        rig.engine
            .with_store(|s| {
                s.transaction(|s| {
                    merge_conversation(s, id, segments, Source::Sdcard, Backend::OnDevice)
                })
            })
            .unwrap();
        rig.engine.shared.wake();
        rig.wait_jobs_done();
    };
    let vault = rig.dir.path().join("vault");
    let daily = |root: &str, at: i64| {
        let name = date(at).strftime("%Y-%m-%d.md").to_string();
        let found = walk(&vault.join(root));
        let path = found.iter().find(|p| p.ends_with(&name))?;
        Some(fs::read_to_string(path).unwrap())
    };

    // 며칠 전의 녹음이 오늘 것보다 늦게 온다.
    let (now, past) = (now_ms(), now_ms() - 5 * DAY);
    merge("today", now);
    merge("late", past);
    let link = "|제목]] · SD card\n    - 요약";
    assert!(daily("Daily", now).unwrap().contains(link));
    assert!(daily("Daily", past).unwrap().contains(link));

    // 시작이 이틀 앞당겨지면 있던 날에서 빠진다.
    merge("late", past - 2 * DAY);
    assert!(daily("Daily", past - 2 * DAY).unwrap().contains(link));
    assert!(!daily("Daily", past).unwrap().contains("제목"));

    // 잘못된 규칙은 다른 설정까지 저장하지 않는다.
    let bad = Settings {
        note_path_rule: "../{title}".into(),
        app_language: "ko".into(),
        ..settings.clone()
    };
    assert!(matches!(
        rig.engine.save_settings(&bad),
        Err(EngineError::Backend(BackendError::Permanent(_)))
    ));
    assert_eq!(rig.engine.settings().unwrap(), settings);

    settings.note_path_rule = "Talks/{year}-{month}-{day} {time} {title}".into();
    settings.daily_path_rule = "Days/{year}-{month}-{day}".into();
    rig.engine.save_settings(&settings).unwrap();
    rig.wait_jobs_done();
    assert!(walk(&vault.join("Daily")).is_empty());
    assert!(walk(&vault.join("Conversations")).is_empty());
    assert_eq!(walk(&vault.join("Talks")).len(), 2);
    assert_eq!(walk(&vault.join("Days")).len(), 3);

    rig.engine.delete_conversation("late").unwrap();
    rig.wait_jobs_done();
    let empty = daily("Days", past - 2 * DAY).unwrap();
    assert!(empty.contains("No conversations left"), "{empty}");

    // 끄면 날짜 노트는 그대로 남고 더 쓰지 않는다.
    settings.daily_notes = false;
    rig.engine.save_settings(&settings).unwrap();
    let before = daily("Days", now);
    merge("more", now + 1);
    assert_eq!(daily("Days", now), before);
    // 다시 켜면 있던 대화까지 넣는다.
    settings.daily_notes = true;
    rig.engine.save_settings(&settings).unwrap();
    rig.wait_jobs_done();
    assert_ne!(daily("Days", now), before);
}

#[test]
fn a_fragment_gets_no_note_until_the_user_wants_it() {
    let rig = Rig::new();
    let settings = Settings {
        vault_folder: "v".into(),
        daily_notes: true,
        ..on_device()
    };
    rig.engine.save_settings(&settings).unwrap();
    rig.fake.fragment.store(true, Relaxed);
    let now = now_ms();
    let merge = |id: &str, text: &str| {
        let segments = vec![segment(text, now)];
        rig.engine
            .with_store(|s| {
                s.transaction(|s| {
                    merge_conversation(s, id, segments, Source::Omi, Backend::OnDevice)
                })
            })
            .unwrap();
        rig.engine.shared.wake();
    };
    let vault = rig.dir.path().join("vault");
    let notes = || walk(&vault.join("Conversations")).len();
    let daily = || fs::read_to_string(&walk(&vault.join("Daily"))[0]).unwrap();
    let fragment = |id: &str| {
        let found = rig.engine.with_store(|s| s.conversation(id));
        found.unwrap().unwrap().fragment
    };

    // 요약보다 노트 작업이 먼저 돌아도 노트를 쓰지 않는다.
    let gate = lock(&rig.fake.llm_gate);
    merge("a", "네");
    rig.wait("note job", |r| {
        let jobs = r.engine.with_store(|s| s.jobs()).unwrap();
        jobs.iter().all(|j| j.kind == SUMMARIZE)
    });
    drop(gate);
    rig.wait_jobs_done();
    assert!(fragment("a"));
    assert_eq!(notes(), 0);
    assert!(daily().contains("짧은 대화 1건"));
    assert_eq!(texts(&rig.conversations()[0]), ["네"]);

    rig.engine.set_fragment("a", false).unwrap();
    rig.wait_jobs_done();
    assert_eq!(notes(), 1);
    assert!(daily().contains("|맞장구]]"));
    rig.engine.reprocess("a").unwrap();
    rig.wait_jobs_done();
    assert!(!fragment("a"));

    // 말이 더해져 길어지면 다음 판정에서 풀린다.
    merge("b", "응");
    rig.wait_jobs_done();
    assert!(fragment("b") && notes() == 1);
    merge("b", &"가".repeat(101));
    rig.wait_jobs_done();
    assert!(!fragment("b") && notes() == 2);

    // 요약할 수 없으면 판정 없이 쓴다.
    rig.fake.no_llm.store(true, Relaxed);
    merge("c", "음");
    rig.wait("note without a summary", |_| notes() == 3);
}

/// 쓰다가 앱이 죽었고 다음 실행 전에 대화까지 지워졌다.
#[test]
fn a_note_cut_off_by_a_crash_is_restored_at_the_next_start() {
    let mut rig = Rig::new();
    let settings = Settings {
        vault_folder: "v".into(),
        ..on_device()
    };
    rig.engine.save_settings(&settings).unwrap();
    let write = store::VaultWrite {
        path: "a.md".into(),
        hash: String::new(),
        base: "a".into(),
        body: Some("앱의 글\n내 글".into()),
    };
    rig.engine
        .with_store(|s| s.save_vault_write("gone", &write))
        .unwrap();
    let vault = rig.dir.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "앱").unwrap();
    rig.restart();
    rig.wait_jobs_done();
    let text = fs::read_to_string(vault.join("a.md")).unwrap();
    assert_eq!(text, "앱의 글\n내 글");
}

/// `Texts.kt`가 이 문장으로 안내를 고른다.
#[test]
fn daily_note_conflicts_are_held_with_a_fixed_reason() {
    let rig = Rig::new();
    let mut settings = Settings {
        vault_folder: "v".into(),
        daily_notes: true,
        ..on_device()
    };
    rig.engine.save_settings(&settings).unwrap();
    let at = now_ms();
    let segments = vec![segment("a", at)];
    rig.engine
        .with_store(|s| merge_conversation(s, "a", segments, Source::Omi, Backend::OnDevice))
        .unwrap();
    rig.engine.shared.wake();
    rig.wait_jobs_done();
    let held = |reason: &str| {
        rig.wait(reason, |r| {
            let jobs = r.engine.with_store(|s| s.jobs()).unwrap();
            jobs.len() == 1 && jobs[0].held && jobs[0].last_error.as_deref() == Some(reason)
        });
    };
    let daily = walk(&rig.dir.path().join("vault/Daily")).remove(0);
    let text = fs::read_to_string(&daily).unwrap();
    fs::write(&daily, text.clone() + "내 글").unwrap();
    settings.daily_path_rule = "Days/{year}-{month}-{day}".into();
    rig.engine.save_settings(&settings).unwrap();
    held("daily note was updated but not moved to the new path");
    fs::write(&daily, text.replace("%% weft:end %%", "")).unwrap();
    rig.engine.retry_jobs().unwrap();
    held("daily note has no usable markers");
    fs::write(&daily, text.replace("제목", "고친 제목")).unwrap();
    rig.engine.retry_jobs().unwrap();
    held("note was edited outside the app");
}

#[test]
fn server_transcription_progress_is_exposed_via_queue_progress() {
    use crate::backend::http::fake as http;

    let release = Arc::new(AtomicBool::new(false));
    let release_flag = release.clone();
    let seen_running = Arc::new(AtomicBool::new(false));
    let seen_running_flag = seen_running.clone();
    let fake = http::serve(move |req| {
        if req.line.starts_with("DELETE ") {
            return (204, String::new(), String::new());
        }
        if !seen_running_flag.swap(true, Relaxed) {
            return http::ok(r#"{"status":"running","progress":0.42}"#);
        }
        if !release_flag.load(Relaxed) {
            return http::ok(r#"{"status":"running","progress":0.42}"#);
        }
        http::ok(
            r#"{"status":"done","segments":[{"text":"서버","speaker_id":0,"start_at":1000,"end_at":2000}]}"#,
        )
    });

    let rig = Rig::new();
    rig.engine
        .secrets()
        .set(crate::settings::SecretKey::ServerToken.as_str(), "tok")
        .unwrap();
    let mut settings = on_device();
    settings.stt = Backend::Server;
    settings.server_url = fake.url.clone();
    rig.engine.save_settings(&settings).unwrap();

    // 40ms PCM16 녹음 파일을 준비해 대기열에 넣는다.
    let rec_path = rig.dir.path().join("app/recordings/rec-prog.rec");
    let mut writer = crate::recording::RecordingWriter::create(&rec_path).unwrap();
    writer.write(&vec![0u8; 640]).unwrap();
    writer.write(&vec![0u8; 640]).unwrap();
    writer.finish().unwrap();

    rig.engine
        .with_store(|s| {
            s.save_recording(&Recording {
                id: "rec-prog".into(),
                conversation_id: "c-prog".into(),
                path: "rec-prog.rec".into(),
                codec: "pcm16".into(),
                source: Source::Omi,
                started_at: 1_000,
            })?;
            s.put_job(TRANSCRIBE, "rec-prog", "", now_ms())
        })
        .unwrap();
    rig.engine.shared.wake();

    rig.wait("server progress", |r| {
        let snap = r.engine.queue_progress().unwrap();
        snap.active_jobs
            .iter()
            .any(|j| j.kind == TRANSCRIBE && j.progress == Some(0.42))
    });
    let with_duration = rig.engine.recordings_with_duration().unwrap();
    assert_eq!(with_duration.len(), 1);
    assert_eq!(with_duration[0].1, Some(40));

    let snap = rig.engine.queue_progress().unwrap();
    assert_eq!(snap.active, 1);
    assert_eq!(snap.progress, Some(0.42));
    assert_eq!(snap.active_jobs[0].duration_ms, Some(40));

    release.store(true, Relaxed);
    rig.wait_jobs_done();

    let done = rig.engine.queue_progress().unwrap();
    assert_eq!(
        (done.completed, done.active, done.queued, done.held),
        (0, 0, 0, 0)
    );
    assert_eq!(done.progress, None);
    assert_eq!(done.eta_ms, None);
}

#[test]
fn changing_stt_backend_resets_transcribe_ewma_samples() {
    let rig = Rig::new();
    let j1 = store::Job {
        id: "j1".into(),
        kind: TRANSCRIBE.into(),
        target: "r1".into(),
        payload: String::new(),
        attempts: 0,
        next_attempt_at: 0,
        held: false,
        last_error: None,
        created_at: 0,
    };
    let j2 = store::Job {
        id: "j2".into(),
        target: "r2".into(),
        ..j1.clone()
    };
    rig.engine.shared.progress.begin(&j1, Some(10_000), 0);
    rig.engine
        .shared
        .progress
        .finish(&j1, true, 5_000, Some(10_000), 1);

    let rec_path = rig.dir.path().join("app/recordings/r2.rec");
    let mut writer = crate::recording::RecordingWriter::create(&rec_path).unwrap();
    writer.write(&vec![0u8; 32_000]).unwrap(); // 1초
    writer.finish().unwrap();
    rig.engine
        .with_store(|s| {
            s.save_recording(&Recording {
                id: "r2".into(),
                conversation_id: "c2".into(),
                path: "r2.rec".into(),
                codec: "pcm16".into(),
                source: Source::Omi,
                started_at: 1_000,
            })?;
            s.put_job(TRANSCRIBE, "r2", "", now_ms() + 600_000)
        })
        .unwrap();
    let before = rig.engine.queue_progress().unwrap();
    assert_eq!(before.eta_ms, Some(500));

    let mut settings = on_device();
    settings.stt = Backend::Cloud;
    rig.engine.save_settings(&settings).unwrap();

    // `save_settings`가 작업을 release하면 곧바로 실행되므로, 직접 tracker 상태 확인.
    let after =
        rig.engine
            .shared
            .progress
            .snapshot(&[j2], &HashMap::from([("r2".into(), 1_000)]), 0);
    assert_eq!(after.eta_ms, None);
}

#[test]
fn button_mapping_routes_swapped_none_toggle_and_ignores_other_codes() {
    let rig = Rig::new();
    let swapped = Settings {
        button_single_tap: ButtonAction::SaveConversation,
        button_double_tap: ButtonAction::Ask,
        ..on_device()
    };
    rig.engine.save_settings(&swapped).unwrap();

    // 1회 누르기 → 대화 저장(대기 중이라 NothingToSave + Long).
    rig.engine.button(&[1, 0, 0, 0]);
    rig.wait_event(&Event::Notice(Notice::NothingToSave));
    assert!(lock(&rig.events).contains(&Event::Haptic(Haptic::Long)));

    // 2회 누르기 → 질문 시작 요청 후 start() 시 Asking 진입.
    rig.engine.button(&[2, 0, 0, 0]);
    rig.wait_event(&Event::StartRequested);
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Asking);
    rig.engine.stop();
    rig.wait_state(State::Idle);

    // 둘 다 None이면 아무 이벤트도 나지 않는다.
    let none = Settings {
        button_single_tap: ButtonAction::None,
        button_double_tap: ButtonAction::None,
        ..on_device()
    };
    rig.engine.save_settings(&none).unwrap();
    lock(&rig.events).clear();
    rig.engine.button(&[1, 0, 0, 0]);
    rig.engine.button(&[2, 0, 0, 0]);
    // 같은 엔진 채널의 동기 요청으로 앞선 버튼 메시지가 처리될 때까지 기다린다.
    assert!(!rig.engine.save_now().unwrap());
    assert!(
        !lock(&rig.events).iter().any(|e| matches!(
            e,
            Event::Haptic(_)
                | Event::Notice(_)
                | Event::StartRequested
                | Event::ToggleRecordingRequested
        )),
        "둘 다 None이면 버튼 이벤트가 없어야 한다"
    );

    // 길게 누르기·떼기·알 수 없는 코드는 ToggleRecording 매핑에서도 무시한다.
    let toggle = Settings {
        button_single_tap: ButtonAction::ToggleRecording,
        button_double_tap: ButtonAction::ToggleRecording,
        ..on_device()
    };
    rig.engine.save_settings(&toggle).unwrap();
    for code in [3u8, 4, 5, 99] {
        rig.engine.button(&[code, 0, 0, 0]);
    }
    rig.engine.button(&[1, 0, 0, 0]);
    rig.wait_event(&Event::ToggleRecordingRequested);
    assert!(!rig.engine.save_now().unwrap());
    let events = lock(&rig.events);
    assert!(
        !events.iter().any(|e| matches!(e, Event::Haptic(_))),
        "ToggleRecording은 코어에서 중복 햅틱을 내지 않는다: {events:?}"
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| **e == Event::ToggleRecordingRequested)
            .count(),
        1,
        "무시 코드가 토글 이벤트를 만들면 안 된다: {events:?}"
    );
}

#[test]
fn paused_ask_does_not_leave_ask_on_start_behind() {
    let rig = Rig::new();
    let paused = Settings {
        recording_paused: true,
        ..on_device()
    };
    rig.engine.save_settings(&paused).unwrap();
    rig.engine.button(&[1, 0, 0, 0]);
    rig.wait_event(&Event::StartRequested);

    // 이후 사용자가 수동으로 일시 중지를 해제하고 녹음을 시작하면 Asking으로 튀면 안 된다.
    rig.engine.save_settings(&on_device()).unwrap();
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    rig.engine.stop();
    rig.wait_state(State::Idle);

    // 일시 중지 전에 누른 Ask도 일시 중지로 전환되면 비워진다.
    rig.engine.button(&[1, 0, 0, 0]);
    rig.wait_event(&Event::StartRequested);
    rig.engine.save_settings(&paused).unwrap();
    rig.engine.save_settings(&on_device()).unwrap();
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
}

fn queue_pcm_recording(rig: &Rig, id: &str, conv_id: &str, frames: usize) {
    let name = format!("{id}.rec");
    let rec_path = rig.dir.path().join("app/recordings").join(&name);
    let mut writer = crate::recording::RecordingWriter::create(&rec_path).unwrap();
    for _ in 0..frames {
        writer.write(&[1u8; 640]).unwrap(); // 20 ms
    }
    writer.finish().unwrap();
    rig.engine
        .with_store(|s| {
            s.save_recording(&Recording {
                id: id.into(),
                conversation_id: conv_id.into(),
                path: name,
                codec: "pcm16".into(),
                source: Source::Omi,
                started_at: 10_000,
            })?;
            s.put_job(TRANSCRIBE, id, "", now_ms())
        })
        .unwrap();
    rig.engine.shared.wake();
}

fn server_profile(
    id: &str,
    name: &str,
    url: &str,
    enabled: bool,
) -> crate::settings::ServerProfile {
    crate::settings::ServerProfile {
        id: id.into(),
        name: name.into(),
        url: url.into(),
        enabled,
    }
}

#[test]
fn transcribe_falls_back_across_servers_and_deletes_only_the_winner() {
    use crate::backend::http::fake as http;

    // 1순위는 503 overloaded, 503 model_not_ready, 500을 차례로 반환한다.
    let s1_calls = Arc::new(Mutex::new(0usize));
    let s1_counter = s1_calls.clone();
    let s1 = http::serve(move |req| {
        if req.line.starts_with("GET ") {
            return (404, String::new(), "{}".into());
        }
        let mut n = lock(&s1_counter);
        let idx = *n;
        *n += 1;
        match idx {
            0 => (
                503,
                String::new(),
                r#"{"error":{"code":"overloaded","message":"queue full"}}"#.into(),
            ),
            1 => (
                503,
                String::new(),
                r#"{"error":{"code":"model_not_ready","message":"loading"}}"#.into(),
            ),
            _ => (
                500,
                String::new(),
                r#"{"error":{"code":"internal","message":"boom"}}"#.into(),
            ),
        }
    });
    let s2 = http::serve(|req| {
        if req.line.starts_with("DELETE ") {
            return (204, String::new(), String::new());
        }
        if req.line.starts_with("GET ") {
            return http::ok(
                r#"{"status":"done","segments":[{"text":"둘째서버","speaker_id":0,"start_at":10000,"end_at":11000}]}"#,
            );
        }
        http::ok(r#"{"status":"queued"}"#)
    });

    let rig = Rig::new();
    rig.engine.secrets().set("server_token:mac", "t1").unwrap();
    rig.engine
        .secrets()
        .set("server_token:linux", "t2")
        .unwrap();
    rig.engine
        .save_settings(&Settings {
            stt: Backend::Server,
            servers: vec![
                server_profile("mac", "Mac", &s1.url, true),
                server_profile("linux", "Linux", &s2.url, true),
            ],
            ..on_device()
        })
        .unwrap();

    for i in 0..3 {
        let id = format!("rec-fb-{i}");
        let conv_id = format!("conv-fb-{i}");
        queue_pcm_recording(&rig, &id, &conv_id, 2);
        rig.wait("transcribed by s2", |r| {
            r.engine
                .with_store(|s| s.conversation(&conv_id))
                .unwrap()
                .is_some()
        });
        let conv = rig
            .engine
            .with_store(|s| s.conversation(&conv_id))
            .unwrap()
            .unwrap();
        assert_eq!(conv.stt_backend, Some(Backend::Server));
        assert_eq!(conv.segments[0].text, "둘째서버");
    }
    rig.wait("all deletes sent", |_| {
        s2.lines()
            .iter()
            .filter(|l| l.starts_with("DELETE "))
            .count()
            == 3
    });
    assert!(
        !s1.lines().iter().any(|l| l.starts_with("DELETE ")),
        "DELETE는 실제 처리한 2순위 서버로만 가야 한다"
    );
}

#[test]
fn transcribe_falls_back_from_unreachable_and_overloaded_servers_to_cloud_and_tracks_usage() {
    use crate::{
        backend::http::fake as http,
        settings::{CloudStt, Usage},
    };

    let s2 = http::serve(|_| {
        (
            503,
            String::new(),
            r#"{"error":{"code":"overloaded","message":"busy"}}"#.into(),
        )
    });

    // 1순위 연결 불가, 2순위 503 overloaded, 3순위 Cloud(키 없음 -> NotConfigured), 4순위 OnDevice 성공.
    // 실제 처리 백엔드(OnDevice)가 기록되고 클라우드 사용량과 서버 DELETE는 남지 않아야 한다.
    let rig = Rig::new();
    rig.engine.secrets().set("server_token:dead", "t0").unwrap();
    rig.engine
        .secrets()
        .set("server_token:linux", "t2")
        .unwrap();
    rig.engine
        .save_settings(&Settings {
            stt: Backend::Server,
            stt_fallbacks: vec![Backend::Cloud, Backend::OnDevice],
            cloud_stt: CloudStt::Deepgram,
            servers: vec![
                server_profile("dead", "Dead", "http://127.0.0.1:9", true),
                server_profile("linux", "Linux", &s2.url, true),
            ],
            ..on_device()
        })
        .unwrap();

    queue_pcm_recording(&rig, "rec-chain", "conv-chain", 5);
    rig.wait("fallback to on_device", |r| {
        r.engine
            .with_store(|s| s.conversation("conv-chain"))
            .unwrap()
            .is_some()
    });
    let conv = rig
        .engine
        .with_store(|s| s.conversation("conv-chain"))
        .unwrap()
        .unwrap();
    assert_eq!(conv.stt_backend, Some(Backend::OnDevice));
    assert!(
        Usage::load(&rig.engine.shared.store())
            .unwrap()
            .stt_seconds
            .is_empty()
    );
    assert!(
        !s2.lines().iter().any(|l| l.starts_with("DELETE ")),
        "실패한 서버에는 DELETE를 보내지 않는다"
    );

    // 1순위 Retryable(503 overloaded) + Fallback NotConfigured(키 없음) -> 대표 오류는 Retryable.
    rig.engine
        .save_settings(&Settings {
            stt: Backend::Server,
            stt_fallbacks: vec![Backend::Cloud],
            cloud_stt: CloudStt::Deepgram,
            servers: vec![server_profile("linux", "Linux", &s2.url, true)],
            ..on_device()
        })
        .unwrap();
    queue_pcm_recording(&rig, "rec-prio", "conv-prio", 2);
    rig.wait("retryable error recorded", |r| {
        r.engine
            .with_store(|s| s.jobs())
            .unwrap()
            .iter()
            .any(|j| j.target == "rec-prio" && j.last_error.is_some())
    });
    let job = rig
        .engine
        .with_store(|s| s.jobs())
        .unwrap()
        .into_iter()
        .find(|j| j.target == "rec-prio")
        .unwrap();
    assert!(
        !job.held,
        "Retryable이 우선돼 보류되지 않고 재시도해야 한다: {job:?}"
    );
    assert!(
        job.last_error.as_deref().unwrap().contains("busy"),
        "오류 문구: {:?}",
        job.last_error
    );
}

#[test]
fn permanent_error_stops_fallback_immediately_and_default_never_falls_back() {
    use crate::backend::http::fake as http;

    let s1 = http::serve(|_| {
        (
            400,
            String::new(),
            r#"{"error":{"code":"bad_recording","message":"bad input"}}"#.into(),
        )
    });
    let s2 = http::serve(|_| {
        http::ok(
            r#"{"status":"done","segments":[{"text":"되면안됨","speaker_id":0,"start_at":1,"end_at":2}]}"#,
        )
    });

    let rig = Rig::new();
    rig.engine.secrets().set("server_token:s1", "t1").unwrap();
    rig.engine.secrets().set("server_token:s2", "t2").unwrap();
    rig.engine
        .save_settings(&Settings {
            stt: Backend::Server,
            stt_fallbacks: vec![Backend::OnDevice],
            servers: vec![
                server_profile("s1", "S1", &s1.url, true),
                server_profile("s2", "S2", &s2.url, true),
            ],
            ..on_device()
        })
        .unwrap();

    queue_pcm_recording(&rig, "rec-bad", "conv-bad", 2);
    rig.wait("held on permanent error", |r| {
        r.engine
            .with_store(|s| s.jobs())
            .unwrap()
            .iter()
            .any(|j| j.target == "rec-bad" && j.held)
    });
    assert!(
        s2.lines().is_empty(),
        "영구 오류는 2순위 서버로 넘어가면 안 된다"
    );
    assert!(
        lock(&rig.fake.transcribed).is_empty(),
        "온디바이스로도 넘어가면 안 된다"
    );

    // 기본값(Fallback 빈 목록)에서는 503에도 다른 백엔드로 자동 전환하지 않는다.
    let s_over = http::serve(|_| {
        (
            503,
            String::new(),
            r#"{"error":{"code":"overloaded","message":"full"}}"#.into(),
        )
    });
    rig.engine
        .save_settings(&Settings {
            stt: Backend::Server,
            stt_fallbacks: Vec::new(),
            servers: vec![server_profile("s1", "S1", &s_over.url, true)],
            ..on_device()
        })
        .unwrap();
    queue_pcm_recording(&rig, "rec-no-fb", "conv-no-fb", 2);
    rig.wait("retry scheduled without fallback", |r| {
        r.engine
            .with_store(|s| s.jobs())
            .unwrap()
            .iter()
            .any(|j| j.target == "rec-no-fb" && j.last_error.is_some())
    });
    assert!(lock(&rig.fake.transcribed).is_empty());
    assert!(
        rig.engine
            .with_store(|s| s.conversation("conv-no-fb"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn summarize_and_ask_fall_back_and_record_actual_llm_backend_and_usage() {
    use crate::{
        backend::http::fake as http,
        settings::{CloudLlm, Usage},
    };

    let s1 = http::serve(|_| {
        (
            500,
            String::new(),
            r#"{"error":{"code":"internal","message":"down"}}"#.into(),
        )
    });
    let cloud = http::serve(|_| {
        http::ok(
            serde_json::json!({
                "choices": [{"message": {"content": r#"{"title":"클라우드요약","summary":"내용","memories":[],"tasks":[]}"#}}],
                "usage": {"prompt_tokens": 11, "completion_tokens": 7},
            })
            .to_string(),
        )
    });

    let rig = Rig::new();
    rig.engine.secrets().set("server_token:s1", "t1").unwrap();
    rig.engine
        .save_settings(&Settings {
            llm: Backend::Server,
            llm_fallbacks: vec![Backend::Cloud],
            cloud_llm: CloudLlm::Custom,
            custom_llm_url: cloud.url.clone(),
            custom_llm_model: "m-fb".into(),
            servers: vec![server_profile("s1", "S1", &s1.url, true)],
            ..on_device()
        })
        .unwrap();

    rig.engine
        .with_store(|s| {
            merge_conversation(
                s,
                "c-llm-fb",
                vec![segment("안녕하세요", 1_000)],
                Source::Omi,
                Backend::OnDevice,
            )
        })
        .unwrap();
    rig.engine.shared.wake();
    rig.wait("summarized by cloud", |r| {
        r.engine
            .with_store(|s| s.conversation("c-llm-fb"))
            .unwrap()
            .is_some_and(|c| !c.title.is_empty())
    });
    let conv = rig
        .engine
        .with_store(|s| s.conversation("c-llm-fb"))
        .unwrap()
        .unwrap();
    assert_eq!(conv.llm_backend, Some(Backend::Cloud));
    assert_eq!(
        Usage::load(&rig.engine.shared.store()).unwrap().llm_tokens["m-fb"],
        (11, 7)
    );

    // 질문(ask)도 1순위 서버 500 -> Cloud Fallback으로 답한다.
    lock(&rig.events).clear();
    rig.engine.ask("무슨 내용이었어?").unwrap();
    rig.wait("answer received", |_| {
        lock(&rig.events)
            .iter()
            .any(|e| matches!(e, Event::Answer { .. }))
    });
    assert_eq!(cloud.lines().len(), 2);
}

#[test]
fn live_pins_to_first_active_server_and_spools_when_no_server_with_fallback() {
    use crate::backend::http::fake as http;

    let s2 = http::serve(|_| (503, String::new(), "{}".into()));
    let rig = Rig::new();
    rig.engine.secrets().set("server_token:s1", "t1").unwrap();
    rig.engine.secrets().set("server_token:s2", "t2").unwrap();
    rig.engine
        .save_settings(&Settings {
            stt: Backend::Server,
            stt_fallbacks: vec![Backend::OnDevice],
            servers: vec![
                server_profile("s1", "S1", "http://127.0.0.1:9", true),
                server_profile("s2", "S2", &s2.url, true),
            ],
            ..on_device()
        })
        .unwrap();

    // 1순위 서버가 죽어 있어도 실시간은 2순위 서버나 온디바이스로 넘어가지 않는다.
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    for _ in 0..5 {
        rig.engine.mic_pcm(&[0u8; 640]);
    }
    std::thread::sleep(Duration::from_millis(80));
    assert!(
        s2.lines().is_empty(),
        "실시간 중에는 2순위 서버에 어떤 요청도 가지 않아야 한다: {:?}",
        s2.lines()
    );
    assert!(
        lock(&rig.fake.sink).is_none(),
        "실시간은 온디바이스 fallback을 열지 않아야 한다"
    );
    rig.engine.stop();
    rig.wait_state(State::Idle);
    // 녹음 종료 후 대기열 Fallback으로 넘어가므로 2순위 서버에는 /v1/stream이 없어야 한다.
    rig.wait("spooled recording fell back after stop", |r| {
        !r.conversations().is_empty()
    });
    assert!(
        !s2.lines().iter().any(|l| l.contains("/v1/stream")),
        "2순위 서버에는 실시간 /v1/stream 요청이 없어야 한다: {:?}",
        s2.lines()
    );

    // 활성 서버가 0대 + Fallback 있음 -> 스풀링 후 대기열 Fallback으로 전사된다.
    let before_convs = rig.conversations().len();
    rig.engine
        .save_settings(&Settings {
            stt: Backend::Server,
            stt_fallbacks: vec![Backend::OnDevice],
            servers: vec![server_profile("s1", "S1", "http://127.0.0.1:9", false)],
            ..on_device()
        })
        .unwrap();
    lock(&rig.events).clear();
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    rig.wait("transcriber failed emitted", |_| {
        lock(&rig.events).iter().any(|e| {
            matches!(
                e,
                Event::TranscriberFailed(BackendError::NotConfigured("address"))
            )
        })
    });
    assert!(
        lock(&rig.fake.sink).is_none(),
        "실시간 중에는 fallback을 열지 않는다"
    );
    for _ in 0..5 {
        rig.engine.mic_pcm(&[1u8; 640]);
    }
    rig.engine.stop();
    rig.wait_state(State::Idle);
    rig.wait("spooled conversation transcribed by on_device", |r| {
        r.conversations().len() > before_convs
    });
    assert_eq!(rig.conversations()[0].stt_backend, Some(Backend::OnDevice));
}

#[test]
fn deleting_server_profile_removes_token_and_changing_servers_resets_ewma() {
    use crate::backend::http::fake as http;

    let info_srv = http::serve(|_| {
        http::ok(
            serde_json::json!({
                "name": "disabled-srv",
                "version": "0.2.0",
                "protocol": 1,
                "stt": {"model": "m", "ready": true},
                "llm": {"model": "l", "ready": true},
                "queue": {"queued": 1, "running": 1, "pending_audio_ms": 12000, "overloaded": false}
            })
            .to_string(),
        )
    });

    let rig = Rig::new();
    rig.engine.secrets().set("server_token", "legacy").unwrap();
    rig.engine
        .secrets()
        .set("server_token:linux", "t2")
        .unwrap();
    rig.engine
        .save_settings(&Settings {
            stt: Backend::Server,
            servers: vec![
                server_profile("default", "Default", "http://127.0.0.1:9", true),
                server_profile("linux", "Linux", &info_srv.url, false),
            ],
            ..on_device()
        })
        .unwrap();

    // 비활성 프로파일도 test_server_profile로 단독 시험할 수 있다.
    let info = rig.engine.test_server_profile("linux").unwrap();
    assert_eq!(info.name, "disabled-srv");
    assert_eq!(info.queue.unwrap().queued, 1);

    // EWMA 표본을 쌓은 뒤 servers/fallbacks 변경 시 초기화되는지 확인.
    let j1 = store::Job {
        id: "j1".into(),
        kind: TRANSCRIBE.into(),
        target: "r1".into(),
        payload: String::new(),
        attempts: 0,
        next_attempt_at: 0,
        held: false,
        last_error: None,
        created_at: 0,
    };
    let j2 = store::Job {
        id: "j2".into(),
        target: "r2".into(),
        ..j1.clone()
    };
    rig.engine.shared.progress.begin(&j1, Some(10_000), 0);
    rig.engine
        .shared
        .progress
        .finish(&j1, true, 5_000, Some(10_000), 1);
    assert_eq!(
        rig.engine
            .shared
            .progress
            .snapshot(
                std::slice::from_ref(&j2),
                &HashMap::from([("r2".into(), 1_000)]),
                0
            )
            .eta_ms,
        Some(500)
    );

    // linux 삭제 + default 유지 -> linux 토큰 삭제, default/legacy 유지.
    rig.engine
        .save_settings(&Settings {
            stt: Backend::Server,
            stt_fallbacks: vec![Backend::Cloud],
            servers: vec![server_profile(
                "default",
                "Default",
                "http://127.0.0.1:9",
                true,
            )],
            ..on_device()
        })
        .unwrap();
    assert_eq!(
        rig.engine.secrets().get("server_token:linux").unwrap(),
        Some(String::new())
    );
    assert_eq!(
        rig.engine.secrets().get("server_token").unwrap(),
        Some("legacy".into())
    );
    assert_eq!(
        rig.engine
            .shared
            .progress
            .snapshot(&[j2], &HashMap::from([("r2".into(), 1_000)]), 0)
            .eta_ms,
        None
    );

    // default 삭제 -> server_token:default 와 구 server_token 모두 제거.
    rig.engine
        .save_settings(&Settings {
            stt: Backend::OnDevice,
            servers: Vec::new(),
            ..on_device()
        })
        .unwrap();
    assert_eq!(
        rig.engine.secrets().get("server_token:default").unwrap(),
        Some(String::new())
    );
    assert_eq!(
        rig.engine.secrets().get("server_token").unwrap(),
        Some(String::new())
    );
}

#[test]
fn legacy_token_migration_preserves_original_on_copy_failure() {
    struct FailSetDefault(Mutex<HashMap<String, String>>);
    impl SecretStore for FailSetDefault {
        fn get(&self, key: &str) -> PlatformResult<Option<String>> {
            Ok(lock(&self.0).get(key).cloned())
        }
        fn set(&self, key: &str, value: &str) -> PlatformResult<()> {
            if key == "server_token:default" {
                return Err(PlatformError::Failed("keystore locked".into()));
            }
            lock(&self.0).insert(key.into(), value.into());
            Ok(())
        }
    }

    let store = FailSetDefault(Mutex::new(HashMap::from([(
        "server_token".into(),
        "keep-me".into(),
    )])));
    assert!(providers::migrate_legacy_server_token(&store).is_err());
    assert_eq!(store.get("server_token").unwrap(), Some("keep-me".into()));

    let ok_store = Secrets::default();
    ok_store.set("server_token", "legacy-tok").unwrap();
    providers::migrate_legacy_server_token(&ok_store).unwrap();
    assert_eq!(
        ok_store.get("server_token:default").unwrap(),
        Some("legacy-tok".into())
    );
    assert_eq!(
        ok_store.get("server_token").unwrap(),
        Some("legacy-tok".into())
    );
}

#[test]
fn no_speech_retry_forgets_best_effort_across_all_active_servers() {
    use crate::backend::http::fake as http;

    let s1 = http::serve(|r| match r.line.split(' ').next() {
        Some("DELETE") => (
            500,
            String::new(),
            r#"{"error":{"code":"err","message":"x"}}"#.into(),
        ),
        _ => http::ok(r#"{"status":"done","segments":[]}"#),
    });
    let mut s2_stored = true;
    let s2 = http::serve(move |r| match r.line.split(' ').next() {
        Some("DELETE") => {
            s2_stored = false;
            (204, String::new(), String::new())
        }
        Some("GET") if !s2_stored => (404, String::new(), "{}".into()),
        _ => {
            s2_stored = true;
            http::ok(r#"{"status":"done","segments":[]}"#)
        }
    });

    let rig = Rig::new();
    rig.engine.secrets().set("server_token:s1", "t1").unwrap();
    rig.engine.secrets().set("server_token:s2", "t2").unwrap();
    rig.engine
        .save_settings(&Settings {
            stt: Backend::Server,
            servers: vec![
                server_profile("s1", "S1", &s1.url, true),
                server_profile("s2", "S2", &s2.url, true),
            ],
            ..on_device()
        })
        .unwrap();

    let pending = Pending {
        codec: Codec::Opus,
        offset: 0,
        total: 88_000,
        seconds: 11,
        ring: false,
    };
    rig.engine.sd_start(pending).unwrap();
    let mut packet = vec![0u8; 440];
    packet[0] = 80;
    for _ in 0..200 {
        rig.engine.sd_packet(&packet);
    }
    rig.engine.sd_packet(&[100]);
    let held = |r: &Rig| {
        let jobs = r.engine.with_store(|s| s.jobs()).unwrap();
        jobs.len() == 1 && jobs[0].held
    };
    rig.wait("held", held);
    rig.engine.retry_jobs().unwrap();
    rig.wait("s1 and s2 both got DELETE", |_| {
        s1.lines().iter().any(|l| l.starts_with("DELETE "))
            && s2.lines().iter().any(|l| l.starts_with("DELETE "))
    });
}

#[test]
fn live_partial_and_segment_apply_replacements_and_keep_raw_text() {
    let rig = Rig::new();
    rig.engine
        .save_settings(&Settings {
            replacements: vec![ReplacementRule {
                from: "리버오미".into(),
                to: "LibreOmi".into(),
                ignore_case: true,
            }],
            ..on_device()
        })
        .unwrap();
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait("listening", |r| {
        r.engine.snapshot().state == State::Listening
    });

    let sink = lock(&rig.fake.sink).clone().unwrap();
    sink(SttEvent::Partial("리버오미의 자막".into()));
    rig.wait("partial replaced", |r| {
        r.engine.snapshot().partial == "LibreOmi의 자막"
    });
    sink(SttEvent::Segment(segment("리버오미 테스트", now_ms())));
    rig.wait("segment replaced", |r| {
        r.engine.snapshot().segments.len() == 1
    });
    let seg = &rig.engine.snapshot().segments[0];
    assert_eq!(seg.text, "LibreOmi 테스트");
    assert_eq!(seg.raw_text.as_deref(), Some("리버오미 테스트"));

    rig.engine.stop();
    rig.wait("saved", |r| !r.conversations().is_empty());
    let id = rig.conversations()[0].id.clone();
    let stored = rig
        .engine
        .with_store(|s| s.conversation(&id))
        .unwrap()
        .unwrap();
    assert_eq!(stored.segments[0].text, "LibreOmi 테스트");
    assert_eq!(
        stored.segments[0].raw_text.as_deref(),
        Some("리버오미 테스트")
    );
}

#[test]
fn file_transcription_applies_replacements_after_no_speech_check() {
    // 1) `녹음`을 빈 문자열로 치환해도 NO_SPEECH 판정은 치환 전에 수행되므로 실패하지 않는다.
    let rig_empty = Rig::new();
    rig_empty
        .engine
        .save_settings(&Settings {
            replacements: vec![ReplacementRule {
                from: "녹음".into(),
                to: "".into(),
                ignore_case: true,
            }],
            ..on_device()
        })
        .unwrap();
    let pending = Pending {
        codec: Codec::Opus,
        offset: 0,
        total: 88_000,
        seconds: 11,
        ring: false,
    };
    rig_empty.engine.sd_start(pending).unwrap();
    let mut packet = vec![0u8; 440];
    packet[0] = 80;
    for _ in 0..200 {
        rig_empty.engine.sd_packet(&packet);
    }
    rig_empty.engine.sd_packet(&[100]);
    rig_empty.wait("transcribe job settled without NO_SPEECH", |r| {
        r.engine.with_store(|s| s.jobs()).unwrap().is_empty()
            && !lock(&r.fake.transcribed).is_empty()
    });
    assert!(rig_empty.conversations().is_empty());

    // 2) 일반 치환은 대화 저장 시 교정된 text와 최초 raw_text를 모두 보존한다.
    let rig = Rig::new();
    rig.engine
        .save_settings(&Settings {
            replacements: vec![ReplacementRule {
                from: "녹음".into(),
                to: "교정됨".into(),
                ignore_case: true,
            }],
            ..on_device()
        })
        .unwrap();
    rig.engine.sd_start(pending).unwrap();
    for _ in 0..200 {
        rig.engine.sd_packet(&packet);
    }
    rig.engine.sd_packet(&[100]);
    rig.wait("conversation saved", |r| !r.conversations().is_empty());
    let id = rig.conversations()[0].id.clone();
    let stored = rig
        .engine
        .with_store(|s| s.conversation(&id))
        .unwrap()
        .unwrap();
    assert_eq!(stored.segments[0].text, "교정됨");
    assert_eq!(stored.segments[0].raw_text.as_deref(), Some("녹음"));
}

#[test]
fn reapply_and_suggestions_lifecycle_and_delete_cleanup() {
    use crate::backend::http::fake as http;

    let llm = http::serve(|_| {
        http::ok(
            r#"{"choices":[{"message":{"content":"{\"title\":\"회의\",\"summary\":\"요약\",\"memories\":[],\"tasks\":[],\"topics\":[],\"fragment\":false,\"corrections\":[{\"from\":\"오미앱\",\"to\":\"LibreOmi\"},{\"from\":\"러스트어\",\"to\":\"Rust\"}]}"}}],"usage":{"prompt_tokens":10,"completion_tokens":5}}"#,
        )
    });

    let rig = Rig::new();
    rig.engine
        .save_settings(&Settings {
            llm: Backend::Cloud,
            cloud_llm: crate::settings::CloudLlm::Custom,
            custom_llm_url: llm.url.clone(),
            custom_llm_model: "fake-model".into(),
            vault_folder: "vault".into(),
            ..on_device()
        })
        .unwrap();

    let id = "conv-repl";
    let conv = Conversation {
        id: id.into(),
        created_at: 1_000_000,
        title: "원래".into(),
        summary: "".into(),
        segments: vec![segment("오미앱과 러스트어", 1_000_000)],
        source: Some(Source::Omi),
        stt_backend: Some(Backend::OnDevice),
        llm_backend: None,
        topics: vec![],
        fragment: false,
        speaker_names: Default::default(),
    };
    rig.engine
        .with_store(|s| s.save_conversation(&conv))
        .unwrap();
    rig.engine.reprocess(id).unwrap();
    rig.wait("suggestions stored", |r| {
        r.engine.correction_suggestions(id).unwrap().len() == 2
    });

    // 무시: 제안만 제거되고 규칙과 전사문은 그대로다.
    rig.engine
        .dismiss_correction_suggestion(id, "러스트어")
        .unwrap();
    assert_eq!(
        rig.engine.correction_suggestions(id).unwrap(),
        [CorrectionSuggestion {
            from: "오미앱".into(),
            to: "LibreOmi".into(),
        }]
    );
    assert!(rig.engine.settings().unwrap().replacements.is_empty());

    // 수락: 규칙 저장 + 대화 재적용 + TinyASR 힌트 동기화 + 제안 제거.
    let changed = rig
        .engine
        .accept_correction_suggestion(id, "오미앱", "LibreOmi")
        .unwrap();
    assert_eq!(changed, 1);
    assert!(rig.engine.correction_suggestions(id).unwrap().is_empty());
    assert_eq!(
        rig.engine.settings().unwrap().replacements,
        [ReplacementRule {
            from: "오미앱".into(),
            to: "LibreOmi".into(),
            ignore_case: true,
        }]
    );
    assert_eq!(rig.engine.shared.tinyasr.replacement_hints(), ["오미앱"]);
    let updated = rig
        .engine
        .with_store(|s| s.conversation(id))
        .unwrap()
        .unwrap();
    assert_eq!(updated.segments[0].text, "LibreOmi과 러스트어");
    assert_eq!(
        updated.segments[0].raw_text.as_deref(),
        Some("오미앱과 러스트어")
    );

    // 수동 재적용: 새 규칙을 추가하고 호출하면 최초 raw_text는 유지된다.
    rig.engine
        .save_settings(&Settings {
            replacements: vec![ReplacementRule {
                from: "러스트어".into(),
                to: "Rust".into(),
                ignore_case: true,
            }],
            ..rig.engine.settings().unwrap()
        })
        .unwrap();
    assert_eq!(
        rig.engine.apply_replacements_to_conversation(id).unwrap(),
        1
    );
    assert_eq!(
        rig.engine.apply_replacements_to_conversation(id).unwrap(),
        0
    );
    let twice = rig
        .engine
        .with_store(|s| s.conversation(id))
        .unwrap()
        .unwrap();
    assert_eq!(twice.segments[0].text, "LibreOmi과 Rust");
    assert_eq!(
        twice.segments[0].raw_text.as_deref(),
        Some("오미앱과 러스트어")
    );

    // 대화 삭제 시 kv 제안 키도 함께 정리된다.
    rig.engine
        .with_store(|s| {
            s.put(
                &replacements::suggestions_key(id),
                &vec![CorrectionSuggestion {
                    from: "남은오타".into(),
                    to: "정답".into(),
                }],
            )
        })
        .unwrap();
    rig.engine.delete_conversation(id).unwrap();
    assert!(rig.engine.correction_suggestions(id).unwrap().is_empty());
}

#[test]
fn tinyasr_hints_sync_without_polluting_cloud_terms() {
    let rig = Rig::new();
    rig.engine
        .save_settings(&Settings {
            terms: vec!["LibreOmi".into()],
            replacements: vec![ReplacementRule {
                from: "리버오미".into(),
                to: "LibreOmi".into(),
                ignore_case: true,
            }],
            ..on_device()
        })
        .unwrap();

    // TinyASR에는 `from` 오인식어가 힌트로 동기화된다.
    assert_eq!(rig.engine.shared.tinyasr.replacement_hints(), ["리버오미"]);

    // 엔진 재오픈 시에도 TinyASR 힌트가 복원된다.
    let engine2 = open(rig.dir.path(), &rig.fake, &rig.events);
    assert_eq!(engine2.shared.tinyasr.replacement_hints(), ["리버오미"]);
    engine2.shutdown();

    // 실시간·파일 전사 `SttOptions.terms`(Deepgram/Gemini 공유 경로)에는 오인식어가 섞이지 않는다.
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait("live options captured", |r| {
        !lock(&r.fake.live_terms).is_empty()
    });
    assert_eq!(lock(&rig.fake.live_terms)[0], ["LibreOmi"]);
    rig.engine.stop();
    rig.wait("stopped", |r| r.engine.snapshot().state == State::Idle);

    let pending = Pending {
        codec: Codec::Opus,
        offset: 0,
        total: 88_000,
        seconds: 11,
        ring: false,
    };
    rig.engine.sd_start(pending).unwrap();
    let mut packet = vec![0u8; 440];
    packet[0] = 80;
    for _ in 0..200 {
        rig.engine.sd_packet(&packet);
    }
    rig.engine.sd_packet(&[100]);
    rig.wait("file options captured", |r| {
        !lock(&r.fake.file_terms).is_empty()
    });
    assert_eq!(lock(&rig.fake.file_terms)[0], ["LibreOmi"]);
}

#[test]
fn live_ready_recording_retains_valid_wav_and_deletes_with_conversation() {
    // PCM16 실시간 녹음(Keep7Days 기본) → 유효한 WAV 보존, 중복 프레임 없음, 대화 삭제 시 제거.
    let rig = Rig::new();
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    let conv_id = rig.engine.snapshot().conversation_id;
    let chunk = vec![1u8; 3_200];
    rig.engine.mic_pcm(&chunk);
    rig.engine.mic_pcm(&chunk);
    rig.wait("segments", |r| r.engine.snapshot().segments.len() == 2);
    rig.engine.stop();
    rig.wait_state(State::Idle);
    rig.wait("saved", |r| r.conversations().len() == 1);
    rig.wait_jobs_done();

    let kept = rig
        .engine
        .retained_audio_path(&conv_id)
        .unwrap()
        .expect("live recording WAV must be retained under default Keep7Days");
    assert_eq!(kept.extension().and_then(|e| e.to_str()), Some("wav"));
    let bytes = fs::read(&kept).unwrap();
    let wav = crate::audio::parse_wav(&bytes).expect("must be valid RIFF/WAVE");
    assert_eq!(
        (wav.sample_rate, wav.channels, wav.bits_per_sample),
        (16_000, 1, 16)
    );
    assert_eq!(
        wav.pcm.len(),
        chunk.len() * 2,
        "must record each frame exactly once"
    );
    assert_eq!(
        rig.all_recording_entries(),
        vec![format!("{conv_id}.wav")],
        "no leftover .live-* dotfiles"
    );

    rig.engine.delete_conversation(&conv_id).unwrap();
    assert_eq!(rig.engine.retained_audio_path(&conv_id).unwrap(), None);
    assert!(rig.all_recording_entries().is_empty());

    // Opus 실시간 녹음(Source::Omi) → 디코드된 PCM16 WAV 보존.
    let mut encoder =
        opus::Encoder::new(16_000, opus::Channels::Mono, opus::Application::Voip).unwrap();
    let opus_pkt = encoder.encode_vec(&[0i16; 320], 400).unwrap();
    rig.engine.start(Source::Omi, Some(20)).unwrap();
    rig.wait_state(State::Listening);
    let omi_conv_id = rig.engine.snapshot().conversation_id;
    let mut ble_pkt = vec![0u8, 0, 0];
    ble_pkt.extend_from_slice(&opus_pkt);
    rig.engine.audio_packet(&ble_pkt);
    rig.wait("omi segment", |r| r.engine.snapshot().segments.len() == 1);
    rig.engine.stop();
    rig.wait_state(State::Idle);
    rig.wait("omi saved", |r| r.conversations().len() == 1);
    rig.wait_jobs_done();

    let omi_kept = rig
        .engine
        .retained_audio_path(&omi_conv_id)
        .unwrap()
        .expect("live Opus recording WAV must be retained");
    let omi_bytes = fs::read(&omi_kept).unwrap();
    let omi_wav = crate::audio::parse_wav(&omi_bytes).unwrap();
    assert_eq!(
        (
            omi_wav.sample_rate,
            omi_wav.channels,
            omi_wav.bits_per_sample
        ),
        (16_000, 1, 16)
    );
    assert_eq!(omi_wav.pcm.len(), 320 * 2);
    assert!(
        !rig.all_recording_entries()
            .iter()
            .any(|n| n.starts_with(".live-"))
    );
    assert!(rig.engine.delete_retained_audio(&omi_conv_id).unwrap());
    assert_eq!(rig.engine.retained_audio_path(&omi_conv_id).unwrap(), None);
    assert!(rig.all_recording_entries().is_empty());
}

#[test]
fn live_ready_delete_after_transcribe_removes_temp_file() {
    let rig = Rig::new();
    let mut settings = rig.engine.settings().unwrap();
    settings.audio_retention = crate::settings::AudioRetention::DeleteAfterTranscribe;
    rig.engine.save_settings(&settings).unwrap();

    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    let conv_id = rig.engine.snapshot().conversation_id;
    rig.engine.mic_pcm(&vec![2u8; 3_200]);
    rig.wait("segment", |r| r.engine.snapshot().segments.len() == 1);
    rig.engine.stop();
    rig.wait_state(State::Idle);
    rig.wait("saved", |r| r.conversations().len() == 1);
    rig.wait_jobs_done();

    assert_eq!(rig.engine.retained_audio_path(&conv_id).unwrap(), None);
    assert!(
        rig.all_recording_entries().is_empty(),
        "DeleteAfterTranscribe must leave zero files including .live-* dotfiles"
    );
}

#[test]
fn live_ready_pinned_conversation_is_retained_even_when_delete_after_transcribe() {
    let rig = Rig::new();
    let mut settings = rig.engine.settings().unwrap();
    settings.audio_retention = crate::settings::AudioRetention::DeleteAfterTranscribe;
    rig.engine.save_settings(&settings).unwrap();

    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    let conv_id = rig.engine.snapshot().conversation_id;
    rig.engine.mic_pcm(&vec![3u8; 3_200]);
    rig.wait("segment", |r| r.engine.snapshot().segments.len() == 1);
    // 녹음 도중 고정(Pin)해도 원음이 유지돼야 한다.
    rig.engine.set_conversation_pinned(&conv_id, true).unwrap();
    rig.engine.stop();
    rig.wait_state(State::Idle);
    rig.wait("saved", |r| r.conversations().len() == 1);
    rig.wait_jobs_done();

    let kept = rig
        .engine
        .retained_audio_path(&conv_id)
        .unwrap()
        .expect("pinned conversation must retain live WAV");
    let bytes = fs::read(&kept).unwrap();
    let wav = crate::audio::parse_wav(&bytes).unwrap();
    assert_eq!(wav.pcm.len(), 3_200);
    assert_eq!(rig.all_recording_entries(), vec![format!("{conv_id}.wav")]);
}

#[test]
fn live_finalize_does_not_overwrite_existing_retained_audio() {
    let rig = Rig::new();
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    let conv_id = rig.engine.snapshot().conversation_id;
    rig.engine.mic_pcm(&vec![4u8; 3_200]);
    rig.wait("segment", |r| r.engine.snapshot().segments.len() == 1);

    // macOS 앵커 보존 경로가 먼저 retained_audio:{id}를 등록한 상황을 모사한다.
    let anchor_name = format!("anchor-{conv_id}.wav");
    let anchor_path = rig.dir.path().join("app/recordings").join(&anchor_name);
    let anchor_bytes = [&crate::audio::wav_header(4)[..], &[0x11, 0x22, 0x33, 0x44]].concat();
    fs::write(&anchor_path, &anchor_bytes).unwrap();
    rig.engine
        .with_store(|s| s.put(&format!("retained_audio:{conv_id}"), &anchor_name))
        .unwrap();

    rig.engine.stop();
    rig.wait_state(State::Idle);
    rig.wait("saved", |r| r.conversations().len() == 1);
    rig.wait_jobs_done();

    assert_eq!(
        rig.engine.retained_audio_path(&conv_id).unwrap(),
        Some(anchor_path.clone())
    );
    assert_eq!(fs::read(&anchor_path).unwrap(), anchor_bytes);
    assert_eq!(
        rig.all_recording_entries(),
        vec![anchor_name],
        "must not create duplicate <conv_id>.wav or leak .live-* dotfile"
    );
}

#[test]
fn recover_cleans_stale_live_dotfile_only() {
    let dir = tempfile::tempdir().unwrap();
    let recordings = dir.path().join("recordings");
    fs::create_dir(&recordings).unwrap();
    let stale_live = recordings.join(".live-stale.wav");
    let recovery_pcm = recordings.join(".recovery_session.pcm");
    let pending_wav = recordings.join(".pending-123.wav");
    let retained_wav = recordings.join("conv-123.wav");
    fs::write(&stale_live, b"live").unwrap();
    fs::write(&recovery_pcm, b"pcm").unwrap();
    fs::write(&pending_wav, b"wav").unwrap();
    fs::write(&retained_wav, b"wav").unwrap();

    let mut store = Store::open(&dir.path().join("weft.db")).unwrap();
    recover(&mut store, &recordings).unwrap();
    assert!(!stale_live.exists(), "stale .live-* must be cleaned");
    assert!(recovery_pcm.exists());
    assert!(pending_wav.exists());
    assert!(retained_wav.exists());
}

#[test]
fn custom_headers_session_ids_and_model_listing_work_end_to_end() {
    use crate::{
        backend::http::fake::{ok, serve},
        settings::{CloudLlm, CustomHeader, EgressPolicy, opencode_go_header},
    };
    let server = serve(|r| {
        if r.line == "GET /models" {
            ok(serde_json::json!({"data": [{"id": "go-1"}, {"id": "go-2"}]}))
        } else {
            ok(serde_json::json!({
                "choices": [{"message": {"content": r#"{"title":"t","summary":"s"}"#}}],
                "usage": {"prompt_tokens": 2, "completion_tokens": 1},
            }))
        }
    });
    let rig = Rig::new();
    let canary = "super-secret-header-canary";

    // 잘못된 커스텀 헤더는 저장 전에 거부되며 DB에 남지 않는다.
    for bad in [
        CustomHeader {
            name: "Authorization".into(),
            value: canary.into(),
        },
        CustomHeader {
            name: "X-Line".into(),
            value: format!("{canary}\r\nInjected: 1"),
        },
        CustomHeader {
            name: "".into(),
            value: canary.into(),
        },
    ] {
        let invalid = Settings {
            llm: Backend::Cloud,
            cloud_llm: CloudLlm::Custom,
            custom_llm_url: server.url.clone(),
            custom_llm_model: "go-1".into(),
            custom_llm_headers: vec![bad],
            ..Settings::default()
        };
        let err = rig.engine.save_settings(&invalid).unwrap_err().to_string();
        assert!(!err.contains(canary), "{err}");
    }
    assert!(rig.engine.settings().unwrap().custom_llm_headers.is_empty());
    assert!(server.lines().is_empty());

    // 유효한 OpenCode Go 세션 헤더 + 정적 헤더 저장.
    let mut settings = Settings {
        llm: Backend::Cloud,
        cloud_llm: CloudLlm::Custom,
        custom_llm_url: server.url.clone(),
        custom_llm_model: "go-1".into(),
        custom_llm_headers: vec![
            opencode_go_header(),
            CustomHeader {
                name: "x-team".into(),
                value: "weft".into(),
            },
        ],
        ..Settings::default()
    };
    rig.engine.save_settings(&settings).unwrap();

    // list_cloud_llm_models / custom_llm_models는 정적 헤더만 보내고 {{session_id}} 헤더는 생략한다.
    assert_eq!(
        rig.engine
            .list_cloud_llm_models(Some(CloudLlm::Custom))
            .unwrap(),
        ["go-1", "go-2"]
    );
    assert_eq!(rig.engine.custom_llm_models().unwrap(), ["go-1", "go-2"]);
    for i in 0..2 {
        let req = server.request(i);
        assert_eq!(req.line, "GET /models");
        assert_eq!(req.header("x-team"), Some("weft"));
        assert_eq!(req.header("x-opencode-session"), None);
    }

    // 키 없는 공식 제공자 모델 조회는 요청 없이 NotConfigured.
    for provider in [CloudLlm::OpenAi, CloudLlm::Gemini, CloudLlm::Anthropic] {
        assert!(matches!(
            rig.engine.list_cloud_llm_models(Some(provider)),
            Err(EngineError::Backend(BackendError::NotConfigured("key")))
        ));
    }
    assert_eq!(server.lines().len(), 2);

    // test_llm은 test-* 세션 ID를 치환해서 전송한다.
    rig.engine.test_llm().unwrap();
    let test_sid = server
        .request(2)
        .header("x-opencode-session")
        .unwrap()
        .to_owned();
    assert!(test_sid.starts_with("weft-test-"), "{test_sid}");
    assert_eq!(server.request(2).header("x-team"), Some("weft"));

    // 요약은 conv-<id> 세션 ID를 사용한다.
    rig.engine
        .with_store(|s| {
            s.save_conversation(&Conversation {
                id: "conv-xyz".into(),
                created_at: now_ms(),
                title: String::new(),
                summary: String::new(),
                segments: vec![segment("hello", now_ms())],
                source: Some(Source::PhoneMic),
                stt_backend: Some(Backend::OnDevice),
                llm_backend: None,
                topics: Vec::new(),
                fragment: false,
                speaker_names: HashMap::new(),
            })
        })
        .unwrap();
    rig.engine.reprocess("conv-xyz").unwrap();
    rig.wait("summarized", |_| server.requests.lock().unwrap().len() >= 4);
    assert_eq!(
        server.request(3).header("x-opencode-session"),
        Some("weft-conv-conv-xyz")
    );

    // 연속 질문은 같은 chat-* 세션 ID를 유지하고, 채팅 삭제 후에는 새 ID가 된다.
    rig.engine.ask("first").unwrap();
    rig.wait("first answer", |_| {
        server.requests.lock().unwrap().len() >= 5
    });
    let chat_sid_1 = server
        .request(4)
        .header("x-opencode-session")
        .unwrap()
        .to_owned();
    assert!(chat_sid_1.starts_with("weft-chat-"), "{chat_sid_1}");

    rig.engine.ask("second").unwrap();
    rig.wait("second answer", |_| {
        server.requests.lock().unwrap().len() >= 6
    });
    let chat_sid_2 = server
        .request(5)
        .header("x-opencode-session")
        .unwrap()
        .to_owned();
    assert_eq!(chat_sid_1, chat_sid_2);

    rig.engine.with_store(|s| s.clear_chat()).unwrap();
    rig.engine.ask("after clear").unwrap();
    rig.wait("third answer", |_| {
        server.requests.lock().unwrap().len() >= 7
    });
    let chat_sid_3 = server
        .request(6)
        .header("x-opencode-session")
        .unwrap()
        .to_owned();
    assert!(chat_sid_3.starts_with("weft-chat-"), "{chat_sid_3}");
    assert_ne!(chat_sid_1, chat_sid_3);

    // PrivateOnly/DeviceOnly에서는 모델 조회가 차단된다.
    settings.egress_policy = EgressPolicy::PrivateOnly;
    rig.engine.save_settings(&settings).unwrap();
    assert!(matches!(
        rig.engine.list_cloud_llm_models(Some(CloudLlm::Custom)),
        Err(EngineError::Backend(BackendError::BlockedByPolicy(_)))
    ));
    settings.egress_policy = EgressPolicy::DeviceOnly;
    rig.engine.save_settings(&settings).unwrap();
    assert!(matches!(
        rig.engine.list_cloud_llm_models(Some(CloudLlm::Custom)),
        Err(EngineError::Backend(BackendError::BlockedByPolicy(_)))
    ));
}

#[test]
fn live_leading_silence_records_anchors_before_first_segment_created_at() {
    let rig = Rig::new();
    rig.fake.slow.store(true, Relaxed);
    rig.engine.start(Source::PhoneMic, None).unwrap();
    rig.wait_state(State::Listening);
    let conv_id = rig.engine.snapshot().conversation_id;

    // 2초 선행 무음 PCM을 먼저 기록한다(`AudioPath::stamp`가 시작 시각을 약 2초 전으로 잡는다).
    let leading_silence = vec![0u8; 2 * 32_000];
    let speech_at = now_ms();
    rig.engine.mic_pcm(&leading_silence);
    rig.wait("live file started", |r| {
        r.all_recording_entries()
            .iter()
            .any(|n| n == &format!(".live-{conv_id}.wav"))
    });

    // 뒤늦게 첫 발화 조각이 `speech_at` 시각으로 들어온다.
    let sink = lock(&rig.fake.sink).clone().expect("live sink");
    sink(SttEvent::Segment(segment("첫 발화", speech_at)));
    rig.wait("segment received", |r| {
        r.engine.snapshot().segments.len() == 1
    });
    // 발화 구간 1초 PCM을 추가로 기록한 뒤 정상 종료시킨다.
    rig.engine.mic_pcm(&vec![1u8; 32_000]);
    rig.engine.stop();
    sink(SttEvent::Finished);
    rig.wait_state(State::Idle);
    rig.wait("saved", |r| r.conversations().len() == 1);
    rig.wait_jobs_done();

    let conv = rig.conversations().into_iter().next().unwrap();
    assert_eq!(conv.id, conv_id);
    assert_eq!(conv.created_at, speech_at);

    let anchors = rig
        .engine
        .with_store(|s| s.get::<serde_json::Value>(&format!("retained_audio_anchors:{conv_id}")))
        .unwrap()
        .expect("live capture must persist retained_audio_anchors for leading silence offset");
    let first_anchor = anchors["anchors"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|pair| pair.as_array())
        .expect("at least one anchor pair [stream_ms, wall_ms]");
    let stream_ms = first_anchor[0].as_i64().unwrap();
    let wall_ms = first_anchor[1].as_i64().unwrap();
    assert_eq!(stream_ms, 0);
    assert!(
        wall_ms <= conv.created_at - 1_500,
        "WAV start anchor ({wall_ms}) must precede Conversation.created_at ({}) by leading silence",
        conv.created_at
    );

    let info = rig
        .engine
        .retained_audio_info(&conv_id)
        .unwrap()
        .expect("retained_audio_info must return WAV metadata and anchors");
    assert!(
        info.duration_ms.is_some_and(|d| d >= 2_800),
        "actual WAV duration must include leading silence: {:?}",
        info.duration_ms
    );
    assert_eq!(info.started_at_ms, Some(wall_ms));
    assert!(!info.anchors.is_empty());
}

#[test]
fn live_capture_counts_corrupt_opus_decode_failures_and_keeps_sync() {
    let dir = tempfile::tempdir().unwrap();
    let mut cap = audio::LiveCapture::create(dir.path(), "opus-err", AudioFormat::Opus).unwrap();
    let mut encoder =
        opus::Encoder::new(16_000, opus::Channels::Mono, opus::Application::Voip).unwrap();
    let valid_pkt = encoder.encode_vec(&[100i16; 320], 400).unwrap();

    cap.write_frame(&valid_pkt, 10_000).unwrap();
    cap.write_frame(&[0xFF], 10_020).unwrap(); // 손상된 Opus 패킷 -> 무음 대체 + 카운트 증가
    cap.write_frame(&valid_pkt, 10_040).unwrap();

    assert_eq!(cap.decode_failures(), 1);
    let (wav_path, sync) = cap.finish_wav().unwrap();
    assert_eq!(crate::audio::wav_duration_ms(&wav_path), Some(60));
    assert_eq!(sync.anchors.first(), Some(&(0, 10_000)));
    assert_eq!(sync.total_samples, 960);
    let _ = fs::remove_file(wav_path);
}

#[test]
fn failed_rec_conversion_must_not_be_returned_as_retained_audio() {
    let rig = Rig::new();
    let recordings_dir = rig.dir.path().join("app/recordings");

    // 1) 이미 DB에 `.rec`이 `retained_audio`로 등록돼 있어도 재생 가능 경로로 반환하지 않아야 한다.
    let legacy_id = "legacy-rec-conv";
    let legacy_rec = recordings_dir.join(format!("{legacy_id}.rec"));
    fs::write(&legacy_rec, b"not-a-wav-container").unwrap();
    rig.engine
        .with_store(|s| {
            s.put(
                &format!("retained_audio:{legacy_id}"),
                &format!("{legacy_id}.rec"),
            )
        })
        .unwrap();
    assert_eq!(
        rig.engine.retained_audio_path(legacy_id).unwrap(),
        None,
        "legacy .rec must never be returned as playable retained_audio_path"
    );

    // 2) `transcribed()`에서 `.rec -> .wav` 변환이 실패하면 `.rec`을 오등록하지 않고 원본 파일은 보존한다.
    let rec_id = "unconvertible-rec";
    let conv_id = "conv-unconvertible";
    let rec_path = recordings_dir.join(format!("{rec_id}.rec"));
    fs::write(&rec_path, b"custom-rec-bytes").unwrap();
    let recording = Recording {
        id: rec_id.into(),
        conversation_id: conv_id.into(),
        path: format!("{rec_id}.rec"),
        codec: "unknown-codec".into(),
        source: Source::Sdcard,
        started_at: 10_000,
    };
    rig.engine
        .with_store(|s| s.save_recording(&recording))
        .unwrap();
    let (reply_tx, reply_rx) = mpsc::channel();
    rig.engine
        .tx
        .send(Msg::Transcribed(
            recording,
            vec![segment("변환 실패 대화", 10_000)],
            Backend::OnDevice,
            reply_tx,
        ))
        .unwrap();
    reply_rx.recv().unwrap().unwrap();

    assert_eq!(
        rig.engine
            .with_store(|s| s.get::<Option<String>>(&format!("retained_audio:{conv_id}")))
            .unwrap()
            .flatten(),
        None,
        "failed .rec conversion must not register .rec under retained_audio"
    );
    assert_eq!(rig.engine.retained_audio_path(conv_id).unwrap(), None);
    assert!(
        rec_path.is_file(),
        "original .rec file must remain safely on disk when retention keeps audio"
    );
}

#[test]
fn transcribed_others_split_retains_audio_for_each_conversation() {
    let rig = Rig::new();
    let recordings_dir = rig.dir.path().join("app/recordings");
    let rec_id = "split-rec";
    let own_id = "conv-own";
    let started_at = 1_700_000_000_000i64;
    let rec_path = recordings_dir.join(format!("{rec_id}.rec"));

    // 130초 분량 Opus 무음 프레임(20ms * 6500)으로 `.rec`을 만든다.
    let mut encoder =
        opus::Encoder::new(16_000, opus::Channels::Mono, opus::Application::Voip).unwrap();
    let silent_pkt = encoder.encode_vec(&[0i16; 320], 400).unwrap();
    let mut writer = crate::recording::RecordingWriter::create(&rec_path).unwrap();
    for _ in 0..6_500 {
        writer.write(&silent_pkt).unwrap();
    }
    writer.finish().unwrap();

    let recording = Recording {
        id: rec_id.into(),
        conversation_id: own_id.into(),
        path: format!("{rec_id}.rec"),
        codec: "opus".into(),
        source: Source::Sdcard,
        started_at,
    };
    rig.engine
        .with_store(|s| s.save_recording(&recording))
        .unwrap();

    let seg_own = segment("첫 번째 대화", started_at + 2_000);
    let seg_other = segment("두 번째 대화", started_at + 125_000);
    let (reply_tx, reply_rx) = mpsc::channel();
    rig.engine
        .tx
        .send(Msg::Transcribed(
            recording,
            vec![seg_own, seg_other],
            Backend::OnDevice,
            reply_tx,
        ))
        .unwrap();
    reply_rx.recv().unwrap().unwrap();

    let convs = rig.conversations();
    assert_eq!(convs.len(), 2, "2분 초과 침묵으로 대화가 2개로 분할돼야 함");
    let other_conv = convs
        .iter()
        .find(|c| c.id != own_id)
        .expect("split other conversation");
    let own_wav = rig
        .engine
        .retained_audio_path(own_id)
        .unwrap()
        .expect("own conversation must retain wav");
    let other_wav = rig
        .engine
        .retained_audio_path(&other_conv.id)
        .unwrap()
        .expect("split other conversation must also retain playable wav");
    assert_ne!(
        own_wav, other_wav,
        "each split conversation needs its own wav file"
    );
    assert_eq!(other_wav.extension().and_then(|e| e.to_str()), Some("wav"));
    let other_bytes = fs::read(&other_wav).unwrap();
    let parsed = crate::audio::parse_wav(&other_bytes).expect("other wav must be valid");
    assert!(parsed.duration_seconds() >= 0.5);

    // 원본 대화를 지워도 분할된 대화의 원음은 남아 있어야 한다.
    rig.engine.delete_conversation(own_id).unwrap();
    assert!(
        other_wav.is_file(),
        "deleting own conversation must not break split audio"
    );
}

#[test]
fn import_audio_wav_queues_transcribe_job_and_rejects_bad_headers() {
    let rig = Rig::new();
    // 1. 정상 16 kHz 모노 PCM16 WAV(0.5초)는 세션이 비어 있지 않아도 대기열에 안전하게 등록된다.
    let wav_path = rig.dir.path().join("external.wav");
    let pcm = crate::audio::pcm_to_bytes(&vec![100_i16; 8_000]);
    let mut wav = crate::audio::wav_header(pcm.len() as u32).to_vec();
    wav.extend_from_slice(&pcm);
    fs::write(&wav_path, &wav).unwrap();

    let rec_id = rig
        .engine
        .import_audio_wav(&wav_path, 1_700_000_000_000)
        .unwrap();
    let recordings = rig.engine.with_store(|s| s.recordings()).unwrap();
    let rec = recordings
        .iter()
        .find(|r| r.id == rec_id)
        .expect("saved recording");
    assert_eq!(rec.codec, "pcm16");
    assert_eq!(rec.started_at, 1_700_000_000_000);
    assert!(
        rig.dir
            .path()
            .join("app")
            .join("recordings")
            .join(&rec.path)
            .is_file()
    );

    // 백그라운드 워커가 전사해 대화를 생성해야 한다.
    rig.wait("imported conversation transcribed", |r| {
        !r.conversations().is_empty()
    });
    let convs = rig.conversations();
    assert_eq!(convs.len(), 1);
    assert_eq!(convs[0].created_at, 1_700_000_000_000);

    // 2. 손상된 파일 · 빈 데이터 WAV · 비-16kHz WAV는 거부한다.
    let bad_path = rig.dir.path().join("bad.wav");
    fs::write(&bad_path, b"not a wav").unwrap();
    assert!(matches!(
        rig.engine.import_audio_wav(&bad_path, 0),
        Err(EngineError::UnsupportedCodec)
    ));

    let empty_wav = rig.dir.path().join("empty.wav");
    fs::write(&empty_wav, crate::audio::wav_header(0)).unwrap();
    assert!(matches!(
        rig.engine.import_audio_wav(&empty_wav, 0),
        Err(EngineError::UnsupportedCodec)
    ));

    let mut wrong_rate = crate::audio::wav_header(pcm.len() as u32).to_vec();
    wrong_rate[24..28].copy_from_slice(&44_100_u32.to_le_bytes());
    wrong_rate[28..32].copy_from_slice(&88_200_u32.to_le_bytes());
    wrong_rate.extend_from_slice(&pcm);
    let wrong_path = rig.dir.path().join("44k.wav");
    fs::write(&wrong_path, &wrong_rate).unwrap();
    assert!(matches!(
        rig.engine.import_audio_wav(&wrong_path, 0),
        Err(EngineError::UnsupportedCodec)
    ));
}

#[test]
fn test_cloud_llm_tests_selected_provider_independent_of_primary_and_respects_policy() {
    use crate::{
        backend::http::fake::{ok, serve},
        settings::{CloudLlm, EgressPolicy, opencode_go_header},
    };
    let server = serve(|r| {
        assert_eq!(r.line, "POST /chat/completions");
        let sid = r.header("x-opencode-session");
        assert!(
            sid.is_some_and(|v| v.starts_with("weft-test-")),
            "unexpected session header: {sid:?}"
        );
        ok(serde_json::json!({
            "choices": [{"message": {"content": "OK"}}],
            "usage": {"prompt_tokens": 5, "completion_tokens": 2}
        }))
    });

    let rig = Rig::new();
    let mut settings = rig.engine.settings().unwrap();
    // 1순위 LLM이 Disabled여도 선택 클라우드 제공자 직접 시험이 동작해야 한다.
    settings.llm = Backend::Disabled;
    settings.cloud_llm = CloudLlm::OpenAi;
    settings.custom_llm_url = server.url.clone();
    settings.set_cloud_llm_model(CloudLlm::Custom, "test-model");
    settings.custom_llm_headers = vec![opencode_go_header()];
    rig.engine.save_settings(&settings).unwrap();

    rig.engine.test_cloud_llm(CloudLlm::Custom).unwrap();
    assert_eq!(server.requests.lock().unwrap().len(), 1);

    settings.egress_policy = EgressPolicy::DeviceOnly;
    rig.engine.save_settings(&settings).unwrap();
    assert!(matches!(
        rig.engine.test_cloud_llm(CloudLlm::Custom),
        Err(EngineError::Backend(BackendError::BlockedByPolicy(_)))
    ));
    assert_eq!(server.requests.lock().unwrap().len(), 1);
}

#[test]
fn apply_speaker_turns_avoids_id_collision_notifies_on_name_cleanup_and_preserves_user() {
    let rig = Rig::new();
    let mut settings = rig.engine.settings().unwrap();
    settings.vault_folder = "vault".into();
    rig.engine.save_settings(&settings).unwrap();

    // 1) changed == 0 && names_changed == true(고아 화자 이름 제거) 시 Topic::Conversations 및 NOTE 작업 적재.
    let mut names = std::collections::HashMap::new();
    names.insert(0, "김PM".into());
    names.insert(9, "고아".into());
    let conv_orphan = Conversation {
        id: "c-orphan".into(),
        created_at: 1_000,
        title: "t".into(),
        summary: String::new(),
        segments: vec![Segment {
            text: "a".into(),
            speaker_id: 0,
            start: 0.0,
            end: 2.0,
            is_user: false,
            start_at: Some(1_000),
            end_at: Some(3_000),
            raw_text: None,
            user_edited: false,
        }],
        source: Some(Source::PhoneMic),
        stt_backend: Some(Backend::OnDevice),
        llm_backend: None,
        topics: vec![],
        fragment: false,
        speaker_names: names,
    };
    rig.engine
        .with_store(|s| s.save_conversation(&conv_orphan))
        .unwrap();
    lock(&rig.events).clear();
    let turns = vec![crate::diarization::SpeakerTurn {
        start_ms: 1_000,
        end_ms: 3_000,
        speaker_id: 0,
    }];
    let changed = rig.engine.apply_speaker_turns("c-orphan", &turns).unwrap();
    assert_eq!(changed, 0);
    assert!(
        lock(&rig.events)
            .iter()
            .any(|e| matches!(e, Event::Changed(Topic::Conversations)))
    );
    let saved = rig
        .engine
        .with_store(|s| s.conversation("c-orphan"))
        .unwrap()
        .unwrap();
    assert_eq!(
        saved.speaker_names.get(&0).map(String::as_str),
        Some("김PM")
    );
    assert!(!saved.speaker_names.contains_key(&9));
    let jobs = rig.engine.with_store(|s| s.jobs()).unwrap();
    assert!(
        jobs.iter()
            .any(|j| j.kind == NOTE && j.target == "c-orphan")
    );

    // 2) is_user=true 보존 + 미매칭/상대시각 기존 화자(speaker_id=0)가 새 turns(0)와 병합되지 않는다.
    let conv_mix = Conversation {
        id: "c-mix".into(),
        created_at: 10_000,
        title: "m".into(),
        summary: String::new(),
        segments: vec![
            Segment {
                text: "user".into(),
                speaker_id: 0,
                start: 0.0,
                end: 1.0,
                is_user: true,
                start_at: Some(10_000),
                end_at: Some(11_000),
                raw_text: None,
                user_edited: false,
            },
            Segment {
                text: "rel-only".into(),
                speaker_id: 1,
                start: 1.0,
                end: 2.0,
                is_user: false,
                start_at: None,
                end_at: None,
                raw_text: None,
                user_edited: false,
            },
            Segment {
                text: "abs-new".into(),
                speaker_id: 1,
                start: 2.0,
                end: 4.0,
                is_user: false,
                start_at: Some(12_000),
                end_at: Some(14_000),
                raw_text: None,
                user_edited: false,
            },
        ],
        source: Some(Source::PhoneMic),
        stt_backend: Some(Backend::OnDevice),
        llm_backend: None,
        topics: vec![],
        fragment: false,
        speaker_names: std::collections::HashMap::new(),
    };
    rig.engine
        .with_store(|s| s.save_conversation(&conv_mix))
        .unwrap();
    let mix_turns = vec![crate::diarization::SpeakerTurn {
        start_ms: 12_000,
        end_ms: 14_000,
        speaker_id: 0,
    }];
    let changed_mix = rig.engine.apply_speaker_turns("c-mix", &mix_turns).unwrap();
    assert!(changed_mix > 0);
    let saved_mix = rig
        .engine
        .with_store(|s| s.conversation("c-mix"))
        .unwrap()
        .unwrap();
    assert!(saved_mix.segments[0].is_user);
    assert_eq!(saved_mix.segments[0].speaker_id, 0);
    assert_eq!(saved_mix.segments[1].speaker_id, 1);
    assert_eq!(saved_mix.segments[2].speaker_id, 2);
}
