//! `weft-core::Engine` 래퍼 및 앱 데이터 폴더 관리.

use std::{fs, path::PathBuf};

use weft_core::{
    backend::{BackendError, BackendResult, LlmBackend, SttBackend},
    engine::{Engine, EngineError, Platform},
    platform::OnDevice,
    settings::{EgressPolicy, Settings},
};

use crate::platform::{keychain::KeychainSecrets, vault::LocalVault};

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
    fn stt(&self, _model: &str) -> BackendResult<Box<dyn SttBackend>> {
        Err(BackendError::NotConfigured("macOS STT model"))
    }
    fn llm(&self, _model: &str) -> BackendResult<Box<dyn LlmBackend>> {
        Err(BackendError::NotConfigured("macOS LLM model"))
    }
}

pub fn open_engine() -> Result<Engine, EngineError> {
    let dir = app_data_dir();
    fs::create_dir_all(&dir)?;
    let vault_dir = dir.join("vault");
    let platform = Platform {
        secrets: Box::new(KeychainSecrets::default()),
        vault: Box::new(LocalVault::new(vault_dir)),
        on_device: Box::new(MacOnDevice),
        listener: Box::new(|_| {}),
    };
    Engine::open(&dir, platform)
}

pub fn load_egress_policy(engine: &Engine) -> EgressPolicy {
    engine
        .settings()
        .map(|s: Settings| s.egress_policy)
        .unwrap_or(EgressPolicy::Standard)
}
