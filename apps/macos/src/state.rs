//! `weft-core::Engine` 래퍼 및 앱 데이터 폴더 관리.

use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use weft_core::{
    backend::{BackendError, BackendResult, LlmBackend, SttBackend, tinyasr},
    engine::{Engine, EngineError, Event, Platform},
    platform::OnDevice,
};

use crate::platform::{keychain::KeychainSecrets, vault::LocalVault};

/// 코어 엔진 백그라운드 이벤트를 UI 스레드로 전달하는 공유 피드.
#[derive(Debug, Default)]
pub struct EngineEventFeed {
    pub last_error: Option<String>,
    pub data_changed: bool,
    pub notice: Option<String>,
}

/// 기본 macOS 앱 데이터 폴더(`~/Library/Application Support/Weft/`).
pub fn app_data_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME") {
        PathBuf::from(home).join("Library/Application Support/Weft")
    } else {
        std::env::temp_dir().join("weft-macos")
    }
}

struct MacOnDevice;
impl OnDevice for MacOnDevice {
    fn stt(&self, model: &str) -> BackendResult<Box<dyn SttBackend>> {
        log::warn!("event=macos_on_device_stt_unconfigured model={model}");
        Err(BackendError::NotConfigured("macOS STT model"))
    }
    fn llm(&self, _model: &str) -> BackendResult<Box<dyn LlmBackend>> {
        Err(BackendError::NotConfigured("macOS LLM model"))
    }
}

pub fn open_engine() -> Result<(Engine, Arc<Mutex<EngineEventFeed>>), EngineError> {
    let dir = app_data_dir();
    fs::create_dir_all(&dir)?;
    let vault_dir = dir.join("vault");
    let feed = Arc::new(Mutex::new(EngineEventFeed::default()));
    let feed_cb = feed.clone();
    let platform = Platform {
        secrets: Box::new(KeychainSecrets::default()),
        vault: Box::new(LocalVault::new(vault_dir)),
        on_device: Box::new(MacOnDevice),
        listener: Box::new(move |event| {
            if let Ok(mut f) = feed_cb.lock() {
                match event {
                    Event::StartFailed(err) => {
                        f.last_error = Some(format!("녹음 시작 실패: {err}"));
                    }
                    Event::TranscriberFailed(err) => {
                        f.last_error = Some(format!("전사 오류(오디오는 계속 녹음됨): {err}"));
                    }
                    Event::AnswerFailed(err) => {
                        f.last_error = Some(format!("질문 응답 실패: {err}"));
                    }
                    Event::StorageFailed => {
                        f.last_error = Some("로컬 저장소에 기록하지 못했습니다".into());
                    }
                    Event::Changed(_) => {
                        f.data_changed = true;
                    }
                    Event::Notice(n) => {
                        f.notice = Some(format!("{n:?}"));
                    }
                    _ => {}
                }
            }
        }),
    };
    let engine = Engine::open(&dir, platform)?;
    let models_dir = dir.join("models");
    let _ = fs::create_dir_all(&models_dir);
    engine.set_tinyasr_dir(Some(models_dir));

    // macOS 기본 온디바이스 STT가 비어 있으면 코어 내장 TinyASR로 자동 연결한다.
    // (빈 문자열이면 MacOnDevice::stt로 빠져 StartFailed(NotConfigured)로 녹음이 무효화된다.)
    if let Ok(mut s) = engine.settings()
        && s.on_device_stt_model.trim().is_empty()
    {
        s.on_device_stt_model = tinyasr::MODEL_ID.to_owned();
        let _ = engine.save_settings(&s);
    }

    Ok((engine, feed))
}
