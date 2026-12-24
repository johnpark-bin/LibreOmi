//! 파일 전사 대기열. 작업마다 `<id>.json`(상태)과 `<id>.rec`(오디오) 두 파일을 둔다.

use std::{
    collections::HashMap,
    fs, io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

use libreomi_core::{
    backend::{AudioFormat, Cancel},
    recording::RecordingFile,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tempfile::NamedTempFile;

use crate::{
    infer::{InferError, Inference},
    models::Role,
    now_ms,
    vad::{Splitter, Utterance},
    write_atomic,
};

const KEEP_MS: i64 = 7 * 24 * 60 * 60 * 1_000;
/// 추론이 도중에 죽었을 때 같은 발화를 다시 해 보는 횟수.
const ATTEMPTS: u32 = 3;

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
            // 오디오가 없으면 폰이 다시 올리도록 잊는다.
            let lost = job.status == Status::Queued && !dir.join(format!("{id}.rec")).is_file();
            if lost {
                let _ = fs::remove_file(dir.join(format!("{id}.json")));
            }
            !lost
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
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(old) = jobs.get(&job.id).filter(|j| j.status != Status::Failed) {
            return Ok((false, old.view()));
        }
        audio.persist(self.path(&job.id, "rec"))?;
        self.save(&job)?;
        log::info!("event=job_queued id={}", job.id);
        let view = job.view();
        jobs.insert(job.id.clone(), job);
        self.added.notify_one();
        Ok((true, view))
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
    // ponytail: 취소는 발화 사이에서만 본다. 넘긴 발화(30초 이하)를 끊으려면 추론 요청에 취소를 넣는다.
    pub fn run(&self, infer: &dyn Inference) {
        loop {
            self.purge(now_ms());
            let Some(job) = self.next(infer) else {
                continue;
            };
            let started = Instant::now();
            // 깨진 입력 하나가 대기열 전체를 멈추지 않게 한다.
            let result = catch_unwind(AssertUnwindSafe(|| self.transcribe(&job, infer)))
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

    /// 모델이 준비됐고 할 일이 있으면 가장 오래된 것을 꺼낸다. 없으면 잠시 기다렸다 돌아온다.
    fn next(&self, infer: &dyn Inference) -> Option<Job> {
        let ready = infer.status(Role::Stt).ready;
        let mut jobs = self.jobs.lock().unwrap();
        let oldest = jobs
            .values_mut()
            .filter(|j| ready && j.status == Status::Queued)
            .min_by_key(|j| j.created_at);
        if let Some(job) = oldest {
            job.status = Status::Running;
            return Some(job.clone());
        }
        let wait = if ready { 1_000 } else { 200 };
        drop(self.added.wait_timeout(jobs, Duration::from_millis(wait)));
        None
    }

    fn transcribe(&self, job: &Job, infer: &dyn Inference) -> Result<Vec<Piece>, JobError> {
        let storage = |e: io::Error| {
            log::warn!("event=job_read_failed id={} error=\"{e}\"", job.id);
            failure("storage", "could not read the recording", true)
        };
        let recording = RecordingFile {
            path: self.path(&job.id, "rec"),
            format: AudioFormat::parse(&job.codec)
                .ok_or_else(|| failure("bad_recording", "unknown codec", false))?,
            started_at: job.started_at,
        };
        let total = recording.frames().map_err(storage)?.count();
        if total == 0 && fs::metadata(&recording.path).map_err(storage)?.len() > 0 {
            return Err(failure("bad_recording", "no readable frames", false));
        }
        let mut splitter = Splitter::new();
        let mut segments = Vec::new();
        let mut samples = 0;
        for (index, pcm) in recording.pcm().map_err(storage)?.enumerate() {
            let pcm = pcm.map_err(storage)?;
            let at = job.started_at + samples as i64 / 16;
            samples += pcm.len();
            for utterance in splitter.push(at, &pcm) {
                segments.extend(self.piece(job, utterance, infer)?);
                self.set_progress(job, (index + 1) as f32 / total as f32);
            }
            if job.cancel.is_cancelled() {
                return Err(failure("cancelled", "cancelled", false));
            }
        }
        if let Some(utterance) = splitter.flush() {
            segments.extend(self.piece(job, utterance, infer)?);
        }
        Ok(segments)
    }

    fn piece(
        &self,
        job: &Job,
        utterance: Utterance,
        infer: &dyn Inference,
    ) -> Result<Option<Piece>, JobError> {
        for _ in 0..ATTEMPTS {
            while !infer.status(Role::Stt).ready {
                if job.cancel.is_cancelled() {
                    return Err(failure("cancelled", "cancelled", false));
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            match infer.transcribe(&utterance.pcm, &job.language) {
                Ok(text) => return Ok(piece(text, &utterance)),
                Err(InferError::Rejected(code)) => {
                    return Err(failure(code, "the model rejected the audio", false));
                }
                Err(InferError::Unavailable) => std::thread::sleep(Duration::from_millis(300)),
            }
        }
        Err(failure(
            "inference_failed",
            "the model stopped responding",
            true,
        ))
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

/// 말이 없다고 답한 발화는 조각을 만들지 않는다.
pub fn piece(text: String, utterance: &Utterance) -> Option<Piece> {
    (!text.is_empty()).then_some(Piece {
        text,
        speaker_id: 0,
        start_at: utterance.start_at,
        end_at: utterance.end_at,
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
}
