//! 설정에서 고른 백엔드를 만든다. 키가 없으면 백엔드가 요청 없이 `NotConfigured`를 돌려준다.

use super::Shared;
use crate::{
    backend::{
        BackendError, BackendResult, LlmBackend, SttBackend, anthropic::Anthropic,
        deepgram::Deepgram, gemini::Gemini, openai::OpenAi, server::Server,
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
