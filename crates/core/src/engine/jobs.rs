//! 전사, 요약, 노트 작업. 종류마다 스레드 하나가 대기열에서 꺼내 한다.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        PoisonError,
        mpsc::{self, Sender},
    },
    time::{Duration, Instant},
};

use jiff::{Timestamp, tz::TimeZone};

use super::{
    Event, Msg, NOTE, SUMMARIZE, Shared, TRANSCRIBE, Topic, lock, now_ms, providers, save_chat,
};
use crate::{
    backend::{AudioFormat, BackendError, BackendResult, LlmMessage, LlmRequest, SttOptions},
    insights::{self, Insights, TokenUsage},
    model::{Backend, ChatMessage, Memory, Source, Task, is_short, new_id},
    platform::PlatformError,
    recording::RecordingFile,
    replacements,
    settings::{Settings, Usage},
    store::{self, Job, Store, StoreError},
    vault::{self, NoteLanguage, NoteOutcome, VaultError},
};

const FIRST_RETRY_MS: i64 = 60_000;
const MAX_RETRY_MS: i64 = 30 * 60_000;
const MAX_ATTEMPTS: u32 = 10;
/// 요약할 때 보여 줄 주제의 수. 글자 수는 `insights`가 다시 줄인다.
const KNOWN_TOPICS: u32 = 50;
/// 앱이 이 문장을 보고 안내를 고른다.
const NO_SPEECH: &str = "no speech was recognized";
/// 기다릴 작업이 없을 때도 이만큼마다 다시 본다. 폰이 잠들면 타이머가 늦을 수 있다.
const IDLE: Duration = Duration::from_secs(3_600);

/// 작업이 끝난 뒤 대기열에서 지우는 일까지 했는지.
enum Outcome {
    Finish,
    /// 결과를 반영하면서 이미 지웠다.
    Settled,
}

pub(super) fn run(shared: &Shared, tx: &Sender<Msg>, kind: &'static str) {
    while !shared.shutdown.is_cancelled() {
        let seen = *lock(&shared.wake.0);
        let now = now_ms();
        let (job, next) = {
            let store = shared.store();
            (store.next_due_job(kind, now), store.next_job_at(kind))
        };
        match job {
            Ok(Some(job)) => {
                if let Err(e) = begin(shared, &job) {
                    log::error!("task={kind}.queue result=failed error={e}");
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
                let duration_ms = (kind == TRANSCRIBE)
                    .then(|| recording_duration(shared, &job.target))
                    .flatten();
                let started_at = now_ms();
                let started = Instant::now();
                shared.progress.begin(&job, duration_ms, started_at);
                shared.changed(&[Topic::Jobs]);
                let result = run_caught(kind, || match kind {
                    TRANSCRIBE => transcribe(shared, tx, &job, duration_ms),
                    SUMMARIZE => summarize(shared, &job),
                    _ => note(shared, &job),
                });
                let elapsed_ms = started.elapsed().as_millis() as i64;
                log::info!(
                    "task={kind} attempt={} took_ms={} result={}",
                    job.attempts + 1,
                    elapsed_ms,
                    match &result {
                        Ok(_) => "ok".to_owned(),
                        Err(e) => format!("failed error={e}"),
                    }
                );
                let succeeded = result.is_ok();
                settle(shared, &job, result, succeeded, elapsed_ms, duration_ms);
            }
            job => {
                if let Err(e) = job {
                    log::error!("task={kind}.queue result=failed error={e}");
                }
                let wait = match next {
                    Ok(Some(at)) => Duration::from_millis(u64::try_from(at - now).unwrap_or(0)),
                    _ => IDLE,
                };
                let guard = lock(&shared.wake.0);
                drop(
                    shared
                        .wake
                        .1
                        .wait_timeout_while(guard, wait.min(IDLE), |n| *n == seen)
                        .unwrap_or_else(PoisonError::into_inner),
                );
            }
        }
    }
}

/// 돌리는 동안 앱이 죽으면 이 값이 남는다.
fn begin(shared: &Shared, job: &Job) -> store::Result<()> {
    let attempts = job.attempts + 1;
    let at = now_ms() + retry_delay(attempts);
    let held = attempts >= MAX_ATTEMPTS;
    let store = shared.store();
    store.start_job(&job.id, attempts, at, held)?;
    if held {
        note_without_summary(shared, &store, job)?;
    }
    Ok(())
}

fn recording_duration(shared: &Shared, target: &str) -> Option<i64> {
    let recording = shared
        .store()
        .recordings()
        .ok()?
        .into_iter()
        .find(|r| r.id == target)?;
    let format = AudioFormat::parse(&recording.codec)?;
    let path = shared.recordings.join(&recording.path);
    lock(&shared.durations).get(&path, format)
}

fn settle(
    shared: &Shared,
    job: &Job,
    result: BackendResult<Outcome>,
    succeeded: bool,
    elapsed_ms: i64,
    duration_ms: Option<i64>,
) {
    let db_result = match result {
        Ok(Outcome::Settled) => Ok(()),
        Ok(Outcome::Finish) => shared.store().finish_job(&job.id),
        // 앱이 끝나는 중이다. 다음 실행이 다시 한다.
        Err(BackendError::Cancelled) => {
            shared
                .store()
                .start_job(&job.id, job.attempts, job.next_attempt_at, false)
        }
        Err(e) => {
            let attempts = job.attempts + 1;
            let held = !matches!(e, BackendError::Retryable(_)) || attempts >= MAX_ATTEMPTS;
            let at = now_ms() + retry_delay(attempts);
            let store = shared.store();
            let result = store.retry_job(&job.id, attempts, at, held, &e.to_string());
            if held {
                result.and_then(|()| note_without_summary(shared, &store, job))
            } else {
                result
            }
        }
    };
    if let Err(e) = db_result {
        // 기록하지 못했으면 같은 작업이 곧바로 다시 나온다. 쉬지 않고 돌지 않게 한다.
        log::error!("task=queue result=failed error={e}");
        std::thread::sleep(Duration::from_secs(1));
    }
    let remaining_non_held = shared
        .store()
        .jobs()
        .map(|jobs| jobs.iter().filter(|j| !j.held && j.id != job.id).count())
        .unwrap_or(0);
    shared
        .progress
        .finish(job, succeeded, elapsed_ms, duration_ms, remaining_non_held);
    shared.changed(&[Topic::Jobs]);
}

/// 짧은 대화의 노트는 요약이 토막인지 정하기를 기다린다. 요약이 멈췄으면 판정 없이 쓴다.
fn note_without_summary(shared: &Shared, store: &Store, job: &Job) -> store::Result<()> {
    if job.kind == SUMMARIZE && !Settings::load(store)?.vault_folder.is_empty() {
        store.put_job(NOTE, &job.target, "", now_ms())?;
        shared.wake();
    }
    Ok(())
}

fn retry_delay(attempts: u32) -> i64 {
    FIRST_RETRY_MS
        .saturating_mul(1 << attempts.saturating_sub(1).min(20))
        .min(MAX_RETRY_MS)
}

fn storage(e: &StoreError) -> BackendError {
    BackendError::Retryable(format!("storage: {e}"))
}

/// 작업 중 패닉이 나도 워커 스레드를 살려 두고, 진행 상태를 해제해 오류로 남긴다.
fn run_caught(
    kind: &'static str,
    f: impl FnOnce() -> BackendResult<Outcome>,
) -> BackendResult<Outcome> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| {
        let msg = panic_message(payload.as_ref());
        log::error!("task={kind}.panic message={msg}");
        Err(BackendError::Permanent(format!(
            "internal error: worker panicked ({msg})"
        )))
    })
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_owned()
    }
}

fn transcribe(
    shared: &Shared,
    tx: &Sender<Msg>,
    job: &Job,
    duration_ms: Option<i64>,
) -> BackendResult<Outcome> {
    let (recording, settings) = {
        let store = shared.store();
        let recordings = store.recordings().map_err(|e| storage(&e))?;
        (
            recordings.into_iter().find(|r| r.id == job.target),
            Settings::load(&store).map_err(|e| storage(&e))?,
        )
    };
    let Some(recording) = recording else {
        return Ok(Outcome::Finish);
    };
    let path = shared.recordings.join(&recording.path);
    let (segments, file, used_backend, used_server) = if path.exists() {
        let format = AudioFormat::parse(&recording.codec)
            .ok_or_else(|| BackendError::Permanent("unknown codec".into()))?;
        let file = RecordingFile {
            path,
            format,
            started_at: recording.started_at,
        };
        let options = SttOptions {
            input: format,
            language: settings.speech_language.clone(),
            terms: settings.terms.clone(),
        };
        // 서버는 끝난 결과를 7일 동안 돌려준다. 말이 없다던 결과를 버려야 다시 전사한다.
        let has_server =
            settings.stt == Backend::Server || settings.stt_fallbacks.contains(&Backend::Server);
        if has_server && job.last_error.as_deref() == Some(NO_SPEECH) {
            for profile in settings.active_servers() {
                match providers::server_for_profile(shared, profile, settings.egress_policy)
                    .and_then(|server| server.forget(&file, &shared.shutdown))
                {
                    Ok(()) => {}
                    Err(BackendError::Cancelled) => return Err(BackendError::Cancelled),
                    Err(e) => {
                        log::warn!(
                            "task=transcribe.forget_retry server={} result=failed error={e}",
                            profile.id
                        );
                    }
                }
            }
        }
        let candidates = providers::stt_candidates(&settings);
        if candidates.is_empty() {
            return Err(
                if settings.egress_policy != crate::settings::EgressPolicy::Standard {
                    BackendError::BlockedByPolicy(
                        "no allowed STT backend under current policy".into(),
                    )
                } else {
                    BackendError::NotConfigured("address")
                },
            );
        }
        let multi = candidates.len() > 1;
        let mut errors = Vec::new();
        let mut chosen = None;
        for (idx, candidate) in candidates.into_iter().enumerate() {
            if idx > 0 {
                shared.progress.clear_progress(&job.id);
            }
            let attempt = match &candidate {
                providers::Candidate::Server(profile) => {
                    let on_progress = |p: f32| {
                        if shared.progress.update(&job.id, p) {
                            shared.changed(&[Topic::Jobs]);
                        }
                    };
                    providers::server_for_profile(shared, profile, settings.egress_policy).and_then(
                        |server| {
                            server.transcribe_with_progress(
                                &file,
                                &options,
                                &shared.shutdown,
                                Some(&on_progress),
                            )
                        },
                    )
                }
                providers::Candidate::OnDevice
                    if crate::backend::tinyasr::is_tinyasr_model(&settings.on_device_stt_model) =>
                {
                    if shared.tinyasr.dir().is_none() {
                        Err(BackendError::NotConfigured("stt model"))
                    } else {
                        let on_progress = |p: f32| {
                            if shared.progress.update(&job.id, p) {
                                shared.changed(&[Topic::Jobs]);
                            }
                        };
                        shared
                            .tinyasr
                            .transcribe_with_progress(
                                &file,
                                &options,
                                &shared.shutdown,
                                duration_ms,
                                Some(&on_progress),
                            )
                            .and_then(|segments| {
                                providers::apply_post_diarizer(
                                    shared,
                                    &settings,
                                    &settings.on_device_stt_model,
                                    &file,
                                    segments,
                                    &shared.shutdown,
                                )
                            })
                    }
                }
                _ => providers::stt_for_candidate(shared, &settings, &candidate)
                    .and_then(|stt| stt.transcribe(&file, &options, &shared.shutdown)),
            };
            match attempt {
                Ok(segments) => {
                    chosen = Some((segments, candidate));
                    break;
                }
                Err(BackendError::Cancelled) => return Err(BackendError::Cancelled),
                Err(e) if providers::should_fallback(&e) => {
                    let label = candidate.label();
                    let annotated = providers::annotate_retryable(&label, e, multi);
                    if multi {
                        log::warn!("task=transcribe.fallback candidate={label} error={annotated}");
                    }
                    errors.push(annotated);
                }
                Err(e) => return Err(e),
            }
        }
        let Some((segments, candidate)) = chosen else {
            return Err(providers::pick_representative(errors));
        };
        let used_backend = candidate.backend();
        let used_server = match candidate {
            providers::Candidate::Server(profile) => Some(profile),
            _ => None,
        };
        if used_backend == Backend::Cloud {
            let seconds = file.duration_ms().unwrap_or(0) as f64 / 1_000.0;
            let result =
                Usage::add_stt(&shared.store(), &providers::file_model(&settings), seconds);
            if let Err(e) = result {
                log::warn!("task=usage result=failed error={e}");
            }
        }
        // 기기의 원본은 이미 지웠다. 비었다고 버리면 유일한 사본이 사라진다.
        let heard = segments.iter().any(|s| !s.text.trim().is_empty());
        if recording.source == Source::Sdcard && !heard {
            return Err(BackendError::Permanent(NO_SPEECH.into()));
        }
        let mut segments = segments;
        replacements::apply_to_segments(&mut segments, &settings.replacements);
        (segments, Some(file), used_backend, used_server)
    } else {
        log::warn!("task=transcribe result=missing_file");
        (Vec::new(), None, settings.stt, None)
    };
    let (reply, done) = mpsc::channel();
    let msg = Msg::Transcribed(recording, segments, used_backend, reply);
    tx.send(msg).map_err(|_| BackendError::Cancelled)?;
    done.recv()
        .map_err(|_| BackendError::Cancelled)?
        .map_err(|e| storage(&e))?;
    // 저장한 뒤에 실제 전사한 서버의 사본을 지운다. 못 지워도 서버가 7일 뒤에 지운다.
    if let (Some(profile), Some(file)) = (used_server, file)
        && let Err(e) = providers::server_for_profile(shared, &profile, settings.egress_policy)
            .and_then(|server| server.forget(&file, &shared.shutdown))
    {
        log::warn!(
            "task=transcribe.forget server={} result=failed error={e}",
            profile.id
        );
    }
    Ok(Outcome::Settled)
}

fn add_tokens(shared: &Shared, settings: &Settings, backend: Backend, usage: TokenUsage) {
    if backend != Backend::Cloud || usage == TokenUsage::default() {
        return;
    }
    let model = providers::llm_model(settings);
    if let Err(e) = Usage::add_llm(&shared.store(), &model, usage.input, usage.output) {
        log::warn!("task=usage result=failed error={e}");
    }
}

/// 짧은 질문 하나로 키, 주소, 모델을 한꺼번에 확인한다. 모델 목록은 키 없이도 주는 업체가 있다.
fn test_llm_request() -> LlmRequest {
    LlmRequest {
        system: String::new(),
        messages: vec![LlmMessage {
            from_user: true,
            text: "Reply with OK.".into(),
        }],
        // 추론 모델이 생각하다 답을 내지 못하지 않을 만큼.
        max_tokens: 1_024,
        json_schema: None,
        session_id: Some(format!("test-{}", new_id())),
    }
}

pub(super) fn test_llm(shared: &Shared, settings: &Settings) -> BackendResult<()> {
    let request = test_llm_request();
    let reply = providers::llm(shared, settings)?.complete(&request, &shared.shutdown)?;
    let usage = TokenUsage {
        input: reply.input_tokens,
        output: reply.output_tokens,
    };
    add_tokens(shared, settings, settings.llm, usage);
    Ok(())
}

/// 1순위 LLM 설정을 바꾸지 않고 지정한 클라우드 제공자의 키·주소·모델·헤더를 시험한다.
pub(super) fn test_cloud_llm(
    shared: &Shared,
    settings: &Settings,
    provider: crate::settings::CloudLlm,
) -> BackendResult<()> {
    let request = test_llm_request();
    let reply = providers::llm_for_cloud_provider(shared, settings, provider)?
        .complete(&request, &shared.shutdown)?;
    let usage = TokenUsage {
        input: reply.input_tokens,
        output: reply.output_tokens,
    };
    add_tokens(shared, settings, Backend::Cloud, usage);
    Ok(())
}

/// 1순위 LLM 설정을 바꾸지 않고 현재 선택된 로컬 ACP 에이전트를 시험한다.
pub(super) fn test_acp_llm(shared: &Shared, settings: &Settings) -> BackendResult<()> {
    let request = test_llm_request();
    let _reply = providers::llm_for_acp(shared, settings)?.complete(&request, &shared.shutdown)?;
    Ok(())
}

#[derive(serde::Deserialize)]
struct CalendarContextEvent {
    title: String,
    start_ms: i64,
    end_ms: i64,
}

const CALENDAR_CONTEXT_KEY: &str = "calendar_context_events";
const CALENDAR_OVERLAP_PAD_MS: i64 = 10 * 60_000;

fn overlapping_calendar_titles(store: &Store, conv: &crate::model::Conversation) -> Vec<String> {
    let Ok(Some(events)) = store.get::<Vec<CalendarContextEvent>>(CALENDAR_CONTEXT_KEY) else {
        return Vec::new();
    };
    let start_ms = conv.created_at.saturating_sub(CALENDAR_OVERLAP_PAD_MS);
    let end_ms = conv
        .segments
        .iter()
        .filter_map(|s| s.end_at)
        .max()
        .unwrap_or(conv.created_at)
        .saturating_add(CALENDAR_OVERLAP_PAD_MS);
    let mut out = Vec::new();
    for ev in events {
        let title = ev.title.trim();
        if title.is_empty() {
            continue;
        }
        if ev.start_ms <= end_ms
            && ev.end_ms >= start_ms
            && !out.iter().any(|t: &String| t == title)
        {
            out.push(title.to_owned());
            if out.len() >= 10 {
                break;
            }
        }
    }
    out
}

fn summarize(shared: &Shared, job: &Job) -> BackendResult<Outcome> {
    let (conversation, settings, topics, calendar_titles) = {
        let store = shared.store();
        let conversation = store.conversation(&job.target).map_err(|e| storage(&e))?;
        let settings = Settings::load(&store).map_err(|e| storage(&e))?;
        let topics = store.used_topics(KNOWN_TOPICS).map_err(|e| storage(&e))?;
        let calendar_titles = match (&conversation, settings.use_calendar_context_for_summary) {
            (Some(conv), true) => overlapping_calendar_titles(&store, conv),
            _ => Vec::new(),
        };
        (conversation, settings, topics, calendar_titles)
    };
    let Some(conversation) = conversation else {
        return Ok(Outcome::Finish);
    };
    // 요약 끄기(전사 전용)에서는 보류·경고 없이 작업을 마치고 노트만 갱신한다.
    if settings.llm == Backend::Disabled {
        if !settings.vault_folder.is_empty() {
            let store = shared.store();
            let _ = store.put_job(NOTE, &job.target, "", now_ms());
            shared.wake();
        }
        return Ok(Outcome::Finish);
    }
    let candidates = providers::llm_candidates(&settings);
    if candidates.is_empty() {
        return Err(
            if settings.egress_policy != crate::settings::EgressPolicy::Standard {
                BackendError::BlockedByPolicy("no allowed LLM backend under current policy".into())
            } else {
                BackendError::NotConfigured("address")
            },
        );
    }
    let multi = candidates.len() > 1;
    let mut errors = Vec::new();
    let mut chosen = None;
    for candidate in candidates {
        let backend = candidate.backend();
        let llm = match providers::llm_for_candidate(shared, &settings, &candidate) {
            Ok(llm) => llm,
            Err(BackendError::Cancelled) => return Err(BackendError::Cancelled),
            Err(e) if providers::should_fallback(&e) => {
                let label = candidate.label();
                let annotated = providers::annotate_retryable(&label, e, multi);
                if multi {
                    log::warn!("task=summarize.fallback candidate={label} error={annotated}");
                }
                errors.push(annotated);
                continue;
            }
            Err(e) => return Err(e),
        };
        let cal_slice: &[String] = if backend == Backend::OnDevice
            || settings.egress_policy != crate::settings::EgressPolicy::DeviceOnly
        {
            &calendar_titles
        } else {
            &[]
        };
        let session_id = format!("conv-{}", conversation.id);
        let (usage, result) = insights::summarize_with_session(
            llm.as_ref(),
            &conversation.segments,
            &topics,
            &settings.terms,
            &settings.replacements,
            cal_slice,
            Some(&session_id),
            conversation.created_at,
            &TimeZone::system(),
            &shared.shutdown,
        );
        // 나눠 요약하는 도중 실패한 클라우드 요청에서 이미 돌려받은 토큰은 기존처럼 더한다.
        add_tokens(shared, &settings, backend, usage);
        match result {
            Ok(insights) => {
                chosen = Some((insights, backend));
                break;
            }
            Err(BackendError::Cancelled) => return Err(BackendError::Cancelled),
            Err(e) if providers::should_fallback(&e) => {
                let label = candidate.label();
                let annotated = providers::annotate_retryable(&label, e, multi);
                if multi {
                    log::warn!("task=summarize.fallback candidate={label} error={annotated}");
                }
                errors.push(annotated);
            }
            Err(e) => return Err(e),
        }
    }
    let Some((insights, used_llm)) = chosen else {
        return Err(providers::pick_representative(errors));
    };
    let mut store = shared.store();
    store
        .transaction(|s| {
            // 요약하는 동안 사용자가 고치거나 다시 요약하라고 했으면 이 결과는 낡았다.
            if !s.has_job(&job.id)? {
                return Ok(());
            }
            apply(s, &job.target, &insights, used_llm, &settings)?;
            // 함께 지우지 않으면 방금 등록한 노트가 이 요약을 더 기다린다.
            s.finish_job(&job.id)
        })
        .map_err(|e| storage(&e))?;
    drop(store);
    shared.changed(&[
        Topic::Conversations,
        Topic::Memories,
        Topic::Tasks,
        Topic::Jobs,
    ]);
    shared.wake();
    Ok(Outcome::Settled)
}

/// 결과를 한 번에 반영한다. 그사이 지워진 대화면 아무것도 만들지 않는다.
fn apply(
    store: &Store,
    id: &str,
    insights: &Insights,
    llm: Backend,
    settings: &Settings,
) -> store::Result<()> {
    if store.conversation(id)?.is_none() {
        return Ok(());
    }
    store.update_insights(id, &insights.title, &insights.summary, llm)?;
    store.set_topics(id, &insights.topics)?;
    let suggestions_key = replacements::suggestions_key(id);
    if insights.corrections.is_empty() {
        store.delete(&suggestions_key)?;
    } else {
        store.put(&suggestions_key, &insights.corrections)?;
    }
    // 앞선 요약에서 나온 것이 있어도 뜻이 있는 대화다.
    let kept = !store.memories_from(id)?.is_empty() || !store.tasks_from(id)?.is_empty();
    store.judge_fragment(id, insights.fragment && !kept)?;
    let now = now_ms();
    for content in &insights.memories {
        if !store.has_similar_memory(content)? {
            store.save_memory(&Memory {
                id: new_id(),
                content: content.clone(),
                category: "fact".into(),
                created_at: now,
                source_conversation_id: Some(id.into()),
            })?;
        }
    }
    for task in &insights.tasks {
        if !store.has_similar_open_task(&task.title)? {
            store.save_task(&Task {
                id: new_id(),
                title: task.title.clone(),
                description: None,
                due_date: task.due_date,
                created_at: now,
                source_conversation_id: Some(id.into()),
                is_completed: false,
                notification_id: store.next_notification_id()?,
            })?;
        }
    }
    if !settings.vault_folder.is_empty() {
        store.put_job(NOTE, id, "", now)?;
    }
    Ok(())
}

fn note(shared: &Shared, job: &Job) -> BackendResult<Outcome> {
    let (settings, conversation) = {
        let store = shared.store();
        (
            Settings::load(&store).map_err(|e| storage(&e))?,
            store.conversation(&job.target).map_err(|e| storage(&e))?,
        )
    };
    if settings.vault_folder.is_empty() {
        return Ok(Outcome::Finish);
    }
    if let Some(c) = &conversation
        && is_short(&c.segments)
        && shared
            .store()
            .awaits_judgement(&c.id)
            .map_err(|e| storage(&e))?
    {
        // 요약이 끝나거나 멈추면 다시 등록된다.
        return Ok(Outcome::Finish);
    }
    let (folder, tz) = (shared.platform.vault.as_ref(), TimeZone::system());
    let outcome = if let Some(date) = vault::day_of(&job.target) {
        vault::write_day(&shared.store, folder, date, &tz)
    } else {
        let language = conversation
            .as_ref()
            .map_or(NoteLanguage::English, vault::language_of);
        if job.payload == "force" {
            vault::write_note_force(&shared.store, folder, &job.target, &tz, language)
        } else {
            vault::write_note(&shared.store, folder, &job.target, &tz, language)
        }
    };
    if let (Some(c), Ok(_)) = (conversation, &outcome) {
        // 링크할 경로가 정해졌다. 먼저 등록된 노트들이 끝난 뒤에 한 번만 쓰인다.
        vault::queue_day(&shared.store(), c.created_at, &tz, now_ms()).map_err(|e| storage(&e))?;
    }
    // 앱이 이 문장들로 안내를 고른다(`Texts.kt`).
    match outcome {
        Ok(NoteOutcome::ExternallyModified) => Err(BackendError::Permanent(
            "note was edited outside the app".into(),
        )),
        Ok(NoteOutcome::NoMarkers) => Err(BackendError::Permanent(
            "daily note has no usable markers".into(),
        )),
        Ok(NoteOutcome::NotMoved) => Err(BackendError::Permanent(
            "daily note was updated but not moved to the new path".into(),
        )),
        Ok(_) => Ok(Outcome::Finish),
        Err(VaultError::Platform(PlatformError::AccessLost(_))) => {
            Err(BackendError::NotConfigured("vault folder"))
        }
        Err(VaultError::Platform(PlatformError::Failed(e))) => Err(BackendError::Retryable(e)),
        Err(VaultError::PathRule(_)) => Err(BackendError::NotConfigured("note path rule")),
        Err(VaultError::Store(e)) => Err(storage(&e)),
    }
}

/// 같은 날의 채팅 기록이 유지되는 동안 안정적인 세션 ID(`chat-<YYYY-MM-DD>[-<id>]`)를 만든다.
/// 기록을 지우고 새로 묻거나 날짜가 바뀌면 새 세션 ID가 부여된다.
fn chat_session_id(messages: &[ChatMessage], now: i64, tz: &TimeZone) -> String {
    let day = Timestamp::from_millisecond(now)
        .unwrap_or_default()
        .to_zoned_datetime(tz.clone())
        .date();
    let first_id = messages
        .iter()
        .find(|m| {
            Timestamp::from_millisecond(m.created_at)
                .unwrap_or_default()
                .to_zoned_datetime(tz.clone())
                .date()
                == day
        })
        .map(|m| m.id.trim())
        .filter(|id| !id.is_empty());
    match first_id {
        Some(id) => format!("chat-{day}-{id}"),
        None => format!("chat-{day}"),
    }
}

/// 질문에 답하고 채팅에 남긴다. 질문은 부르기 전에 저장돼 있다.
pub(super) fn answer(shared: &Shared, question: &str) {
    let result = (|| {
        let now = now_ms();
        let tz = TimeZone::system();
        let (settings, memories, recent, chat_history) = {
            let store = shared.store();
            (
                Settings::load(&store).map_err(|e| storage(&e))?,
                store.memories().map_err(|e| storage(&e))?,
                store.conversations("", 5, 0).map_err(|e| storage(&e))?,
                store.chat(200).map_err(|e| storage(&e))?,
            )
        };
        let session_id = chat_session_id(&chat_history, now, &tz);
        let candidates = providers::llm_candidates(&settings);
        if candidates.is_empty() {
            return Err(
                if settings.llm != Backend::Disabled
                    && settings.egress_policy != crate::settings::EgressPolicy::Standard
                {
                    BackendError::BlockedByPolicy(
                        "no allowed LLM backend under current policy".into(),
                    )
                } else {
                    BackendError::NotConfigured("address")
                },
            );
        }
        let multi = candidates.len() > 1;
        let mut errors = Vec::new();
        let mut chosen = None;
        for candidate in candidates {
            let backend = candidate.backend();
            let llm = match providers::llm_for_candidate(shared, &settings, &candidate) {
                Ok(llm) => llm,
                Err(BackendError::Cancelled) => return Err(BackendError::Cancelled),
                Err(e) if providers::should_fallback(&e) => {
                    let label = candidate.label();
                    let annotated = providers::annotate_retryable(&label, e, multi);
                    if multi {
                        log::warn!("task=answer.fallback candidate={label} error={annotated}");
                    }
                    errors.push(annotated);
                    continue;
                }
                Err(e) => return Err(e),
            };
            let (usage, answer) = insights::answer_with_session(
                llm.as_ref(),
                question,
                &memories,
                &recent,
                &settings.terms,
                Some(&session_id),
                now,
                &tz,
                &shared.shutdown,
            );
            add_tokens(shared, &settings, backend, usage);
            match answer {
                Ok(answer) => {
                    chosen = Some(answer);
                    break;
                }
                Err(BackendError::Cancelled) => return Err(BackendError::Cancelled),
                Err(e) if providers::should_fallback(&e) => {
                    let label = candidate.label();
                    let annotated = providers::annotate_retryable(&label, e, multi);
                    if multi {
                        log::warn!("task=answer.fallback candidate={label} error={annotated}");
                    }
                    errors.push(annotated);
                }
                Err(e) => return Err(e),
            }
        }
        let Some(answer) = chosen else {
            return Err(providers::pick_representative(errors));
        };
        save_chat(shared, &answer, false).map_err(|e| storage(&e))?;
        Ok(answer)
    })();
    match result {
        Ok(answer) => shared.emit(Event::Answer {
            question: question.into(),
            answer,
        }),
        Err(e) => {
            log::warn!("task=answer result=failed error={e}");
            shared.emit(Event::AnswerFailed(e));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_back_off_to_a_ceiling() {
        let minutes: Vec<_> = (1..=10).map(|n| retry_delay(n) / 60_000).collect();
        assert_eq!(minutes, [1, 2, 4, 8, 16, 30, 30, 30, 30, 30]);
    }

    #[test]
    fn run_caught_turns_panics_into_errors() {
        let ok = run_caught("transcribe", || Ok(Outcome::Finish));
        assert!(matches!(ok, Ok(Outcome::Finish)));

        let err = run_caught("transcribe", || panic!("boom"));
        assert!(matches!(
            err,
            Err(BackendError::Permanent(ref msg)) if msg.contains("boom")
        ));

        let owned = run_caught("summarize", || panic!("{}", "owned boom".to_owned()));
        assert!(matches!(
            owned,
            Err(BackendError::Permanent(ref msg)) if msg.contains("owned boom")
        ));
    }

    #[test]
    fn chat_session_id_is_stable_within_same_day_and_changes_on_reset_or_new_day() {
        let tz = TimeZone::fixed(jiff::tz::offset(9));
        let day1 = 1_782_000_000_000; // 2026-06-21 09:00 KST
        let day2 = day1 + 24 * 3_600_000;
        let msg = |id: &str, created_at: i64| ChatMessage {
            id: id.into(),
            conversation_id: None,
            text: "q".into(),
            is_user: true,
            created_at,
        };
        let first = chat_session_id(&[msg("u1", day1)], day1, &tz);
        let second = chat_session_id(
            &[msg("u1", day1), msg("u2", day1 + 60_000)],
            day1 + 60_000,
            &tz,
        );
        assert_eq!(first, "chat-2026-06-21-u1");
        assert_eq!(first, second);
        let cleared = chat_session_id(&[msg("u3", day1 + 120_000)], day1 + 120_000, &tz);
        assert_eq!(cleared, "chat-2026-06-21-u3");
        assert_ne!(first, cleared);
        let next_day = chat_session_id(&[msg("u1", day1), msg("u4", day2)], day2, &tz);
        assert_eq!(next_day, "chat-2026-06-22-u4");
        assert_ne!(first, next_day);
        assert_eq!(chat_session_id(&[], day1, &tz), "chat-2026-06-21");
    }
}
