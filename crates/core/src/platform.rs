//! 플랫폼이 구현하는 일. 코어는 이 밖의 OS 기능을 쓰지 않는다.

use crate::backend::{BackendResult, LlmBackend, SttBackend};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlatformError {
    /// 권한이 사라졌거나 폴더가 없다. 사용자가 다시 골라야 한다.
    #[error("access lost: {0}")]
    AccessLost(String),
    #[error("{0}")]
    Failed(String),
}

pub type PlatformResult<T> = Result<T, PlatformError>;

/// API 키와 토큰. Android는 Keystore로 감싼다. 실패를 삼키지 않는다.
pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> PlatformResult<Option<String>>;
    /// 빈 값이면 지운다.
    fn set(&self, key: &str, value: &str) -> PlatformResult<()>;
}

/// 사용자가 고른 Markdown 폴더. 경로는 `/`로 나눈 상대 경로이고 `..`는 없다.
pub trait VaultFolder: Send + Sync {
    /// 파일이 없으면 `None`.
    fn read(&self, path: &str) -> PlatformResult<Option<Vec<u8>>>;
    /// 중간 폴더를 만들고 통째로 바꿔 쓴다.
    fn write(&self, path: &str, bytes: &[u8]) -> PlatformResult<()>;
    fn delete(&self, path: &str) -> PlatformResult<()>;
}

/// 온디바이스 추론. `model`은 설정에 저장한 이름이고 비어 있으면 플랫폼의 기본 모델이다.
/// 모델이 없으면 `NotConfigured`를 돌려준다.
pub trait OnDevice: Send + Sync {
    fn stt(&self, model: &str) -> BackendResult<Box<dyn SttBackend>>;
    fn llm(&self, model: &str) -> BackendResult<Box<dyn LlmBackend>>;
}
