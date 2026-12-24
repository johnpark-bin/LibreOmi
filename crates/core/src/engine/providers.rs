//! 설정에서 고른 백엔드를 만든다.

use super::Shared;
use crate::{
    backend::{BackendError, BackendResult, LlmBackend, SttBackend},
    model::Backend,
    settings::Settings,
};

pub(super) fn stt(shared: &Shared, settings: &Settings) -> BackendResult<Box<dyn SttBackend>> {
    match settings.stt {
        Backend::OnDevice => shared.platform.on_device.stt(&settings.on_device_stt_model),
        _ => Err(BackendError::NotConfigured("todo")),
    }
}

pub(super) fn llm(shared: &Shared, settings: &Settings) -> BackendResult<Box<dyn LlmBackend>> {
    match settings.llm {
        Backend::OnDevice => shared.platform.on_device.llm(&settings.on_device_llm_model),
        _ => Err(BackendError::NotConfigured("todo")),
    }
}

pub(super) fn live_model(_: &Settings) -> String {
    String::new()
}
pub(super) fn file_model(_: &Settings) -> String {
    String::new()
}
pub(super) fn llm_model(_: &Settings) -> String {
    String::new()
}
