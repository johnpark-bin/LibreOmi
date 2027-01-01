//! `weft-core::Engine` 래퍼, 머신 공용 모델 디렉터리 및 앱 데이터 폴더 관리.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use weft_core::{
    backend::{BackendError, BackendResult, LlmBackend, SttBackend, tinyasr},
    engine::{Engine, EngineError, Event, Platform},
    platform::OnDevice,
    sdcard::SdError,
    session::Notice,
    settings::Settings,
};

use crate::{
    i18n::{self, Lang},
    platform::{
        keychain::KeychainSecrets,
        local_runtime::{
            CohereLlamaStt, GemmaLlamaLlm, LlamaModel, LlamaSupervisor, shared_llama_supervisor,
        },
        offline_models::{
            COHERE_STT_MODEL_ID, GEMMA_12B_MODEL_ID, GEMMA_26B_MODEL_ID, WHISPER_TURBO_MODEL_ID,
            offline_model_paths,
        },
        vault::LocalVault,
        whisper_stt::{WhisperCliStt, whisper_cli_path, whisper_model_path},
    },
    transcribe,
};

/// 코어 엔진 백그라운드 오류 알림(표시 시점의 언어 설정에 맞춰 번역한다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineErrorNotice {
    Start(String),
    Transcriber(String),
    Storage,
}

impl EngineErrorNotice {
    pub fn format(&self, lang: Lang) -> String {
        match self {
            Self::Start(err) => match lang {
                Lang::Ko => format!("녹음 시작 실패: {err}"),
                Lang::En => format!("Failed to start recording: {err}"),
            },
            Self::Transcriber(err) => match lang {
                Lang::Ko => format!("전사 오류(오디오는 계속 녹음됨): {err}"),
                Lang::En => format!("Transcription error (audio still recording): {err}"),
            },
            Self::Storage => i18n::tr(
                lang,
                "로컬 저장소에 기록하지 못했습니다",
                "Failed to write to local storage",
            )
            .to_owned(),
        }
    }
}

/// 코어 엔진 SD 카드 동기화 이벤트(UI 스레드에서 CoreBluetooth 쓰기로 전달).
#[derive(Debug, Clone, PartialEq)]
pub enum SdBridgeEvent {
    Command(Vec<u8>),
    Clear(Vec<u8>),
    Progress(f32),
    Done,
    Failed(SdError),
}

/// 코어 엔진 질문/응답 이벤트(UI 스레드에서 로딩 해제·실시간 갱신·정책/설정 안내로 변환).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatBridgeEvent {
    Thinking,
    Answer,
    Failed(BackendError),
}

/// 코어 엔진 백그라운드 이벤트를 UI 스레드로 전달하는 공유 피드.
#[derive(Debug, Default)]
pub struct EngineEventFeed {
    pub last_error: Option<EngineErrorNotice>,
    pub data_changed: bool,
    pub notice: Option<Notice>,
    pub sd_events: Vec<SdBridgeEvent>,
    pub chat_events: Vec<ChatBridgeEvent>,
}

pub(crate) fn route_engine_event(feed: &mut EngineEventFeed, event: Event) {
    match event {
        Event::StartFailed(err) => {
            feed.last_error = Some(EngineErrorNotice::Start(err.to_string()));
        }
        Event::TranscriberFailed(err) => {
            feed.last_error = Some(EngineErrorNotice::Transcriber(err.to_string()));
        }
        Event::Thinking(_) => {
            feed.chat_events.push(ChatBridgeEvent::Thinking);
        }
        Event::Answer { .. } => {
            feed.data_changed = true;
            feed.chat_events.push(ChatBridgeEvent::Answer);
        }
        Event::AnswerFailed(err) => {
            feed.chat_events.push(ChatBridgeEvent::Failed(err));
        }
        Event::StorageFailed => {
            feed.last_error = Some(EngineErrorNotice::Storage);
        }
        Event::Changed(_) => {
            feed.data_changed = true;
        }
        Event::Notice(n) => {
            feed.notice = Some(n);
        }
        Event::SdCommand(bytes) => {
            feed.sd_events.push(SdBridgeEvent::Command(bytes));
        }
        Event::SdClear(bytes) => {
            feed.sd_events.push(SdBridgeEvent::Clear(bytes));
        }
        Event::SdProgress(progress) => {
            feed.sd_events.push(SdBridgeEvent::Progress(progress));
        }
        Event::SdDone => {
            feed.sd_events.push(SdBridgeEvent::Done);
        }
        Event::SdFailed(err) => {
            feed.sd_events.push(SdBridgeEvent::Failed(err));
        }
        _ => {}
    }
}

/// 기본 macOS 앱 데이터 폴더(`~/Library/Application Support/Weft/`).
pub fn app_data_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME") {
        PathBuf::from(home).join("Library/Application Support/Weft")
    } else {
        std::env::temp_dir().join("weft-macos")
    }
}

/// 머신 전체 공용 모델 저장 디렉터리:
/// `WEFT_MODELS_DIR` → `$XDG_DATA_HOME/weft/models` → `~/.local/share/weft/models`.
/// macOS `Weft.app`과 `weft-server` 등 로컬 도구가 중복 다운로드 없이 모델을 공유한다.
pub fn shared_models_dir() -> PathBuf {
    shared_models_dir_with(
        std::env::var_os("WEFT_MODELS_DIR").as_deref(),
        std::env::var_os("XDG_DATA_HOME").as_deref(),
        std::env::var_os("HOME").map(PathBuf::from),
    )
    .unwrap_or_else(|| app_data_dir().join("models"))
}

pub(crate) fn shared_models_dir_with(
    override_dir: Option<&std::ffi::OsStr>,
    xdg_data_home: Option<&std::ffi::OsStr>,
    home_dir: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(dir) = override_dir.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    if let Some(xdg) = xdg_data_home.filter(|v| !v.is_empty()) {
        let p = PathBuf::from(xdg);
        if p.is_absolute() {
            return Some(p.join("weft").join("models"));
        }
    }
    home_dir.map(|h| h.join(".local/share/weft/models"))
}

/// 기존 앱 전용 모델(`Weft/models/*`)을 공용 경로로 심볼릭 링크/이동 없이 안전하게 이어받는다(Unix 심볼릭 링크).
fn link_legacy_models_into_shared(shared_dir: &Path) {
    let _ = fs::create_dir_all(shared_dir);
    let legacy_dirs = [
        app_data_dir().join("models"),
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Library/Application Support/weft-server/models"))
            .unwrap_or_default(),
    ];
    for legacy in legacy_dirs {
        if legacy.as_os_str().is_empty() || !legacy.is_dir() || legacy == shared_dir {
            continue;
        }
        let Ok(entries) = fs::read_dir(&legacy) else {
            continue;
        };
        for entry in entries.flatten() {
            let src = entry.path();
            let dst = shared_dir.join(entry.file_name());
            if !dst.exists() {
                #[cfg(unix)]
                let _ = std::os::unix::fs::symlink(&src, &dst);
            }
        }
    }
}

/// 온디바이스 STT/LLM 모델 및 로컬 추론 런타임 준비 상태 판정 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnDeviceReadiness {
    Ready,
    ModelMissing,
    RuntimeMissing,
    Unsupported,
}

impl OnDeviceReadiness {
    pub fn is_ready(self) -> bool {
        self == Self::Ready
    }
}

/// 순수 헬퍼: 선택된 온디바이스 STT 모델의 파일·런타임 준비 상태를 판정한다.
/// 코어 `providers::stt_for_candidate` 라우팅과 1:1 일치하도록 빈 ID는 `Unsupported`로 분류한다.
pub fn on_device_stt_readiness_with(
    model: &str,
    tinyasr_installed: bool,
    cohere_model_installed: bool,
    llama_runtime_installed: bool,
    whisper_model_installed: bool,
    whisper_runtime_installed: bool,
) -> OnDeviceReadiness {
    let trimmed = model.trim();
    if tinyasr::is_tinyasr_model(trimmed) {
        if tinyasr_installed {
            OnDeviceReadiness::Ready
        } else {
            OnDeviceReadiness::ModelMissing
        }
    } else if trimmed == COHERE_STT_MODEL_ID {
        if !cohere_model_installed {
            OnDeviceReadiness::ModelMissing
        } else if !llama_runtime_installed {
            OnDeviceReadiness::RuntimeMissing
        } else {
            OnDeviceReadiness::Ready
        }
    } else if trimmed == WHISPER_TURBO_MODEL_ID {
        if !whisper_model_installed {
            OnDeviceReadiness::ModelMissing
        } else if !whisper_runtime_installed {
            OnDeviceReadiness::RuntimeMissing
        } else {
            OnDeviceReadiness::Ready
        }
    } else {
        OnDeviceReadiness::Unsupported
    }
}

/// 공용 모델 저장소와 탐지된 런타임 유무로 선택된 온디바이스 STT 준비 상태를 계산한다.
pub fn on_device_stt_readiness(
    model: &str,
    models_root: &Path,
    llama_runtime_present: bool,
    whisper_runtime_present: bool,
) -> OnDeviceReadiness {
    on_device_stt_readiness_with(
        model,
        transcribe::tinyasr_installed(models_root),
        offline_model_paths(models_root, COHERE_STT_MODEL_ID).is_some(),
        llama_runtime_present,
        whisper_model_path(models_root).is_some(),
        whisper_runtime_present,
    )
}

/// 순수 헬퍼: 선택된 온디바이스 LLM(`Gemma 4`)의 파일·`llama-server` 런타임 준비 상태를 판정한다.
pub fn on_device_llm_readiness_with(
    model: &str,
    gemma_12b_installed: bool,
    gemma_26b_installed: bool,
    llama_runtime_installed: bool,
) -> OnDeviceReadiness {
    let model_installed = match model.trim() {
        GEMMA_12B_MODEL_ID => gemma_12b_installed,
        GEMMA_26B_MODEL_ID => gemma_26b_installed,
        _ => return OnDeviceReadiness::Unsupported,
    };
    if !model_installed {
        OnDeviceReadiness::ModelMissing
    } else if !llama_runtime_installed {
        OnDeviceReadiness::RuntimeMissing
    } else {
        OnDeviceReadiness::Ready
    }
}

/// 공용 모델 저장소와 `llama-server` 런타임 유무로 선택된 온디바이스 LLM 준비 상태를 계산한다.
pub fn on_device_llm_readiness(
    model: &str,
    models_root: &Path,
    llama_runtime_present: bool,
) -> OnDeviceReadiness {
    on_device_llm_readiness_with(
        model,
        offline_model_paths(models_root, GEMMA_12B_MODEL_ID).is_some(),
        offline_model_paths(models_root, GEMMA_26B_MODEL_ID).is_some(),
        llama_runtime_present,
    )
}

/// `on_device_stt_model`이 비어 있을 때만 기본값 `tinyasr`로 채우고, 사용자가 고른 모델 ID는 보존한다.
pub fn ensure_default_on_device_stt_model(settings: &mut Settings) -> bool {
    if settings.on_device_stt_model.trim().is_empty() {
        settings.on_device_stt_model = tinyasr::MODEL_ID.to_owned();
        true
    } else {
        false
    }
}

/// macOS 온디바이스 추론 공급자(OM-03):
/// - `cohere-transcribe-2.0-q8` → `CohereLlamaStt` (`llama-server` 단일 감독기 공유)
/// - `whisper-large-v3-turbo-q8` → `WhisperCliStt` (`whisper-cli` 외부 서브프로세스)
/// - `gemma-4-12b-qat-q4` / `gemma-4-26b-a4b-qat-q4` → `GemmaLlamaLlm` (`llama-server` 단일 감독기 공유)
pub struct MacOnDevice {
    supervisor: Arc<LlamaSupervisor>,
    models_root: Option<PathBuf>,
    whisper_cli_override: Option<Option<PathBuf>>,
}

impl MacOnDevice {
    pub fn shared() -> Self {
        Self {
            supervisor: shared_llama_supervisor(),
            models_root: None,
            whisper_cli_override: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        supervisor: Arc<LlamaSupervisor>,
        models_root: PathBuf,
        whisper_cli_override: Option<PathBuf>,
    ) -> Self {
        Self {
            supervisor,
            models_root: Some(models_root),
            whisper_cli_override: Some(whisper_cli_override),
        }
    }

    fn models_root(&self) -> PathBuf {
        self.models_root.clone().unwrap_or_else(shared_models_dir)
    }

    fn resolve_whisper_cli(&self) -> Option<PathBuf> {
        match &self.whisper_cli_override {
            Some(override_path) => override_path.clone().filter(|p| p.is_file()),
            None => whisper_cli_path(),
        }
    }

    /// 지정한 온디바이스 LLM 모델 파일과 `llama-server` 런타임이 모두 준비됐는지 확인한다.
    #[allow(dead_code)]
    pub fn has_llm(&self, model: &str) -> bool {
        let Some(llama_model) = LlamaModel::from_llm_id(model) else {
            return false;
        };
        self.supervisor.is_configured(llama_model)
    }
}

impl OnDevice for MacOnDevice {
    fn stt(&self, model: &str) -> BackendResult<Box<dyn SttBackend>> {
        let trimmed = model.trim();
        if trimmed == COHERE_STT_MODEL_ID {
            self.supervisor.check_configured(LlamaModel::CohereStt)?;
            return Ok(Box::new(CohereLlamaStt::new(self.supervisor.clone())));
        }
        if trimmed == WHISPER_TURBO_MODEL_ID {
            let root = self.models_root();
            let Some(cli_path) = self.resolve_whisper_cli() else {
                log::warn!("event=macos_on_device_stt_unconfigured model={WHISPER_TURBO_MODEL_ID}");
                return Err(BackendError::NotConfigured("whisper runtime"));
            };
            let Some(model_path) = whisper_model_path(&root) else {
                log::warn!("event=macos_on_device_stt_unconfigured model={WHISPER_TURBO_MODEL_ID}");
                return Err(BackendError::NotConfigured("whisper model"));
            };
            let backend = if self.whisper_cli_override.is_some() {
                WhisperCliStt::with_paths(Some(cli_path), Some(model_path))
            } else {
                WhisperCliStt::new(root)
            };
            return Ok(Box::new(backend));
        }
        log::warn!("event=macos_on_device_stt_unsupported");
        Err(BackendError::NotConfigured("macOS STT model"))
    }

    fn llm(&self, model: &str) -> BackendResult<Box<dyn LlmBackend>> {
        let Some(llama_model) = LlamaModel::from_llm_id(model) else {
            log::warn!("event=macos_on_device_llm_unsupported");
            return Err(BackendError::NotConfigured("macOS LLM model"));
        };
        self.supervisor.check_configured(llama_model)?;
        Ok(Box::new(GemmaLlamaLlm::new(
            self.supervisor.clone(),
            llama_model.model_id(),
        )?))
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
        on_device: Box::new(MacOnDevice::shared()),
        listener: Box::new(move |event| {
            if let Ok(mut f) = feed_cb.lock() {
                route_engine_event(&mut f, event);
            }
        }),
    };
    let engine = Engine::open(&dir, platform)?;
    let models_dir = shared_models_dir();
    link_legacy_models_into_shared(&models_dir);
    engine.set_tinyasr_dir(Some(models_dir));

    // macOS 기본 온디바이스 STT가 비어 있을 때만 TinyASR로 지정하고 사용자 선택(Cohere/Whisper)은 보존한다.
    if let Ok(mut s) = engine.settings()
        && ensure_default_on_device_stt_model(&mut s)
    {
        let _ = engine.save_settings(&s);
    }

    Ok((engine, feed))
}

/// 코어 세션의 `Notice` 열거형을 사용자 표시용 문구로 변환한다.
#[allow(dead_code)]
pub fn format_notice(notice: Notice, lang: Lang) -> &'static str {
    match notice {
        Notice::Saving => i18n::tr(lang, "녹음을 저장하는 중입니다.", "Saving recording."),
        Notice::NothingToSave => i18n::tr(lang, "저장할 녹음이 없습니다.", "Nothing to save."),
        Notice::QuestionUnheard => i18n::tr(
            lang,
            "질문을 듣지 못했습니다. 다시 말씀해 주세요.",
            "Could not hear the question. Please try again.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_notice_returns_localized_copy_without_raw_debug() {
        for notice in [
            Notice::Saving,
            Notice::NothingToSave,
            Notice::QuestionUnheard,
        ] {
            let debug = format!("{notice:?}");
            for lang in [Lang::Ko, Lang::En] {
                let text = format_notice(notice, lang);
                assert!(!text.trim().is_empty());
                assert_ne!(text, debug, "raw debug leaked: {text}");
                assert!(!text.contains("Notice::"), "raw debug leaked: {text}");
            }
            let en = format_notice(notice, Lang::En);
            assert!(
                !en.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                "unexpected hangul in en notice: {en}"
            );
        }
    }

    #[test]
    fn shared_models_dir_resolves_to_weft_models() {
        let dir = shared_models_dir();
        assert!(dir.ends_with("models"));
    }

    #[test]
    fn shared_models_dir_ignores_relative_xdg_data_home() {
        use std::ffi::OsStr;
        let home = Some(PathBuf::from("/Users/test"));
        assert_eq!(
            shared_models_dir_with(
                Some(OsStr::new("/custom/models")),
                Some(OsStr::new("/xdg")),
                home.clone(),
            ),
            Some(PathBuf::from("/custom/models"))
        );
        assert_eq!(
            shared_models_dir_with(None, Some(OsStr::new("/xdg")), home.clone()),
            Some(PathBuf::from("/xdg/weft/models"))
        );
        assert_eq!(
            shared_models_dir_with(None, Some(OsStr::new("relative/xdg")), home),
            Some(PathBuf::from("/Users/test/.local/share/weft/models"))
        );
        assert_eq!(shared_models_dir_with(None, None, None), None);
    }

    #[test]
    fn route_engine_event_bridges_chat_thinking_answer_and_failure() {
        let mut feed = EngineEventFeed::default();
        route_engine_event(&mut feed, Event::Thinking("hello".into()));
        route_engine_event(
            &mut feed,
            Event::Answer {
                question: "hello".into(),
                answer: "world".into(),
            },
        );
        route_engine_event(
            &mut feed,
            Event::AnswerFailed(BackendError::BlockedByPolicy("device-only".into())),
        );

        assert!(feed.data_changed);
        assert!(feed.last_error.is_none());
        assert_eq!(
            feed.chat_events,
            vec![
                ChatBridgeEvent::Thinking,
                ChatBridgeEvent::Answer,
                ChatBridgeEvent::Failed(BackendError::BlockedByPolicy("device-only".into())),
            ]
        );
    }

    #[test]
    fn ensure_default_on_device_stt_model_preserves_user_selection() {
        let mut settings = Settings::default();
        assert!(ensure_default_on_device_stt_model(&mut settings));
        assert_eq!(settings.on_device_stt_model, tinyasr::MODEL_ID);
        assert!(!ensure_default_on_device_stt_model(&mut settings));

        for chosen in [
            COHERE_STT_MODEL_ID,
            WHISPER_TURBO_MODEL_ID,
            tinyasr::MODEL_ID,
            "tinyasr-ko",
        ] {
            settings.on_device_stt_model = chosen.to_owned();
            assert!(!ensure_default_on_device_stt_model(&mut settings));
            assert_eq!(settings.on_device_stt_model, chosen);
        }
    }

    #[test]
    fn on_device_stt_readiness_covers_all_model_and_runtime_combinations() {
        for tiny in [false, true] {
            for cohere in [false, true] {
                for llama_rt in [false, true] {
                    for whisper in [false, true] {
                        for whisper_rt in [false, true] {
                            let got_tiny = on_device_stt_readiness_with(
                                tinyasr::MODEL_ID,
                                tiny,
                                cohere,
                                llama_rt,
                                whisper,
                                whisper_rt,
                            );
                            assert_eq!(
                                got_tiny,
                                if tiny {
                                    OnDeviceReadiness::Ready
                                } else {
                                    OnDeviceReadiness::ModelMissing
                                }
                            );

                            let got_cohere = on_device_stt_readiness_with(
                                COHERE_STT_MODEL_ID,
                                tiny,
                                cohere,
                                llama_rt,
                                whisper,
                                whisper_rt,
                            );
                            let expected_cohere = match (cohere, llama_rt) {
                                (false, _) => OnDeviceReadiness::ModelMissing,
                                (true, false) => OnDeviceReadiness::RuntimeMissing,
                                (true, true) => OnDeviceReadiness::Ready,
                            };
                            assert_eq!(got_cohere, expected_cohere);

                            let got_whisper = on_device_stt_readiness_with(
                                WHISPER_TURBO_MODEL_ID,
                                tiny,
                                cohere,
                                llama_rt,
                                whisper,
                                whisper_rt,
                            );
                            let expected_whisper = match (whisper, whisper_rt) {
                                (false, _) => OnDeviceReadiness::ModelMissing,
                                (true, false) => OnDeviceReadiness::RuntimeMissing,
                                (true, true) => OnDeviceReadiness::Ready,
                            };
                            assert_eq!(got_whisper, expected_whisper);

                            assert_eq!(
                                on_device_stt_readiness_with(
                                    "", tiny, cohere, llama_rt, whisper, whisper_rt
                                ),
                                OnDeviceReadiness::Unsupported
                            );
                            assert_eq!(
                                on_device_stt_readiness_with(
                                    "unknown-stt",
                                    tiny,
                                    cohere,
                                    llama_rt,
                                    whisper,
                                    whisper_rt
                                ),
                                OnDeviceReadiness::Unsupported
                            );
                        }
                    }
                }
            }
        }
        assert_eq!(
            on_device_stt_readiness_with("tinyasr-ko", true, false, false, false, false),
            OnDeviceReadiness::Ready
        );
    }

    #[test]
    fn on_device_llm_readiness_covers_all_model_and_runtime_combinations() {
        for g12 in [false, true] {
            for g26 in [false, true] {
                for llama_rt in [false, true] {
                    assert_eq!(
                        on_device_llm_readiness_with(GEMMA_12B_MODEL_ID, g12, g26, llama_rt),
                        match (g12, llama_rt) {
                            (false, _) => OnDeviceReadiness::ModelMissing,
                            (true, false) => OnDeviceReadiness::RuntimeMissing,
                            (true, true) => OnDeviceReadiness::Ready,
                        }
                    );
                    assert_eq!(
                        on_device_llm_readiness_with(GEMMA_26B_MODEL_ID, g12, g26, llama_rt),
                        match (g26, llama_rt) {
                            (false, _) => OnDeviceReadiness::ModelMissing,
                            (true, false) => OnDeviceReadiness::RuntimeMissing,
                            (true, true) => OnDeviceReadiness::Ready,
                        }
                    );
                    assert_eq!(
                        on_device_llm_readiness_with("", g12, g26, llama_rt),
                        OnDeviceReadiness::Unsupported
                    );
                    assert_eq!(
                        on_device_llm_readiness_with("unknown-llm", g12, g26, llama_rt),
                        OnDeviceReadiness::Unsupported
                    );
                }
            }
        }
    }

    #[test]
    fn mac_on_device_dispatches_cohere_whisper_and_gemma_and_checks_readiness() {
        use std::{os::unix::fs::PermissionsExt, time::Duration};

        use crate::platform::offline_models::{LLAMA_RUNTIME_ID, find_offline_model};

        let base = std::env::temp_dir().join(format!("weft-mac-ondevice-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let models = base.join("models");
        let rt_dir = base.join("runtime").join(LLAMA_RUNTIME_ID);
        fs::create_dir_all(&models).unwrap();
        fs::create_dir_all(&rt_dir).unwrap();

        let fake_llama = rt_dir.join("llama-server");
        let fake_whisper = base.join("whisper-cli");

        // 1) 모델·런타임 모두 미설치 → 전부 NotConfigured / has_llm == false
        let missing_sup = Arc::new(LlamaSupervisor::for_test(
            fake_llama.clone(),
            models.clone(),
            Duration::from_secs(5),
            Duration::from_secs(2),
            Duration::from_secs(2),
        ));
        let unready = MacOnDevice::for_test(missing_sup, models.clone(), None);
        assert!(matches!(
            unready.stt(COHERE_STT_MODEL_ID),
            Err(BackendError::NotConfigured(_))
        ));
        assert!(matches!(
            unready.stt(WHISPER_TURBO_MODEL_ID),
            Err(BackendError::NotConfigured("whisper runtime"))
        ));
        assert!(matches!(
            unready.stt(""),
            Err(BackendError::NotConfigured("macOS STT model"))
        ));
        assert!(matches!(
            unready.stt(tinyasr::MODEL_ID),
            Err(BackendError::NotConfigured("macOS STT model"))
        ));
        assert!(!unready.has_llm(GEMMA_12B_MODEL_ID));
        assert!(!unready.has_llm(GEMMA_26B_MODEL_ID));
        assert!(!unready.has_llm(""));
        assert!(matches!(
            unready.llm(GEMMA_12B_MODEL_ID),
            Err(BackendError::NotConfigured(_))
        ));
        assert!(matches!(
            unready.llm("unknown-llm"),
            Err(BackendError::NotConfigured("macOS LLM model"))
        ));

        // 2) 모델 파일만 설치(런타임 누락) → RuntimeMissing 및 NotConfigured
        for id in [
            COHERE_STT_MODEL_ID,
            WHISPER_TURBO_MODEL_ID,
            GEMMA_12B_MODEL_ID,
            GEMMA_26B_MODEL_ID,
        ] {
            for f in find_offline_model(id).unwrap().files {
                fs::write(models.join(f.name), b"stub").unwrap();
            }
        }
        assert_eq!(
            on_device_stt_readiness(COHERE_STT_MODEL_ID, &models, false, false),
            OnDeviceReadiness::RuntimeMissing
        );
        assert_eq!(
            on_device_stt_readiness(WHISPER_TURBO_MODEL_ID, &models, false, false),
            OnDeviceReadiness::RuntimeMissing
        );
        assert_eq!(
            on_device_llm_readiness(GEMMA_12B_MODEL_ID, &models, false),
            OnDeviceReadiness::RuntimeMissing
        );
        assert!(matches!(
            unready.stt(COHERE_STT_MODEL_ID),
            Err(BackendError::NotConfigured("llama-server runtime"))
        ));
        assert!(matches!(
            unready.llm(GEMMA_12B_MODEL_ID),
            Err(BackendError::NotConfigured("llama-server runtime"))
        ));
        assert!(!unready.has_llm(GEMMA_12B_MODEL_ID));

        // 3) 런타임 설치(가짜 실행 파일) → Whisper/Cohere STT 및 Gemma 12B/26B LLM 정상 분기
        fs::write(&fake_llama, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&fake_llama, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(&fake_whisper, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&fake_whisper, fs::Permissions::from_mode(0o755)).unwrap();

        let ready_sup = Arc::new(LlamaSupervisor::for_test(
            fake_llama,
            models.clone(),
            Duration::from_secs(5),
            Duration::from_secs(2),
            Duration::from_secs(2),
        ));
        let ready = MacOnDevice::for_test(ready_sup, models.clone(), Some(fake_whisper));
        assert_eq!(
            on_device_stt_readiness(COHERE_STT_MODEL_ID, &models, true, true),
            OnDeviceReadiness::Ready
        );
        assert_eq!(
            on_device_stt_readiness(WHISPER_TURBO_MODEL_ID, &models, true, true),
            OnDeviceReadiness::Ready
        );
        assert_eq!(
            on_device_llm_readiness(GEMMA_12B_MODEL_ID, &models, true),
            OnDeviceReadiness::Ready
        );
        assert_eq!(
            on_device_llm_readiness(GEMMA_26B_MODEL_ID, &models, true),
            OnDeviceReadiness::Ready
        );

        assert!(ready.stt(COHERE_STT_MODEL_ID).is_ok());
        assert!(ready.stt(WHISPER_TURBO_MODEL_ID).is_ok());
        assert!(ready.has_llm(GEMMA_12B_MODEL_ID));
        assert!(ready.has_llm(GEMMA_26B_MODEL_ID));
        assert!(!ready.has_llm(""));
        assert!(ready.llm(GEMMA_12B_MODEL_ID).is_ok());
        assert!(ready.llm(GEMMA_26B_MODEL_ID).is_ok());

        // 4) Whisper 파일만 누락 → whisper model NotConfigured
        fs::remove_file(models.join("ggml-large-v3-turbo-q8_0.bin")).unwrap();
        assert!(matches!(
            ready.stt(WHISPER_TURBO_MODEL_ID),
            Err(BackendError::NotConfigured("whisper model"))
        ));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn engine_persists_cohere_whisper_and_gemma_selection_across_reopen() {
        use weft_core::{
            platform::{PlatformError, PlatformResult, SecretStore, VaultFolder},
            settings::Settings,
        };

        struct MemSecrets;
        impl SecretStore for MemSecrets {
            fn get(&self, _: &str) -> PlatformResult<Option<String>> {
                Ok(None)
            }
            fn set(&self, _: &str, _: &str) -> PlatformResult<()> {
                Ok(())
            }
        }
        struct NoopVault;
        impl VaultFolder for NoopVault {
            fn read(&self, _: &str) -> PlatformResult<Option<Vec<u8>>> {
                Ok(None)
            }
            fn write(&self, _: &str, _: &[u8]) -> PlatformResult<()> {
                Err(PlatformError::Failed("unused".into()))
            }
            fn delete(&self, _: &str) -> PlatformResult<()> {
                Ok(())
            }
        }

        let dir =
            std::env::temp_dir().join(format!("weft-ondevice-persist-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let open_and_apply_default = |d: &Path| -> Engine {
            let platform = Platform {
                secrets: Box::new(MemSecrets),
                vault: Box::new(NoopVault),
                on_device: Box::new(MacOnDevice::shared()),
                listener: Box::new(|_| {}),
            };
            let eng = Engine::open(d, platform).unwrap();
            let mut s: Settings = eng.settings().unwrap();
            if ensure_default_on_device_stt_model(&mut s) {
                eng.save_settings(&s).unwrap();
            }
            eng
        };

        // 최초 기동: 빈 값은 tinyasr로 기본 지정
        let eng = open_and_apply_default(&dir);
        assert_eq!(
            eng.settings().unwrap().on_device_stt_model,
            tinyasr::MODEL_ID
        );
        let mut s = eng.settings().unwrap();
        s.on_device_stt_model = COHERE_STT_MODEL_ID.to_owned();
        s.on_device_llm_model = GEMMA_12B_MODEL_ID.to_owned();
        eng.save_settings(&s).unwrap();
        drop(eng);

        // 재기동: Cohere + Gemma 12B 선택 보존(덮어쓰기 금지)
        let eng = open_and_apply_default(&dir);
        let s = eng.settings().unwrap();
        assert_eq!(s.on_device_stt_model, COHERE_STT_MODEL_ID);
        assert_eq!(s.on_device_llm_model, GEMMA_12B_MODEL_ID);
        let mut s = s;
        s.on_device_stt_model = WHISPER_TURBO_MODEL_ID.to_owned();
        s.on_device_llm_model = GEMMA_26B_MODEL_ID.to_owned();
        eng.save_settings(&s).unwrap();
        drop(eng);

        // 재기동: Whisper + Gemma 26B 선택 보존
        let eng = open_and_apply_default(&dir);
        let s = eng.settings().unwrap();
        assert_eq!(s.on_device_stt_model, WHISPER_TURBO_MODEL_ID);
        assert_eq!(s.on_device_llm_model, GEMMA_26B_MODEL_ID);
        drop(eng);

        let _ = fs::remove_dir_all(&dir);
    }
}
