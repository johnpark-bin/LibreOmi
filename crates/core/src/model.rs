//! 저장하고 내보내는 데이터. 시각은 모두 유닉스 밀리초다.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Segment {
    pub text: String,
    pub speaker_id: i64,
    /// 전사 백엔드가 준 상대 초. 벽시계가 없을 때만 길이 계산에 쓴다.
    pub start: f64,
    pub end: f64,
    pub is_user: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_at: Option<i64>,
    /// 전사 교정 규칙을 적용하기 전의 최초 원문. 교정이 일어나지 않았으면 비어 있다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
    /// 사용자가 직접 편집·마스킹했는지 여부. 자동 교정 재적용이 덮어쓰지 않게 보호한다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub user_edited: bool,
}

/// 예전 앱과 손으로 고친 파일이 필드를 빠뜨리거나 `speaker`로 적은 것까지 읽는다.
impl<'de> Deserialize<'de> for Segment {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            text: Option<String>,
            speaker_id: Option<i64>,
            speaker: Option<i64>,
            start: Option<f64>,
            end: Option<f64>,
            is_user: Option<bool>,
            start_at: Option<f64>,
            end_at: Option<f64>,
            raw_text: Option<String>,
            user_edited: Option<bool>,
        }
        let raw = Raw::deserialize(d)?;
        Ok(Self {
            text: raw.text.unwrap_or_default(),
            speaker_id: raw.speaker_id.or(raw.speaker).unwrap_or(0),
            start: raw.start.unwrap_or(0.0),
            end: raw.end.unwrap_or(0.0),
            is_user: raw.is_user.unwrap_or(false),
            start_at: raw.start_at.map(|v| v as i64),
            end_at: raw.end_at.map(|v| v as i64),
            raw_text: raw.raw_text,
            user_edited: raw.user_edited.unwrap_or(false),
        })
    }
}

/// 실시간 북마크·한 줄 메모 유형. 스펙: docs/specs/meeting-session.md §2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerKind {
    Decision,
    Action,
    Question,
    #[default]
    #[serde(other)]
    Bookmark,
}

impl MarkerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bookmark => "bookmark",
            Self::Decision => "decision",
            Self::Action => "action",
            Self::Question => "question",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "decision" => Self::Decision,
            "action" => Self::Action,
            "question" => Self::Question,
            _ => Self::Bookmark,
        }
    }
}

/// 회의 중·후에 기록한 시점 북마크·메모.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub id: i64,
    pub conversation_id: String,
    pub at_ms: i64,
    pub kind: MarkerKind,
    pub note: String,
    pub created_at: i64,
}

/// 월간 캘린더 날짜별 대화 통계 버킷. 스펙: docs/specs/calendar-view.md §1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayBucket {
    /// `YYYY-MM-DD` (현지 시간대 오프셋 기준).
    pub day: String,
    pub count: u64,
    pub total_duration_ms: i64,
}

/// LLM에 보내는 전사문. 화자 번호를 화면과 노트처럼 1부터 줄 앞에 붙인다.
pub fn transcript_text(segments: &[Segment]) -> String {
    segments
        .iter()
        .map(|s| format!("Speaker {}: {}", s.speaker_id + 1, s.text))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn duration_ms(segments: &[Segment]) -> i64 {
    let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
        return 0;
    };
    match (first.start_at, last.end_at) {
        (Some(start), Some(end)) => end - start,
        _ => ((last.end - first.start) * 1_000.0).round() as i64,
    }
    .max(0)
}

/// 오디오가 들어온 경로.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Omi,
    PhoneMic,
    Sdcard,
}

/// 전사나 LLM을 처리한 곳.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    OnDevice,
    Cloud,
    Server,
    /// 요약 끄기(전사 전용). LLM에만 허용한다.
    Disabled,
    /// 로컬 코딩 하네스 ACP(Agent Client Protocol). LLM에만 허용한다(macOS 데스크톱).
    Acp,
}

macro_rules! text_enum {
    ($ty:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        impl $ty {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
            pub fn parse(text: &str) -> Option<Self> {
                match text { $($text => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}
text_enum!(Source { Omi = "omi", PhoneMic = "phone_mic", Sdcard = "sdcard" });
text_enum!(Backend {
    OnDevice = "on_device",
    Cloud = "cloud",
    Server = "server",
    Disabled = "disabled",
    Acp = "acp",
});

#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    pub id: String,
    pub created_at: i64,
    pub title: String,
    pub summary: String,
    pub segments: Vec<Segment>,
    /// 가져온 옛 대화는 출처와 구성을 모른다.
    pub source: Option<Source>,
    pub stt_backend: Option<Backend>,
    pub llm_backend: Option<Backend>,
    /// [`clean_topics`]를 거친 1–3개. 요약하기 전이거나 모델이 내지 않았으면 비어 있다.
    pub topics: Vec<String>,
    /// 맞장구와 잡음뿐이라 노트를 쓰지 않는 대화. [`crate::store::Store::save_conversation`]은 바꾸지 않는다.
    pub fragment: bool,
    /// 대화별 화자 표시명(`speaker_id -> name`). 비어 있으면 `화자 N` / `Speaker N`으로 표시한다.
    pub speaker_names: std::collections::HashMap<i64, String>,
}

const FRAGMENT_MAX_LETTERS: usize = 100;
const FRAGMENT_MAX_MS: i64 = 5 * 60_000;

/// 토막이라는 판정을 받아들일 만큼 짧은가. 모델이 틀려도 긴 대화의 노트는 빠지지 않는다.
pub fn is_short(segments: &[Segment]) -> bool {
    let chars = segments.iter().flat_map(|s| s.text.chars());
    chars.filter(|c| c.is_alphanumeric()).count() <= FRAGMENT_MAX_LETTERS
        && duration_ms(segments) <= FRAGMENT_MAX_MS
}

const MAX_TOPICS: usize = 3;
const TOPIC_MAX_CHARS: usize = 30;

/// 모델이나 백업 파일이 준 주제에서 쓸 수 있는 것만 남긴다. 긴 것은 주제가 아니라 문장이다.
pub fn clean_topics<'a>(raw: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut topics: Vec<String> = Vec::new();
    for topic in raw {
        let topic = one_line(&topic.replace(char::is_control, " "));
        let topic = topic.trim_start_matches('#').trim();
        let key = topic_key(topic);
        if key.is_empty()
            || topic.chars().count() > TOPIC_MAX_CHARS
            || topics.iter().any(|t| topic_key(t) == key)
        {
            continue;
        }
        topics.push(topic.to_owned());
        if topics.len() == MAX_TOPICS {
            break;
        }
    }
    topics
}

pub const MAX_TERMS: usize = 100;
pub const TERM_MAX_CHARS: usize = 50;

/// 사용자가 적은 이름과 용어에서 쓸 수 있는 것만 적은 순서대로 남긴다. 자르면 다른 말이 되므로 긴 것은
/// 버린다.
pub fn clean_terms(raw: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    raw.iter()
        .map(|term| one_line(&term.replace(char::is_control, " ")))
        .filter(|term| !term.is_empty() && term.chars().count() <= TERM_MAX_CHARS)
        .filter(|term| seen.insert(term.to_lowercase()))
        .take(MAX_TERMS)
        .collect()
}

/// `부엌 공사`를 `부엌-공사`로. Obsidian이 태그로 읽지 않는 글자를 줄표로 바꾼다. 숫자만 남아도
/// 언제나 `topic/`을 붙여 쓰므로 태그가 된다.
pub fn topic_tag(topic: &str) -> String {
    topic
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// 띄어쓰기, 기호, 대소문자만 다른 주제는 같은 것이다.
pub fn topic_key(topic: &str) -> String {
    let letters = topic.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// 목록용. 요약이 비어 있을 때만 첫 전사 문장 발췌(`preview`)를 채운다.
#[derive(Debug, Clone, PartialEq)]
pub struct ConversationSummary {
    pub id: String,
    pub created_at: i64,
    pub title: String,
    pub summary: String,
    pub duration_ms: i64,
    pub source: Option<Source>,
    pub fragment: bool,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Memory {
    pub id: String,
    pub content: String,
    pub category: String,
    pub created_at: i64,
    pub source_conversation_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub due_date: Option<i64>,
    pub created_at: i64,
    pub source_conversation_id: Option<String>,
    pub is_completed: bool,
    /// 예약한 알림을 취소할 때 쓰는 안정된 번호.
    pub notification_id: i64,
}

/// 만든 시각에서 뽑은 알림 번호. 백업에 번호가 없는 옛 태스크도 같은 값을 얻는다.
pub fn notification_id_for(created_at: i64) -> i64 {
    created_at & 0x7fff_ffff
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub id: String,
    pub conversation_id: Option<String>,
    pub text: String,
    pub is_user: bool,
    pub created_at: i64,
}

pub(crate) fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(json: &str) -> Segment {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn segment_reads_sparse_and_legacy_json() {
        let sparse = segment("{}");
        assert_eq!((sparse.text.as_str(), sparse.speaker_id), ("", 0));
        assert_eq!((sparse.start, sparse.start_at), (0.0, None));
        let legacy = segment(r#"{"text":"a","speaker":2,"start":1,"end":2.5,"start_at":1000.0}"#);
        assert_eq!((legacy.speaker_id, legacy.start, legacy.end), (2, 1.0, 2.5));
        assert_eq!(legacy.start_at, Some(1000));
        // 벽시계가 없으면 키를 쓰지 않는다.
        let text = serde_json::to_string(&sparse).unwrap();
        assert!(!text.contains("start_at"), "{text}");
        assert!(!text.contains("raw_text"), "{text}");
        let corrected = segment(r#"{"text":"LibreOmi","raw_text":"리버오미"}"#);
        assert_eq!(corrected.raw_text.as_deref(), Some("리버오미"));
        assert!(
            serde_json::to_string(&corrected)
                .unwrap()
                .contains("raw_text")
        );
    }

    #[test]
    fn duration_prefers_wall_clock_and_never_goes_negative() {
        let a = segment(r#"{"start":0,"end":1,"start_at":1000,"end_at":2000}"#);
        let b = segment(r#"{"start":0,"end":3.5,"start_at":60000,"end_at":61000}"#);
        assert_eq!(duration_ms(&[]), 0);
        assert_eq!(duration_ms(&[a.clone(), b.clone()]), 60_000);
        assert_eq!(duration_ms(&[b.clone(), a.clone()]), 0);
        let relative = Segment { end_at: None, ..b };
        assert_eq!(duration_ms(&[a, relative]), 3_500);
    }

    #[test]
    fn topics_are_short_unique_and_valid_as_tags() {
        let long = "가".repeat(31);
        let raw = [
            " #부엌\n공사 ",
            "부엌공사",
            "",
            "!?",
            &long,
            "C++/Rust",
            "2026",
            "넷째",
        ];
        assert_eq!(clean_topics(raw), ["부엌 공사", "C++/Rust", "2026"]);
        for (topic, tag) in [
            ("부엌 공사", "부엌-공사"),
            ("C++/Rust", "C-Rust"),
            ("a_b #c]]", "a_b-c"),
            ("2026", "2026"),
        ] {
            assert_eq!(topic_tag(topic), tag);
        }
    }

    #[test]
    fn transcript_lines_carry_the_speaker() {
        let a = segment(r#"{"text":"hi","speaker_id":1}"#);
        let b = segment(r#"{"text":"yo"}"#);
        assert_eq!(transcript_text(&[a, b]), "Speaker 2: hi\nSpeaker 1: yo");
    }
}
