//! BLE 세션 캡처(`.jsonl`) 한 줄의 형식. 실기기 기록과 재생 테스트가 함께 쓴다.
//! 형식 설명은 crates/core/tests/fixtures/README.md에 있다.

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

/// 알림이 아니라 연결의 상태를 적는 줄. `b`가 없어 재생할 때는 건너뛴다.
/// 기기를 알아볼 수 있는 값은 넣지 않는다.
#[derive(Serialize)]
struct LinkLine {
    t: u64,
    link: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    mtu: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    codec: Option<u8>,
}

/// 줄바꿈을 뺀 한 줄. `mtu`가 있으면 연결됨, 없으면 끊김이다. `codec`은 코덱 특성의 원래 값이고
/// 읽지 못했으면 없다.
pub fn link_line(at_ms: u64, mtu: Option<u32>, codec: Option<u8>) -> String {
    serde_json::to_string(&LinkLine {
        t: at_ms,
        link: if mtu.is_some() {
            "connected"
        } else {
            "disconnected"
        },
        mtu,
        codec,
    })
    .expect("고정된 필드만 직렬화한다")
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

    #[test]
    fn link_lines_tell_the_state_and_are_not_replayed() {
        let up = link_line(5, Some(247), Some(20));
        assert_eq!(up, r#"{"t":5,"link":"connected","mtu":247,"codec":20}"#);
        let down = link_line(9, None, None);
        assert_eq!(down, r#"{"t":9,"link":"disconnected"}"#);
        assert_eq!(parse_capture(&format!("{up}\n{down}")), []);
    }
}
