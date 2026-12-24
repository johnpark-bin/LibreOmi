//! BLE 세션 캡처(`.jsonl`) 한 줄의 형식. 실기기 기록과 재생 테스트가 함께 쓴다.
//! 형식 설명은 test/fixtures/README.md에 있다.

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Audio,
    Button,
    Battery,
    Storage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureEvent {
    /// 세션 시작부터의 밀리초.
    pub at_ms: u64,
    pub channel: Channel,
    /// 기기가 보낸 그대로의 알림 바이트.
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct Line {
    t: u64,
    ch: Channel,
    b: String,
}

impl CaptureEvent {
    /// 줄바꿈을 뺀 한 줄.
    pub fn to_line(&self) -> String {
        serde_json::to_string(&Line {
            t: self.at_ms,
            ch: self.channel,
            b: STANDARD.encode(&self.bytes),
        })
        .expect("고정된 필드만 직렬화한다")
    }

    fn from_line(line: &str) -> Option<Self> {
        let line: Line = serde_json::from_str(line).ok()?;
        Some(Self {
            at_ms: line.t,
            channel: line.ch,
            bytes: STANDARD.decode(line.b).ok()?,
        })
    }
}

/// 읽을 수 없는 줄은 건너뛴다. 쓰다가 끊긴 캡처도 그 앞까지는 재생해야 한다.
pub fn parse_capture(text: &str) -> Vec<CaptureEvent> {
    text.lines().filter_map(CaptureEvent::from_line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_skips_broken_lines() {
        let event = CaptureEvent {
            at_ms: 110,
            channel: Channel::Button,
            bytes: vec![1, 0, 0, 0],
        };
        let line = event.to_line();
        assert_eq!(line, r#"{"t":110,"ch":"button","b":"AQAAAA=="}"#);
        let text = format!(
            "{line}\n\n{{\"t\":1}}\n{{\"t\":1,\"ch\":\"nope\",\"b\":\"\"}}\n\
             {{\"t\":1,\"ch\":\"audio\",\"b\":\"***\"}}\n{line}\n{{\"t\":120,\"ch\":\"au"
        );
        assert_eq!(parse_capture(&text), [event.clone(), event]);
    }
}
