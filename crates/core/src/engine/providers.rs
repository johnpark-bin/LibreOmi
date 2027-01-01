//! 설정에서 고른 백엔드를 만든다. 키가 없으면 백엔드가 요청 없이 `NotConfigured`를 돌려준다.

use super::Shared;
use crate::{
    backend::{
        BackendError, BackendResult, LlmBackend, SttBackend, anthropic::Anthropic,
        deepgram::Deepgram, gemini::Gemini, http, openai::OpenAi, server::Server, tinyasr,
    },
    model::Backend,
    platform::SecretStore,
    settings::{
        self, CloudLlm, CloudStt, DEFAULT_SERVER_ID, EgressPolicy, SecretKey, ServerProfile,
        Settings,
    },
};

/// 실행 후보 체인의 한 항목. `Backend::Server`는 활성 프로파일마다 하나씩 펼쳐진다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Candidate {
    OnDevice,
    Cloud,
    Server(ServerProfile),
    Acp,
}

impl Candidate {
    pub(super) fn backend(&self) -> Backend {
        match self {
            Self::OnDevice => Backend::OnDevice,
            Self::Cloud => Backend::Cloud,
            Self::Server(_) => Backend::Server,
            Self::Acp => Backend::Acp,
        }
    }

    pub(super) fn label(&self) -> String {
        match self {
            Self::OnDevice => "on_device".into(),
            Self::Cloud => "cloud".into(),
            Self::Server(profile) if !profile.name.is_empty() => {
                format!("server({})", profile.name)
            }
            Self::Server(profile) => format!("server({})", profile.id),
            Self::Acp => "acp".into(),
        }
    }
}

/// 실시간 전사 대상(OD-4).
pub(super) enum LiveTarget {
    Backend(Box<dyn SttBackend>),
    /// 1순위 활성 서버가 없지만 Fallback이 설정돼 있어 녹음 스풀링만 수행한다.
    SpoolOnly(BackendError),
}

fn secret(shared: &Shared, key: SecretKey) -> BackendResult<String> {
    // 잠긴 화면처럼 잠시 읽지 못하는 때가 있다. 키가 없는 것과 구분한다.
    shared
        .platform
        .secrets
        .get(key.as_str())
        .map(Option::unwrap_or_default)
        .map_err(|e| BackendError::Retryable(format!("secret store: {e}")))
}

/// 구 `"server_token"`을 `"server_token:default"`로 무손실 복사한다.
/// 복사 성공 전(및 호환 유지 중)에는 원본 `"server_token"`을 지우지 않는다.
pub(super) fn migrate_legacy_server_token(secrets: &dyn SecretStore) -> BackendResult<()> {
    let default_key = settings::server_token_key(DEFAULT_SERVER_ID);
    let existing = secrets
        .get(&default_key)
        .map_err(|e| BackendError::Retryable(format!("secret store: {e}")))?;
    if existing.is_some_and(|v| !v.trim().is_empty()) {
        return Ok(());
    }
    let legacy = secrets
        .get(SecretKey::ServerToken.as_str())
        .map_err(|e| BackendError::Retryable(format!("secret store: {e}")))?;
    if let Some(value) = legacy.filter(|v| !v.trim().is_empty()) {
        secrets
            .set(&default_key, value.trim())
            .map_err(|e| BackendError::Retryable(format!("secret store: {e}")))?;
    }
    Ok(())
}

pub(super) fn server_token(shared: &Shared, id: &str) -> BackendResult<String> {
    let key = settings::server_token_key(id);
    let value = shared
        .platform
        .secrets
        .get(&key)
        .map_err(|e| BackendError::Retryable(format!("secret store: {e}")))?;
    if let Some(value) = value.filter(|v| !v.trim().is_empty()) {
        return Ok(value.trim().to_owned());
    }
    if id == DEFAULT_SERVER_ID {
        migrate_legacy_server_token(shared.platform.secrets.as_ref())?;
        let migrated = shared
            .platform
            .secrets
            .get(&key)
            .map_err(|e| BackendError::Retryable(format!("secret store: {e}")))?;
        return Ok(migrated.unwrap_or_default().trim().to_owned());
    }
    Ok(String::new())
}

pub(super) fn candidate_allowed(policy: EgressPolicy, candidate: &Candidate) -> bool {
    match policy {
        EgressPolicy::Standard => true,
        EgressPolicy::PrivateOnly => !matches!(candidate, Candidate::Cloud | Candidate::Acp),
        EgressPolicy::DeviceOnly => matches!(candidate, Candidate::OnDevice),
    }
}

fn check_candidate_policy(policy: EgressPolicy, candidate: &Candidate) -> BackendResult<()> {
    if candidate_allowed(policy, candidate) {
        return Ok(());
    }
    let reason = match (policy, candidate) {
        (EgressPolicy::PrivateOnly, Candidate::Cloud) => "cloud blocked in private-only mode",
        (EgressPolicy::PrivateOnly, Candidate::Acp) => "acp blocked in private-only mode",
        (EgressPolicy::DeviceOnly, Candidate::Cloud) => "cloud blocked in device-only mode",
        (EgressPolicy::DeviceOnly, Candidate::Acp) => "acp blocked in device-only mode",
        (EgressPolicy::DeviceOnly, Candidate::Server(_)) => "server blocked in device-only mode",
        _ => "blocked by egress policy",
    };
    Err(BackendError::BlockedByPolicy(reason.into()))
}

pub(super) fn server_for_profile(
    shared: &Shared,
    profile: &ServerProfile,
    policy: EgressPolicy,
) -> BackendResult<Server> {
    if policy == EgressPolicy::DeviceOnly {
        return Err(BackendError::BlockedByPolicy(
            "server blocked in device-only mode".into(),
        ));
    }
    let token = server_token(shared, &profile.id)?;
    Ok(Server::new(&profile.url, &token).with_local_only(policy == EgressPolicy::PrivateOnly))
}

pub(super) fn server(shared: &Shared, settings: &Settings) -> BackendResult<Server> {
    if settings.egress_policy == EgressPolicy::DeviceOnly {
        return Err(BackendError::BlockedByPolicy(
            "server blocked in device-only mode".into(),
        ));
    }
    let profile = settings
        .active_servers()
        .into_iter()
        .next()
        .ok_or(BackendError::NotConfigured("address"))?;
    server_for_profile(shared, profile, settings.egress_policy)
}

/// 연결 시험용: 활성 여부와 무관하게 지정된 ID의 단일 서버 프로파일만 연다.
pub(super) fn server_by_id(
    shared: &Shared,
    settings: &Settings,
    id: &str,
) -> BackendResult<Server> {
    if settings.egress_policy == EgressPolicy::DeviceOnly {
        return Err(BackendError::BlockedByPolicy(
            "server blocked in device-only mode".into(),
        ));
    }
    let id = id.trim();
    if !settings::is_valid_server_id(id) {
        return Err(BackendError::Permanent("invalid server id".into()));
    }
    let profile = settings
        .servers
        .iter()
        .find(|s| s.id == id)
        .ok_or(BackendError::NotConfigured("server profile"))?;
    server_for_profile(shared, profile, settings.egress_policy)
}

fn expand_candidates(
    primary: Backend,
    fallbacks: &[Backend],
    settings: &Settings,
    allow_acp: bool,
) -> Vec<Candidate> {
    let mut order = Vec::with_capacity(1 + fallbacks.len());
    order.push(primary);
    order.extend(if allow_acp {
        settings::clean_fallbacks(primary, fallbacks)
    } else {
        settings::clean_stt_fallbacks(primary, fallbacks)
    });

    let mut out = Vec::new();
    for backend in order {
        match backend {
            Backend::Disabled => {}
            Backend::Acp if allow_acp => out.push(Candidate::Acp),
            Backend::Acp => {}
            Backend::OnDevice => out.push(Candidate::OnDevice),
            Backend::Cloud => out.push(Candidate::Cloud),
            Backend::Server => {
                for profile in settings.active_servers() {
                    out.push(Candidate::Server(profile.clone()));
                }
            }
        }
    }
    out.into_iter()
        .filter(|c| candidate_allowed(settings.egress_policy, c))
        .collect()
}

pub(super) fn stt_candidates(settings: &Settings) -> Vec<Candidate> {
    expand_candidates(settings.stt, &settings.stt_fallbacks, settings, false)
}

pub(super) fn llm_candidates(settings: &Settings) -> Vec<Candidate> {
    if settings.llm == Backend::Disabled {
        return Vec::new();
    }
    expand_candidates(settings.llm, &settings.llm_fallbacks, settings, true)
}

/// Fallback 전환 대상 오류인지 판별한다(OA-9).
pub(super) fn should_fallback(error: &BackendError) -> bool {
    matches!(
        error,
        BackendError::Retryable(_)
            | BackendError::NotConfigured(_)
            | BackendError::BlockedByPolicy(_)
    )
}

fn error_rank(error: &BackendError) -> u8 {
    match error {
        BackendError::Retryable(_) => 4,
        BackendError::NotConfigured(_) => 3,
        BackendError::BlockedByPolicy(_) => 2,
        BackendError::Permanent(_) => 1,
        BackendError::Cancelled => 0,
    }
}

/// 모든 후보가 실패했을 때 대표 오류를 고른다: `Retryable > NotConfigured > Permanent`.
pub(super) fn pick_representative(errors: Vec<BackendError>) -> BackendError {
    errors
        .into_iter()
        .max_by_key(error_rank)
        .unwrap_or(BackendError::NotConfigured("address"))
}

pub(super) fn annotate_retryable(label: &str, error: BackendError, multi: bool) -> BackendError {
    match error {
        BackendError::Retryable(msg) if multi => {
            BackendError::Retryable(http::short(&format!("{label}: {msg}")))
        }
        other => other,
    }
}

pub(super) fn stt_live(shared: &Shared, settings: &Settings) -> BackendResult<LiveTarget> {
    let primary_candidate = match settings.stt {
        Backend::OnDevice | Backend::Disabled | Backend::Acp => Candidate::OnDevice,
        Backend::Cloud => Candidate::Cloud,
        Backend::Server => {
            if let Some(profile) = settings.active_servers().into_iter().next() {
                let candidate = Candidate::Server(profile.clone());
                if let Err(blocked) = check_candidate_policy(settings.egress_policy, &candidate) {
                    if !stt_candidates(settings).is_empty() {
                        return Ok(LiveTarget::SpoolOnly(blocked));
                    }
                    return Err(blocked);
                }
                return Ok(LiveTarget::Backend(Box::new(server_for_profile(
                    shared,
                    profile,
                    settings.egress_policy,
                )?)));
            }
            let has_fallback = !stt_candidates(settings).is_empty();
            if has_fallback {
                return Ok(LiveTarget::SpoolOnly(BackendError::NotConfigured(
                    "address",
                )));
            }
            return Err(BackendError::NotConfigured("address"));
        }
    };
    if let Err(blocked) = check_candidate_policy(settings.egress_policy, &primary_candidate) {
        if !stt_candidates(settings).is_empty() {
            return Ok(LiveTarget::SpoolOnly(blocked));
        }
        return Err(blocked);
    }
    Ok(LiveTarget::Backend(stt_for_candidate(
        shared,
        settings,
        &primary_candidate,
    )?))
}

pub(super) fn apply_post_diarizer(
    shared: &Shared,
    settings: &Settings,
    model_id: &str,
    recording: &crate::recording::RecordingFile,
    segments: Vec<crate::model::Segment>,
    cancel: &crate::backend::Cancel,
) -> BackendResult<Vec<crate::model::Segment>> {
    if segments.is_empty()
        || !crate::diarization::should_run_on_device_diarization(settings, model_id)
    {
        return Ok(segments);
    }
    let Some(diarizer) = super::lock(&shared.post_diarizer).clone() else {
        return Ok(segments);
    };
    run_post_diarizer_fn(&diarizer, model_id, recording, segments, cancel)
}

fn run_post_diarizer_fn(
    diarizer: &super::PostDiarizer,
    model_id: &str,
    recording: &crate::recording::RecordingFile,
    mut segments: Vec<crate::model::Segment>,
    cancel: &crate::backend::Cancel,
) -> BackendResult<Vec<crate::model::Segment>> {
    if segments.is_empty() {
        return Ok(segments);
    }
    cancel.check()?;
    let mut turns = diarizer(recording, model_id, &segments, cancel);
    cancel.check()?;
    if turns.is_empty() {
        return Ok(segments);
    }
    crate::diarization::compact_speaker_turns(&mut turns);
    let abs_indices: Vec<usize> = segments
        .iter()
        .enumerate()
        .filter_map(|(i, seg)| {
            (!seg.is_user && seg.start_at.is_some() && seg.end_at.is_some()).then_some(i)
        })
        .collect();
    let all_non_user_abs = !abs_indices.is_empty()
        && abs_indices.len() == segments.iter().filter(|seg| !seg.is_user).count();
    if all_non_user_abs {
        // `PostDiarizer` 계약은 오디오 파일 기준 상대 ms(`0..duration_ms`)다.
        for turn in &mut turns {
            turn.start_ms = recording.started_at.saturating_add(turn.start_ms);
            turn.end_ms = recording.started_at.saturating_add(turn.end_ms);
        }
        crate::diarization::apply_turns_preserving_user(&mut segments, &turns, true);
    } else if !abs_indices.is_empty() {
        // 혼합 시각에서는 상대 ms 턴으로 절대 시각 조각을 오비교하지 않고, 절대 시각 보유 조각만 변환해 배정한다.
        for turn in &mut turns {
            turn.start_ms = recording.started_at.saturating_add(turn.start_ms);
            turn.end_ms = recording.started_at.saturating_add(turn.end_ms);
        }
        let max_existing = segments
            .iter()
            .map(|s| s.speaker_id)
            .max()
            .unwrap_or(0)
            .max(0);
        let offset = max_existing.saturating_add(1);
        for turn in &mut turns {
            turn.speaker_id = turn.speaker_id.max(0).saturating_add(offset);
        }
        let mut target: Vec<crate::model::Segment> =
            abs_indices.iter().map(|&i| segments[i].clone()).collect();
        crate::diarization::assign_speakers_by_overlap(&mut target, &turns);
        for (&i, seg) in abs_indices.iter().zip(target) {
            segments[i].speaker_id = seg.speaker_id;
        }
        crate::diarization::compact_segment_speakers(&mut segments);
    } else {
        crate::diarization::apply_turns_preserving_user(&mut segments, &turns, false);
    }
    Ok(segments)
}

struct PostDiarizingStt<B> {
    inner: B,
    diarizer: super::PostDiarizer,
    model_id: String,
}

impl<B: SttBackend> SttBackend for PostDiarizingStt<B> {
    fn open_live(
        &self,
        options: &crate::backend::SttOptions,
        sink: crate::backend::SttSink,
    ) -> BackendResult<Box<dyn crate::backend::LiveTranscriber>> {
        self.inner.open_live(options, sink)
    }

    fn transcribe(
        &self,
        recording: &crate::recording::RecordingFile,
        options: &crate::backend::SttOptions,
        cancel: &crate::backend::Cancel,
    ) -> BackendResult<Vec<crate::model::Segment>> {
        let segments = self.inner.transcribe(recording, options, cancel)?;
        run_post_diarizer_fn(&self.diarizer, &self.model_id, recording, segments, cancel)
    }
}

pub(super) fn stt_for_candidate(
    shared: &Shared,
    settings: &Settings,
    candidate: &Candidate,
) -> BackendResult<Box<dyn SttBackend>> {
    check_candidate_policy(settings.egress_policy, candidate)?;
    let model = settings.cloud_stt_model_for(settings.cloud_stt);
    Ok(match (candidate, settings.cloud_stt) {
        (Candidate::OnDevice, _) if tinyasr::is_tinyasr_model(&settings.on_device_stt_model) => {
            if shared.tinyasr.dir().is_none() {
                return Err(BackendError::NotConfigured("stt model"));
            }
            let inner = shared.tinyasr.clone();
            if crate::diarization::should_run_on_device_diarization(
                settings,
                &settings.on_device_stt_model,
            ) && let Some(diarizer) = super::lock(&shared.post_diarizer).clone()
            {
                Box::new(PostDiarizingStt {
                    inner,
                    diarizer,
                    model_id: settings.on_device_stt_model.clone(),
                })
            } else {
                Box::new(inner)
            }
        }
        (Candidate::OnDevice, _) => shared
            .platform
            .on_device
            .stt(&settings.on_device_stt_model)?,
        (Candidate::Server(profile), _) => {
            Box::new(server_for_profile(shared, profile, settings.egress_policy)?)
        }
        (Candidate::Cloud, CloudStt::Gemini) => {
            Box::new(Gemini::new(&secret(shared, SecretKey::Gemini)?, model))
        }
        (Candidate::Cloud, CloudStt::Deepgram) => {
            Box::new(Deepgram::new(&secret(shared, SecretKey::Deepgram)?, model))
        }
        (Candidate::Acp, _) => {
            return Err(BackendError::Permanent("acp is llm only".into()));
        }
    })
}

#[cfg(test)]
pub(super) fn stt(shared: &Shared, settings: &Settings) -> BackendResult<Box<dyn SttBackend>> {
    let candidate = match settings.stt {
        Backend::OnDevice | Backend::Disabled | Backend::Acp => Candidate::OnDevice,
        Backend::Cloud => Candidate::Cloud,
        Backend::Server => {
            let profile = settings
                .active_servers()
                .into_iter()
                .next()
                .ok_or(BackendError::NotConfigured("address"))?;
            Candidate::Server(profile.clone())
        }
    };
    stt_for_candidate(shared, settings, &candidate)
}

/// 지정한 클라우드 LLM 제공자 백엔드를 전송 정책 검증 후 만든다.
pub(super) fn llm_for_cloud_provider(
    shared: &Shared,
    settings: &Settings,
    provider: CloudLlm,
) -> BackendResult<Box<dyn LlmBackend>> {
    check_candidate_policy(settings.egress_policy, &Candidate::Cloud)?;
    let model = settings.cloud_llm_model_for(provider);
    Ok(match provider {
        CloudLlm::Gemini => Box::new(OpenAi::gemini(&secret(shared, SecretKey::Gemini)?, model)),
        CloudLlm::OpenAi => Box::new(OpenAi::official(&secret(shared, SecretKey::OpenAi)?, model)),
        CloudLlm::Anthropic => Box::new(Anthropic::new(
            &secret(shared, SecretKey::Anthropic)?,
            model,
        )),
        CloudLlm::Custom => Box::new(
            OpenAi::custom(
                &settings.custom_llm_url,
                &secret(shared, SecretKey::CustomLlm)?,
                model,
            )
            .with_headers(settings.custom_llm_headers.clone()),
        ),
    })
}

pub(super) fn llm_for_candidate(
    shared: &Shared,
    settings: &Settings,
    candidate: &Candidate,
) -> BackendResult<Box<dyn LlmBackend>> {
    check_candidate_policy(settings.egress_policy, candidate)?;
    Ok(match candidate {
        Candidate::OnDevice => shared
            .platform
            .on_device
            .llm(&settings.on_device_llm_model)?,
        Candidate::Server(profile) => {
            let local_only = settings.egress_policy == EgressPolicy::PrivateOnly;
            if local_only {
                server_for_profile(shared, profile, settings.egress_policy)?
                    .verify_local_only(&shared.shutdown)?;
            }
            let token = server_token(shared, &profile.id)?;
            Box::new(OpenAi::server(&profile.url, &token).with_local_only(local_only))
        }
        Candidate::Cloud => llm_for_cloud_provider(shared, settings, settings.cloud_llm)?,
        Candidate::Acp => llm_for_acp(shared, settings)?,
    })
}

/// 지정한(현재 설정된) 로컬 ACP 에이전트 백엔드를 전송 정책 검증 후 만든다.
pub(super) fn llm_for_acp(
    shared: &Shared,
    settings: &Settings,
) -> BackendResult<Box<dyn LlmBackend>> {
    check_candidate_policy(settings.egress_policy, &Candidate::Acp)?;
    #[cfg(all(feature = "acp", unix))]
    {
        let acp_dir = shared
            .recordings
            .parent()
            .map(|p| p.join("acp"))
            .unwrap_or_else(|| shared.recordings.join("acp"));
        Ok(Box::new(crate::backend::acp::AcpBackend::from_settings(
            settings, acp_dir,
        )?))
    }
    #[cfg(not(all(feature = "acp", unix)))]
    {
        let _ = shared;
        Err(BackendError::NotConfigured("acp"))
    }
}

pub(super) fn llm(shared: &Shared, settings: &Settings) -> BackendResult<Box<dyn LlmBackend>> {
    let candidate = match settings.llm {
        Backend::Disabled => return Err(BackendError::NotConfigured("llm disabled")),
        Backend::OnDevice => Candidate::OnDevice,
        Backend::Cloud => Candidate::Cloud,
        Backend::Acp => Candidate::Acp,
        Backend::Server => {
            let profile = settings
                .active_servers()
                .into_iter()
                .next()
                .ok_or(BackendError::NotConfigured("address"))?;
            Candidate::Server(profile.clone())
        }
    };
    llm_for_candidate(shared, settings, &candidate)
}

/// 지정한(없으면 현재 선택된) 클라우드 LLM 제공자가 내놓는 모델 목록.
pub(super) fn list_cloud_llm_models(
    shared: &Shared,
    settings: &Settings,
    provider: Option<CloudLlm>,
) -> BackendResult<Vec<String>> {
    check_candidate_policy(settings.egress_policy, &Candidate::Cloud)?;
    let provider = provider.unwrap_or(settings.cloud_llm);
    match provider {
        CloudLlm::OpenAi => {
            let key = secret(shared, SecretKey::OpenAi)?;
            OpenAi::official(&key, "").models(&shared.shutdown)
        }
        CloudLlm::Gemini => {
            let key = secret(shared, SecretKey::Gemini)?;
            OpenAi::gemini(&key, "").models(&shared.shutdown)
        }
        CloudLlm::Anthropic => {
            let key = secret(shared, SecretKey::Anthropic)?;
            Anthropic::new(&key, "").models(&shared.shutdown)
        }
        CloudLlm::Custom => {
            let key = secret(shared, SecretKey::CustomLlm)?;
            OpenAi::custom(&settings.custom_llm_url, &key, "")
                .with_headers(settings.custom_llm_headers.clone())
                .models(&shared.shutdown)
        }
    }
}

/// 직접 입력한 주소가 내놓는 모델 목록. 하위 호환 래퍼다.
#[cfg(test)]
pub(super) fn custom_models(shared: &Shared, settings: &Settings) -> BackendResult<Vec<String>> {
    list_cloud_llm_models(shared, settings, Some(CloudLlm::Custom))
}

// 사용량에 적는 모델 이름. 기본값을 고르는 규칙이 백엔드에만 있도록 거기서 묻는다.

pub(super) fn live_model(settings: &Settings) -> String {
    let model = settings.cloud_stt_model_for(settings.cloud_stt);
    match settings.cloud_stt {
        CloudStt::Gemini => Gemini::new("", model).live_model().into(),
        CloudStt::Deepgram => Deepgram::new("", model).model().into(),
    }
}

pub(super) fn file_model(settings: &Settings) -> String {
    let model = settings.cloud_stt_model_for(settings.cloud_stt);
    match settings.cloud_stt {
        CloudStt::Gemini => Gemini::new("", model).file_model().into(),
        CloudStt::Deepgram => live_model(settings),
    }
}

pub(super) fn llm_model(settings: &Settings) -> String {
    let model = settings.cloud_llm_model_for(settings.cloud_llm);
    match settings.cloud_llm {
        CloudLlm::Gemini => OpenAi::gemini("", model).model().into(),
        CloudLlm::OpenAi => OpenAi::official("", model).model().into(),
        CloudLlm::Anthropic => Anthropic::new("", model).model().into(),
        CloudLlm::Custom => settings.cloud_llm_model_for(CloudLlm::Custom).into(),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        path::PathBuf,
        sync::{
            Arc, Condvar, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use super::*;
    use crate::{
        backend::{Cancel, LlmBackend, SttBackend, tinyasr::TinyAsr},
        engine::{Platform, Shared, progress, snapshot},
        platform::{PlatformError, SecretStore, VaultFolder},
        recording::DurationCache,
        session::Session,
        store::Store,
    };

    struct EmptySecrets;
    impl SecretStore for EmptySecrets {
        fn get(&self, _key: &str) -> Result<Option<String>, PlatformError> {
            Ok(None)
        }
        fn set(&self, _key: &str, _value: &str) -> Result<(), PlatformError> {
            Ok(())
        }
    }

    struct EmptyVault;
    impl VaultFolder for EmptyVault {
        fn read(&self, _path: &str) -> Result<Option<Vec<u8>>, PlatformError> {
            Ok(None)
        }
        fn write(&self, _path: &str, _bytes: &[u8]) -> Result<(), PlatformError> {
            Ok(())
        }
        fn delete(&self, _path: &str) -> Result<(), PlatformError> {
            Ok(())
        }
    }

    struct CountingOnDevice(Arc<AtomicUsize>);
    impl crate::platform::OnDevice for CountingOnDevice {
        fn stt(&self, _model: &str) -> BackendResult<Box<dyn SttBackend>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Err(BackendError::NotConfigured("platform stt"))
        }
        fn llm(&self, _model: &str) -> BackendResult<Box<dyn LlmBackend>> {
            Err(BackendError::NotConfigured("platform llm"))
        }
    }

    fn shared(
        dir: &std::path::Path,
        calls: Arc<AtomicUsize>,
        tinyasr_dir: Option<PathBuf>,
    ) -> Shared {
        let store = Store::open(&dir.join("test.db")).unwrap();
        let session = Session::default();
        Shared {
            store: Mutex::new(store),
            platform: Platform {
                secrets: Box::new(EmptySecrets),
                vault: Box::new(EmptyVault),
                on_device: Box::new(CountingOnDevice(calls)),
                listener: Box::new(|_| {}),
            },
            recordings: dir.to_path_buf(),
            snapshot: Mutex::new(snapshot(&session, "", 0)),
            progress: progress::Tracker::default(),
            durations: Mutex::new(DurationCache::default()),
            wake: (Mutex::new(0), Condvar::new()),
            shutdown: Cancel::default(),
            tinyasr: TinyAsr::new(tinyasr_dir),
            post_diarizer: Mutex::new(None),
            replacements: Mutex::new(Arc::new(Vec::new())),
        }
    }

    #[test]
    fn tinyasr_model_id_routes_to_core_and_others_to_platform() {
        let dir = tempfile::tempdir().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let mut settings = Settings {
            stt: Backend::OnDevice,
            on_device_stt_model: tinyasr::MODEL_ID.into(),
            ..Settings::default()
        };

        // 폴더 미설정: 플랫폼 OnDevice를 부르지 않고 NotConfigured를 반환한다.
        let s = shared(dir.path(), calls.clone(), None);
        assert_eq!(
            stt(&s, &settings).err(),
            Some(BackendError::NotConfigured("stt model"))
        );
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        // 폴더 설정: 플랫폼 OnDevice를 부르지 않고 코어 TinyAsr를 반환한다.
        let s = shared(dir.path(), calls.clone(), Some(dir.path().to_path_buf()));
        assert!(stt(&s, &settings).is_ok());
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        // 빈 모델 ID와 기존 Nemotron은 기존 플랫폼 OnDevice 경로를 유지한다.
        for other in ["", "nemotron-3.5-streaming-560ms"] {
            settings.on_device_stt_model = other.into();
            assert_eq!(
                stt(&s, &settings).err(),
                Some(BackendError::NotConfigured("platform stt"))
            );
        }
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn post_diarizing_stt_maps_and_compacts_non_contiguous_turns() {
        struct FakeStt;
        impl SttBackend for FakeStt {
            fn open_live(
                &self,
                _options: &crate::backend::SttOptions,
                _sink: crate::backend::SttSink,
            ) -> BackendResult<Box<dyn crate::backend::LiveTranscriber>> {
                Err(BackendError::Permanent("unused".into()))
            }

            fn transcribe(
                &self,
                _recording: &crate::recording::RecordingFile,
                _options: &crate::backend::SttOptions,
                _cancel: &Cancel,
            ) -> BackendResult<Vec<crate::model::Segment>> {
                Ok(vec![
                    crate::model::Segment {
                        text: "a".into(),
                        speaker_id: 0,
                        start: 0.0,
                        end: 3.0,
                        is_user: false,
                        start_at: Some(1_000),
                        end_at: Some(4_000),
                        raw_text: None,
                        user_edited: false,
                    },
                    crate::model::Segment {
                        text: "b".into(),
                        speaker_id: 0,
                        start: 4.0,
                        end: 7.0,
                        is_user: false,
                        start_at: Some(5_000),
                        end_at: Some(8_000),
                        raw_text: None,
                        user_edited: false,
                    },
                ])
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let rec_path = dir.path().join("r.wav");
        std::fs::write(&rec_path, b"").unwrap();
        let rec = crate::recording::RecordingFile {
            path: rec_path,
            format: crate::backend::AudioFormat::Pcm16,
            started_at: 1_000,
        };
        let diarizer: super::super::PostDiarizer = Arc::new(|_, _, _, _| {
            vec![
                crate::diarization::SpeakerTurn {
                    start_ms: 0,
                    end_ms: 3_000,
                    speaker_id: 3,
                },
                crate::diarization::SpeakerTurn {
                    start_ms: 4_000,
                    end_ms: 7_000,
                    speaker_id: 1,
                },
            ]
        });
        let wrapped = PostDiarizingStt {
            inner: FakeStt,
            diarizer,
            model_id: tinyasr::MODEL_ID.into(),
        };
        let opts = crate::backend::SttOptions {
            input: crate::backend::AudioFormat::Pcm16,
            language: "ko".into(),
            terms: vec![],
        };
        let segs = wrapped.transcribe(&rec, &opts, &Cancel::default()).unwrap();
        assert_eq!(
            segs.iter().map(|s| s.speaker_id).collect::<Vec<_>>(),
            vec![0, 1]
        );
    }

    #[test]
    fn device_only_blocks_all_remote_candidates_with_zero_connections() {
        let dir = tempfile::tempdir().unwrap();
        let fake = http::fake::serve(|_| {
            http::fake::ok(serde_json::json!({
                "name": "weft-server",
                "version": "0.1.0",
                "protocol": 1,
                "stt": {"model": "m", "ready": true},
                "llm": {"model": "m", "ready": true},
                "egress": {"local_only_capable": true}
            }))
        });
        let s = shared(dir.path(), Arc::new(AtomicUsize::new(0)), None);
        let profile = ServerProfile {
            id: "s1".into(),
            name: "Local".into(),
            url: fake.url.clone(),
            enabled: true,
        };
        let settings = Settings {
            egress_policy: EgressPolicy::DeviceOnly,
            stt: Backend::Server,
            stt_fallbacks: vec![Backend::Cloud],
            llm: Backend::Cloud,
            llm_fallbacks: vec![Backend::Server],
            servers: vec![profile.clone()],
            custom_llm_url: fake.url.clone(),
            ..Settings::default()
        };
        assert!(stt_candidates(&settings).is_empty());
        assert!(llm_candidates(&settings).is_empty());
        assert!(matches!(
            stt(&s, &settings),
            Err(BackendError::BlockedByPolicy(_))
        ));
        assert!(matches!(
            llm(&s, &settings),
            Err(BackendError::BlockedByPolicy(_))
        ));
        assert!(matches!(
            server(&s, &settings),
            Err(BackendError::BlockedByPolicy(_))
        ));
        assert!(matches!(
            server_by_id(&s, &settings, "s1"),
            Err(BackendError::BlockedByPolicy(_))
        ));
        assert!(matches!(
            custom_models(&s, &settings),
            Err(BackendError::BlockedByPolicy(_))
        ));
        assert!(matches!(
            stt_live(&s, &settings),
            Err(BackendError::BlockedByPolicy(_))
        ));
        assert_eq!(fake.requests.lock().unwrap().len(), 0);
    }

    #[test]
    fn private_only_blocks_cloud_and_fails_closed_on_legacy_server() {
        struct MapSecrets(Mutex<std::collections::HashMap<String, String>>);
        impl SecretStore for MapSecrets {
            fn get(&self, key: &str) -> Result<Option<String>, PlatformError> {
                Ok(self.0.lock().unwrap().get(key).cloned())
            }
            fn set(&self, key: &str, value: &str) -> Result<(), PlatformError> {
                self.0.lock().unwrap().insert(key.into(), value.into());
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let legacy = http::fake::serve(|_| {
            http::fake::ok(serde_json::json!({
                "name": "libreomi-server",
                "version": "0.1.0",
                "protocol": 1,
                "stt": {"model": "m", "ready": true},
                "llm": {"model": "m", "ready": true}
            }))
        });
        let compliant = http::fake::serve(|_| {
            http::fake::ok(serde_json::json!({
                "name": "weft-server",
                "version": "0.1.0",
                "protocol": 1,
                "stt": {"model": "m", "ready": true},
                "llm": {"model": "m", "ready": true},
                "egress": {"local_only_capable": true}
            }))
        });
        let mut s = shared(dir.path(), Arc::new(AtomicUsize::new(0)), None);
        s.platform.secrets = Box::new(MapSecrets(Mutex::new(std::collections::HashMap::new())));
        s.platform.secrets.set("server_token:old", "tok").unwrap();
        s.platform.secrets.set("server_token:new", "tok").unwrap();

        let legacy_profile = ServerProfile {
            id: "old".into(),
            name: "Legacy".into(),
            url: legacy.url.clone(),
            enabled: true,
        };
        let new_profile = ServerProfile {
            id: "new".into(),
            name: "New".into(),
            url: compliant.url.clone(),
            enabled: true,
        };
        let settings = Settings {
            egress_policy: EgressPolicy::PrivateOnly,
            stt: Backend::Cloud,
            stt_fallbacks: vec![Backend::Server],
            llm: Backend::Server,
            llm_fallbacks: vec![Backend::Cloud],
            servers: vec![legacy_profile.clone(), new_profile.clone()],
            ..Settings::default()
        };
        assert_eq!(
            stt_candidates(&settings),
            vec![
                Candidate::Server(legacy_profile.clone()),
                Candidate::Server(new_profile.clone())
            ]
        );
        assert!(matches!(
            stt_for_candidate(&s, &settings, &Candidate::Cloud),
            Err(BackendError::BlockedByPolicy(_))
        ));
        assert!(matches!(
            llm_for_candidate(&s, &settings, &Candidate::Server(legacy_profile)),
            Err(BackendError::BlockedByPolicy(_))
        ));
        assert!(llm_for_candidate(&s, &settings, &Candidate::Server(new_profile)).is_ok());
        assert_eq!(compliant.request(0).header("x-weft-local-only"), Some("1"));
        assert_eq!(legacy.request(0).header("x-weft-local-only"), Some("1"));
    }

    #[test]
    fn disabled_llm_is_normalized_and_produces_no_candidates() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("settings.db")).unwrap();
        let settings = Settings {
            stt: Backend::Disabled,
            stt_fallbacks: vec![Backend::Disabled, Backend::Cloud],
            llm: Backend::Disabled,
            llm_fallbacks: vec![Backend::Disabled, Backend::Cloud],
            ..Settings::default()
        };
        settings.save(&store).unwrap();
        let loaded = Settings::load(&store).unwrap();
        assert_eq!(loaded.stt, Backend::OnDevice);
        assert_eq!(loaded.stt_fallbacks, vec![Backend::Cloud]);
        assert_eq!(loaded.llm, Backend::Disabled);
        assert_eq!(loaded.llm_fallbacks, vec![Backend::Cloud]);
        assert!(llm_candidates(&loaded).is_empty());
    }

    #[test]
    fn acp_is_fail_closed_under_private_only_and_device_only_and_excluded_from_stt() {
        let dir = tempfile::tempdir().unwrap();
        let s = shared(dir.path(), Arc::new(AtomicUsize::new(0)), None);
        let base = Settings {
            stt: Backend::Acp,
            stt_fallbacks: vec![Backend::Acp, Backend::OnDevice],
            llm: Backend::Acp,
            acp_agent_id: crate::backend::acp::CUSTOM_AGENT_ID.into(),
            acp_custom_command: "/nonexistent/acp-never-spawn".into(),
            ..Settings::default()
        };

        assert_eq!(stt_candidates(&base), vec![Candidate::OnDevice]);

        for policy in [EgressPolicy::PrivateOnly, EgressPolicy::DeviceOnly] {
            let restricted = Settings {
                egress_policy: policy,
                ..base.clone()
            };
            assert!(llm_candidates(&restricted).is_empty(), "{policy:?}");
            assert!(
                matches!(llm(&s, &restricted), Err(BackendError::BlockedByPolicy(_))),
                "{policy:?}"
            );
            assert!(
                matches!(
                    llm_for_acp(&s, &restricted),
                    Err(BackendError::BlockedByPolicy(_))
                ),
                "{policy:?}"
            );
        }

        // Standard에서는 후보로 허용되며, 존재하지 않는 실행 파일이면 NotConfigured를 반환한다.
        let standard = Settings {
            egress_policy: EgressPolicy::Standard,
            ..base
        };
        assert_eq!(llm_candidates(&standard), vec![Candidate::Acp]);
        assert_eq!(
            llm_for_acp(&s, &standard).err(),
            Some(BackendError::NotConfigured(
                if cfg!(all(feature = "acp", unix)) {
                    "acp command"
                } else {
                    "acp"
                }
            ))
        );
    }

    #[cfg(all(feature = "acp", unix))]
    #[test]
    fn acp_runs_under_standard_policy_via_providers_llm() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let s = shared(dir.path(), Arc::new(AtomicUsize::new(0)), None);
        let marker = dir.path().join("invoked");
        let script_path = dir.path().join("fake-acp-provider");
        let script = format!(
            r#"#!/bin/sh
touch "{}"
IFS= read -r _
printf '%s\n' '{{"id":0,"result":{{"protocolVersion":1,"agentCapabilities":{{"sessionCapabilities":{{"systemPrompt":{{"mode":{{"override":{{}}}}}}}}}}}}}}'
IFS= read -r _
printf '%s\n' '{{"id":1,"result":{{"sessionId":"p1"}}}}'
IFS= read -r _
printf '%s\n' '{{"method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"m1","content":{{"type":"text","text":"OK"}}}}}}}}'
printf '%s\n' '{{"id":2,"result":{{"stopReason":"end_turn"}}}}'
"#,
            marker.display()
        );
        std::fs::write(&script_path, script).unwrap();
        let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script_path, perms).unwrap();

        let restricted = Settings {
            egress_policy: EgressPolicy::PrivateOnly,
            llm: Backend::Acp,
            acp_agent_id: crate::backend::acp::CUSTOM_AGENT_ID.into(),
            acp_custom_command: script_path.display().to_string(),
            ..Settings::default()
        };
        assert!(matches!(
            llm(&s, &restricted),
            Err(BackendError::BlockedByPolicy(_))
        ));
        assert!(!marker.exists(), "blocked policy must not spawn ACP binary");

        let standard = Settings {
            egress_policy: EgressPolicy::Standard,
            ..restricted
        };
        let req = crate::backend::LlmRequest {
            system: "sys".into(),
            messages: vec![crate::backend::LlmMessage {
                from_user: true,
                text: "Reply with OK.".into(),
            }],
            max_tokens: 64,
            json_schema: None,
            session_id: None,
        };
        let reply = llm(&s, &standard)
            .unwrap()
            .complete(&req, &Cancel::default())
            .unwrap();
        assert_eq!(reply.text, "OK");
        assert!(marker.exists());
    }

    #[test]
    fn run_post_diarizer_propagates_cancel_and_handles_mixed_timestamps() {
        use crate::{diarization::SpeakerTurn, model::Segment, recording::RecordingFile};

        let rec = RecordingFile {
            path: std::path::PathBuf::from("/tmp/dummy.wav"),
            format: crate::backend::AudioFormat::Pcm16,
            started_at: 10_000,
        };
        let segs = vec![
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
                text: "rel".into(),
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
                text: "abs".into(),
                speaker_id: 1,
                start: 2.0,
                end: 4.0,
                is_user: false,
                start_at: Some(12_000),
                end_at: Some(14_000),
                raw_text: None,
                user_edited: false,
            },
        ];

        // 이미 취소된 토큰이면 diarizer 콜백을 호출하지 않고 즉시 Cancelled를 돌려준다.
        let pre_cancel = Cancel::default();
        pre_cancel.cancel();
        let called = Arc::new(AtomicUsize::new(0));
        let called_ref = Arc::clone(&called);
        let never_diarizer: super::super::PostDiarizer = Arc::new(move |_, _, _, _| {
            called_ref.fetch_add(1, Ordering::SeqCst);
            Vec::new()
        });
        assert!(matches!(
            run_post_diarizer_fn(&never_diarizer, "tinyasr", &rec, segs.clone(), &pre_cancel),
            Err(BackendError::Cancelled)
        ));
        assert_eq!(called.load(Ordering::SeqCst), 0);

        // 취소 토큰이 diarizer 호출 중 설정되면 즉시 Cancelled를 전파한다.
        let cancel = Cancel::default();
        let cancel_diarizer: super::super::PostDiarizer = Arc::new(|_, _, _, c| {
            c.cancel();
            vec![SpeakerTurn {
                start_ms: 2_000,
                end_ms: 4_000,
                speaker_id: 0,
            }]
        });
        assert!(matches!(
            run_post_diarizer_fn(&cancel_diarizer, "tinyasr", &rec, segs.clone(), &cancel),
            Err(BackendError::Cancelled)
        ));

        // 혼합 시각에서는 상대 ms 턴을 started_at으로 보정해 절대 시각 조각에만 오프셋 배정·압축한다.
        let ok_diarizer: super::super::PostDiarizer = Arc::new(|_, _, _, _| {
            vec![SpeakerTurn {
                start_ms: 2_000,
                end_ms: 4_000,
                speaker_id: 0,
            }]
        });
        let out =
            run_post_diarizer_fn(&ok_diarizer, "tinyasr", &rec, segs, &Cancel::default()).unwrap();
        assert_eq!(out[0].speaker_id, 0);
        assert!(out[0].is_user);
        assert_eq!(out[1].speaker_id, 1);
        assert_eq!(out[2].speaker_id, 2);
    }
}
