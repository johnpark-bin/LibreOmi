//! 전사와 LLM 백엔드의 공통 계약. 스펙: docs/specs/processing-backends.md.

pub mod acp;
pub mod anthropic;
pub mod deepgram;
pub mod gemini;
pub mod http;
mod live;
pub mod openai;
pub mod server;
pub mod tinyasr;
pub mod tls;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use crate::{model::Segment, recording::RecordingFile};

/// 재시도 큐는 이 구분만 본다. 메시지에 전사 내용이나 키를 넣지 않는다.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackendError {
    /// 네트워크, 시간 초과, 429, 5xx처럼 그대로 다시 하면 될 수 있는 실패.
    #[error("{0}")]
    Retryable(String),
    /// 키 오류나 거부된 요청처럼 사용자가 무언가 바꿔야 하는 실패.
    #[error("{0}")]
    Permanent(String),
    /// 키, 주소, 모델이 없다. 요청을 보내지 않았다.
    #[error("not configured: {0}")]
    NotConfigured(&'static str),
    /// 전송 정책(`EgressPolicy`)에 의해 외부 또는 원격 전송이 차단됐다. 요청을 보내지 않았다.
    #[error("blocked by egress policy: {0}")]
    BlockedByPolicy(String),
    #[error("cancelled")]
    Cancelled,
}

pub type BackendResult<T> = Result<T, BackendError>;

/// 여러 스레드가 함께 보는 취소 표시. 백엔드는 기다리는 동안 짧은 간격으로 확인한다.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub fn check(&self) -> BackendResult<()> {
        if self.is_cancelled() {
            Err(BackendError::Cancelled)
        } else {
            Ok(())
        }
    }
}

// --- 전사 ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    /// 프레임 단위 Opus, 16 kHz 모노.
    Opus,
    /// 16비트 리틀엔디언, 16 kHz 모노.
    Pcm16,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SttEvent {
    /// 확정된 조각. `start_at`과 `end_at`(유닉스 밀리초)이 반드시 있다.
    Segment(Segment),
    /// 아직 바뀔 수 있는 자막. 저장하지 않는다.
    Partial(String),
    /// 지금부터 보내는 오디오는 처리된다. 온디바이스도 처음에 한 번 보낸다.
    /// 이것이 오기 전의 오디오는 엔진이 모아 두었다가 보낸다.
    Ready,
    /// 연결이 끊겨 스스로 다시 잇는 중이다. 이 사이의 오디오는 받는 쪽이 보관한다.
    Interrupted(String),
    /// 더 하지 않는다. 뒤에는 이벤트가 없다.
    Failed(BackendError),
    /// `finish`가 끝났다. 뒤에는 이벤트가 없다.
    Finished,
}

pub type SttSink = Box<dyn Fn(SttEvent) + Send + Sync>;

/// 실시간 전사 하나. 버리면(drop) 남은 결과를 기다리지 않고 끊는다.
pub trait LiveTranscriber: Send {
    fn format(&self) -> AudioFormat;
    /// `at`은 이 청크가 시작한 유닉스 밀리초. 네트워크를 기다리지 않는다.
    fn feed(&mut self, audio: &[u8], at: i64);
    /// 더 보낼 오디오가 없다. 남은 조각을 낸 뒤 `Finished`나 `Failed`를 보낸다.
    /// 부른 스레드를 막지 않는다.
    fn finish(&mut self);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SttOptions {
    /// 오디오가 들어오는 형식. 백엔드가 못 받으면 `format`으로 PCM을 요구한다.
    pub input: AudioFormat,
    /// BCP 47의 언어 부분(`ko`, `en`). 비어 있으면 자동 감지.
    pub language: String,
    /// 자주 틀리는 이름과 용어. 지원이 확인된 모델에만 넘기고 나머지 백엔드는 무시한다.
    pub terms: Vec<String>,
}

pub trait SttBackend: Send + Sync {
    fn open_live(
        &self,
        options: &SttOptions,
        sink: SttSink,
    ) -> BackendResult<Box<dyn LiveTranscriber>>;

    /// 녹음 전체를 전사한다. 일부라도 실패하면 오류다. 말이 없으면 빈 목록이다.
    /// 조각의 시각은 `recording.started_at`에 상대 시간을 더한 값이다.
    fn transcribe(
        &self,
        recording: &RecordingFile,
        options: &SttOptions,
        cancel: &Cancel,
    ) -> BackendResult<Vec<Segment>>;
}

// --- LLM ----------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmMessage {
    pub from_user: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LlmRequest {
    pub system: String,
    pub messages: Vec<LlmMessage>,
    pub max_tokens: u32,
    /// 있으면 이 JSON 스키마에 맞는 객체를 요청한다. 지원하지 않는 백엔드는 무시할 수 있다.
    pub json_schema: Option<serde_json::Value>,
    /// 요청을 묶는 안정 세션 ID(`conv-<id>`, `chat-<id>`, `test-<id>`).
    /// 커스텀 헤더의 `{{session_id}}` 플레이스홀더 치환에 쓰인다.
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LlmReply {
    pub text: String,
    /// 과금 기준 토큰. 사고 토큰은 출력에 넣는다. 모르면 0이다.
    pub input_tokens: u64,
    pub output_tokens: u64,
}

pub trait LlmBackend: Send + Sync {
    fn complete(&self, request: &LlmRequest, cancel: &Cancel) -> BackendResult<LlmReply>;

    /// 한 번에 넣을 수 있는 입력의 대략적인 글자 수. 넘으면 부르는 쪽이 나눈다.
    fn max_input_chars(&self) -> usize;
}
