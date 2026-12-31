//! 처리 대기열의 배치 진행률, 실행 중 작업, EWMA 처리 속도 기반 ETA 집계.
//! 규칙: docs/16-operations-ux-plan.md §5.2, OA-5, OA-6.

use std::{collections::HashMap, sync::Mutex};

use super::{NOTE, SUMMARIZE, TRANSCRIBE, lock};
use crate::store::Job;

/// 최근 처리 속도를 반영하는 지수이동평균 가중치.
const EWMA_ALPHA: f64 = 0.3;
/// 세부 진행률이 이 값을 넘어야 `elapsed * (1 - p) / p` 추정을 신뢰한다.
const MIN_RELIABLE_PROGRESS: f32 = 0.05;
/// UI 알림 과다를 막는 세부 진행률 변화 문턱값.
const PROGRESS_STEP: f32 = 0.005;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StageProgress {
    pub completed: u32,
    pub active: u32,
    pub queued: u32,
    pub held: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActiveJob {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub started_at: i64,
    /// 0.0..=1.0. 단계 내부 진행률을 모르면 `None`.
    pub progress: Option<f32>,
    /// 전사 작업의 오디오 길이(ms). 알 수 없거나 다른 종류면 `None`.
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueueProgress {
    pub completed: u32,
    pub active: u32,
    pub queued: u32,
    pub held: u32,
    /// 0.0..=1.0. 보류(`held`)는 분모에서 제외하며, 진행 중 배치 작업이 없으면 `None`.
    pub progress: Option<f32>,
    /// 최종 완료까지 예상 남은 시간(ms). 표본이 없고 신뢰할 진행률도 없으면 `None`.
    pub eta_ms: Option<i64>,
    pub transcribe: StageProgress,
    pub summarize: StageProgress,
    pub note: StageProgress,
    pub active_jobs: Vec<ActiveJob>,
}

#[derive(Debug, Default)]
struct BatchCompleted {
    transcribe: u32,
    summarize: u32,
    note: u32,
}

impl BatchCompleted {
    fn add(&mut self, kind: &str) {
        match kind {
            TRANSCRIBE => self.transcribe += 1,
            SUMMARIZE => self.summarize += 1,
            NOTE => self.note += 1,
            _ => {}
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Default)]
struct State {
    active: HashMap<String, ActiveJob>,
    completed: BatchCompleted,
    /// 전사 실시간 배수(`처리 시간 / 오디오 길이`) EWMA.
    transcribe_rtf: Option<f64>,
    /// 요약 건당 소요 시간(ms) EWMA.
    summarize_ms: Option<f64>,
    /// 노트 쓰기 건당 소요 시간(ms) EWMA.
    note_ms: Option<f64>,
}

/// 여러 작업 스레드와 UI 조회가 함께 쓰는 진행 상태 추적기.
#[derive(Debug, Default)]
pub(crate) struct Tracker {
    state: Mutex<State>,
}

fn ewma(current: Option<f64>, sample: f64) -> Option<f64> {
    if !sample.is_finite() || sample <= 0.0 {
        return current;
    }
    Some(match current {
        Some(prev) => EWMA_ALPHA * sample + (1.0 - EWMA_ALPHA) * prev,
        None => sample,
    })
}

impl Tracker {
    pub(crate) fn begin(&self, job: &Job, duration_ms: Option<i64>, started_at: i64) {
        let mut state = lock(&self.state);
        state.active.insert(
            job.id.clone(),
            ActiveJob {
                id: job.id.clone(),
                kind: job.kind.clone(),
                target: job.target.clone(),
                started_at,
                progress: None,
                duration_ms: duration_ms.filter(|d| *d > 0),
            },
        );
    }

    /// 세부 진행률을 갱신한다. 의미 있는 변화가 있어 UI에 알릴 만하면 `true`.
    pub(crate) fn update(&self, job_id: &str, progress: f32) -> bool {
        if !progress.is_finite() {
            return false;
        }
        let clamped = progress.clamp(0.0, 1.0);
        let mut state = lock(&self.state);
        let Some(active) = state.active.get_mut(job_id) else {
            return false;
        };
        let changed = match active.progress {
            None => true,
            Some(prev) => (clamped - prev).abs() >= PROGRESS_STEP,
        };
        active.progress = Some(clamped);
        changed
    }

    /// 후보 전환 시 이전 후보가 보고한 세부 진행률을 비운다.
    pub(crate) fn clear_progress(&self, job_id: &str) {
        if let Some(active) = lock(&self.state).active.get_mut(job_id) {
            active.progress = None;
        }
    }

    /// 작업이 끝났을 때 호출한다. 성공이면 완료 수와 EWMA 표본을 갱신하고,
    /// `remaining_non_held == 0`이면 배치 완료 카운터를 초기화한다.
    pub(crate) fn finish(
        &self,
        job: &Job,
        succeeded: bool,
        elapsed_ms: i64,
        duration_ms: Option<i64>,
        remaining_non_held: usize,
    ) {
        let mut state = lock(&self.state);
        state.active.remove(&job.id);
        if succeeded {
            state.completed.add(&job.kind);
            if elapsed_ms > 0 {
                match job.kind.as_str() {
                    TRANSCRIBE => {
                        if let Some(dur) = duration_ms.filter(|d| *d > 0) {
                            state.transcribe_rtf =
                                ewma(state.transcribe_rtf, elapsed_ms as f64 / dur as f64);
                        }
                    }
                    SUMMARIZE => {
                        state.summarize_ms = ewma(state.summarize_ms, elapsed_ms as f64);
                    }
                    NOTE => {
                        state.note_ms = ewma(state.note_ms, elapsed_ms as f64);
                    }
                    _ => {}
                }
            }
        }
        // 실행 중이거나 대기 중인 비보류 작업이 없으면 배치를 끝낸다.
        if state.active.is_empty() && remaining_non_held == 0 {
            state.completed.reset();
        }
    }

    pub(crate) fn reset_stt_rate(&self) {
        lock(&self.state).transcribe_rtf = None;
    }

    pub(crate) fn reset_llm_rate(&self) {
        lock(&self.state).summarize_ms = None;
    }

    pub(crate) fn reset_note_rate(&self) {
        lock(&self.state).note_ms = None;
    }

    /// DB의 현재 작업 목록과 녹음 길이(`target -> duration_ms`)로 스냅샷을 계산한다.
    pub(crate) fn snapshot(
        &self,
        jobs: &[Job],
        recording_durations: &HashMap<String, i64>,
        now: i64,
    ) -> QueueProgress {
        let mut state = lock(&self.state);
        let mut transcribe = StageProgress {
            completed: state.completed.transcribe,
            ..StageProgress::default()
        };
        let mut summarize = StageProgress {
            completed: state.completed.summarize,
            ..StageProgress::default()
        };
        let mut note = StageProgress {
            completed: state.completed.note,
            ..StageProgress::default()
        };

        let mut queued_audio_ms: i64 = 0;
        let mut active_jobs = Vec::new();
        let mut active_progress_sum = 0.0f32;

        for job in jobs {
            let stage = match job.kind.as_str() {
                TRANSCRIBE => &mut transcribe,
                SUMMARIZE => &mut summarize,
                NOTE => &mut note,
                _ => continue,
            };
            if let Some(active) = state.active.get(&job.id) {
                stage.active += 1;
                if let Some(p) = active.progress {
                    active_progress_sum += p;
                }
                active_jobs.push(active.clone());
            } else if job.held {
                stage.held += 1;
            } else {
                stage.queued += 1;
                if job.kind == TRANSCRIBE
                    && let Some(dur) = recording_durations.get(&job.target)
                    && *dur > 0
                {
                    queued_audio_ms = queued_audio_ms.saturating_add(*dur);
                }
            }
        }

        active_jobs.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));

        let active = transcribe.active + summarize.active + note.active;
        let queued = transcribe.queued + summarize.queued + note.queued;
        let held = transcribe.held + summarize.held + note.held;

        if active + queued == 0 {
            state.completed.reset();
            transcribe.completed = 0;
            summarize.completed = 0;
            note.completed = 0;
            return QueueProgress {
                held,
                transcribe,
                summarize,
                note,
                ..QueueProgress::default()
            };
        }

        let completed = transcribe.completed + summarize.completed + note.completed;
        let total = completed + active + queued;
        let progress =
            Some(((completed as f32 + active_progress_sum) / total as f32).clamp(0.0, 1.0));

        let eta_ms = compute_eta(
            &state,
            &active_jobs,
            transcribe,
            summarize,
            note,
            queued_audio_ms,
            now,
        );

        QueueProgress {
            completed,
            active,
            queued,
            held,
            progress,
            eta_ms,
            transcribe,
            summarize,
            note,
            active_jobs,
        }
    }
}

fn compute_eta(
    state: &State,
    active_jobs: &[ActiveJob],
    transcribe: StageProgress,
    summarize: StageProgress,
    note: StageProgress,
    queued_audio_ms: i64,
    now: i64,
) -> Option<i64> {
    let transcribe_eta = transcribe_eta_ms(
        state.transcribe_rtf,
        active_jobs.iter().find(|j| j.kind == TRANSCRIBE),
        transcribe.queued,
        queued_audio_ms,
        now,
    );
    let summarize_eta = simple_stage_eta_ms(
        state.summarize_ms,
        active_jobs.iter().find(|j| j.kind == SUMMARIZE),
        summarize.queued,
        now,
    );
    let note_eta = simple_stage_eta_ms(
        state.note_ms,
        active_jobs.iter().find(|j| j.kind == NOTE),
        note.queued,
        now,
    );
    // 세 종류는 별도 스레드로 병렬 실행된다. 추정치가 있는 단계 중 가장 오래 걸리는 값을 쓴다.
    [transcribe_eta, summarize_eta, note_eta]
        .into_iter()
        .flatten()
        .max()
}

fn transcribe_eta_ms(
    rtf: Option<f64>,
    active: Option<&ActiveJob>,
    queued_count: u32,
    queued_audio_ms: i64,
    now: i64,
) -> Option<i64> {
    if active.is_none() && queued_count == 0 {
        return None;
    }
    // 대기 중인 녹음 길이를 아는데 RTF 표본이 없으면 과소 추정을 피한다.
    if queued_count > 0 && queued_audio_ms > 0 && rtf.is_none() {
        return None;
    }
    let mut total = 0.0;
    let mut has_estimate = false;

    if let Some(job) = active {
        let elapsed = (now - job.started_at).max(0) as f64;
        if let Some(p) = job.progress.filter(|p| *p > MIN_RELIABLE_PROGRESS) {
            total += elapsed * (1.0 - p as f64) / p as f64;
            has_estimate = true;
        } else if let (Some(rtf), Some(dur)) = (rtf, job.duration_ms.filter(|d| *d > 0)) {
            total += (rtf * dur as f64 - elapsed).max(0.0);
            has_estimate = true;
        }
    }

    if queued_audio_ms > 0
        && let Some(rtf) = rtf
    {
        total += rtf * queued_audio_ms as f64;
        has_estimate = true;
    }

    has_estimate.then_some(total.round().max(0.0) as i64)
}

fn simple_stage_eta_ms(
    avg_ms: Option<f64>,
    active: Option<&ActiveJob>,
    queued_count: u32,
    now: i64,
) -> Option<i64> {
    let avg = avg_ms?;
    if active.is_none() && queued_count == 0 {
        return None;
    }
    let mut total = avg * f64::from(queued_count);
    if let Some(job) = active {
        let elapsed = (now - job.started_at).max(0) as f64;
        total += (avg - elapsed).max(0.0);
    }
    Some(total.round().max(0.0) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, kind: &str, target: &str, held: bool) -> Job {
        Job {
            id: id.into(),
            kind: kind.into(),
            target: target.into(),
            payload: String::new(),
            attempts: 0,
            next_attempt_at: 0,
            held,
            last_error: None,
            created_at: 0,
        }
    }

    #[test]
    fn no_samples_and_no_reliable_progress_gives_no_eta() {
        let tracker = Tracker::default();
        let j1 = job("j1", TRANSCRIBE, "r1", false);
        let j2 = job("j2", TRANSCRIBE, "r2", false);
        let durations = HashMap::from([("r1".into(), 60_000), ("r2".into(), 60_000)]);

        tracker.begin(&j1, Some(60_000), 1_000);
        let snap = tracker.snapshot(&[j1.clone(), j2.clone()], &durations, 2_000);
        assert_eq!(snap.eta_ms, None);
        assert_eq!(
            (snap.completed, snap.active, snap.queued, snap.held),
            (0, 1, 1, 0)
        );
        assert_eq!(snap.progress, Some(0.0));

        // 0.05 이하의 초기 진행률은 신뢰하지 않는다.
        assert!(tracker.update("j1", 0.05));
        let snap = tracker.snapshot(&[j1, j2], &durations, 3_000);
        assert_eq!(snap.eta_ms, None);
    }

    #[test]
    fn reliable_progress_estimates_single_active_transcribe_without_samples() {
        let tracker = Tracker::default();
        let j1 = job("j1", TRANSCRIBE, "r1", false);
        let durations = HashMap::from([("r1".into(), 60_000)]);
        tracker.begin(&j1, Some(60_000), 1_000);
        assert!(tracker.update("j1", 0.25));

        // 10초 경과, 25% 완료 -> 남은 시간 30초.
        let snap = tracker.snapshot(std::slice::from_ref(&j1), &durations, 11_000);
        assert_eq!(snap.eta_ms, Some(30_000));
        assert_eq!(snap.progress, Some(0.25));

        // 같은 값 근처는 알림을 아낀다.
        assert!(!tracker.update("j1", 0.252));
    }

    #[test]
    fn reliable_progress_does_not_underestimate_unknown_queued_recordings() {
        let tracker = Tracker::default();
        let j1 = job("j1", TRANSCRIBE, "r1", false);
        let j2 = job("j2", TRANSCRIBE, "r2", false);
        let durations = HashMap::from([("r1".into(), 60_000), ("r2".into(), 60_000)]);
        tracker.begin(&j1, Some(60_000), 1_000);
        tracker.update("j1", 0.5);
        // 대기 중인 r2의 속도를 아직 모르므로 ETA를 숨긴다.
        let snap = tracker.snapshot(&[j1, j2], &durations, 11_000);
        assert_eq!(snap.eta_ms, None);
    }

    #[test]
    fn held_jobs_are_excluded_from_denominator_and_batch_resets_when_done() {
        let tracker = Tracker::default();
        let j1 = job("j1", SUMMARIZE, "c1", false);
        let j2 = job("j2", SUMMARIZE, "c2", false);
        let held = job("h1", NOTE, "c3", true);
        let durations = HashMap::new();

        tracker.begin(&j1, None, 0);
        tracker.finish(&j1, true, 10_000, None, 1);

        // 완료 1, 대기 1, 보류 1 -> 분모는 2(50%), 보류는 별도 집계.
        let snap = tracker.snapshot(&[j2.clone(), held.clone()], &durations, 10_000);
        assert_eq!(
            (snap.completed, snap.active, snap.queued, snap.held),
            (1, 0, 1, 1)
        );
        assert_eq!(snap.progress, Some(0.5));
        assert_eq!(snap.eta_ms, Some(10_000));

        // 마지막 비보류 작업이 끝나면 보류가 남아 있어도 배치를 초기화한다.
        tracker.begin(&j2, None, 10_000);
        tracker.finish(&j2, true, 20_000, None, 0);
        let snap = tracker.snapshot(&[held], &durations, 30_000);
        assert_eq!(
            (snap.completed, snap.active, snap.queued, snap.held),
            (0, 0, 0, 1)
        );
        assert_eq!(snap.progress, None);
        assert_eq!(snap.eta_ms, None);
    }

    #[test]
    fn active_job_premarked_held_in_db_still_counts_as_active() {
        let tracker = Tracker::default();
        let j1 = job("j1", SUMMARIZE, "c1", false);
        let j1_in_db = job("j1", SUMMARIZE, "c1", true);
        tracker.begin(&j1, None, 1_000);
        let snap = tracker.snapshot(&[j1_in_db], &HashMap::new(), 2_000);
        assert_eq!((snap.active, snap.held, snap.queued), (1, 0, 0));
    }

    #[test]
    fn ewma_uses_alpha_0_3_and_resets_per_stage() {
        let tracker = Tracker::default();
        let t1 = job("t1", TRANSCRIBE, "r1", false);
        let t2 = job("t2", TRANSCRIBE, "r2", false);
        let t3 = job("t3", TRANSCRIBE, "r3", false);
        let durations = HashMap::from([("r3".into(), 100_000)]);

        // 첫 표본: RTF = 10_000 / 20_000 = 0.5
        tracker.begin(&t1, Some(20_000), 0);
        tracker.finish(&t1, true, 10_000, Some(20_000), 2);
        // 둘째 표본: RTF = 1.0 -> EWMA = 0.3 * 1.0 + 0.7 * 0.5 = 0.65
        tracker.begin(&t2, Some(20_000), 0);
        tracker.finish(&t2, true, 20_000, Some(20_000), 1);

        let snap = tracker.snapshot(std::slice::from_ref(&t3), &durations, 0);
        assert_eq!(snap.eta_ms, Some(65_000));

        // 요약 표본 추가
        let s1 = job("s1", SUMMARIZE, "c1", false);
        let s2 = job("s2", SUMMARIZE, "c2", false);
        tracker.begin(&s1, None, 0);
        tracker.finish(&s1, true, 4_000, None, 2);

        // STT 속도만 초기화하면 요약 추정치는 유지된다.
        tracker.reset_stt_rate();
        let snap = tracker.snapshot(&[t3], &durations, 0);
        assert_eq!(snap.eta_ms, None);
        let snap = tracker.snapshot(std::slice::from_ref(&s2), &durations, 0);
        assert_eq!(snap.eta_ms, Some(4_000));

        tracker.reset_llm_rate();
        let snap = tracker.snapshot(&[s2], &durations, 0);
        assert_eq!(snap.eta_ms, None);
    }
}
