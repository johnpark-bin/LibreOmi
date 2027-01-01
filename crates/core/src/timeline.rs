//! 확장 가능한 수집원(`CaptureSource`) 및 통합 타임라인 항목(`TimelineItem`).
//! 스펙: docs/specs/timeline-events.md.

use serde::{Deserialize, Serialize};

use crate::model::ConversationSummary;

/// 삶의 이벤트·기록 수집원. 1차 핵심은 음성 전사·수동 메모·읽기 전용 로컬 캘린더다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureSource {
    OmiBle,
    PhoneMic,
    MacMic,
    MacSystemAudio,
    MacMicAndSystem,
    ImportedAudio,
    OmiSdcard,
    ManualNote,
    LocalCalendar,
    #[default]
    #[serde(other)]
    Unknown,
}

impl CaptureSource {
    /// 기존 `Conversation.source` 자유 문자열을 손실 없이 매핑한다.
    pub fn from_legacy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "omi" | "omi_ble" | "ble" => Self::OmiBle,
            "phone" | "phone_mic" | "mic" => Self::PhoneMic,
            "mac_mic" => Self::MacMic,
            "mac_system" | "mac_system_audio" | "system_audio" => Self::MacSystemAudio,
            "mac_mic_and_system" | "mic_and_system" => Self::MacMicAndSystem,
            "file" | "import" | "imported" | "imported_audio" => Self::ImportedAudio,
            "sdcard" | "omi_sdcard" | "ring" => Self::OmiSdcard,
            "note" | "manual" | "manual_note" | "marker" => Self::ManualNote,
            "calendar" | "local_calendar" => Self::LocalCalendar,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OmiBle => "omi_ble",
            Self::PhoneMic => "phone_mic",
            Self::MacMic => "mac_mic",
            Self::MacSystemAudio => "mac_system_audio",
            Self::MacMicAndSystem => "mac_mic_and_system",
            Self::ImportedAudio => "imported_audio",
            Self::OmiSdcard => "omi_sdcard",
            Self::ManualNote => "manual_note",
            Self::LocalCalendar => "local_calendar",
            Self::Unknown => "unknown",
        }
    }
}

/// 통합 타임라인 항목 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineItemKind {
    VoiceConversation,
    StandaloneNote,
    CalendarOverlay,
}

/// 캘린더·하루 일과 타임라인·날짜 뷰에서 수집원을 공통으로 다루는 읽기 모델.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineItem {
    pub id: String,
    pub source: CaptureSource,
    pub kind: TimelineItemKind,
    /// 유닉스 밀리초.
    pub start_at: i64,
    /// 유닉스 밀리초 (`>= start_at`).
    pub end_at: i64,
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub speaker_labels: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// 로컬 캘린더처럼 DB·백업·외부 전송에 절대 포함하지 않는 읽기 전용 오버레이 여부.
    #[serde(default)]
    pub read_only_overlay: bool,
}

impl TimelineItem {
    /// 대화 목록 요약을 통합 타임라인 항목으로 변환한다.
    pub fn from_conversation_summary(
        conv: &ConversationSummary,
        speaker_labels: Vec<String>,
        tags: Vec<String>,
    ) -> Self {
        let start_at = conv.created_at;
        let end_at = start_at.saturating_add(conv.duration_ms.max(0));
        let source = conv
            .source
            .map(|s| CaptureSource::from_legacy(s.as_str()))
            .unwrap_or(CaptureSource::Unknown);
        Self {
            id: format!("conv:{}", conv.id),
            source,
            kind: TimelineItemKind::VoiceConversation,
            start_at,
            end_at,
            title: conv.title.clone(),
            summary: conv.summary.clone(),
            speaker_labels,
            tags,
            read_only_overlay: false,
        }
    }

    /// 반열린 구간 `[from_ms, until_ms)`와 겹치는지 판정한다.
    /// 0길이 항목은 `from_ms <= start_at < until_ms`일 때 포함한다.
    pub fn overlaps(&self, from_ms: i64, until_ms: i64) -> bool {
        if until_ms <= from_ms {
            return false;
        }
        let end = self.end_at.max(self.start_at);
        if end == self.start_at {
            self.start_at >= from_ms && self.start_at < until_ms
        } else {
            self.start_at < until_ms && end > from_ms
        }
    }
}

/// `[from_ms, until_ms)` 구간과 겹치는 항목만 골라 결정적 순서로 정렬한다.
pub fn filter_and_sort(items: &[TimelineItem], from_ms: i64, until_ms: i64) -> Vec<TimelineItem> {
    let mut out: Vec<TimelineItem> = items
        .iter()
        .filter(|item| item.overlaps(from_ms, until_ms))
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        a.start_at
            .cmp(&b.start_at)
            .then_with(|| a.end_at.max(a.start_at).cmp(&b.end_at.max(b.start_at)))
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Source;

    #[test]
    fn capture_source_maps_legacy_and_unknown_values() {
        assert_eq!(CaptureSource::from_legacy("omi"), CaptureSource::OmiBle);
        assert_eq!(CaptureSource::from_legacy("phone"), CaptureSource::PhoneMic);
        assert_eq!(
            CaptureSource::from_legacy("sdcard"),
            CaptureSource::OmiSdcard
        );
        assert_eq!(CaptureSource::from_legacy("mac_mic"), CaptureSource::MacMic);
        assert_eq!(
            CaptureSource::from_legacy("mac_system_audio"),
            CaptureSource::MacSystemAudio
        );
        assert_eq!(
            CaptureSource::from_legacy("mac_mic_and_system"),
            CaptureSource::MacMicAndSystem
        );
        assert_eq!(
            CaptureSource::from_legacy("imported_audio"),
            CaptureSource::ImportedAudio
        );
        assert_eq!(
            CaptureSource::from_legacy("manual_note"),
            CaptureSource::ManualNote
        );
        assert_eq!(
            CaptureSource::from_legacy("local_calendar"),
            CaptureSource::LocalCalendar
        );
        assert_eq!(
            CaptureSource::from_legacy("future_sensor"),
            CaptureSource::Unknown
        );

        let decoded: CaptureSource = serde_json::from_str("\"brand_new_source\"").unwrap();
        assert_eq!(decoded, CaptureSource::Unknown);
        assert_eq!(
            serde_json::to_string(&CaptureSource::MacMicAndSystem).unwrap(),
            "\"mac_mic_and_system\""
        );
    }

    #[test]
    fn overlap_handles_zero_length_midnight_and_deterministic_sort() {
        let midnight = TimelineItem {
            id: "conv:overnight".into(),
            source: CaptureSource::MacMic,
            kind: TimelineItemKind::VoiceConversation,
            start_at: 950,
            end_at: 1_050,
            title: "야간 회의".into(),
            summary: String::new(),
            speaker_labels: vec![],
            tags: vec![],
            read_only_overlay: false,
        };
        let point = TimelineItem {
            id: "note:1".into(),
            source: CaptureSource::ManualNote,
            kind: TimelineItemKind::StandaloneNote,
            start_at: 1_000,
            end_at: 1_000,
            title: "메모".into(),
            summary: String::new(),
            speaker_labels: vec![],
            tags: vec![],
            read_only_overlay: false,
        };
        let end_edge = TimelineItem {
            id: "cal:1".into(),
            source: CaptureSource::LocalCalendar,
            kind: TimelineItemKind::CalendarOverlay,
            start_at: 2_000,
            end_at: 2_500,
            title: "다음 날 일정".into(),
            summary: String::new(),
            speaker_labels: vec![],
            tags: vec![],
            read_only_overlay: true,
        };
        let filtered = filter_and_sort(&[end_edge, point, midnight], 1_000, 2_000);
        let ids: Vec<&str> = filtered.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec!["conv:overnight", "note:1"]);
        assert!(!filtered[0].overlaps(2_000, 2_000));
    }

    #[test]
    fn converts_conversation_summary_without_overlay_flag() {
        let conv = ConversationSummary {
            id: "abc".into(),
            title: "주간 싱크".into(),
            summary: "일정 확정".into(),
            created_at: 10_000,
            duration_ms: 60_000,
            source: Some(Source::Omi),
            fragment: false,
            preview: String::new(),
        };
        let item = TimelineItem::from_conversation_summary(
            &conv,
            vec!["나".into(), "김PM".into()],
            vec!["일정".into()],
        );
        assert_eq!(item.id, "conv:abc");
        assert_eq!(item.source, CaptureSource::OmiBle);
        assert_eq!(item.kind, TimelineItemKind::VoiceConversation);
        assert_eq!(item.start_at, 10_000);
        assert_eq!(item.end_at, 70_000);
        assert_eq!(item.tags, vec!["일정"]);
        assert_eq!(item.speaker_labels, vec!["나", "김PM"]);
        assert!(!item.read_only_overlay);
    }
}
