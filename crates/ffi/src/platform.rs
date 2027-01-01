//! 플랫폼이 구현하는 인터페이스와 코어 트레이트 사이의 변환.

use std::sync::{Arc, OnceLock};

use weft_core::{
    engine::{self, Platform},
    platform::{self as core, PlatformResult},
};

use crate::{
    on_device::{OnDevice, OnDeviceAdapter, PostDiarizerSlot},
    types::*,
};

/// 인터페이스 구현이 던지는 예외. 예상하지 못한 예외도 `Failed`로 바뀐다.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum PlatformFailure {
    /// 권한이 사라졌거나 폴더가 없다. 사용자가 다시 골라야 한다.
    #[error("access lost: {reason}")]
    AccessLost { reason: String },
    #[error("{reason}")]
    Failed { reason: String },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for PlatformFailure {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed { reason: e.reason }
    }
}

impl From<PlatformFailure> for core::PlatformError {
    fn from(e: PlatformFailure) -> Self {
        match e {
            PlatformFailure::AccessLost { reason } => Self::AccessLost(reason),
            PlatformFailure::Failed { reason } => Self::Failed(reason),
        }
    }
}

/// API 키와 토큰. OS의 키 저장소로 보호하고 실패하면 예외를 던진다.
#[uniffi::export(with_foreign)]
pub trait SecretStore: Send + Sync {
    fn get(&self, key: String) -> Result<Option<String>, PlatformFailure>;
    /// 빈 값이면 지운다.
    fn set(&self, key: String, value: String) -> Result<(), PlatformFailure>;
}

/// 설정의 `vault_folder`가 가리키는 폴더. 경로는 `/`로 나눈 상대 경로다.
#[uniffi::export(with_foreign)]
pub trait VaultFolder: Send + Sync {
    /// 파일이 없으면 `None`. 폴더에 닿을 수 없으면 `AccessLost`.
    fn read(&self, path: String) -> Result<Option<Vec<u8>>, PlatformFailure>;
    /// 중간 폴더를 만들고 통째로 바꿔 쓴다. 잘린 파일을 남기지 않는다.
    fn write(&self, path: String, bytes: Vec<u8>) -> Result<(), PlatformFailure>;
    fn delete(&self, path: String) -> Result<(), PlatformFailure>;
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Event {
    /// 이 주제의 내용을 다시 읽는다.
    Changed {
        topic: Topic,
    },
    /// 기기와 폰을 함께 울린다.
    Haptic {
        level: Haptic,
    },
    Notice {
        notice: Notice,
    },
    /// 쉬는 중에 버튼을 눌렀다. 서비스를 띄우고 `start`를 부른다.
    StartRequested,
    /// 녹음 시작/중단(일시 중지 토글)이 요청됐다.
    ToggleRecordingRequested,
    StartFailed {
        failure: Failure,
    },
    /// 전사가 멈췄다. 녹음은 이어지고 오디오는 나중에 전사한다.
    TranscriberFailed {
        failure: Failure,
    },
    Thinking {
        question: String,
    },
    Answer {
        question: String,
        answer: String,
    },
    AnswerFailed {
        failure: Failure,
    },
    StorageFailed,
    /// 저장소 데이터 특성에 쓴다.
    SdCommand {
        bytes: Vec<u8>,
    },
    /// 저장소 데이터 특성에 쓰고 결과를 `sd_cleared`로 알린다.
    SdClear {
        bytes: Vec<u8>,
    },
    /// 0에서 1.
    SdProgress {
        progress: f32,
    },
    SdDone,
    SdFailed {
        failure: SdFailure,
    },
}

impl From<engine::Event> for Event {
    fn from(e: engine::Event) -> Self {
        use engine::Event as E;
        match e {
            E::Changed(topic) => Self::Changed { topic },
            E::Haptic(level) => Self::Haptic { level },
            E::Notice(notice) => Self::Notice { notice },
            E::StartRequested => Self::StartRequested,
            E::ToggleRecordingRequested => Self::ToggleRecordingRequested,
            E::StartFailed(e) => Self::StartFailed { failure: e.into() },
            E::TranscriberFailed(e) => Self::TranscriberFailed { failure: e.into() },
            E::Thinking(question) => Self::Thinking { question },
            E::Answer { question, answer } => Self::Answer { question, answer },
            E::AnswerFailed(e) => Self::AnswerFailed { failure: e.into() },
            E::StorageFailed => Self::StorageFailed,
            E::SdCommand(bytes) => Self::SdCommand { bytes },
            E::SdClear(bytes) => Self::SdClear { bytes },
            E::SdProgress(progress) => Self::SdProgress { progress },
            E::SdDone => Self::SdDone,
            E::SdFailed(e) => Self::SdFailed { failure: e.into() },
        }
    }
}

/// 여러 스레드에서 불린다. 바로 돌아오고, 안에서 코어를 부르지 않는다.
#[uniffi::export(with_foreign)]
pub trait EventListener: Send + Sync {
    fn on_event(&self, event: Event);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
}

#[uniffi::export(with_foreign)]
pub trait LogSink: Send + Sync {
    fn log(&self, level: LogLevel, message: String);
}

struct LogBridge(Arc<dyn LogSink>);

impl log::Log for LogBridge {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        // 라이브러리의 로그에는 주소나 헤더가 섞일 수 있다.
        metadata.target().starts_with("libreomi")
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let level = match record.level() {
            log::Level::Error => LogLevel::Error,
            log::Level::Warn => LogLevel::Warn,
            log::Level::Info => LogLevel::Info,
            log::Level::Debug | log::Level::Trace => LogLevel::Debug,
        };
        self.0.log(level, record.args().to_string());
    }

    fn flush(&self) {}
}

pub(crate) fn install_log(sink: Arc<dyn LogSink>) {
    static BRIDGE: OnceLock<LogBridge> = OnceLock::new();
    // 프로세스에 하나뿐이다. 코어를 다시 열어도 처음 것을 쓴다.
    if log::set_logger(BRIDGE.get_or_init(|| LogBridge(sink))).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
        install_panic_hook();
    }
}

/// Android에서는 stderr가 logcat에 남지 않으므로 Rust 패닉을 로그로 옮긴다.
fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".into());
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-string panic");
        log::error!("task=panic thread={name} at={loc} message={msg}");
        default(info);
    }));
}

struct Secrets(Arc<dyn SecretStore>);

impl core::SecretStore for Secrets {
    fn get(&self, key: &str) -> PlatformResult<Option<String>> {
        Ok(self.0.get(key.into())?)
    }
    fn set(&self, key: &str, value: &str) -> PlatformResult<()> {
        Ok(self.0.set(key.into(), value.into())?)
    }
}

struct Vault(Arc<dyn VaultFolder>);

impl core::VaultFolder for Vault {
    fn read(&self, path: &str) -> PlatformResult<Option<Vec<u8>>> {
        Ok(self.0.read(path.into())?)
    }
    fn write(&self, path: &str, bytes: &[u8]) -> PlatformResult<()> {
        Ok(self.0.write(path.into(), bytes.to_vec())?)
    }
    fn delete(&self, path: &str) -> PlatformResult<()> {
        Ok(self.0.delete(path.into())?)
    }
}

pub(crate) fn mcp_secrets(secrets: Arc<dyn SecretStore>) -> Arc<dyn core::SecretStore> {
    Arc::new(Secrets(secrets))
}

pub(crate) fn adapt(
    secrets: Arc<dyn SecretStore>,
    vault: Arc<dyn VaultFolder>,
    on_device: Arc<dyn OnDevice>,
    listener: Arc<dyn EventListener>,
    post_diarizer: PostDiarizerSlot,
) -> Platform {
    Platform {
        secrets: Box::new(Secrets(secrets)),
        vault: Box::new(Vault(vault)),
        on_device: Box::new(OnDeviceAdapter(on_device, post_diarizer)),
        listener: Box::new(move |event| listener.on_event(event.into())),
    }
}
