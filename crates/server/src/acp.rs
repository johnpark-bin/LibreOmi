//! 자체 서버용 ACP 래퍼. 프로토콜·샌드박스 구현은 공용 `weft_core::backend::acp`를 재사용한다.

use std::{path::Path, time::Duration};

use serde_json::Value;
use weft_core::backend::Cancel;
pub use weft_core::backend::acp::{
    AGENTS, AcpAgentStatus, Agent, AgentError, CUSTOM_AGENT_ID, CustomCommand, codex_home, find,
};

use crate::infer::InferError;

/// 서버가 어댑터에 보낼 클라이언트 이름.
const CLIENT_NAME: &str = "weft-server";

/// OpenAI Chat Completions 요청을 공용 ACP 클라이언트에 맡기고 같은 모양의 답을 돌려준다.
pub fn complete(
    agent: &Agent,
    dir: &Path,
    body: &Value,
    timeout: Duration,
) -> Result<Value, AgentError> {
    weft_core::backend::acp::complete_with_client(
        agent,
        dir,
        body,
        timeout,
        CLIENT_NAME,
        &Cancel::default(),
    )
}

impl From<&AgentError> for InferError {
    fn from(e: &AgentError) -> Self {
        match e {
            AgentError::Refused => Self::Rejected("rejected_by_model"),
            _ => Self::Unavailable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_agent_errors_to_infer_errors() {
        assert!(matches!(
            InferError::from(&AgentError::Refused),
            InferError::Rejected("rejected_by_model")
        ));
        assert!(matches!(
            InferError::from(&AgentError::Login),
            InferError::Unavailable
        ));
        assert!(matches!(
            InferError::from(&AgentError::Cancelled),
            InferError::Unavailable
        ));
        assert!(matches!(
            InferError::from(&AgentError::Failed("timeout".into())),
            InferError::Unavailable
        ));
    }

    #[test]
    fn reexports_shared_agents_including_opencode() {
        for id in [
            "claude-haiku",
            "claude-sonnet",
            "codex",
            "antigravity",
            "opencode",
        ] {
            assert!(find(id).is_some(), "missing {id}");
        }
        assert!(find("unknown").is_none());
    }
}
