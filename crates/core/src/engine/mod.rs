//! 세션, 저장소, 백엔드, 작업 대기열을 묶는다. 스레드 규칙은 docs/03-architecture.md §3에 있다.

mod audio;
mod jobs;
mod progress;
mod providers;
#[cfg(test)]
mod tests;

pub use progress::{ActiveJob, QueueProgress, StageProgress};

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::{
    backend::{
        AudioFormat, BackendError, BackendResult, Cancel, LiveTranscriber, SttEvent, SttOptions,
        server::ServerInfo, tinyasr::TinyAsr,
    },
    backup::{self, BackupError, ImportMode, ImportReport},
    device::DeviceStatus,
    model::{Backend, ChatMessage, Conversation, Segment, Source, new_id},
    path_rule::{self, PathRuleError, PathRuleKind},
    platform::{OnDevice, SecretStore, VaultFolder},
    protocol::{ButtonEvent, Codec, parse_audio, parse_button, parse_storage_list},
    recording::DurationCache,
    replacements::{self, CorrectionSuggestion, ReplacementRule},
    ring::{self, Ring},
    sdcard::{Pending, SdError, Step, Transfer},
    session::{Effect, Haptic, Link, Notice, SILENCE_MS, Session, State},
    settings::{DEFAULT_SERVER_ID, SecretKey, Settings, server_token_key},
    store::{self, Recording, Store, StoreError},
    vault,
};
use audio::AudioPath;

pub(crate) const TRANSCRIBE: &str = "transcribe";
pub(crate) const SUMMARIZE: &str = "summarize";
pub(crate) const NOTE: &str = vault::JOB_KIND;

/// 보존된 원음 스트림과 벽시계 사이의 앵커 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedAudioAnchor {
    pub stream_ms: i64,
    pub wall_ms: i64,
}

/// 대화의 보존 원음 메타데이터(재생 가능 파일 경로·실제 길이·타임라인 앵커).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedAudioInfo {
    pub path: PathBuf,
    pub duration_ms: Option<i64>,
    pub started_at_ms: Option<i64>,
    pub anchors: Vec<RetainedAudioAnchor>,
    pub total_samples: u64,
}

/// 무엇이 바뀌었는지만 알린다. 내용은 화면이 다시 읽는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topic {
    Session,
    Conversations,
    Memories,
    /// 리마인더 예약도 이때 태스크 목록에서 다시 맞춘다.
    Tasks,
    Chat,
    Jobs,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Changed(Topic),
    Haptic(Haptic),
    Notice(Notice),
    /// 버튼이 눌렸다. 플랫폼이 서비스를 띄우고 `start`를 부른다.
    StartRequested,
    /// 녹음 시작/중단(일시 중지 토글)이 요청됐다.
    ToggleRecordingRequested,
    /// 녹음이 시작되지 못했다.
    StartFailed(BackendError),
    /// 전사가 멈췄다. 녹음은 이어지고 오디오는 나중에 전사한다.
    TranscriberFailed(BackendError),
    Thinking(String),
    Answer {
        question: String,
        answer: String,
    },
    AnswerFailed(BackendError),
    /// 저장하지 못했다. 저장 공간이 없을 때가 대부분이다.
    StorageFailed,
    /// 저장소 데이터 특성에 쓸 명령.
    SdCommand(Vec<u8>),
    /// 다 옮겼으니 지우라는 명령. 쓰고 나서 `sd_cleared`를 부른다.
    SdClear(Vec<u8>),
    SdProgress(f32),
    SdDone,
    SdFailed(SdError),
}

pub struct Platform {
    pub secrets: Box<dyn SecretStore>,
    pub vault: Box<dyn VaultFolder>,
    pub on_device: Box<dyn OnDevice>,
    /// 바로 돌아와야 한다. 안에서 엔진을 부르지 않는다.
    pub listener: Box<dyn Fn(Event) + Send + Sync>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub state: State,
    pub link: Link,
    pub source: Source,
    pub conversation_id: String,
    pub segments: Vec<Segment>,
    pub partial: String,
    /// 이 세션에서 BLE 패킷 번호가 건너뛴 횟수.
    pub packet_gaps: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Backend(#[from] BackendError),
    #[error("a session is already running")]
    Busy,
    /// 기기의 코덱을 모르거나 전사할 수 없다. 추측하면 잡음이 전사로 바뀐다.
    #[error("unsupported codec")]
    UnsupportedCodec,
    #[error("nothing to transfer")]
    NothingPending,
    #[error("the engine has stopped")]
    Stopped,
}

enum Msg {
    Start(Source, AudioFormat, Sender<bool>),
    Stop,
    SetPaused(bool),
    SaveNow(Sender<bool>),
    Button(Vec<u8>),
    Audio(Vec<u8>, i64),
    Opened(u64, BackendResult<Box<dyn LiveTranscriber>>),
    /// 1순위 활성 서버는 없지만 Fallback이 있어 실시간 연결 없이 스풀링만 한다.
    SpoolOnly(u64, BackendError),
    Stt(u64, SttEvent),
    Answered,
    Transcribed(Recording, Vec<Segment>, Backend, Sender<store::Result<()>>),
    TestStart(AudioFormat),
    TestStop(Sender<Vec<i16>>),
    SdStart(Pending, Sender<io::Result<()>>),
    SdPacket(Vec<u8>),
    SdDisconnected,
    SdCancel,
    SdCleared(bool),
    Shutdown,
}

/// `TinyASR` 등 코어 내장 온디바이스 STT의 파일 전사 완료 직후 플랫폼이 공용 화자 구분을 실행하는 훅.
pub type PostDiarizer = Arc<
    dyn Fn(
            &crate::recording::RecordingFile,
            &str,
            &[crate::model::Segment],
            &Cancel,
        ) -> Vec<crate::diarization::SpeakerTurn>
        + Send
        + Sync,
>;

/// 플랫폼, 저장소, 작업 스레드가 함께 보는 것.
pub(crate) struct Shared {
    store: Mutex<Store>,
    platform: Platform,
    recordings: PathBuf,
    snapshot: Mutex<Snapshot>,
    progress: progress::Tracker,
    durations: Mutex<DurationCache>,
    /// 대기열이 바뀔 때마다 오른다. 작업 스레드가 놓친 신호 없이 잠든다.
    wake: (Mutex<u64>, Condvar),
    shutdown: Cancel,
    tinyasr: TinyAsr,
    post_diarizer: Mutex<Option<PostDiarizer>>,
    replacements: Mutex<Arc<Vec<ReplacementRule>>>,
}

pub struct Engine {
    shared: Arc<Shared>,
    tx: Sender<Msg>,
    threads: Mutex<Vec<thread::JoinHandle<()>>>,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// 잠금을 쥔 채 패닉한 스레드가 있어도 SQLite 트랜잭션은 되돌려져 있으므로 이어서 쓴다.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub(crate) fn store(&self) -> MutexGuard<'_, Store> {
        lock(&self.store)
    }

    pub(crate) fn emit(&self, event: Event) {
        (self.platform.listener)(event);
    }

    pub(crate) fn changed(&self, topics: &[Topic]) {
        for topic in topics {
            self.emit(Event::Changed(*topic));
        }
    }

    /// 새 작업이 있다고 작업 스레드를 깨운다.
    pub(crate) fn wake(&self) {
        *lock(&self.wake.0) += 1;
        self.wake.1.notify_all();
    }

    pub(crate) fn replacements(&self) -> Arc<Vec<ReplacementRule>> {
        lock(&self.replacements).clone()
    }

    pub(crate) fn set_replacements(&self, rules: &[ReplacementRule]) {
        *lock(&self.replacements) = Arc::new(rules.to_vec());
        self.tinyasr
            .set_replacement_hints(replacements::replacement_hints(rules));
    }
}

/// 진행 중인 대화가 어디서 왔는지. 앱이 죽은 뒤 되살릴 때 쓴다.
#[derive(Serialize, Deserialize)]
struct LiveOrigin {
    source: String,
    stt: Backend,
}

impl Engine {
    /// `dir`은 앱 전용 폴더다. 지난 실행이 마치지 못한 대화와 녹음을 이어받는다.
    pub fn open(dir: &Path, platform: Platform) -> Result<Self, EngineError> {
        let recordings = dir.join("recordings");
        fs::create_dir_all(&recordings)?;
        let mut store = Store::open(&dir.join(store::FILE_NAME))?;
        recover(&mut store, &recordings)?;
        // 구 단일 server_url + server_token을 읽은 직후 토큰을 무손실 복사한다.
        let mut tinyasr_threads = 0;
        let mut initial_replacements = Vec::new();
        if let Ok(settings) = Settings::load(&store) {
            tinyasr_threads = settings.tinyasr_threads;
            initial_replacements = settings.replacements.clone();
            if settings.servers.iter().any(|s| s.id == DEFAULT_SERVER_ID)
                && let Err(e) = providers::migrate_legacy_server_token(platform.secrets.as_ref())
            {
                log::warn!("task=settings.migrate_token result=failed error={e}");
            }
        }

        let session = Session::default();
        let shared = Arc::new(Shared {
            store: Mutex::new(store),
            platform,
            recordings,
            snapshot: Mutex::new(snapshot(&session, "", 0)),
            progress: progress::Tracker::default(),
            durations: Mutex::new(DurationCache::default()),
            wake: (Mutex::new(0), Condvar::new()),
            shutdown: Cancel::default(),
            tinyasr: TinyAsr::default(),
            post_diarizer: Mutex::new(None),
            replacements: Mutex::new(Arc::new(initial_replacements.clone())),
        });
        shared.tinyasr.set_threads(tinyasr_threads);
        shared
            .tinyasr
            .set_replacement_hints(replacements::replacement_hints(&initial_replacements));
        let (tx, rx) = mpsc::channel();
        let mut threads = Vec::new();
        for kind in [TRANSCRIBE, SUMMARIZE, NOTE] {
            let (shared, tx) = (shared.clone(), tx.clone());
            threads.push(
                thread::Builder::new()
                    .name(kind.into())
                    .spawn(move || jobs::run(&shared, &tx, kind))?,
            );
        }
        let core = Core::new(shared.clone(), tx.clone(), session);
        threads.push(
            thread::Builder::new()
                .name("engine".into())
                .spawn(move || core.run(&rx))?,
        );
        Ok(Self {
            shared,
            tx,
            threads: Mutex::new(threads),
        })
    }

    fn send(&self, msg: Msg) {
        // 엔진 스레드는 `Shutdown` 뒤에만 없다.
        let _ = self.tx.send(msg);
    }

    fn request<T>(&self, msg: impl FnOnce(Sender<T>) -> Msg) -> Result<T, EngineError> {
        let (tx, rx) = mpsc::channel();
        self.send(msg(tx));
        rx.recv().map_err(|_| EngineError::Stopped)
    }

    // --- 세션 -----------------------------------------------------------------

    /// `codec_id`는 기기의 코덱 특성 값이다. 폰 마이크면 보지 않는다.
    /// 전사기를 여는 동안 돌아오고, 실패하면 `StartFailed`가 온다.
    pub fn start(&self, source: Source, codec_id: Option<u8>) -> Result<(), EngineError> {
        let format = match source {
            Source::PhoneMic => AudioFormat::Pcm16,
            _ => match codec_id.and_then(Codec::from_id) {
                Some(codec) if codec.is_opus() => AudioFormat::Opus,
                _ => return Err(EngineError::UnsupportedCodec),
            },
        };
        if self.request(|reply| Msg::Start(source, format, reply))? {
            Ok(())
        } else {
            Err(EngineError::Busy)
        }
    }

    pub fn stop(&self) {
        self.send(Msg::Stop);
    }

    /// 저장할 조각이 없으면 `false`.
    pub fn save_now(&self) -> Result<bool, EngineError> {
        self.request(Msg::SaveNow)
    }

    pub fn snapshot(&self) -> Snapshot {
        lock(&self.shared.snapshot).clone()
    }

    /// 버튼 특성의 알림 그대로.
    pub fn button(&self, raw: &[u8]) {
        self.send(Msg::Button(raw.to_vec()));
    }

    /// 오디오 특성의 알림 그대로.
    pub fn audio_packet(&self, raw: &[u8]) {
        self.send(Msg::Audio(raw.to_vec(), now_ms()));
    }

    /// 폰 마이크의 16 kHz 모노 PCM16.
    pub fn mic_pcm(&self, pcm: &[u8]) {
        self.send(Msg::Audio(pcm.to_vec(), now_ms()));
    }

    /// 오디오 시험: 멈출 때까지 들어온 소리를 전사하지 않고 모은다(최대 30초).
    pub fn audio_test_start(&self, source: Source) {
        self.send(Msg::TestStart(match source {
            Source::PhoneMic => AudioFormat::Pcm16,
            _ => AudioFormat::Opus,
        }));
    }

    pub fn audio_test_stop(&self) -> Result<Vec<i16>, EngineError> {
        self.request(Msg::TestStop)
    }

    // --- 질문 -----------------------------------------------------------------

    /// 화면에서 보낸 질문. 답은 채팅에 저장되고 `Answer`로 알린다.
    pub fn ask(&self, question: &str) -> Result<(), EngineError> {
        save_chat(&self.shared, question, true)?;
        let (shared, question) = (self.shared.clone(), question.to_owned());
        thread::spawn(move || jobs::answer(&shared, &question));
        Ok(())
    }

    // --- 데이터 ---------------------------------------------------------------

    /// 화면이 읽고 고친다. 안에서 네트워크나 플랫폼을 부르지 않는다.
    pub fn with_store<T>(
        &self,
        f: impl FnOnce(&mut Store) -> store::Result<T>,
    ) -> store::Result<T> {
        f(&mut self.shared.store())
    }

    /// 화면에서 고친 뒤 무엇이 바뀌었는지 알린다.
    pub fn edit<T>(
        &self,
        topic: Topic,
        f: impl FnOnce(&mut Store) -> store::Result<T>,
    ) -> store::Result<T> {
        let result = f(&mut self.shared.store())?;
        self.shared.changed(&[topic]);
        Ok(result)
    }

    pub fn secrets(&self) -> &dyn SecretStore {
        self.shared.platform.secrets.as_ref()
    }

    /// 대화와 아직 전사하지 않은 녹음을 지운다. 노트는 남긴다.
    pub fn delete_conversation(&self, id: &str) -> store::Result<()> {
        let retained = self.shared.store().transaction(|s| {
            let mut recordings = s.recordings()?;
            recordings.retain(|r| r.conversation_id == id);
            for recording in &recordings {
                s.delete_recording(&recording.id)?;
            }
            let retained_rel = s
                .get::<Option<String>>(&format!("retained_audio:{id}"))?
                .flatten();
            let _ = s.delete(&format!("retained_audio:{id}"));
            let _ = s.delete(&format!("retained_audio_anchors:{id}"));
            let conversation = s.conversation(id)?;
            s.delete_conversation(id)?;
            if let Some(c) = conversation {
                vault::refresh_day(s, c.created_at, &TimeZone::system(), now_ms())?;
            }
            Ok((recordings, retained_rel))
        })?;
        for recording in retained.0 {
            remove_file(&self.shared.recordings.join(&recording.path));
        }
        if let Some(rel) = retained.1
            && let Some(name) = Path::new(&rel).file_name()
            && rel == name.to_string_lossy()
        {
            remove_file(&self.shared.recordings.join(name));
        }
        for ext in ["wav", "opus", "m4a", "caf", "flac", "mp3"] {
            remove_file(&self.shared.recordings.join(format!("{id}.{ext}")));
        }
        self.shared.changed(&[Topic::Conversations]);
        self.jobs_changed();
        Ok(())
    }

    /// 아직 전사하지 않은 녹음 하나를 지운다. 되돌릴 수 없다.
    pub fn delete_recording(&self, id: &str) -> store::Result<()> {
        let recording = self.shared.store().transaction(|s| {
            let recording = s.recordings()?.into_iter().find(|r| r.id == id);
            s.delete_recording(id)?;
            Ok(recording)
        })?;
        if let Some(recording) = recording {
            remove_file(&self.shared.recordings.join(&recording.path));
        }
        self.shared.changed(&[Topic::Jobs]);
        Ok(())
    }

    /// 제목과 요약을 고치고 노트를 다시 쓴다.
    pub fn edit_conversation(&self, id: &str, title: &str, summary: &str) -> store::Result<()> {
        self.shared.store().transaction(|s| {
            s.edit_conversation(id, title, summary)?;
            // 지워진 대화의 작업은 작업 스레드가 그냥 끝낸다.
            if !Settings::load(s)?.vault_folder.is_empty() {
                s.put_job(NOTE, id, "", now_ms())?;
            }
            Ok(())
        })?;
        self.shared.changed(&[Topic::Conversations]);
        self.jobs_changed();
        Ok(())
    }

    /// 토막 표시를 바꾸고 노트를 맞춘다. 거짓이면 다시 요약해도 토막이 되지 않는다.
    pub fn set_fragment(&self, id: &str, fragment: bool) -> store::Result<()> {
        self.shared.store().transaction(|s| {
            s.set_fragment(id, fragment)?;
            if !Settings::load(s)?.vault_folder.is_empty() {
                s.put_job(NOTE, id, "", now_ms())?;
            }
            Ok(())
        })?;
        self.shared.changed(&[Topic::Conversations]);
        self.jobs_changed();
        Ok(())
    }

    /// 지금 설정으로 다시 요약한다. 고친 제목과 요약도 새 결과로 바뀐다.
    pub fn reprocess(&self, id: &str) -> store::Result<()> {
        self.shared.store().transaction(|s| {
            s.allow_new_summary(id)?;
            s.put_job(SUMMARIZE, id, "", now_ms())
        })?;
        self.jobs_changed();
        Ok(())
    }

    /// 기존 대화의 전사 조각에 현재 교정 규칙을 다시 적용한다. 바뀐 조각 수를 돌려준다.
    pub fn apply_replacements_to_conversation(&self, id: &str) -> Result<usize, EngineError> {
        let (changed, queued_note) = self.shared.store().transaction(|s| {
            let settings = Settings::load(s)?;
            let Some(mut conversation) = s.conversation(id)? else {
                return Ok((0, false));
            };
            let changed =
                replacements::apply_to_segments(&mut conversation.segments, &settings.replacements);
            let mut queued_note = false;
            if changed > 0 {
                s.save_conversation(&conversation)?;
                if !settings.vault_folder.is_empty() {
                    s.put_job(NOTE, id, "", now_ms())?;
                    queued_note = true;
                }
            }
            Ok((changed, queued_note))
        })?;
        if changed > 0 {
            self.shared.changed(&[Topic::Conversations]);
            if queued_note {
                self.jobs_changed();
            }
        }
        Ok(changed)
    }

    // --- 마커, 전사 편집, 화자 이름/병합, 캘린더 범위, 분할/병합, 음성 프로필 ---

    pub fn add_marker(
        &self,
        conversation_id: &str,
        at_ms: i64,
        kind: crate::model::MarkerKind,
        note: &str,
    ) -> store::Result<crate::model::Marker> {
        let marker =
            self.shared
                .store()
                .add_marker(conversation_id, at_ms, kind, note, now_ms())?;
        self.shared.changed(&[Topic::Conversations]);
        Ok(marker)
    }

    pub fn markers_for(&self, conversation_id: &str) -> store::Result<Vec<crate::model::Marker>> {
        self.shared.store().markers_for(conversation_id)
    }

    pub fn update_marker(
        &self,
        id: i64,
        kind: crate::model::MarkerKind,
        note: &str,
    ) -> store::Result<bool> {
        let ok = self.shared.store().update_marker(id, kind, note)?;
        if ok {
            self.shared.changed(&[Topic::Conversations]);
        }
        Ok(ok)
    }

    pub fn delete_marker(&self, id: i64) -> store::Result<bool> {
        let ok = self.shared.store().delete_marker(id)?;
        if ok {
            self.shared.changed(&[Topic::Conversations]);
        }
        Ok(ok)
    }

    pub fn edit_segment_text(
        &self,
        conversation_id: &str,
        index: usize,
        new_text: &str,
    ) -> store::Result<bool> {
        let (ok, queued) = self.shared.store().transaction(|s| {
            let ok = s.edit_segment_text(conversation_id, index, new_text)?;
            let mut queued = false;
            if ok && !Settings::load(s)?.vault_folder.is_empty() {
                s.put_job(NOTE, conversation_id, "", now_ms())?;
                queued = true;
            }
            Ok((ok, queued))
        })?;
        if ok {
            self.shared.changed(&[Topic::Conversations]);
            if queued {
                self.jobs_changed();
            }
        }
        Ok(ok)
    }

    pub fn restore_segment_raw_text(
        &self,
        conversation_id: &str,
        index: usize,
    ) -> store::Result<bool> {
        let (ok, queued) = self.shared.store().transaction(|s| {
            let ok = s.restore_segment_raw_text(conversation_id, index)?;
            let mut queued = false;
            if ok && !Settings::load(s)?.vault_folder.is_empty() {
                s.put_job(NOTE, conversation_id, "", now_ms())?;
                queued = true;
            }
            Ok((ok, queued))
        })?;
        if ok {
            self.shared.changed(&[Topic::Conversations]);
            if queued {
                self.jobs_changed();
            }
        }
        Ok(ok)
    }

    pub fn rename_speaker(
        &self,
        conversation_id: &str,
        speaker_id: i64,
        name: &str,
    ) -> store::Result<bool> {
        let (ok, queued) = self.shared.store().transaction(|s| {
            let ok = s.rename_speaker(conversation_id, speaker_id, name)?;
            let mut queued = false;
            if ok && !Settings::load(s)?.vault_folder.is_empty() {
                s.put_job(NOTE, conversation_id, "", now_ms())?;
                queued = true;
            }
            Ok((ok, queued))
        })?;
        if ok {
            self.shared.changed(&[Topic::Conversations]);
            if queued {
                self.jobs_changed();
            }
        }
        Ok(ok)
    }

    pub fn merge_speakers(
        &self,
        conversation_id: &str,
        from_id: i64,
        into_id: i64,
    ) -> store::Result<usize> {
        let (changed, queued) = self.shared.store().transaction(|s| {
            let changed = s.merge_speakers(conversation_id, from_id, into_id)?;
            let mut queued = false;
            if changed > 0 && !Settings::load(s)?.vault_folder.is_empty() {
                s.put_job(NOTE, conversation_id, "", now_ms())?;
                queued = true;
            }
            Ok((changed, queued))
        })?;
        if changed > 0 {
            self.shared.changed(&[Topic::Conversations]);
            if queued {
                self.jobs_changed();
            }
        }
        Ok(changed)
    }

    /// 실시간 녹음 종료 후 전체 오디오 화자 구분 결과(`turns`)를 저장된 대화 조각에 겹침 매핑하고
    /// 비연속 화자 ID를 `0, 1, 2, …`(표시 `화자 1, 2, …`)로 재정렬해 저장한다.
    /// `is_user == true` 조각은 그대로 보존한다.
    pub fn apply_speaker_turns(
        &self,
        conversation_id: &str,
        turns: &[crate::diarization::SpeakerTurn],
    ) -> store::Result<usize> {
        if turns.is_empty() {
            return Ok(0);
        }
        let (changed, saved, queued) = self.shared.store().transaction(|s| {
            let Some(mut conv) = s.conversation(conversation_id)? else {
                return Ok((0, false, false));
            };
            if conv.segments.is_empty() {
                return Ok((0, false, false));
            }
            let original_ids: Vec<i64> = conv.segments.iter().map(|seg| seg.speaker_id).collect();
            // `turns`는 항상 `wall_ms` 기준이므로 절대 시각(`start_at`/`end_at`)을 가진 비-사용자 조각에만 매핑한다.
            // 기존 미매칭/상대시각/사용자 화자 ID와 충돌하지 않도록 오프셋 후 최종 압축한다.
            let abs_indices: Vec<usize> = conv
                .segments
                .iter()
                .enumerate()
                .filter_map(|(i, seg)| {
                    (!seg.is_user && seg.start_at.is_some() && seg.end_at.is_some()).then_some(i)
                })
                .collect();
            if !abs_indices.is_empty() {
                let max_existing = conv
                    .segments
                    .iter()
                    .map(|s| s.speaker_id)
                    .max()
                    .unwrap_or(0)
                    .max(0);
                let offset = max_existing.saturating_add(1);
                let offset_turns: Vec<crate::diarization::SpeakerTurn> = turns
                    .iter()
                    .map(|t| crate::diarization::SpeakerTurn {
                        start_ms: t.start_ms,
                        end_ms: t.end_ms,
                        speaker_id: t.speaker_id.max(0).saturating_add(offset),
                    })
                    .collect();
                let mut abs_target: Vec<crate::model::Segment> = abs_indices
                    .iter()
                    .map(|&i| conv.segments[i].clone())
                    .collect();
                crate::diarization::assign_speakers_by_overlap(&mut abs_target, &offset_turns);
                for (&i, seg) in abs_indices.iter().zip(abs_target) {
                    conv.segments[i].speaker_id = seg.speaker_id;
                }
            }
            crate::diarization::compact_segment_speakers(&mut conv.segments);
            let remapped_names = crate::diarization::remap_speaker_names_by_segments(
                &original_ids,
                &conv.segments,
                &conv.speaker_names,
            );
            let names_changed = remapped_names != conv.speaker_names;
            conv.speaker_names = remapped_names;
            let changed = conv
                .segments
                .iter()
                .zip(original_ids.iter())
                .filter(|(seg, orig)| seg.speaker_id != **orig)
                .count();
            if changed == 0 && !names_changed {
                return Ok((0, false, false));
            }
            s.save_conversation(&conv)?;
            let mut queued = false;
            if !Settings::load(s)?.vault_folder.is_empty() {
                s.put_job(NOTE, conversation_id, "", now_ms())?;
                queued = true;
            }
            Ok((changed, true, queued))
        })?;
        if saved {
            self.shared.changed(&[Topic::Conversations]);
            if queued {
                self.jobs_changed();
            }
        }
        Ok(changed)
    }

    pub fn conversations_in_range(
        &self,
        from_ms: i64,
        until_ms: i64,
    ) -> store::Result<Vec<crate::model::ConversationSummary>> {
        self.shared
            .store()
            .conversations_in_range(from_ms, until_ms)
    }

    pub fn daily_conversation_stats(
        &self,
        from_ms: i64,
        until_ms: i64,
        tz_offset_minutes: i32,
    ) -> store::Result<Vec<crate::model::DayBucket>> {
        self.shared
            .store()
            .daily_conversation_stats(from_ms, until_ms, tz_offset_minutes)
    }

    pub fn format_transcript_for_copy(
        &self,
        conversation_id: &str,
        preset: crate::transcript_format::CopyPreset,
        options: crate::transcript_format::CopyOptions,
        tz_offset_minutes: i32,
    ) -> store::Result<String> {
        let store = self.shared.store();
        let Some(conv) = store.conversation(conversation_id)? else {
            return Ok(String::new());
        };
        let markers = store.markers_for(conversation_id)?;
        Ok(crate::transcript_format::format_transcript_for_copy(
            &conv,
            &markers,
            preset,
            options,
            tz_offset_minutes,
        ))
    }

    pub fn split_conversation(&self, id: &str, at_ms: i64) -> store::Result<Option<String>> {
        let second_id = new_id();
        let ok = self
            .shared
            .store()
            .transaction(|s| s.split_conversation(id, at_ms, &second_id))?;
        if ok {
            self.shared.changed(&[Topic::Conversations]);
            Ok(Some(second_id))
        } else {
            Ok(None)
        }
    }

    pub fn merge_conversations(&self, first_id: &str, second_id: &str) -> store::Result<bool> {
        let ok = self
            .shared
            .store()
            .transaction(|s| s.merge_conversations(first_id, second_id))?;
        if ok {
            self.shared.changed(&[Topic::Conversations]);
        }
        Ok(ok)
    }

    pub fn speaker_profiles(&self) -> store::Result<Vec<crate::diarization::SpeakerProfile>> {
        self.shared.store().speaker_profiles()
    }

    pub fn save_speaker_profile(
        &self,
        profile: &crate::diarization::SpeakerProfile,
    ) -> store::Result<()> {
        self.shared.store().save_speaker_profile(profile)
    }

    pub fn delete_speaker_profile(&self, id: &str) -> store::Result<bool> {
        self.shared.store().delete_speaker_profile(id)
    }

    pub fn delete_all_speaker_profiles(&self) -> store::Result<usize> {
        self.shared.store().delete_all_speaker_profiles()
    }

    /// 16 kHz 모노 PCM16 WAV 파일을 내부 녹음 파일(`.rec`)로 스트리밍 복사하고 전사 대기열에 넣는다.
    /// 진행 중인 실시간 세션과 충돌하지 않고 기존 재시도·폴백·보관 정책 파이프라인을 그대로 탄다.
    pub fn import_audio_wav(&self, path: &Path, started_at: i64) -> Result<String, EngineError> {
        use std::io::{Read, Seek, SeekFrom};

        let Some(info) = crate::audio::read_wav_info(path) else {
            return Err(EngineError::UnsupportedCodec);
        };
        if info.sample_rate != crate::audio::SAMPLE_RATE
            || info.channels != 1
            || info.bits_per_sample != 16
            || info.data_len < 2
        {
            return Err(EngineError::UnsupportedCodec);
        }
        let aligned_len = info.data_len & !1;
        let mut reader = io::BufReader::new(fs::File::open(path)?);
        reader.seek(SeekFrom::Start(info.data_offset))?;

        let recording_id = new_id();
        let conversation_id = new_id();
        let rel_path = format!("{recording_id}.rec");
        let dst = self.shared.recordings.join(&rel_path);
        fs::create_dir_all(&self.shared.recordings)?;

        let copy_result = (|| -> io::Result<u64> {
            let mut writer = crate::recording::RecordingWriter::create(&dst)?;
            let mut remaining = aligned_len;
            let mut buf = [0u8; 6_400];
            let mut written = 0u64;
            while remaining >= 2 {
                let want = (buf.len() as u64).min(remaining) as usize & !1;
                let n = reader.read(&mut buf[..want])?;
                if n < 2 {
                    break;
                }
                let frame_len = n & !1;
                writer.write(&buf[..frame_len])?;
                remaining -= frame_len as u64;
                written += frame_len as u64;
            }
            writer.finish()?;
            Ok(written)
        })();

        match copy_result {
            Ok(written) if written >= 2 => {}
            Ok(_) => {
                remove_file(&dst);
                return Err(EngineError::UnsupportedCodec);
            }
            Err(e) => {
                remove_file(&dst);
                return Err(EngineError::Io(e));
            }
        }

        let recording = Recording {
            id: recording_id.clone(),
            conversation_id,
            path: rel_path,
            codec: AudioFormat::Pcm16.as_str().into(),
            source: Source::PhoneMic,
            started_at,
        };
        if let Err(e) = self.shared.store().transaction(|s| {
            s.save_recording(&recording)?;
            s.put_job(TRANSCRIBE, &recording_id, "", now_ms())
        }) {
            remove_file(&dst);
            return Err(EngineError::Store(e));
        }
        self.shared.changed(&[Topic::Jobs]);
        self.shared.wake();
        Ok(recording_id)
    }

    /// 요약이 제안한 전사 교정 후보 목록.
    pub fn correction_suggestions(&self, id: &str) -> store::Result<Vec<CorrectionSuggestion>> {
        Ok(self
            .shared
            .store()
            .get(&replacements::suggestions_key(id))?
            .unwrap_or_default())
    }

    /// 교정 제안을 규칙에 추가 저장하고 해당 대화에 즉시 재적용한 뒤 제안을 제거한다.
    pub fn accept_correction_suggestion(
        &self,
        id: &str,
        from: &str,
        to: &str,
    ) -> Result<usize, EngineError> {
        let from_trimmed = from.trim();
        let to_trimmed = to.trim();
        let (saved_rules, changed) = self.shared.store().transaction(|s| {
            let old = Settings::load(s)?;
            let mut next = old.clone();
            if !from_trimmed.is_empty() && !to_trimmed.is_empty() {
                next.replacements.push(ReplacementRule {
                    from: from_trimmed.to_owned(),
                    to: to_trimmed.to_owned(),
                    ignore_case: true,
                });
            }
            let saved = next.normalized(Some(&old));
            next.save(s)?;

            let mut changed = 0;
            if let Some(mut conversation) = s.conversation(id)? {
                changed = replacements::apply_to_segments(
                    &mut conversation.segments,
                    &saved.replacements,
                );
                if changed > 0 {
                    s.save_conversation(&conversation)?;
                    if !saved.vault_folder.is_empty() {
                        s.put_job(NOTE, id, "", now_ms())?;
                    }
                }
            }

            let key = replacements::suggestions_key(id);
            let target = from_trimmed.to_lowercase();
            if let Some(mut suggestions) = s.get::<Vec<CorrectionSuggestion>>(&key)? {
                suggestions.retain(|item| item.from.trim().to_lowercase() != target);
                if suggestions.is_empty() {
                    s.delete(&key)?;
                } else {
                    s.put(&key, &suggestions)?;
                }
            }
            Ok((saved.replacements, changed))
        })?;
        self.shared.set_replacements(&saved_rules);
        self.shared.changed(&[Topic::Conversations]);
        self.jobs_changed();
        Ok(changed)
    }

    /// 교정 제안만 제거하고 규칙에는 추가하지 않는다.
    pub fn dismiss_correction_suggestion(&self, id: &str, from: &str) -> store::Result<()> {
        let key = replacements::suggestions_key(id);
        let target = from.trim().to_lowercase();
        let removed = self.shared.store().transaction(|s| {
            let Some(mut suggestions) = s.get::<Vec<CorrectionSuggestion>>(&key)? else {
                return Ok(false);
            };
            let before = suggestions.len();
            suggestions.retain(|item| item.from.trim().to_lowercase() != target);
            if suggestions.is_empty() {
                s.delete(&key)?;
            } else if suggestions.len() != before {
                s.put(&key, &suggestions)?;
            }
            Ok(suggestions.len() != before)
        })?;
        if removed {
            self.shared.changed(&[Topic::Conversations]);
        }
        Ok(())
    }

    pub fn export(&self) -> Result<String, BackupError> {
        backup::export(&self.shared.store(), now_ms())
    }

    pub fn import(&self, json: &str, mode: ImportMode) -> Result<ImportReport, BackupError> {
        let report = backup::import(&mut self.shared.store(), json, mode)?;
        self.shared.changed(&[
            Topic::Conversations,
            Topic::Memories,
            Topic::Tasks,
            Topic::Chat,
            Topic::Jobs,
        ]);
        Ok(report)
    }

    // --- 설정과 대기열 --------------------------------------------------------

    pub fn settings(&self) -> store::Result<Settings> {
        Settings::load(&self.shared.store())
    }

    /// 저장한 기기에서 마지막으로 읽은 값.
    pub fn device_status(&self) -> store::Result<Option<DeviceStatus>> {
        DeviceStatus::load(&self.shared.store())
    }

    pub fn save_device_status(&self, status: DeviceStatus) -> store::Result<()> {
        status.save(&self.shared.store())
    }

    /// 저장하고, 멈춘 작업을 새 설정으로 다시 하게 한다.
    /// Markdown 폴더가 바뀌었으면 새 폴더에 전부 쓰고, 경로 규칙이 바뀌었으면 옮긴다. 잘못된 규칙이면
    /// 아무것도 저장하지 않는다.
    pub fn save_settings(&self, settings: &Settings) -> Result<(), EngineError> {
        for (kind, rule) in [
            (PathRuleKind::Conversation, &settings.note_path_rule),
            (PathRuleKind::Daily, &settings.daily_path_rule),
        ] {
            preview_path_rule(kind, rule, "")
                .map_err(|e| BackendError::Permanent(e.to_string()))?;
        }
        crate::settings::validate_custom_headers(&settings.custom_llm_headers)
            .map_err(|e| BackendError::Permanent(format!("invalid custom header: {e}")))?;
        let mut store = self.shared.store();
        let old = Settings::load(&store)?;
        let saved = settings.normalized(Some(&old));
        store.transaction(|s| {
            settings.save(s)?;
            let processing = |s: &Settings| {
                (
                    (
                        s.stt,
                        s.cloud_stt,
                        s.cloud_stt_model.clone(),
                        s.cloud_stt_models.clone(),
                        s.stt_fallbacks.clone(),
                    ),
                    (
                        s.llm,
                        s.cloud_llm,
                        s.cloud_llm_model.clone(),
                        s.cloud_llm_models.clone(),
                        s.llm_fallbacks.clone(),
                    ),
                    (
                        s.custom_llm_url.clone(),
                        s.custom_llm_model.clone(),
                        s.custom_llm_headers.clone(),
                    ),
                    (s.server_url.clone(), s.servers.clone()),
                    (
                        s.on_device_stt_model.clone(),
                        s.tinyasr_threads,
                        s.on_device_llm_model.clone(),
                    ),
                )
            };
            if processing(&old) != processing(&saved) {
                s.release_jobs(now_ms())?;
            }
            // 폴더가 바뀌었으면 아래에서 모두 다시 등록한다.
            let daily = settings.daily_notes
                && (!old.daily_notes || old.daily_path_rule != settings.daily_path_rule);
            if !settings.vault_folder.is_empty()
                && old.vault_folder == settings.vault_folder
                && (daily || old.note_path_rule != settings.note_path_rule)
            {
                vault::queue_all(s, now_ms())?;
            }
            Ok(())
        })?;
        if old.vault_folder != settings.vault_folder {
            // 폴더를 껐으면 작업 스레드가 보고 그냥 지운다.
            vault::prepare_export(&mut store, true, now_ms())?;
            self.shared.progress.reset_note_rate();
        }
        drop(store);
        // 삭제된 서버 프로파일의 토큰도 함께 지운다.
        let new_ids: HashSet<&str> = saved.servers.iter().map(|s| s.id.as_str()).collect();
        for profile in &old.servers {
            if !new_ids.contains(profile.id.as_str()) {
                let key = server_token_key(&profile.id);
                if let Err(e) = self.shared.platform.secrets.set(&key, "") {
                    log::warn!("task=server_token.delete server={} error={e}", profile.id);
                }
                if profile.id == DEFAULT_SERVER_ID
                    && let Err(e) = self
                        .shared
                        .platform
                        .secrets
                        .set(SecretKey::ServerToken.as_str(), "")
                {
                    log::warn!("task=server_token.delete_legacy error={e}");
                }
            }
        }
        let stt_key = |s: &Settings| {
            (
                s.stt,
                s.cloud_stt,
                s.cloud_stt_model.clone(),
                s.cloud_stt_models.clone(),
                s.server_url.clone(),
                s.servers.clone(),
                s.stt_fallbacks.clone(),
                s.on_device_stt_model.clone(),
                s.tinyasr_threads,
            )
        };
        if stt_key(&old) != stt_key(&saved) {
            self.shared.progress.reset_stt_rate();
        }
        self.shared.tinyasr.set_threads(saved.tinyasr_threads);
        self.shared.set_replacements(&saved.replacements);
        let llm_key = |s: &Settings| {
            (
                s.llm,
                s.cloud_llm,
                s.cloud_llm_model.clone(),
                s.cloud_llm_models.clone(),
                s.custom_llm_url.clone(),
                s.custom_llm_model.clone(),
                s.custom_llm_headers.clone(),
                s.server_url.clone(),
                s.servers.clone(),
                s.llm_fallbacks.clone(),
                s.on_device_llm_model.clone(),
            )
        };
        if llm_key(&old) != llm_key(&saved) {
            self.shared.progress.reset_llm_rate();
        }
        if old.recording_paused != saved.recording_paused {
            self.send(Msg::SetPaused(saved.recording_paused));
        }
        self.jobs_changed();
        Ok(())
    }

    /// 모든 대화의 노트를 다시 쓴다. 지운 노트도 다시 만든다.
    pub fn export_notes(&self) -> store::Result<()> {
        vault::prepare_export(&mut self.shared.store(), false, now_ms())?;
        self.jobs_changed();
        Ok(())
    }

    /// 자동 삭제 예외(Pin)로 보호된 대화 ID 목록을 반환한다.
    pub fn pinned_conversation_ids(&self) -> store::Result<Vec<String>> {
        Ok(self
            .shared
            .store()
            .get::<Vec<String>>("pinned_conversations")?
            .unwrap_or_default())
    }

    /// 대화가 오디오 자동 삭제 예외(Pin)로 보호됐는지 확인한다.
    pub fn is_conversation_pinned(&self, id: &str) -> store::Result<bool> {
        Ok(self.pinned_conversation_ids()?.iter().any(|x| x == id))
    }

    /// 대화의 오디오 자동 삭제 예외(Pin) 상태를 저장한다.
    pub fn set_conversation_pinned(&self, id: &str, pinned: bool) -> store::Result<()> {
        let store = self.shared.store();
        let mut ids = store
            .get::<Vec<String>>("pinned_conversations")?
            .unwrap_or_default();
        if pinned {
            if !ids.iter().any(|x| x == id) {
                ids.push(id.to_owned());
            }
        } else {
            ids.retain(|x| x != id);
        }
        store.put("pinned_conversations", &ids)
    }

    /// 보존된 대화 원본 오디오 파일 절대 경로를 반환한다(재생 가능 파일이 실제 존재할 때만).
    /// 커스텀 컨테이너(`.rec`)는 재생 불가하므로 반환하지 않는다.
    pub fn retained_audio_path(&self, id: &str) -> store::Result<Option<PathBuf>> {
        let rel = self
            .shared
            .store()
            .get::<Option<String>>(&format!("retained_audio:{id}"))?
            .flatten();
        if let Some(rel_name) = rel
            && let Some(name) = Path::new(&rel_name).file_name()
            && rel_name == name.to_string_lossy()
        {
            let full = self.shared.recordings.join(name);
            if full.is_file() && crate::audio::is_playable_audio_path(&full) {
                return Ok(Some(full));
            }
        }
        for ext in ["wav", "opus", "m4a", "caf", "flac", "mp3"] {
            let full = self.shared.recordings.join(format!("{id}.{ext}"));
            if full.is_file() {
                return Ok(Some(full));
            }
        }
        Ok(None)
    }

    /// 보존된 원음 파일의 경로·실제 WAV 길이·타임라인 앵커 정보를 반환한다.
    pub fn retained_audio_info(&self, id: &str) -> store::Result<Option<RetainedAudioInfo>> {
        let Some(path) = self.retained_audio_path(id)? else {
            return Ok(None);
        };
        let sync = self
            .shared
            .store()
            .get::<crate::audio::AudioTimelineSync>(&format!("retained_audio_anchors:{id}"))?
            .unwrap_or_default();
        let duration_ms = crate::audio::wav_duration_ms(&path).or_else(|| {
            (sync.total_samples > 0).then(|| {
                ((u128::from(sync.total_samples) * 1_000) / u128::from(crate::audio::SAMPLE_RATE))
                    as i64
            })
        });
        let anchors: Vec<RetainedAudioAnchor> = sync
            .anchors
            .into_iter()
            .map(|(stream_ms, wall_ms)| RetainedAudioAnchor { stream_ms, wall_ms })
            .collect();
        let started_at_ms = anchors.first().map(|a| a.wall_ms);
        Ok(Some(RetainedAudioInfo {
            path,
            duration_ms,
            started_at_ms,
            anchors,
            total_samples: sync.total_samples,
        }))
    }

    /// 대화에 연결된 보존 원음 파일을 즉시 삭제하고 관련 메타 키를 정리한다.
    pub fn delete_retained_audio(&self, id: &str) -> store::Result<bool> {
        let mut removed = false;
        let rel = self.shared.store().transaction(|s| {
            let rel = s
                .get::<Option<String>>(&format!("retained_audio:{id}"))?
                .flatten();
            let _ = s.delete(&format!("retained_audio:{id}"));
            let _ = s.delete(&format!("retained_audio_anchors:{id}"));
            Ok(rel)
        })?;
        if let Some(rel_name) = rel
            && let Some(name) = Path::new(&rel_name).file_name()
            && rel_name == name.to_string_lossy()
        {
            let full = self.shared.recordings.join(name);
            if full.is_file() && fs::remove_file(&full).is_ok() {
                removed = true;
            }
        }
        for ext in ["wav", "opus", "m4a", "caf", "flac", "mp3"] {
            let full = self.shared.recordings.join(format!("{id}.{ext}"));
            if full.is_file() && fs::remove_file(&full).is_ok() {
                removed = true;
            }
        }
        if removed {
            self.shared.changed(&[Topic::Conversations]);
        }
        Ok(removed)
    }

    /// 외부 수정으로 멈춘 노트 경고 작업을 파일을 건드리지 않고 일괄 정리(건너뛰기)한다.
    pub fn resolve_vault_conflicts_skip(&self) -> store::Result<u32> {
        let store = self.shared.store();
        let mut cleared = 0u32;
        for job in store.jobs()? {
            if job.kind == vault::JOB_KIND
                && job.last_error.as_deref() == Some("note was edited outside the app")
            {
                store.finish_job(&job.id)?;
                cleared += 1;
            }
        }
        drop(store);
        if cleared > 0 {
            self.jobs_changed();
        }
        Ok(cleared)
    }

    /// 외부 수정으로 멈춘 대화 노트 작업을 앱 내용으로 강제 덮어쓰도록 다시 대기열에 넣는다.
    pub fn resolve_vault_conflicts_overwrite(&self) -> store::Result<u32> {
        let now = now_ms();
        let store = self.shared.store();
        let mut queued = 0u32;
        for job in store.jobs()? {
            if job.kind == vault::JOB_KIND
                && job.last_error.as_deref() == Some("note was edited outside the app")
                && vault::day_of(&job.target).is_none()
            {
                store.put_job(vault::JOB_KIND, &job.target, "force", now)?;
                queued += 1;
            }
        }
        drop(store);
        if queued > 0 {
            self.jobs_changed();
        }
        Ok(queued)
    }

    /// 코어 내장 TinyASR 모델 폴더를 설정한다. `None`이면 해제한다.
    pub fn set_tinyasr_dir(&self, path: Option<PathBuf>) {
        self.shared.tinyasr.set_dir(path);
    }

    /// 코어 내장 `TinyASR` 파일 전사 직후 호출할 공용 화자 구분 콜백을 등록한다.
    pub fn set_post_diarizer(&self, callback: Option<PostDiarizer>) {
        *lock(&self.shared.post_diarizer) = callback;
    }

    /// 멈춘 작업을 다시 시작한다. 키를 바꾸거나 모델을 받은 뒤에도 부른다.
    pub fn retry_jobs(&self) -> store::Result<()> {
        self.shared.store().release_jobs(now_ms())?;
        self.jobs_changed();
        Ok(())
    }

    /// 대기열 배치 진행률과 예상 남은 시간 스냅샷.
    pub fn queue_progress(&self) -> store::Result<QueueProgress> {
        let (jobs, recordings) = {
            let store = self.shared.store();
            (store.jobs()?, store.recordings()?)
        };
        let durations = self.recording_durations(&recordings);
        Ok(self.shared.progress.snapshot(&jobs, &durations, now_ms()))
    }

    /// 아직 전사하지 않은 녹음과 캐시된 오디오 길이(ms).
    pub fn recordings_with_duration(&self) -> store::Result<Vec<(Recording, Option<i64>)>> {
        let recordings = self.shared.store().recordings()?;
        let durations = self.recording_durations(&recordings);
        Ok(recordings
            .into_iter()
            .map(|r| {
                let dur = durations.get(&r.id).copied();
                (r, dur)
            })
            .collect())
    }

    fn recording_durations(&self, recordings: &[Recording]) -> HashMap<String, i64> {
        let mut cache = lock(&self.shared.durations);
        let mut live = HashSet::with_capacity(recordings.len());
        let mut out = HashMap::with_capacity(recordings.len());
        for recording in recordings {
            let path = self.shared.recordings.join(&recording.path);
            if let Some(format) = AudioFormat::parse(&recording.codec)
                && let Some(ms) = cache.get(&path, format)
            {
                out.insert(recording.id.clone(), ms);
            }
            live.insert(path);
        }
        cache.retain(&live);
        out
    }

    /// 저장한 주소와 토큰으로 1순위 활성 자체 서버에 닿는지 본다. 화면 스레드에서 부르지 않는다.
    pub fn test_server(&self) -> Result<ServerInfo, EngineError> {
        let settings = self.settings()?;
        Ok(providers::server(&self.shared, &settings)?.info(&self.shared.shutdown)?)
    }

    /// 지정한 프로파일 ID의 자체 서버 1대에 닿는지 본다(Fallback 없음). 화면 스레드에서 부르지 않는다.
    pub fn test_server_profile(&self, id: &str) -> Result<ServerInfo, EngineError> {
        let settings = self.settings()?;
        Ok(providers::server_by_id(&self.shared, &settings, id)?.info(&self.shared.shutdown)?)
    }

    /// 구 `server_token`을 `server_token:default`로 복사한다(성공 전 원본 미삭제).
    pub fn migrate_default_server_token(&self) -> Result<(), crate::platform::PlatformError> {
        let default_key = server_token_key(DEFAULT_SERVER_ID);
        if self
            .shared
            .platform
            .secrets
            .get(&default_key)?
            .is_some_and(|v| !v.trim().is_empty())
        {
            return Ok(());
        }
        if let Some(value) = self
            .shared
            .platform
            .secrets
            .get(SecretKey::ServerToken.as_str())?
            .filter(|v| !v.trim().is_empty())
        {
            self.shared
                .platform
                .secrets
                .set(&default_key, value.trim())?;
        }
        Ok(())
    }

    /// 고른 LLM에 짧은 질문을 보내 키, 주소, 모델이 맞는지 본다. 화면 스레드에서 부르지 않는다.
    pub fn test_llm(&self) -> Result<(), EngineError> {
        Ok(jobs::test_llm(&self.shared, &self.settings()?)?)
    }

    /// 1순위 LLM 설정을 바꾸지 않고 지정한 클라우드 LLM 제공자를 시험한다. 화면 스레드에서 부르지 않는다.
    pub fn test_cloud_llm(&self, provider: crate::settings::CloudLlm) -> Result<(), EngineError> {
        Ok(jobs::test_cloud_llm(
            &self.shared,
            &self.settings()?,
            provider,
        )?)
    }

    /// 1순위 LLM 설정을 바꾸지 않고 현재 선택된 로컬 ACP 에이전트를 시험한다. 화면 스레드에서 부르지 않는다.
    pub fn test_acp_llm(&self) -> Result<(), EngineError> {
        Ok(jobs::test_acp_llm(&self.shared, &self.settings()?)?)
    }

    /// 클라우드 LLM 제공자가 내놓는 모델 목록. `provider`가 `None`이면 현재 선택된 제공자를 쓴다.
    /// 화면 스레드에서 부르지 않는다.
    pub fn list_cloud_llm_models(
        &self,
        provider: Option<crate::settings::CloudLlm>,
    ) -> Result<Vec<String>, EngineError> {
        Ok(providers::list_cloud_llm_models(
            &self.shared,
            &self.settings()?,
            provider,
        )?)
    }

    /// 직접 입력한 LLM 주소가 내놓는 모델 목록. 화면 스레드에서 부르지 않는다.
    pub fn custom_llm_models(&self) -> Result<Vec<String>, EngineError> {
        self.list_cloud_llm_models(Some(crate::settings::CloudLlm::Custom))
    }

    /// 네트워크가 돌아왔다.
    pub fn network_available(&self) -> store::Result<()> {
        self.shared.store().hurry_jobs(now_ms())?;
        self.shared.wake();
        Ok(())
    }

    fn jobs_changed(&self) {
        self.shared.changed(&[Topic::Jobs]);
        self.shared.wake();
    }

    // --- SD 카드 --------------------------------------------------------------

    /// 저장소 제어 특성의 값과 코덱 특성의 값으로 옮길 녹음이 있는지 본다.
    pub fn sd_pending(list: &[u8], codec_id: Option<u8>) -> Result<Pending, EngineError> {
        let codec = codec_id
            .and_then(Codec::from_id)
            .filter(|c| c.is_opus())
            .ok_or(EngineError::UnsupportedCodec)?;
        Pending::from_list(&parse_storage_list(list), codec).ok_or(EngineError::NothingPending)
    }

    /// 저장소 데이터 특성을 구독한 뒤에 부른다. 끊겼던 전송이면 받은 곳부터 잇는다.
    pub fn sd_start(&self, pending: Pending) -> Result<(), EngineError> {
        Ok(self.request(|reply| Msg::SdStart(pending, reply))??)
    }

    pub fn sd_packet(&self, raw: &[u8]) {
        self.send(Msg::SdPacket(raw.to_vec()));
    }

    pub fn sd_disconnected(&self) {
        self.send(Msg::SdDisconnected);
    }

    pub fn sd_cancel(&self) {
        self.send(Msg::SdCancel);
    }

    /// 지우기 명령을 썼는지. 못 썼으면 다음에 같은 데이터를 다시 받지 않고 지우기만 한다.
    pub fn sd_cleared(&self, ok: bool) {
        self.send(Msg::SdCleared(ok));
    }

    /// 하던 일을 멈추고 스레드가 끝나기를 기다린다. 남은 작업은 다음 실행이 잇는다.
    pub fn shutdown(&self) {
        self.shared.shutdown.cancel();
        self.shared.tinyasr.shutdown();
        self.send(Msg::Shutdown);
        self.shared.wake();
        for thread in lock(&self.threads).drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// 틀을 검사하고 지금 시작한 대화가 놓일 경로를 돌려준다. `title`은 예시에 쓸 제목이다.
pub fn preview_path_rule(
    kind: PathRuleKind,
    rule: &str,
    title: &str,
) -> Result<String, PathRuleError> {
    let at = jiff::ZonedDateTime::now().datetime();
    Ok(path_rule::expand(kind, rule, at, title, Some(Source::Omi))? + ".md")
}

fn snapshot(session: &Session, partial: &str, packet_gaps: u64) -> Snapshot {
    Snapshot {
        state: session.state(),
        link: session.link(),
        source: session.source(),
        conversation_id: session.conversation_id().into(),
        segments: session.segments().to_vec(),
        partial: partial.into(),
        packet_gaps,
    }
}

fn remove_file(path: &Path) {
    if let Err(e) = fs::remove_file(path)
        && e.kind() != io::ErrorKind::NotFound
    {
        log::warn!("task=recording.remove result=failed error={}", e.kind());
    }
}

pub(crate) fn save_chat(shared: &Shared, text: &str, is_user: bool) -> store::Result<()> {
    shared.store().save_chat(&ChatMessage {
        id: new_id(),
        conversation_id: None,
        text: text.into(),
        is_user,
        created_at: now_ms(),
    })?;
    shared.changed(&[Topic::Chat]);
    Ok(())
}

/// 지난 실행이 남긴 조각을 대화로 만들고, 전사하지 못한 녹음을 대기열에 넣는다.
fn recover(store: &mut Store, recordings: &Path) -> store::Result<()> {
    let origin: Option<LiveOrigin> = store.get("live")?;
    let (source, stt) = origin.map_or((Source::Omi, Backend::OnDevice), |o| {
        (Source::parse(&o.source).unwrap_or(Source::Omi), o.stt)
    });
    for id in store.live_conversation_ids()? {
        let segments = store.live_segments(&id)?;
        store.transaction(|s| merge_conversation(s, &id, segments, source, stt))?;
        log::info!("task=session.recover result=saved");
    }
    let known = store.recordings()?;
    let jobs = store.jobs()?;
    for recording in &known {
        if !jobs.iter().any(|j| j.target == recording.id) {
            store.put_job(TRANSCRIBE, &recording.id, "", now_ms())?;
        }
    }
    // 노트를 쓰다가 앱이 죽었고 그 작업은 대화와 함께 지워졌을 수 있다. 잘린 파일을 되돌린다.
    for target in store.unfinished_vault_writes()? {
        if !jobs.iter().any(|j| j.kind == NOTE && j.target == target) {
            store.put_job(NOTE, &target, "", now_ms())?;
        }
    }
    // 기록이 없는 `.part`/`.rec` 파일만 받다 만 SD 전송으로 보고 정리한다.
    // 비정상 종료로 남은 `.live-*` 임시 스트리밍 파일도 정리하되,
    // 링 저장소의 것은 기기에 없으므로 받은 데까지 살리고, 보존 원음(`.wav` 등)·복구용 dotfile(`.recovery_session.pcm`, `.pending-*.wav`)은 건드리지 않는다.
    for entry in fs::read_dir(recordings).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with(".live-") || name_str.starts_with(".diarize-ffi-") {
            remove_file(&entry.path());
            continue;
        }
        if name_str.starts_with('.') || known.iter().any(|r| name == *r.path) {
            continue;
        }
        let path = entry.path();
        match ring::orphan(&path) {
            Some(at) => match register_sd(store, recordings, &path, at, None) {
                Ok(()) => log::info!("task=sdcard.recover result=saved"),
                Err(e) => log::error!("task=sdcard.recover result=failed error={e}"),
            },
            None => {
                let is_orphan_transfer = matches!(
                    path.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_lowercase())
                        .as_deref(),
                    Some("part" | "rec")
                );
                if is_orphan_transfer {
                    remove_file(&path);
                }
            }
        }
    }
    Ok(())
}

/// 나중에 전사한 녹음을 실시간과 같은 침묵 기준으로 나눈다. 시각을 모르는 조각은 앞의 말에 붙인다.
fn split_by_silence(mut segments: Vec<Segment>) -> Vec<Vec<Segment>> {
    segments.retain(|s| !s.text.trim().is_empty());
    segments.sort_by_key(|s| s.start_at);
    let mut talks: Vec<Vec<Segment>> = Vec::new();
    for segment in segments {
        match talks.last_mut() {
            Some(talk) if continues(talk, std::slice::from_ref(&segment)) => talk.push(segment),
            _ => talks.push(vec![segment]),
        }
    }
    talks
}

/// 두 말 사이가 침묵 기준보다 가깝거나 겹친다.
fn continues(a: &[Segment], b: &[Segment]) -> bool {
    // 시각순이라 대개 뒤에서 바로 찾는다.
    a.iter().rev().any(|a| {
        b.iter()
            .any(|b| match (a.start_at, a.end_at, b.start_at, b.end_at) {
                (Some(a_start), Some(a_end), Some(b_start), Some(b_end)) => {
                    b_start - a_end < SILENCE_MS && a_start - b_end < SILENCE_MS
                }
                _ => true,
            })
    })
}

/// 조각을 대화에 더하고 요약과 노트를 등록한다. 대화가 없으면 만든다. 앞서 저장하지 못하고 남은 조각도
/// 함께 넣는다. 트랜잭션 안에서 부른다.
fn merge_conversation(
    store: &Store,
    id: &str,
    segments: Vec<Segment>,
    source: Source,
    stt: Backend,
) -> store::Result<()> {
    let mut all = store.live_segments(id)?;
    for segment in segments {
        if !all.contains(&segment) {
            all.push(segment);
        }
    }
    let segments = all;
    store.clear_live_segments(id)?;
    if segments.is_empty() {
        return Ok(());
    }
    let now = now_ms();
    let old = store.conversation(id)?;
    let old_start = old.as_ref().map(|c| c.created_at);
    let mut conversation = old.unwrap_or_else(|| Conversation {
        id: id.into(),
        created_at: i64::MAX,
        title: String::new(),
        summary: String::new(),
        segments: Vec::new(),
        source: Some(source),
        stt_backend: Some(stt),
        llm_backend: None,
        topics: Vec::new(),
        fragment: false,
        speaker_names: Default::default(),
    });
    conversation.segments.extend(segments);
    conversation.segments.sort_by_key(|s| s.start_at);
    // 실시간 재전송·지연 전사 재병합으로 같은 시각·본문 조각이 중복 저장되는 것을 막는다.
    let mut deduped: Vec<Segment> = Vec::with_capacity(conversation.segments.len());
    for seg in conversation.segments.drain(..) {
        let dup = seg.start_at.is_some()
            && deduped.iter().any(|existing| {
                existing.start_at == seg.start_at
                    && existing.end_at == seg.end_at
                    && existing.text == seg.text
            });
        if !dup {
            deduped.push(seg);
        }
    }
    conversation.segments = deduped;
    let first = conversation.segments.iter().find_map(|s| s.start_at);
    conversation.created_at = conversation.created_at.min(first.unwrap_or(now));
    for segment in &mut conversation.segments {
        let seconds = |at: i64| (at - conversation.created_at) as f64 / 1_000.0;
        if let (Some(start), Some(end)) = (segment.start_at, segment.end_at) {
            segment.start = seconds(start);
            segment.end = seconds(end);
        }
    }
    store.save_conversation(&conversation)?;
    // 더해진 말은 아직 판정하지 않았다. 요약이 멈춰 있어도 노트에서 빠지지 않게 한다.
    store.judge_fragment(id, false)?;
    let settings = Settings::load(store)?;
    if settings.llm != Backend::Disabled {
        store.put_job(SUMMARIZE, id, "", now)?;
    }
    if !settings.vault_folder.is_empty() {
        store.put_job(NOTE, id, "", now)?;
    }
    // 늦게 온 녹음이 시작을 전날로 당겼으면 있던 날에서 빠진다. 새 날은 노트를 쓴 뒤에 등록된다.
    if let Some(start) = old_start.filter(|start| *start != conversation.created_at) {
        vault::refresh_day(store, start, &TimeZone::system(), now)?;
    }
    Ok(())
}

// --- 엔진 스레드 --------------------------------------------------------------

struct Core {
    shared: Arc<Shared>,
    tx: Sender<Msg>,
    session: Session,
    audio: AudioPath,
    transcriber: Option<Box<dyn LiveTranscriber>>,
    /// 닫은 전사기가 뒤늦게 보내는 사건을 가려낸다.
    generation: u64,
    stt: Backend,
    partial: String,
    test: Option<Vec<i16>>,
    sd: Option<Transfer>,
    ring: Option<Ring>,
    sd_active: bool,
}

impl Core {
    fn new(shared: Arc<Shared>, tx: Sender<Msg>, session: Session) -> Self {
        let audio = AudioPath::new(shared.recordings.clone());
        Self {
            shared,
            tx,
            session,
            audio,
            transcriber: None,
            generation: 0,
            stt: Backend::OnDevice,
            partial: String::new(),
            test: None,
            sd: None,
            ring: None,
            sd_active: false,
        }
    }

    fn run(mut self, rx: &Receiver<Msg>) {
        loop {
            let sd = match &self.ring {
                Some(ring) => Some(ring.deadline()),
                None => self.sd.as_ref().map(Transfer::deadline),
            }
            .filter(|_| self.sd_active);
            let deadline = [self.session.deadline(), sd].into_iter().flatten().min();
            let msg = match deadline {
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(at) => {
                    let wait = u64::try_from(at - now_ms()).unwrap_or(0);
                    rx.recv_timeout(Duration::from_millis(wait))
                }
            };
            match msg {
                Ok(Msg::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(msg) => self.handle(msg),
                Err(RecvTimeoutError::Timeout) => {}
            }
            let now = now_ms();
            self.session.tick(now);
            if self.sd_active {
                if let Some(ring) = &mut self.ring {
                    let steps = ring.tick(now);
                    self.ring_steps(steps);
                } else if let Some(sd) = &mut self.sd {
                    let step = sd.tick(now);
                    self.sd_step(step);
                }
            }
            self.apply_effects();
        }
        // 조각은 이미 저장돼 있다. 쌓던 오디오만 닫으면 다음 실행이 잇는다.
        let id = self.session.conversation_id().to_owned();
        self.reclaim(&id);
        self.close_spool(&id);
        self.audio.discard_live();
    }

    fn handle(&mut self, msg: Msg) {
        let now = now_ms();
        match msg {
            Msg::Start(source, format, reply) => {
                let started = self.session.start(source);
                if started {
                    self.audio.reset(format);
                }
                let _ = reply.send(started);
            }
            Msg::Stop => self.session.stop(now),
            Msg::SetPaused(paused) => self.session.set_recording_paused(paused),
            Msg::SaveNow(reply) => {
                let _ = reply.send(self.session.save_now());
            }
            Msg::Button(raw) => {
                let Some(event) = parse_button(&raw) else {
                    return;
                };
                if !matches!(event, ButtonEvent::SingleTap | ButtonEvent::DoubleTap) {
                    return;
                }
                let settings = Settings::load(&self.shared.store()).unwrap_or_default();
                self.session.set_recording_paused(settings.recording_paused);
                let action = if event == ButtonEvent::SingleTap {
                    settings.button_single_tap
                } else {
                    settings.button_double_tap
                };
                self.session.button_action(action, now);
            }
            Msg::Audio(raw, at) => self.audio(&raw, at),
            Msg::Opened(generation, result) => self.opened(generation, result, now),
            Msg::SpoolOnly(generation, error) => self.opened_spool_only(generation, error, now),
            Msg::Stt(generation, event) if generation == self.generation => {
                self.stt_event(event, now);
            }
            Msg::Stt(..) => {}
            Msg::Answered => self.session.answered(),
            Msg::Transcribed(recording, segments, stt, reply) => {
                let _ = reply.send(self.transcribed(&recording, segments, stt, now));
            }
            Msg::TestStart(format) => {
                // 세션이 있으면 그 세션의 소리를 모은다.
                if self.session.state() == State::Idle {
                    self.audio.reset(format);
                }
                self.test = Some(Vec::new());
            }
            Msg::TestStop(reply) => {
                let _ = reply.send(self.test.take().unwrap_or_default());
            }
            Msg::SdStart(pending, reply) => {
                let _ = reply.send(self.sd_start(pending, now));
            }
            Msg::SdPacket(raw) => {
                if self.sd_active {
                    if let Some(ring) = &mut self.ring {
                        let steps = ring.packet(&raw, now);
                        self.ring_steps(steps);
                    } else if let Some(sd) = &mut self.sd {
                        let step = sd.packet(&raw, now);
                        self.sd_step(step);
                    }
                }
            }
            Msg::SdDisconnected => {
                self.sd_active = false;
                if let Some(ring) = &mut self.ring {
                    ring.pause();
                }
            }
            Msg::SdCancel => {
                self.sd_active = false;
                if self.ring.is_some() {
                    self.close_ring();
                    let stop = crate::protocol::StorageCommand::Stop.encode();
                    self.shared.emit(Event::SdCommand(stop));
                }
                if let Some(mut sd) = self.sd.take() {
                    sd.discard();
                    let stop = crate::protocol::StorageCommand::Stop.encode();
                    self.shared.emit(Event::SdCommand(stop));
                }
            }
            Msg::SdCleared(ok) => {
                if ok {
                    self.check(|s| s.put(SD_IMPORTED, &None::<(u32, u32)>));
                }
            }
            Msg::Shutdown => {}
        }
    }

    fn apply_effects(&mut self) {
        let mut changed = false;
        let mut closed_live: Option<audio::LiveCapture> = None;
        for effect in self.session.take_effects() {
            match effect {
                Effect::Changed => changed = true,
                Effect::OpenTranscriber => self.open_transcriber(),
                Effect::FinishTranscriber => {
                    if let Some(transcriber) = &mut self.transcriber {
                        transcriber.finish();
                    }
                }
                Effect::CloseTranscriber(id) => {
                    self.generation += 1;
                    self.transcriber = None;
                    // 밀렸거나 답이 없는 전사기를 버릴 때 보낸 오디오까지 버리지 않는다.
                    self.reclaim(&id);
                    self.partial.clear();
                    self.count_usage();
                }
                Effect::KeepSegment(id, segment) => {
                    self.check(|s| s.append_live_segment(&id, &segment));
                }
                Effect::CloseSpool => {
                    // `finish_conversation`은 대화 번호를 바꾸기 전에 이것을 먼저 보낸다.
                    if let Some(id) = self.audio.conversation_id() {
                        self.close_spool(&id);
                    }
                    if let Some(live) = self.audio.take_live()
                        && let Some(prev) = closed_live.replace(live)
                    {
                        self.flush_closed_live(prev);
                    }
                }
                Effect::SaveConversation(id, segments) => {
                    let (source, stt) = (self.session.source(), self.stt);
                    // 실패해도 조각은 `live_segments`에 남아 다음 실행이 다시 저장한다.
                    self.check(|s| {
                        s.transaction(|s| merge_conversation(s, &id, segments, source, stt))
                    });
                    if let Some(live) = closed_live.take_if(|l| l.conversation_id() == id) {
                        self.finalize_live(live);
                    }
                    self.shared.changed(&[Topic::Conversations, Topic::Jobs]);
                    self.shared.wake();
                }
                Effect::Ask(question) => {
                    self.shared.emit(Event::Thinking(question.clone()));
                    let (shared, tx) = (self.shared.clone(), self.tx.clone());
                    thread::spawn(move || {
                        if save_chat(&shared, &question, true).is_err() {
                            shared.emit(Event::StorageFailed);
                        }
                        jobs::answer(&shared, &question);
                        let _ = tx.send(Msg::Answered);
                    });
                }
                Effect::Haptic(haptic) => self.shared.emit(Event::Haptic(haptic)),
                Effect::Notice(notice) => self.shared.emit(Event::Notice(notice)),
                Effect::RequestStart => self.shared.emit(Event::StartRequested),
                Effect::ToggleRecording => self.shared.emit(Event::ToggleRecordingRequested),
                Effect::IdleRecordingReminder { elapsed_ms } => {
                    log::info!("session=manual event=idle_reminder elapsed_ms={elapsed_ms}");
                }
            }
        }
        if let Some(live) = closed_live {
            self.flush_closed_live(live);
        }
        if changed {
            self.publish();
        }
    }

    fn publish(&self) {
        *lock(&self.shared.snapshot) =
            snapshot(&self.session, &self.partial, self.audio.packet_gaps());
        self.shared.changed(&[Topic::Session]);
    }

    /// 저장소 오류는 되돌릴 방법이 없으니 알리기만 한다.
    fn check(&self, f: impl FnOnce(&mut Store) -> store::Result<()>) {
        let result = f(&mut self.shared.store());
        if let Err(e) = result {
            log::error!("task=store result=failed error={e}");
            self.shared.emit(Event::StorageFailed);
        }
    }

    // --- 전사 -----------------------------------------------------------------

    fn open_transcriber(&mut self) {
        self.generation += 1;
        let generation = self.generation;
        let settings = Settings::load(&self.shared.store()).unwrap_or_default();
        self.stt = settings.stt;
        let origin = LiveOrigin {
            source: self.session.source().as_str().into(),
            stt: self.stt,
        };
        self.check(|s| s.put("live", &origin));
        let options = SttOptions {
            input: self.audio.format(),
            language: settings.speech_language.clone(),
            terms: settings.terms.clone(),
        };
        let (shared, tx) = (self.shared.clone(), self.tx.clone());
        // 온디바이스 모델을 여는 데 몇 초가 걸린다. 그동안에도 정지를 받는다.
        thread::spawn(move || {
            let events = tx.clone();
            let sink = Box::new(move |event| {
                let _ = events.send(Msg::Stt(generation, event));
            });
            match providers::stt_live(&shared, &settings) {
                Ok(providers::LiveTarget::Backend(stt)) => {
                    let result = stt.open_live(&options, sink);
                    let _ = tx.send(Msg::Opened(generation, result));
                }
                Ok(providers::LiveTarget::SpoolOnly(error)) => {
                    let _ = tx.send(Msg::SpoolOnly(generation, error));
                }
                Err(e) => {
                    let _ = tx.send(Msg::Opened(generation, Err(e)));
                }
            }
        });
    }

    fn opened_spool_only(&mut self, generation: u64, error: BackendError, now: i64) {
        if generation != self.generation {
            return;
        }
        self.transcriber = None;
        self.session.opened(now);
        self.session.set_link(Link::Down);
        self.shared.emit(Event::TranscriberFailed(error));
    }

    fn opened(
        &mut self,
        generation: u64,
        result: BackendResult<Box<dyn LiveTranscriber>>,
        now: i64,
    ) {
        if generation != self.generation {
            return;
        }
        match result {
            Ok(transcriber) => {
                self.transcriber = Some(transcriber);
                self.session.opened(now);
                self.flush_audio();
            }
            Err(e) => {
                self.audio.discard_pending();
                self.session.open_failed();
                self.shared.emit(Event::StartFailed(e));
            }
        }
    }

    fn stt_event(&mut self, event: SttEvent, now: i64) {
        match event {
            SttEvent::Segment(mut segment) => {
                self.partial.clear();
                if let Some(end) = segment.end_at {
                    self.audio.transcribed_until(end);
                }
                let rules = self.shared.replacements();
                replacements::apply_to_segments(std::slice::from_mut(&mut segment), &rules);
                self.session.segment(segment, now);
            }
            SttEvent::Partial(text) => {
                let rules = self.shared.replacements();
                let text = replacements::apply_replacements(&text, &rules);
                self.session.partial(&text);
                self.partial = text;
                self.publish();
            }
            SttEvent::Ready => {
                self.session.set_link(Link::Ready);
                self.flush_audio();
            }
            SttEvent::Interrupted(reason) => {
                log::warn!("task=stt.live result=interrupted reason={reason}");
                // 온디바이스는 밀렸을 뿐 받은 오디오를 갖고 있다.
                if self.stt != Backend::OnDevice {
                    let id = self.session.conversation_id().to_owned();
                    self.reclaim(&id);
                }
                self.session.set_link(Link::Down);
            }
            SttEvent::Failed(e) => {
                log::warn!("task=stt.live result=failed error={e}");
                self.transcriber = None;
                let id = self.session.conversation_id().to_owned();
                self.reclaim(&id);
                self.session.transcriber_closed();
                self.shared.emit(Event::TranscriberFailed(e));
            }
            SttEvent::Finished => {
                self.audio.all_transcribed();
                self.transcriber = None;
                self.session.transcriber_closed();
            }
        }
    }

    fn audio(&mut self, raw: &[u8], at: i64) {
        // 폰 마이크는 PCM 그대로, 기기는 헤더가 붙은 패킷으로 온다.
        let frame = if self.audio.format() == AudioFormat::Pcm16 {
            raw
        } else {
            let Some(packet) = parse_audio(raw) else {
                return;
            };
            self.audio.note_packet(packet.index);
            packet.payload
        };
        if let Some(test) = &mut self.test {
            self.audio.collect(frame, test);
            return;
        }
        if !self.session.wants_audio() {
            return;
        }
        let at = self.audio.stamp(frame, at);
        if let Err(e) = self
            .audio
            .record_live(frame, self.session.conversation_id(), at)
        {
            log::error!("task=recording.live_write result=failed error={e}");
            self.shared.emit(Event::StorageFailed);
        }
        if self.session.link() == Link::Ready
            && let Some(transcriber) = &mut self.transcriber
        {
            self.audio.feed(transcriber.as_mut(), frame, at);
        } else if let Err(e) = self.audio.keep(
            frame,
            at,
            self.session.conversation_id(),
            self.session.source(),
            &self.shared.store,
        ) {
            log::error!("task=recording.write result=failed error={e}");
            self.shared.emit(Event::StorageFailed);
        }
    }

    /// 전사기가 준비되면 짧은 끊김 동안 모은 오디오를 이어 보낸다. 길었으면 파일로 전사한다.
    fn flush_audio(&mut self) {
        if self.session.link() != Link::Ready {
            return;
        }
        let Some(transcriber) = &mut self.transcriber else {
            return;
        };
        if self.audio.is_spilled() {
            let id = self.session.conversation_id().to_owned();
            self.close_spool(&id);
        } else {
            self.audio.replay(transcriber.as_mut());
        }
    }

    fn reclaim(&mut self, conversation_id: &str) {
        let closed = self
            .audio
            .reclaim(conversation_id, self.session.source(), &self.shared.store);
        self.queue_recording(closed);
    }

    fn close_spool(&mut self, conversation_id: &str) {
        let closed = self
            .audio
            .close(conversation_id, self.session.source(), &self.shared.store);
        self.queue_recording(closed);
    }

    fn flush_closed_live(&self, live: audio::LiveCapture) {
        let has_owner = {
            let store = self.shared.store();
            let id = live.conversation_id();
            store.conversation(id).ok().flatten().is_some()
                || store
                    .recordings()
                    .is_ok_and(|rows| rows.iter().any(|r| r.conversation_id == id))
                || store.live_segments(id).is_ok_and(|segs| !segs.is_empty())
        };
        if has_owner {
            self.finalize_live(live);
        } else {
            live.discard();
        }
    }

    /// 보관 정책·고정(Pin)·기존 `retained_audio:{id}`를 확인한 뒤 임시 `.live-<id>.wav`를
    /// 표준 `<id>.wav`로 원자적 이동하거나 즉시 삭제한다.
    fn finalize_live(&self, live: audio::LiveCapture) {
        let id = live.conversation_id().to_owned();
        if live.data_len() == 0 {
            live.discard();
            return;
        }
        let wav_name = format!("{id}.wav");
        let dst = self.shared.recordings.join(&wav_name);
        let can_keep = |store: &Store| {
            let Ok(existing) = store.get::<Option<String>>(&format!("retained_audio:{id}")) else {
                return false;
            };
            if existing.flatten().is_some() || dst.exists() {
                return false;
            }
            let Ok(settings) = Settings::load(store) else {
                return false;
            };
            let Ok(pinned) = store.get::<Vec<String>>("pinned_conversations") else {
                return false;
            };
            settings.audio_retention != crate::settings::AudioRetention::DeleteAfterTranscribe
                || pinned.unwrap_or_default().iter().any(|p| p == &id)
        };
        if !can_keep(&self.shared.store()) {
            live.discard();
            return;
        }
        let (tmp_path, sync) = match live.finish_wav() {
            Ok(finished) => finished,
            Err(e) => {
                log::warn!("task=recording.live_finish result=failed error={e}");
                return;
            }
        };
        let mut store = self.shared.store();
        if !can_keep(&store) {
            remove_file(&tmp_path);
            return;
        }
        if let Err(e) = fs::rename(&tmp_path, &dst) {
            log::warn!("task=recording.live_rename result=failed error={e}");
            remove_file(&tmp_path);
            return;
        }
        let saved = store.transaction(|s| {
            s.put(&format!("retained_audio:{id}"), &wav_name)?;
            if !sync.anchors.is_empty() {
                s.put(&format!("retained_audio_anchors:{id}"), &sync)?;
            }
            Ok(())
        });
        if let Err(e) = saved {
            log::warn!("task=recording.live_register result=failed error={e}");
            remove_file(&dst);
        }
    }

    fn queue_recording(&self, closed: io::Result<Option<String>>) {
        match closed {
            Ok(Some(recording)) => {
                self.check(|s| s.put_job(TRANSCRIBE, &recording, "", now_ms()));
                self.shared.changed(&[Topic::Jobs]);
                self.shared.wake();
            }
            Ok(None) => {}
            Err(e) => {
                log::error!("task=recording.close result=failed error={e}");
                self.shared.emit(Event::StorageFailed);
            }
        }
    }

    fn count_usage(&mut self) {
        let seconds = self.audio.take_fed_seconds();
        if seconds > 0.0 && self.stt == Backend::Cloud {
            self.check(|s| {
                let settings = Settings::load(s)?;
                crate::settings::Usage::add_stt(s, &providers::live_model(&settings), seconds)
            });
        }
    }

    /// 녹음 파일의 전사 결과. 아직 진행 중인 대화면 화면에도 보이게 세션에 넣는다.
    fn transcribed(
        &mut self,
        recording: &Recording,
        segments: Vec<Segment>,
        stt: Backend,
        now: i64,
    ) -> store::Result<()> {
        let live = self.session.state() != State::Idle
            && self.session.conversation_id() == recording.conversation_id;
        let id = &recording.conversation_id;
        // 듣는 동안이었으면 침묵에서 나뉘었을 말이다. 이 대화와 이어지는 것만 여기에 넣는다.
        let mut near = if live {
            self.session.segments().to_vec()
        } else {
            let store = self.shared.store();
            let mut near = store.live_segments(id)?;
            near.extend(store.conversation(id)?.map_or(Vec::new(), |c| c.segments));
            near
        };
        let mut talks = split_by_silence(segments);
        if near.is_empty() {
            // 진행 중이면 방금까지 이어진 마지막 말이, 끝난 대화면 첫 말이 이 대화다.
            let own = if live {
                talks.last().filter(|t| {
                    t.iter()
                        .any(|s| s.end_at.is_none_or(|end| now - end < SILENCE_MS))
                })
            } else {
                talks.first()
            };
            near = own.cloned().unwrap_or_default();
        }
        let (own, others): (Vec<_>, Vec<_>) =
            talks.drain(..).partition(|talk| continues(&near, talk));
        let segments: Vec<Segment> = own.into_iter().flatten().collect();
        // 보관 정책이 유지 대상이면 트랜잭션 밖에서 `.rec`를 재생 가능한 `.wav`로 변환해 둔다.
        let src_path = self.shared.recordings.join(&recording.path);
        let is_rec = src_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("rec"));
        let (should_try_keep_own, should_keep_others) = {
            let store = self.shared.store();
            let already_retained = store
                .get::<Option<String>>(&format!("retained_audio:{id}"))?
                .flatten()
                .is_some();
            let settings = Settings::load(&store)?;
            let pinned = store
                .get::<Vec<String>>("pinned_conversations")?
                .unwrap_or_default();
            let policy_keeps =
                settings.audio_retention != crate::settings::AudioRetention::DeleteAfterTranscribe;
            let keep_own = !already_retained && (policy_keeps || pinned.iter().any(|p| p == id));
            let keep_others = !others.is_empty() && policy_keeps;
            (keep_own, keep_others)
        };
        let mut converted_wav_name: Option<String> = None;
        let mut conversion_failed = false;
        if (should_try_keep_own || should_keep_others) && is_rec {
            match crate::backend::AudioFormat::parse(&recording.codec) {
                Some(format) => {
                    let wav_name = format!("{}.wav", recording.id);
                    let wav_dst = self.shared.recordings.join(&wav_name);
                    let wav_tmp = self
                        .shared
                        .recordings
                        .join(format!(".{}.wav.tmp", recording.id));
                    let rec_file = crate::recording::RecordingFile {
                        path: src_path.clone(),
                        format,
                        started_at: recording.started_at,
                    };
                    match rec_file
                        .write_wav(&wav_tmp)
                        .and_then(|_| fs::rename(&wav_tmp, &wav_dst))
                    {
                        Ok(()) => converted_wav_name = Some(wav_name),
                        Err(e) => {
                            conversion_failed = true;
                            remove_file(&wav_tmp);
                            log::warn!(
                                "task=recording.convert_wav result=failed recording_id={} codec={} error={e}",
                                recording.id,
                                recording.codec
                            );
                        }
                    }
                }
                None => {
                    conversion_failed = true;
                    log::warn!(
                        "task=recording.convert_wav result=unsupported_codec recording_id={} codec={}",
                        recording.id,
                        recording.codec
                    );
                }
            }
        }
        let slice_source_wav = converted_wav_name
            .as_deref()
            .map(|name| self.shared.recordings.join(name))
            .or_else(|| {
                (src_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
                    && src_path.is_file())
                .then(|| src_path.clone())
            });
        // 분할된 각 `others` 대화에 독립 WAV 슬라이스와 벽시계 앵커를 준비한다.
        let other_entries: Vec<(String, Vec<Segment>)> =
            others.into_iter().map(|talk| (new_id(), talk)).collect();
        let mut created_slices: Vec<(String, String, crate::audio::AudioTimelineSync)> = Vec::new();
        let mut own_slice: Option<(String, crate::audio::AudioTimelineSync)> = None;
        if let Some(full_wav) = &slice_source_wav
            && let Some(full_info) = crate::audio::read_wav_info(full_wav)
        {
            let total_ms = full_info.duration_ms();
            let talk_bounds = |talk: &[Segment]| -> Option<(i64, i64)> {
                let start = talk.iter().filter_map(|s| s.start_at).min()?;
                let end = talk
                    .iter()
                    .filter_map(|s| s.end_at.or(s.start_at))
                    .max()
                    .unwrap_or(start);
                let rel_start = start
                    .saturating_sub(recording.started_at)
                    .saturating_sub(500);
                let rel_end = end.saturating_sub(recording.started_at).saturating_add(500);
                Some((rel_start.max(0), rel_end.min(total_ms)))
            };
            if should_keep_others {
                for (other_id, talk) in &other_entries {
                    let Some((start_ms, end_ms)) = talk_bounds(talk) else {
                        continue;
                    };
                    let slice_name = format!("{other_id}.wav");
                    let slice_path = self.shared.recordings.join(&slice_name);
                    match crate::audio::slice_pcm16_wav(full_wav, &slice_path, start_ms, end_ms) {
                        Ok(Some((samples, actual_start_ms, _))) => {
                            created_slices.push((
                                other_id.clone(),
                                slice_name,
                                crate::audio::AudioTimelineSync {
                                    anchors: vec![(
                                        0,
                                        recording.started_at.saturating_add(actual_start_ms),
                                    )],
                                    total_samples: samples,
                                },
                            ));
                        }
                        Ok(None) => {}
                        Err(e) => {
                            log::warn!(
                                "task=recording.slice_other result=failed conversation_id={} error={e}",
                                other_id
                            );
                        }
                    }
                }
            }
            if should_try_keep_own
                && !other_entries.is_empty()
                && !segments.is_empty()
                && let Some((start_ms, end_ms)) = talk_bounds(&segments)
            {
                let own_slice_name = format!("{id}.wav");
                let own_slice_path = self.shared.recordings.join(&own_slice_name);
                if !own_slice_path.exists() {
                    match crate::audio::slice_pcm16_wav(full_wav, &own_slice_path, start_ms, end_ms)
                    {
                        Ok(Some((samples, actual_start_ms, _))) => {
                            own_slice = Some((
                                own_slice_name,
                                crate::audio::AudioTimelineSync {
                                    anchors: vec![(
                                        0,
                                        recording.started_at.saturating_add(actual_start_ms),
                                    )],
                                    total_samples: samples,
                                },
                            ));
                        }
                        Ok(None) => {}
                        Err(e) => {
                            log::warn!(
                                "task=recording.slice_own result=failed conversation_id={} error={e}",
                                id
                            );
                        }
                    }
                }
            }
        }
        let own_full_sync = slice_source_wav
            .as_deref()
            .and_then(crate::audio::read_wav_info)
            .map(|info| crate::audio::AudioTimelineSync {
                anchors: vec![(0, recording.started_at)],
                total_samples: info.total_frames(),
            });
        // 커스텀 `.rec` 컨테이너는 변환에 성공했을 때만 재생 가능 원음으로 등록한다.
        let retained_candidate: Option<String> = if is_rec {
            own_slice
                .as_ref()
                .map(|(name, _)| name.clone())
                .or_else(|| converted_wav_name.clone())
        } else if crate::audio::is_playable_audio_path(&src_path) {
            own_slice
                .as_ref()
                .map(|(name, _)| name.clone())
                .or_else(|| Some(recording.path.clone()))
        } else {
            None
        };
        let own_anchor_candidate = own_slice
            .as_ref()
            .map(|(_, sync)| sync.clone())
            .or(own_full_sync);
        let used_full_wav_for_own = own_slice.is_none()
            && converted_wav_name.is_some()
            && retained_candidate.as_deref() == converted_wav_name.as_deref();
        let (wanted, keep_own_audio, keep_others_audio, remove_src) =
            self.shared.store().transaction(|s| {
                // 전사하는 동안 사용자가 대화를 지웠다.
                if !s.recordings()?.iter().any(|r| r.id == recording.id) {
                    return Ok((false, false, false, true));
                }
                s.delete_recording(&recording.id)?;
                if live {
                    for segment in &segments {
                        s.append_live_segment(id, segment)?;
                    }
                } else {
                    merge_conversation(s, id, segments.clone(), recording.source, stt)?;
                }
                for (other_id, talk) in &other_entries {
                    merge_conversation(s, other_id, talk.clone(), recording.source, stt)?;
                }
                let existing_retained = s
                    .get::<Option<String>>(&format!("retained_audio:{id}"))?
                    .flatten();
                let settings = Settings::load(s)?;
                let pinned = s
                    .get::<Vec<String>>("pinned_conversations")?
                    .unwrap_or_default();
                let policy_keeps = settings.audio_retention
                    != crate::settings::AudioRetention::DeleteAfterTranscribe;
                let keep_own =
                    existing_retained.is_none() && (policy_keeps || pinned.iter().any(|p| p == id));
                if keep_own && let Some(candidate) = &retained_candidate {
                    s.put(&format!("retained_audio:{id}"), candidate)?;
                    if let Some(sync) = &own_anchor_candidate {
                        s.put(&format!("retained_audio_anchors:{id}"), sync)?;
                    }
                }
                if policy_keeps {
                    for (other_id, slice_name, sync) in &created_slices {
                        s.put(&format!("retained_audio:{other_id}"), slice_name)?;
                        s.put(&format!("retained_audio_anchors:{other_id}"), sync)?;
                    }
                }
                // `.rec` 변환이 실패했고 보관 대상이면 원본 `.rec` 파일은 안전하게 디스크에 남긴다.
                let keep_unconverted_rec = conversion_failed
                    && is_rec
                    && (keep_own || (policy_keeps && !other_entries.is_empty()));
                let remove_src = !keep_unconverted_rec
                    && existing_retained.as_deref() != Some(recording.path.as_str());
                Ok((true, keep_own, policy_keeps, remove_src))
            })?;
        if let Some((own_slice_name, _)) = &own_slice
            && (!wanted || !keep_own_audio)
        {
            remove_file(&self.shared.recordings.join(own_slice_name));
        }
        if !wanted || !keep_others_audio {
            for (_, slice_name, _) in &created_slices {
                remove_file(&self.shared.recordings.join(slice_name));
            }
        }
        if let Some(wav_name) = &converted_wav_name {
            if !wanted || !keep_own_audio || !used_full_wav_for_own {
                remove_file(&self.shared.recordings.join(wav_name));
            }
            if remove_src {
                remove_file(&src_path);
            }
        } else if remove_src && !keep_own_audio {
            remove_file(&src_path);
        }
        if live && wanted {
            self.session.late_segments(segments, now);
        }
        self.shared.changed(&[Topic::Conversations, Topic::Jobs]);
        self.shared.wake();
        Ok(())
    }

    // --- SD 카드 --------------------------------------------------------------

    fn sd_start(&mut self, pending: Pending, now: i64) -> io::Result<()> {
        if pending.ring {
            let ring = self
                .ring
                .get_or_insert_with(|| Ring::new(self.shared.recordings.clone()));
            let command = ring.start(now);
            self.sd_active = true;
            self.shared.emit(Event::SdCommand(command));
            return Ok(());
        }
        self.close_ring();
        let imported: Option<(u32, u32)> = self
            .shared
            .store()
            .get(SD_IMPORTED)
            .ok()
            .flatten()
            .flatten();
        if imported == Some((pending.offset, pending.total)) {
            // 이미 옮겼는데 지우기만 실패했다.
            self.shared.emit(Event::SdClear(Transfer::clear_command()));
            self.shared.emit(Event::SdDone);
            return Ok(());
        }
        if !self.sd.as_ref().is_some_and(|sd| sd.continues(&pending)) {
            if let Some(mut old) = self.sd.take() {
                old.discard();
            }
            let path = self.shared.recordings.join(format!("{}.part", new_id()));
            self.sd = Some(Transfer::new(pending, path, now)?);
        }
        self.sd_active = true;
        if let Some(sd) = &mut self.sd {
            let command = sd.read_command(now);
            self.shared.emit(Event::SdCommand(command));
        }
        Ok(())
    }

    fn close_ring(&mut self) {
        let mut steps = Vec::new();
        if let Some(mut ring) = self.ring.take() {
            ring.close(&mut steps);
        }
        for step in steps {
            self.sd_step(step);
        }
    }

    fn ring_steps(&mut self, steps: Vec<Step>) {
        for step in steps {
            self.sd_step(step);
        }
        if let Some(progress) = self.ring.as_mut().and_then(Ring::progress_step) {
            self.shared.emit(Event::SdProgress(progress));
        }
    }

    fn sd_step(&mut self, step: Step) {
        match step {
            Step::Continue => {
                if let Some(progress) = self.sd.as_mut().and_then(Transfer::progress_step) {
                    self.shared.emit(Event::SdProgress(progress));
                }
            }
            Step::Send(command) => self.shared.emit(Event::SdCommand(command)),
            Step::Failed(error) => {
                self.sd = None;
                self.ring = None;
                self.sd_active = false;
                log::warn!("task=sdcard result=failed error={error:?}");
                // 듣는 쪽이 없는데 기기가 계속 보내지 않게 한다.
                let stop = crate::protocol::StorageCommand::Stop.encode();
                self.shared.emit(Event::SdCommand(stop));
                self.shared.emit(Event::SdFailed(error));
            }
            Step::Recorded { path, started_at } => {
                match register_sd(
                    &mut self.shared.store(),
                    &self.shared.recordings,
                    &path,
                    started_at,
                    None,
                ) {
                    Ok(()) => {
                        self.shared.changed(&[Topic::Jobs]);
                        self.shared.wake();
                    }
                    // 기기에는 이미 없다. 파일을 남겨 다음 실행이 다시 등록한다.
                    Err(e) => {
                        log::error!("task=sdcard.register result=failed error={e}");
                        self.shared.emit(Event::StorageFailed);
                    }
                }
            }
            Step::Finished => {
                self.ring = None;
                self.sd_active = false;
                self.shared.emit(Event::SdDone);
            }
            Step::Done(path) => {
                let sd = self.sd.take();
                self.sd_active = false;
                let Some(pending) = sd.map(|sd| sd.pending) else {
                    return;
                };
                // 이 규약에는 녹음 시각이 없다. 방금까지 녹음했다고 본 추정값이다.
                let started_at = now_ms() - i64::from(pending.seconds) * 1_000;
                let imported = Some((pending.offset, pending.total));
                let result = register_sd(
                    &mut self.shared.store(),
                    &self.shared.recordings,
                    &path,
                    started_at,
                    imported,
                );
                match result {
                    Ok(()) => {
                        self.shared.changed(&[Topic::Jobs]);
                        self.shared.wake();
                        self.shared.emit(Event::SdClear(Transfer::clear_command()));
                        self.shared.emit(Event::SdDone);
                    }
                    Err(e) => {
                        log::error!("task=sdcard.register result=failed error={e}");
                        remove_file(&path);
                        self.shared.emit(Event::SdFailed(SdError::Disk));
                    }
                }
            }
        }
    }
}

/// 받은 파일을 녹음으로 등록하고 전사를 맡긴다. 실패하면 파일을 원래 이름으로 둔다.
fn register_sd(
    store: &mut Store,
    recordings: &Path,
    part: &Path,
    started_at: i64,
    imported: Option<(u32, u32)>,
) -> Result<(), EngineError> {
    let id = new_id();
    let name = format!("{id}.rec");
    let path = recordings.join(&name);
    fs::rename(part, &path)?;
    let recording = Recording {
        id,
        conversation_id: new_id(),
        path: name,
        codec: AudioFormat::Opus.as_str().into(),
        source: Source::Sdcard,
        started_at,
    };
    let result = store.transaction(|s| {
        s.save_recording(&recording)?;
        s.put_job(TRANSCRIBE, &recording.id, "", now_ms())?;
        match imported {
            Some(_) => s.put(SD_IMPORTED, &imported),
            None => Ok(()),
        }
    });
    if result.is_err() {
        fs::rename(&path, part)?;
    }
    Ok(result?)
}

/// 옮겼지만 기기에서 지운 것을 확인하지 못한 데이터의 (오프셋, 전체).
const SD_IMPORTED: &str = "sd_imported";
