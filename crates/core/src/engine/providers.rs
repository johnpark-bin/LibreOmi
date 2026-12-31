//! 설정에서 고른 백엔드를 만든다. 키가 없으면 백엔드가 요청 없이 `NotConfigured`를 돌려준다.

use super::Shared;
use crate::{
    backend::{
        BackendError, BackendResult, LlmBackend, SttBackend, anthropic::Anthropic,
        deepgram::Deepgram, gemini::Gemini, http, openai::OpenAi, server::Server, tinyasr,
    },
    model::Backend,
    platform::SecretStore,
    settings::{self, CloudLlm, CloudStt, DEFAULT_SERVER_ID, SecretKey, ServerProfile, Settings},
};

/// 실행 후보 체인의 한 항목. `Backend::Server`는 활성 프로파일마다 하나씩 펼쳐진다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Candidate {
    OnDevice,
    Cloud,
    Server(ServerProfile),
}

impl Candidate {
    pub(super) fn backend(&self) -> Backend {
        match self {
            Self::OnDevice => Backend::OnDevice,
            Self::Cloud => Backend::Cloud,
            Self::Server(_) => Backend::Server,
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

pub(super) fn server_for_profile(
    shared: &Shared,
    profile: &ServerProfile,
) -> BackendResult<Server> {
    let token = server_token(shared, &profile.id)?;
    Ok(Server::new(&profile.url, &token))
}

pub(super) fn server(shared: &Shared, settings: &Settings) -> BackendResult<Server> {
    let profile = settings
        .active_servers()
        .into_iter()
        .next()
        .ok_or(BackendError::NotConfigured("address"))?;
    server_for_profile(shared, profile)
}

/// 연결 시험용: 활성 여부와 무관하게 지정된 ID의 단일 서버 프로파일만 연다.
pub(super) fn server_by_id(
    shared: &Shared,
    settings: &Settings,
    id: &str,
) -> BackendResult<Server> {
    let id = id.trim();
    if !settings::is_valid_server_id(id) {
        return Err(BackendError::Permanent("invalid server id".into()));
    }
    let profile = settings
        .servers
        .iter()
        .find(|s| s.id == id)
        .ok_or(BackendError::NotConfigured("server profile"))?;
    server_for_profile(shared, profile)
}

fn expand_candidates(
    primary: Backend,
    fallbacks: &[Backend],
    settings: &Settings,
) -> Vec<Candidate> {
    let mut order = Vec::with_capacity(1 + fallbacks.len());
    order.push(primary);
    order.extend(settings::clean_fallbacks(primary, fallbacks));

    let mut out = Vec::new();
    for backend in order {
        match backend {
            Backend::OnDevice => out.push(Candidate::OnDevice),
            Backend::Cloud => out.push(Candidate::Cloud),
            Backend::Server => {
                for profile in settings.active_servers() {
                    out.push(Candidate::Server(profile.clone()));
                }
            }
        }
    }
    out
}

pub(super) fn stt_candidates(settings: &Settings) -> Vec<Candidate> {
    expand_candidates(settings.stt, &settings.stt_fallbacks, settings)
}

pub(super) fn llm_candidates(settings: &Settings) -> Vec<Candidate> {
    expand_candidates(settings.llm, &settings.llm_fallbacks, settings)
}

/// Fallback 전환 대상 오류인지 판별한다(OA-9).
pub(super) fn should_fallback(error: &BackendError) -> bool {
    matches!(
        error,
        BackendError::Retryable(_) | BackendError::NotConfigured(_)
    )
}

fn error_rank(error: &BackendError) -> u8 {
    match error {
        BackendError::Retryable(_) => 3,
        BackendError::NotConfigured(_) => 2,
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
    if settings.stt == Backend::Server {
        if let Some(profile) = settings.active_servers().into_iter().next() {
            return Ok(LiveTarget::Backend(Box::new(server_for_profile(
                shared, profile,
            )?)));
        }
        let has_fallback =
            !settings::clean_fallbacks(settings.stt, &settings.stt_fallbacks).is_empty();
        if has_fallback {
            return Ok(LiveTarget::SpoolOnly(BackendError::NotConfigured(
                "address",
            )));
        }
        return Err(BackendError::NotConfigured("address"));
    }
    let candidate = match settings.stt {
        Backend::OnDevice => Candidate::OnDevice,
        Backend::Cloud => Candidate::Cloud,
        Backend::Server => unreachable!(),
    };
    Ok(LiveTarget::Backend(stt_for_candidate(
        shared, settings, &candidate,
    )?))
}

pub(super) fn stt_for_candidate(
    shared: &Shared,
    settings: &Settings,
    candidate: &Candidate,
) -> BackendResult<Box<dyn SttBackend>> {
    let model = &settings.cloud_stt_model;
    Ok(match (candidate, settings.cloud_stt) {
        (Candidate::OnDevice, _) if tinyasr::is_tinyasr_model(&settings.on_device_stt_model) => {
            if shared.tinyasr.dir().is_none() {
                return Err(BackendError::NotConfigured("stt model"));
            }
            Box::new(shared.tinyasr.clone())
        }
        (Candidate::OnDevice, _) => shared
            .platform
            .on_device
            .stt(&settings.on_device_stt_model)?,
        (Candidate::Server(profile), _) => Box::new(server_for_profile(shared, profile)?),
        (Candidate::Cloud, CloudStt::Gemini) => {
            Box::new(Gemini::new(&secret(shared, SecretKey::Gemini)?, model))
        }
        (Candidate::Cloud, CloudStt::Deepgram) => {
            Box::new(Deepgram::new(&secret(shared, SecretKey::Deepgram)?, model))
        }
    })
}

#[cfg(test)]
pub(super) fn stt(shared: &Shared, settings: &Settings) -> BackendResult<Box<dyn SttBackend>> {
    let candidate = match settings.stt {
        Backend::OnDevice => Candidate::OnDevice,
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

pub(super) fn llm_for_candidate(
    shared: &Shared,
    settings: &Settings,
    candidate: &Candidate,
) -> BackendResult<Box<dyn LlmBackend>> {
    let model = &settings.cloud_llm_model;
    Ok(match (candidate, settings.cloud_llm) {
        (Candidate::OnDevice, _) => shared
            .platform
            .on_device
            .llm(&settings.on_device_llm_model)?,
        (Candidate::Server(profile), _) => {
            let token = server_token(shared, &profile.id)?;
            Box::new(OpenAi::server(&profile.url, &token))
        }
        (Candidate::Cloud, CloudLlm::Gemini) => {
            Box::new(OpenAi::gemini(&secret(shared, SecretKey::Gemini)?, model))
        }
        (Candidate::Cloud, CloudLlm::OpenAi) => {
            Box::new(OpenAi::official(&secret(shared, SecretKey::OpenAi)?, model))
        }
        (Candidate::Cloud, CloudLlm::Anthropic) => Box::new(Anthropic::new(
            &secret(shared, SecretKey::Anthropic)?,
            model,
        )),
        (Candidate::Cloud, CloudLlm::Custom) => Box::new(OpenAi::custom(
            &settings.custom_llm_url,
            &secret(shared, SecretKey::CustomLlm)?,
            &settings.custom_llm_model,
        )),
    })
}

pub(super) fn llm(shared: &Shared, settings: &Settings) -> BackendResult<Box<dyn LlmBackend>> {
    let candidate = match settings.llm {
        Backend::OnDevice => Candidate::OnDevice,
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
    llm_for_candidate(shared, settings, &candidate)
}

/// 직접 입력한 주소가 내놓는 모델 목록.
pub(super) fn custom_models(shared: &Shared, settings: &Settings) -> BackendResult<Vec<String>> {
    let key = secret(shared, SecretKey::CustomLlm)?;
    OpenAi::custom(&settings.custom_llm_url, &key, "").models(&shared.shutdown)
}

// 사용량에 적는 모델 이름. 기본값을 고르는 규칙이 백엔드에만 있도록 거기서 묻는다.

pub(super) fn live_model(settings: &Settings) -> String {
    match settings.cloud_stt {
        CloudStt::Gemini => Gemini::new("", &settings.cloud_stt_model)
            .live_model()
            .into(),
        CloudStt::Deepgram => Deepgram::new("", &settings.cloud_stt_model).model().into(),
    }
}

pub(super) fn file_model(settings: &Settings) -> String {
    match settings.cloud_stt {
        CloudStt::Gemini => Gemini::new("", &settings.cloud_stt_model)
            .file_model()
            .into(),
        CloudStt::Deepgram => live_model(settings),
    }
}

pub(super) fn llm_model(settings: &Settings) -> String {
    let model = &settings.cloud_llm_model;
    match settings.cloud_llm {
        CloudLlm::Gemini => OpenAi::gemini("", model).model().into(),
        CloudLlm::OpenAi => OpenAi::official("", model).model().into(),
        CloudLlm::Anthropic => Anthropic::new("", model).model().into(),
        CloudLlm::Custom => settings.custom_llm_model.clone(),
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
}
