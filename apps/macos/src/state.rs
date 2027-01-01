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
};

use crate::{
    i18n::{self, Lang},
    platform::{keychain::KeychainSecrets, vault::LocalVault},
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
                route_engine_event(&mut f, event);
            }
        }),
    };
    let engine = Engine::open(&dir, platform)?;
    let models_dir = shared_models_dir();
    link_legacy_models_into_shared(&models_dir);
    engine.set_tinyasr_dir(Some(models_dir));

    // macOS 기본 온디바이스 STT가 비어 있으면 코어 내장 TinyASR로 자동 연결한다.
    if let Ok(mut s) = engine.settings()
        && s.on_device_stt_model.trim().is_empty()
    {
        s.on_device_stt_model = tinyasr::MODEL_ID.to_owned();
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
}
