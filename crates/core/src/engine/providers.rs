//! 설정에서 고른 백엔드를 만든다. 키가 없으면 백엔드가 요청 없이 `NotConfigured`를 돌려준다.

use super::Shared;
use crate::{
    backend::{
        BackendError, BackendResult, LlmBackend, SttBackend, anthropic::Anthropic,
        deepgram::Deepgram, gemini::Gemini, openai::OpenAi, server::Server, tinyasr,
    },
    model::Backend,
    settings::{CloudLlm, CloudStt, SecretKey, Settings},
};

fn secret(shared: &Shared, key: SecretKey) -> BackendResult<String> {
    // 잠긴 화면처럼 잠시 읽지 못하는 때가 있다. 키가 없는 것과 구분한다.
    shared
        .platform
        .secrets
        .get(key.as_str())
        .map(Option::unwrap_or_default)
        .map_err(|e| BackendError::Retryable(format!("secret store: {e}")))
}

pub(super) fn server(shared: &Shared, settings: &Settings) -> BackendResult<Server> {
    let token = secret(shared, SecretKey::ServerToken)?;
    Ok(Server::new(&settings.server_url, &token))
}

pub(super) fn stt(shared: &Shared, settings: &Settings) -> BackendResult<Box<dyn SttBackend>> {
    let model = &settings.cloud_stt_model;
    Ok(match (settings.stt, settings.cloud_stt) {
        (Backend::OnDevice, _) if tinyasr::is_tinyasr_model(&settings.on_device_stt_model) => {
            if shared.tinyasr.dir().is_none() {
                return Err(BackendError::NotConfigured("stt model"));
            }
            Box::new(shared.tinyasr.clone())
        }
        (Backend::OnDevice, _) => shared
            .platform
            .on_device
            .stt(&settings.on_device_stt_model)?,
        (Backend::Server, _) => Box::new(server(shared, settings)?),
        (Backend::Cloud, CloudStt::Gemini) => {
            Box::new(Gemini::new(&secret(shared, SecretKey::Gemini)?, model))
        }
        (Backend::Cloud, CloudStt::Deepgram) => {
            Box::new(Deepgram::new(&secret(shared, SecretKey::Deepgram)?, model))
        }
    })
}

pub(super) fn llm(shared: &Shared, settings: &Settings) -> BackendResult<Box<dyn LlmBackend>> {
    let model = &settings.cloud_llm_model;
    Ok(match (settings.llm, settings.cloud_llm) {
        (Backend::OnDevice, _) => shared
            .platform
            .on_device
            .llm(&settings.on_device_llm_model)?,
        (Backend::Server, _) => {
            let token = secret(shared, SecretKey::ServerToken)?;
            Box::new(OpenAi::server(&settings.server_url, &token))
        }
        (Backend::Cloud, CloudLlm::Gemini) => {
            Box::new(OpenAi::gemini(&secret(shared, SecretKey::Gemini)?, model))
        }
        (Backend::Cloud, CloudLlm::OpenAi) => {
            Box::new(OpenAi::official(&secret(shared, SecretKey::OpenAi)?, model))
        }
        (Backend::Cloud, CloudLlm::Anthropic) => Box::new(Anthropic::new(
            &secret(shared, SecretKey::Anthropic)?,
            model,
        )),
        (Backend::Cloud, CloudLlm::Custom) => Box::new(OpenAi::custom(
            &settings.custom_llm_url,
            &secret(shared, SecretKey::CustomLlm)?,
            &settings.custom_llm_model,
        )),
    })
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
