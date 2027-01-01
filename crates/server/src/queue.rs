//! 파일 전사 대기열. 작업마다 `<id>.json`(상태)과 `<id>.rec`(오디오) 두 파일을 둔다.

use std::{
    collections::HashMap,
    fs,
    io::{self, Seek, SeekFrom, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tempfile::NamedTempFile;
use weft_core::{
    audio::{pcm_to_bytes, wav_header},
    backend::{AudioFormat, BackendError, Cancel, SttOptions},
    model::Segment,
    recording::RecordingFile,
};

use crate::{
    cloud::CloudFactory,
    config::{Config, Store, SttProvider},
    infer::{InferError, Inference, apply_diarization_to_pieces},
    models::Role,
    now_ms,
    vad::{Splitter, Utterance},
    write_atomic,
};

const KEEP_MS: i64 = 7 * 24 * 60 * 60 * 1_000;
/// 추론이 도중에 죽었을 때 같은 발화를 다시 해 보는 횟수.
const ATTEMPTS: u32 = 3;
/// 발화 PCM을 클라우드 `RecordingFile`로 넘길 때 프레임 크기(100ms, 16 kHz 모노).
const TEMP_FRAME_SAMPLES: usize = 1_600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    pub text: String,
    pub speaker_id: i64,
    pub start_at: i64,
    pub end_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Running,
    Done,
    Failed,
}

/// `/v1/info`의 `queue` 객체 및 `admin::Snapshot` 요약.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueStats {
    pub queued: usize,
    pub running: usize,
    pub pending_audio_ms: u64,
    pub overloaded: bool,
}

impl QueueStats {
    fn from_jobs(jobs: &HashMap<String, Job>, config: &Config) -> Self {
        let mut queued = 0usize;
        let mut running = 0usize;
        let mut pending_audio_ms = 0u64;
        for job in jobs.values() {
            match job.status {
                Status::Queued => {
                    queued += 1;
                    pending_audio_ms = pending_audio_ms.saturating_add(job.duration_ms);
                }
                Status::Running => {
                    running += 1;
                    pending_audio_ms = pending_audio_ms.saturating_add(job.duration_ms);
                }
                Status::Done | Status::Failed => {}
            }
        }
        let (max_jobs, max_audio_ms) = config.overload_limits();
        let over_jobs = max_jobs.is_some_and(|max| queued >= max);
        let over_audio = max_audio_ms.is_some_and(|max| pending_audio_ms >= max);
        Self {
            queued,
            running,
            pending_audio_ms,
            overloaded: over_jobs || over_audio,
        }
    }
}

pub enum AddOutcome {
    Added(Value),
    Accepted(Value),
    Overloaded,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub codec: String,
    pub language: String,
    pub started_at: i64,
    pub created_at: i64,
    pub status: Status,
    pub finished_at: Option<i64>,
    pub segments: Vec<Piece>,
    pub error: Option<JobError>,
    /// 추정 오디오 길이(밀리초). 구 버전 `<id>.json`에는 없으므로 0이 기본값이다.
    #[serde(default)]
    pub duration_ms: u64,
    /// `X-Weft-Local-Only` / `X-LibreOmi-Local-Only` 요청 여부. 참이면 로컬 `llama-server`만 사용한다.
    #[serde(default)]
    pub local_only: bool,
    #[serde(skip)]
    pub progress: f32,
    #[serde(skip)]
    cancel: Cancel,
}

impl Job {
    pub fn new(id: String, codec: AudioFormat, language: String, started_at: i64) -> Self {
        Self {
            id,
            codec: codec.as_str().into(),
            language,
            started_at,
            created_at: now_ms(),
            status: Status::Queued,
            finished_at: None,
            segments: Vec::new(),
            error: None,
            duration_ms: 0,
            local_only: false,
            progress: 0.0,
            cancel: Cancel::default(),
        }
    }

    fn view(&self) -> Value {
        let mut view = json!({"id": self.id, "status": self.status, "progress": self.progress});
        if self.status == Status::Done {
            view["segments"] = json!(self.segments);
        }
        if let Some(error) = &self.error {
            view["error"] = json!(error);
        }
        view
    }
}

pub struct Queue {
    pub dir: PathBuf,
    jobs: Mutex<HashMap<String, Job>>,
    added: Condvar,
}

impl Queue {
    /// 끝나지 않은 작업은 상태를 디스크에 `queued`로 두므로 읽기만 하면 처음부터 다시 한다.
    pub fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut jobs = HashMap::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "json") {
                match serde_json::from_slice::<Job>(&fs::read(&path)?) {
                    Ok(job) => {
                        jobs.insert(job.id.clone(), job);
                    }
                    Err(e) => log::warn!("event=job_unreadable error=\"{e}\""),
                }
            }
        }
        jobs.retain(|id, job| {
            job.progress = if job.finished_at.is_some() { 1.0 } else { 0.0 };
            let rec_path = dir.join(format!("{id}.rec"));
            // 오디오가 없으면 폰이 다시 올리도록 잊는다.
            let lost = job.status == Status::Queued && !rec_path.is_file();
            if lost {
                let _ = fs::remove_file(dir.join(format!("{id}.json")));
                return false;
            }
            if job.status == Status::Queued && job.duration_ms == 0 {
                job.duration_ms = estimate_duration_ms(&rec_path, &job.codec, job.started_at);
            }
            true
        });
        // 쓰다 만 임시 파일과, 상태만 저장되고 지우지 못한 오디오를 치운다.
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let id = path.file_stem().unwrap_or_default().to_string_lossy();
            let keep = match path.extension().and_then(|e| e.to_str()) {
                Some("json") => true,
                Some("rec") => jobs.get(&*id).is_some_and(|j| j.status == Status::Queued),
                _ => false,
            };
            if !keep {
                fs::remove_file(&path)?;
            }
        }
        log::info!("event=queue_loaded jobs={}", jobs.len());
        Ok(Self {
            dir: dir.to_owned(),
            jobs: Mutex::new(jobs),
            added: Condvar::new(),
        })
    }

    fn path(&self, id: &str, extension: &str) -> PathBuf {
        self.dir.join(format!("{id}.{extension}"))
    }

    fn save(&self, job: &Job) -> io::Result<()> {
        write_atomic(&self.path(&job.id, "json"), &serde_json::to_vec(job)?)
    }

    pub fn stats(&self, config: &Config) -> QueueStats {
        let jobs = self.jobs.lock().unwrap();
        QueueStats::from_jobs(&jobs, config)
    }

    pub fn is_overloaded(&self, config: &Config) -> bool {
        self.stats(config).overloaded
    }

    pub fn view(&self, id: &str) -> Option<Value> {
        self.jobs.lock().unwrap().get(id).map(Job::view)
    }

    /// 다시 받을 필요가 없는 작업. 실패한 것은 새 본문으로 다시 넣는다.
    pub fn accepted(&self, id: &str) -> Option<Value> {
        let jobs = self.jobs.lock().unwrap();
        jobs.get(id)
            .filter(|j| j.status != Status::Failed)
            .map(Job::view)
    }

    /// 다 받은 오디오를 넣는다. 그 사이 같은 `id`가 들어왔으면 버리고 거짓을 돌려준다.
    pub fn add(&self, job: Job, audio: NamedTempFile) -> io::Result<(bool, Value)> {
        match self.add_with_limit(job, audio, &Config::default())? {
            AddOutcome::Added(view) => Ok((true, view)),
            AddOutcome::Accepted(view) => Ok((false, view)),
            AddOutcome::Overloaded => unreachable!("default config has no overload limit"),
        }
    }

    /// 과부하 상한을 락 안에서 다시 확인하며 새 작업을 넣는다. 이미 수락된 `id`는 과부하 중에도 200으로 유지한다.
    pub fn add_with_limit(
        &self,
        mut job: Job,
        audio: NamedTempFile,
        config: &Config,
    ) -> io::Result<AddOutcome> {
        // 길이 계산은 락 밖에서 수행해 /v1/info 조회를 막지 않는다.
        job.duration_ms = estimate_duration_ms(audio.path(), &job.codec, job.started_at);
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(old) = jobs.get(&job.id).filter(|j| j.status != Status::Failed) {
            return Ok(AddOutcome::Accepted(old.view()));
        }
        if QueueStats::from_jobs(&jobs, config).overloaded {
            return Ok(AddOutcome::Overloaded);
        }
        audio.persist(self.path(&job.id, "rec"))?;
        self.save(&job)?;
        log::info!(
            "event=job_queued id={} duration_ms={}",
            job.id,
            job.duration_ms
        );
        let view = job.view();
        jobs.insert(job.id.clone(), job);
        self.added.notify_one();
        Ok(AddOutcome::Added(view))
    }

    pub fn remove(&self, id: &str) -> io::Result<()> {
        let mut jobs = self.jobs.lock().unwrap();
        let Some(job) = jobs.get(id) else {
            return Ok(());
        };
        job.cancel.cancel();
        for extension in ["json", "rec"] {
            match fs::remove_file(self.path(id, extension)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        jobs.remove(id);
        log::info!("event=job_removed id={id}");
        Ok(())
    }

    /// 오래된 것부터.
    pub fn list(&self) -> Vec<Job> {
        let mut jobs: Vec<Job> = self.jobs.lock().unwrap().values().cloned().collect();
        jobs.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        jobs
    }

    // --- 전사 스레드 ---------------------------------------------------------

    /// 하나씩 차례로 전사한다. 돌아오지 않는다.
    // ponytail: 로컬 추론 취소는 발화 사이에서만 본다. 넘긴 발화(30초 이하)를 끊으려면 추론 요청에 취소를 넣는다.
    pub fn run(&self, infer: &dyn Inference, store: &Store, cloud: &dyn CloudFactory) {
        loop {
            self.purge(now_ms());
            let Some(job) = self.next(infer, store, cloud) else {
                continue;
            };
            let started = Instant::now();
            // 깨진 입력 하나가 대기열 전체를 멈추지 않게 한다.
            let result = catch_unwind(AssertUnwindSafe(|| {
                self.transcribe(&job, infer, store, cloud)
            }))
            .unwrap_or_else(|_| Err(failure("internal", "transcription crashed", false)));
            let outcome = result
                .as_ref()
                .map_or_else(|e| e.code.clone(), |_| "ok".into());
            log::info!(
                "event=job_finished id={} result={} cancelled={} wait_ms={} run_ms={}",
                job.id,
                outcome,
                job.cancel.is_cancelled(),
                now_ms() - job.created_at - started.elapsed().as_millis() as i64,
                started.elapsed().as_millis()
            );
            self.finish(&job, result);
        }
    }

    fn cloud_stt_ready(store: &Store, cloud: &dyn CloudFactory) -> bool {
        let config = store.get();
        config
            .stt_chain()
            .into_iter()
            .any(|provider| match provider {
                SttProvider::Local => false,
                other => cloud.stt(other, &config, store, false).is_some(),
            })
    }

    /// 사용 가능한 STT 경로가 하나라도 있고 할 일이 있으면 가장 오래된 것을 꺼낸다. 없으면 잠시 기다린다.
    /// `local_only` 작업은 로컬 `llama-server`가 준비된 경우에만 꺼낸다.
    fn next(&self, infer: &dyn Inference, store: &Store, cloud: &dyn CloudFactory) -> Option<Job> {
        let local_ready = infer.status(Role::Stt).ready;
        let any_ready = local_ready || Self::cloud_stt_ready(store, cloud);
        let mut jobs = self.jobs.lock().unwrap();
        let oldest = jobs
            .values_mut()
            .filter(|j| {
                j.status == Status::Queued && if j.local_only { local_ready } else { any_ready }
            })
            .min_by_key(|j| j.created_at);
        if let Some(job) = oldest {
            job.status = Status::Running;
            return Some(job.clone());
        }
        let has_local_only_waiting = jobs
            .values()
            .any(|j| j.status == Status::Queued && j.local_only);
        let wait = if !any_ready || (has_local_only_waiting && !local_ready) {
            200
        } else {
            1_000
        };
        drop(self.added.wait_timeout(jobs, Duration::from_millis(wait)));
        None
    }

    fn transcribe(
        &self,
        job: &Job,
        infer: &dyn Inference,
        store: &Store,
        cloud: &dyn CloudFactory,
    ) -> Result<Vec<Piece>, JobError> {
        let format = AudioFormat::parse(&job.codec)
            .ok_or_else(|| failure("bad_recording", "unknown codec", false))?;
        let recording = RecordingFile {
            path: self.path(&job.id, "rec"),
            format,
            started_at: job.started_at,
        };
        let config = store.get();
        let chain = if job.local_only {
            if !config.stt_chain().contains(&SttProvider::Local) {
                return Err(failure(
                    "local_only_required",
                    "local-only mode requires a configured local model",
                    false,
                ));
            }
            vec![SttProvider::Local]
        } else {
            config.stt_chain()
        };
        let has_fallback = chain.len() > 1;
        let mut saw_tls_error = false;
        let mut saw_retryable = false;

        for (index, &provider) in chain.iter().enumerate() {
            if job.cancel.is_cancelled() {
                return Err(failure("cancelled", "cancelled", false));
            }
            let remaining = &chain[index + 1..];
            match provider {
                SttProvider::Local => {
                    if has_fallback && !infer.status(Role::Stt).ready {
                        saw_retryable = true;
                        log::info!(
                            "event=job_stt_skip id={} provider=local reason=not_ready",
                            job.id
                        );
                        continue;
                    }
                    match self.transcribe_local(job, &recording, infer, store, cloud, remaining) {
                        Ok(segments) => return Ok(segments),
                        Err(LocalOutcome::Fatal(err)) => return Err(err),
                        Err(LocalOutcome::FallbackNeeded) => {
                            saw_retryable = true;
                            log::info!(
                                "event=job_stt_fallback id={} from=local reason=unavailable",
                                job.id
                            );
                        }
                    }
                }
                cloud_provider => {
                    let Some((_, backend)) = cloud.stt(cloud_provider, &config, store, false)
                    else {
                        log::info!(
                            "event=job_stt_skip id={} provider={} reason=not_configured",
                            job.id,
                            cloud_provider.as_str()
                        );
                        continue;
                    };
                    let options = SttOptions {
                        input: recording.format,
                        language: job.language.clone(),
                        terms: Vec::new(),
                    };
                    match backend.transcribe(&recording, &options, &job.cancel) {
                        Ok(segments) => {
                            return Ok(segments
                                .into_iter()
                                .filter_map(|seg| piece_from_segment(seg, recording.started_at))
                                .collect());
                        }
                        Err(BackendError::Cancelled) => {
                            return Err(failure("cancelled", "cancelled", false));
                        }
                        Err(ref err) if weft_core::backend::tls::is_tls_permanent_error(err) => {
                            saw_tls_error = true;
                            log::warn!(
                                "event=job_stt_tls_error id={} provider={}",
                                job.id,
                                cloud_provider.as_str()
                            );
                        }
                        Err(BackendError::Permanent(_)) => {
                            log::warn!(
                                "event=job_stt_rejected id={} provider={}",
                                job.id,
                                cloud_provider.as_str()
                            );
                            return Err(failure(
                                "rejected_by_model",
                                "the model rejected the audio",
                                false,
                            ));
                        }
                        Err(BackendError::BlockedByPolicy(_)) => {
                            return Err(failure(
                                "local_only_required",
                                "external provider blocked by local-only policy",
                                false,
                            ));
                        }
                        Err(BackendError::Retryable(_) | BackendError::NotConfigured(_)) => {
                            saw_retryable = true;
                            log::info!(
                                "event=job_stt_fallback id={} from={} reason=unavailable",
                                job.id,
                                cloud_provider.as_str()
                            );
                        }
                    }
                }
            }
        }
        // OA-9 우선순위: 재시도 가능 오류/미준비가 있으면 비재시도 tls_error로 덮지 않는다.
        if saw_retryable || !saw_tls_error {
            Err(failure(
                "inference_failed",
                "the model stopped responding",
                true,
            ))
        } else {
            Err(failure(
                "tls_error",
                "TLS certificate verification failed",
                false,
            ))
        }
    }

    fn transcribe_local(
        &self,
        job: &Job,
        recording: &RecordingFile,
        infer: &dyn Inference,
        store: &Store,
        cloud: &dyn CloudFactory,
        fallbacks: &[SttProvider],
    ) -> Result<Vec<Piece>, LocalOutcome> {
        let storage = |e: io::Error| {
            log::warn!("event=job_read_failed id={} error=\"{e}\"", job.id);
            LocalOutcome::Fatal(failure("storage", "could not read the recording", true))
        };
        let total = recording.frames().map_err(storage)?.count();
        if total == 0 && fs::metadata(&recording.path).map_err(storage)?.len() > 0 {
            return Err(LocalOutcome::Fatal(failure(
                "bad_recording",
                "no readable frames",
                false,
            )));
        }
        let stt_model_id = store.get().stt_model.unwrap_or_default();
        let mut diar_wav = if infer.diarization_enabled(&stt_model_id) {
            let mut wav = NamedTempFile::new().ok();
            if let Some(file) = &mut wav
                && file.write_all(&wav_header(0)).is_err()
            {
                wav = None;
            }
            wav
        } else {
            None
        };
        let mut diar_bytes: u32 = 0;
        let mut splitter = Splitter::new();
        let mut segments = Vec::new();
        let mut samples = 0;
        for (index, pcm) in recording.pcm().map_err(storage)?.enumerate() {
            let pcm = pcm.map_err(storage)?;
            if let Some(file) = &mut diar_wav {
                let bytes = pcm_to_bytes(&pcm);
                if file.write_all(&bytes).is_ok() {
                    diar_bytes = diar_bytes.saturating_add(bytes.len() as u32);
                } else {
                    diar_wav = None;
                }
            }
            let at = job.started_at + samples as i64 / 16;
            samples += pcm.len();
            for utterance in splitter.push(at, &pcm) {
                segments.extend(self.piece(job, utterance, infer, store, cloud, fallbacks)?);
                self.set_progress(job, (index + 1) as f32 / total as f32);
            }
            if job.cancel.is_cancelled() {
                return Err(LocalOutcome::Fatal(failure(
                    "cancelled",
                    "cancelled",
                    false,
                )));
            }
        }
        if let Some(utterance) = splitter.flush() {
            segments.extend(self.piece(job, utterance, infer, store, cloud, fallbacks)?);
        }
        if let Some(mut wav) = diar_wav
            && !segments.is_empty()
            && diar_bytes > 0
            && wav.as_file_mut().seek(SeekFrom::Start(0)).is_ok()
            && wav.write_all(&wav_header(diar_bytes)).is_ok()
            && wav.flush().is_ok()
        {
            let turns = infer.diarize_wav(wav.path(), &stt_model_id);
            apply_diarization_to_pieces(&mut segments, job.started_at, &turns);
        }
        Ok(segments)
    }

    fn piece(
        &self,
        job: &Job,
        utterance: Utterance,
        infer: &dyn Inference,
        store: &Store,
        cloud: &dyn CloudFactory,
        fallbacks: &[SttProvider],
    ) -> Result<Option<Piece>, LocalOutcome> {
        let has_fallbacks = !fallbacks.is_empty();
        for _ in 0..ATTEMPTS {
            while !infer.status(Role::Stt).ready {
                if job.cancel.is_cancelled() {
                    return Err(LocalOutcome::Fatal(failure(
                        "cancelled",
                        "cancelled",
                        false,
                    )));
                }
                if has_fallbacks {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            if infer.status(Role::Stt).ready {
                match infer.transcribe(&utterance.pcm, &job.language) {
                    Ok(text) => return Ok(piece(text, &utterance)),
                    Err(InferError::Rejected(code)) => {
                        return Err(LocalOutcome::Fatal(failure(
                            code,
                            "the model rejected the audio",
                            false,
                        )));
                    }
                    Err(InferError::Unavailable) => {
                        if !has_fallbacks {
                            std::thread::sleep(Duration::from_millis(300));
                        }
                    }
                }
            }
            if has_fallbacks {
                break;
            }
        }
        if has_fallbacks {
            let config = store.get();
            match transcribe_utterance_cloud(
                &utterance,
                &job.language,
                &config,
                store,
                cloud,
                fallbacks,
                &job.cancel,
            ) {
                Ok(piece) => return Ok(piece),
                Err(InferError::Rejected(code)) => {
                    let message = if code == "tls_error" {
                        "TLS certificate verification failed"
                    } else {
                        "the model rejected the audio"
                    };
                    return Err(LocalOutcome::Fatal(failure(code, message, false)));
                }
                Err(InferError::Unavailable) => return Err(LocalOutcome::FallbackNeeded),
            }
        }
        Err(LocalOutcome::Fatal(failure(
            "inference_failed",
            "the model stopped responding",
            true,
        )))
    }

    fn set_progress(&self, job: &Job, progress: f32) {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(current) = jobs.get_mut(&job.id)
            && !job.cancel.is_cancelled()
        {
            current.progress = progress;
        }
    }

    fn finish(&self, job: &Job, result: Result<Vec<Piece>, JobError>) {
        let mut jobs = self.jobs.lock().unwrap();
        // 취소된 뒤 같은 id로 새 작업이 들어왔을 수 있다. 취소 표시는 작업마다 다르다.
        if job.cancel.is_cancelled() {
            return;
        }
        let Some(current) = jobs.get_mut(&job.id) else {
            return;
        };
        current.finished_at = Some(now_ms());
        current.progress = 1.0;
        match result {
            Ok(segments) => {
                current.status = Status::Done;
                current.segments = segments;
            }
            Err(error) => {
                current.status = Status::Failed;
                current.error = Some(error);
            }
        }
        // 결과를 저장하지 못했으면 오디오를 남겨 재시작 뒤 다시 한다.
        match self.save(current) {
            Ok(()) => {
                let _ = fs::remove_file(self.path(&job.id, "rec"));
            }
            Err(e) => log::error!("event=job_save_failed id={} error=\"{e}\"", job.id),
        }
    }

    fn purge(&self, now: i64) {
        let old: Vec<String> = self
            .jobs
            .lock()
            .unwrap()
            .values()
            .filter(|j| j.finished_at.is_some_and(|at| now - at > KEEP_MS))
            .map(|j| j.id.clone())
            .collect();
        for id in old {
            if let Err(e) = self.remove(&id) {
                log::warn!("event=purge_failed id={id} error=\"{e}\"");
            }
        }
    }
}

enum LocalOutcome {
    Fatal(JobError),
    FallbackNeeded,
}

/// 발화 하나의 PCM을 임시 `RecordingFile`로 써서 클라우드 `SttBackend::transcribe`에 넘긴다.
/// 임시 파일은 함수가 끝나면 즉시 삭제된다.
pub(crate) fn transcribe_utterance_cloud(
    utterance: &Utterance,
    language: &str,
    config: &Config,
    store: &Store,
    cloud: &dyn CloudFactory,
    candidates: &[SttProvider],
    cancel: &Cancel,
) -> Result<Option<Piece>, InferError> {
    let temp = write_temp_pcm_recording(&utterance.pcm).map_err(|_| InferError::Unavailable)?;
    let recording = RecordingFile {
        path: temp.path().to_owned(),
        format: AudioFormat::Pcm16,
        started_at: utterance.start_at,
    };
    let options = SttOptions {
        input: AudioFormat::Pcm16,
        language: language.to_owned(),
        terms: Vec::new(),
    };
    let mut saw_tls_error = false;
    let mut saw_retryable = false;
    for &provider in candidates {
        if !provider.is_cloud() {
            continue;
        }
        let Some((_, backend)) = cloud.stt(provider, config, store, false) else {
            continue;
        };
        match backend.transcribe(&recording, &options, cancel) {
            Ok(segments) => {
                let text = segments
                    .into_iter()
                    .map(|s| s.text.trim().to_owned())
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                return Ok(piece(text, utterance));
            }
            Err(ref err) if weft_core::backend::tls::is_tls_permanent_error(err) => {
                saw_tls_error = true;
                log::warn!(
                    "event=utterance_stt_tls_error provider={}",
                    provider.as_str()
                );
            }
            Err(BackendError::Permanent(_)) => {
                return Err(InferError::Rejected("rejected_by_model"));
            }
            Err(BackendError::Cancelled) => return Err(InferError::Unavailable),
            Err(BackendError::BlockedByPolicy(_)) => {
                return Err(InferError::Rejected("local_only_required"));
            }
            Err(BackendError::Retryable(_) | BackendError::NotConfigured(_)) => {
                saw_retryable = true;
                log::info!(
                    "event=utterance_stt_fallback from={} reason=unavailable",
                    provider.as_str()
                );
            }
        }
    }
    if saw_retryable || !saw_tls_error {
        Err(InferError::Unavailable)
    } else {
        Err(InferError::Rejected("tls_error"))
    }
}

fn write_temp_pcm_recording(pcm: &[i16]) -> io::Result<NamedTempFile> {
    let mut temp = NamedTempFile::new()?;
    for chunk in pcm.chunks(TEMP_FRAME_SAMPLES) {
        let bytes = pcm_to_bytes(chunk);
        temp.write_all(&(bytes.len() as u32).to_le_bytes())?;
        temp.write_all(&bytes)?;
    }
    temp.flush()?;
    Ok(temp)
}

fn estimate_duration_ms(path: &Path, codec: &str, started_at: i64) -> u64 {
    let Some(format) = AudioFormat::parse(codec) else {
        return 0;
    };
    RecordingFile {
        path: path.to_owned(),
        format,
        started_at,
    }
    .duration_ms()
    .ok()
    .and_then(|ms| u64::try_from(ms).ok())
    .unwrap_or(0)
}

/// 말이 없다고 답한 발화는 조각을 만들지 않는다.
pub fn piece(text: String, utterance: &Utterance) -> Option<Piece> {
    (!text.is_empty()).then_some(Piece {
        text,
        speaker_id: 0,
        start_at: utterance.start_at,
        end_at: utterance.end_at,
    })
}

pub fn piece_from_segment(seg: Segment, fallback_start_at: i64) -> Option<Piece> {
    let text = seg.text.trim();
    if text.is_empty() {
        return None;
    }
    let start_at = seg
        .start_at
        .unwrap_or_else(|| fallback_start_at + (seg.start * 1_000.0).round() as i64);
    let end_at = seg
        .end_at
        .unwrap_or_else(|| fallback_start_at + (seg.end * 1_000.0).round() as i64);
    Some(Piece {
        text: text.to_owned(),
        speaker_id: seg.speaker_id,
        start_at,
        end_at: end_at.max(start_at),
    })
}

fn failure(code: &str, message: &str, retryable: bool) -> JobError {
    JobError {
        code: code.into(),
        message: message.into(),
        retryable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_jobs_are_forgotten_after_a_week() {
        let dir = tempfile::tempdir().unwrap();
        let queue = Queue::open(dir.path()).unwrap();
        for (id, status, finished_at) in [
            ("old", Status::Done, Some(1_000)),
            ("new", Status::Failed, Some(1_001)),
            ("waiting", Status::Queued, None),
        ] {
            let mut job = Job::new(id.into(), AudioFormat::Pcm16, String::new(), 0);
            job.finished_at = finished_at;
            let audio = NamedTempFile::new_in(dir.path()).unwrap();
            queue.add(job.clone(), audio).unwrap();
            job.status = status;
            queue.save(&job).unwrap();
        }
        let queue = Queue::open(dir.path()).unwrap();
        // 끝난 작업의 오디오는 다시 열 때도 치운다.
        assert!(!dir.path().join("old.rec").exists());
        queue.purge(1_001 + KEEP_MS);
        let mut left: Vec<_> = queue.list().into_iter().map(|j| j.id).collect();
        left.sort();
        assert_eq!(left, ["new", "waiting"]);
        assert!(!dir.path().join("old.json").exists());
    }

    #[test]
    fn stats_track_pending_audio_and_overload_thresholds() {
        let dir = tempfile::tempdir().unwrap();
        let queue = Queue::open(dir.path()).unwrap();
        let mut cfg = Config {
            max_queued_jobs: Some(1),
            ..Config::default()
        };
        let audio = write_temp_pcm_recording(&vec![0i16; 16_000]).unwrap();
        let job = Job::new("j1".into(), AudioFormat::Pcm16, String::new(), 0);
        assert!(matches!(
            queue.add_with_limit(job, audio, &cfg).unwrap(),
            AddOutcome::Added(_)
        ));
        let stats = queue.stats(&cfg);
        assert_eq!(stats.queued, 1);
        assert_eq!(stats.running, 0);
        assert_eq!(stats.pending_audio_ms, 1_000);
        assert!(stats.overloaded);

        // 같은 id는 과부하 중에도 Accepted다.
        let audio2 = write_temp_pcm_recording(&vec![0i16; 16_000]).unwrap();
        let dup = Job::new("j1".into(), AudioFormat::Pcm16, String::new(), 0);
        assert!(matches!(
            queue.add_with_limit(dup, audio2, &cfg).unwrap(),
            AddOutcome::Accepted(_)
        ));

        // 새 id는 Overloaded다.
        let audio3 = write_temp_pcm_recording(&vec![0i16; 16_000]).unwrap();
        let next = Job::new("j2".into(), AudioFormat::Pcm16, String::new(), 0);
        assert!(matches!(
            queue.add_with_limit(next, audio3, &cfg).unwrap(),
            AddOutcome::Overloaded
        ));

        // 0은 무제한이다.
        cfg.max_queued_jobs = Some(0);
        assert!(!queue.stats(&cfg).overloaded);

        // 대기 오디오 분 상한도 동작한다.
        let mut jobs = queue.jobs.lock().unwrap();
        jobs.get_mut("j1").unwrap().duration_ms = 60_000;
        drop(jobs);
        cfg.max_pending_audio_minutes = Some(1);
        assert!(queue.stats(&cfg).overloaded);
        cfg.max_pending_audio_minutes = Some(2);
        assert!(!queue.stats(&cfg).overloaded);
    }

    #[test]
    fn job_local_only_defaults_false_for_legacy_json() {
        let legacy = json!({
            "id": "legacy-1",
            "codec": "pcm16",
            "language": "ko",
            "started_at": 0,
            "created_at": 0,
            "status": "queued",
            "finished_at": null,
            "segments": [],
            "error": null
        });
        let job: Job = serde_json::from_value(legacy).unwrap();
        assert!(!job.local_only);

        let mut local_job = Job::new("local-1".into(), AudioFormat::Pcm16, "ko".into(), 0);
        local_job.local_only = true;
        let roundtrip: Job =
            serde_json::from_slice(&serde_json::to_vec(&local_job).unwrap()).unwrap();
        assert!(roundtrip.local_only);
    }
}
