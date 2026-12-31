//! 외부/사내 LLM 붙여넣기용 전체 대화 복사 포맷터.
//! 스펙: docs/specs/meeting-session.md §3.

use jiff::{Timestamp, tz::Offset};

use crate::{
    diarization::display_speaker_name,
    model::{Conversation, Marker, MarkerKind, duration_ms},
};

/// 전체 대화 복사 프리셋.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CopyPreset {
    /// 회의록용 전체: 메타 헤더 + 시분초 + 화자 + 마커/메모 시간순 통합.
    #[default]
    MeetingFull,
    /// 전사 본문만: 메타 헤더·시각 없이 `화자: 내용`만 출력.
    TranscriptOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyOptions {
    pub merge_consecutive_speaker: bool,
    pub use_corrected_text: bool,
    pub korean: bool,
}

impl Default for CopyOptions {
    fn default() -> Self {
        Self {
            merge_consecutive_speaker: true,
            use_corrected_text: true,
            korean: true,
        }
    }
}

enum TimelineRow {
    Speech {
        at_ms: i64,
        speaker_id: i64,
        text: String,
    },
    Mark {
        at_ms: i64,
        kind: MarkerKind,
        note: String,
    },
}

impl TimelineRow {
    fn at_ms(&self) -> i64 {
        match self {
            Self::Speech { at_ms, .. } | Self::Mark { at_ms, .. } => *at_ms,
        }
    }
}

fn format_clock(ms: i64, offset_minutes: i32) -> String {
    let ts = Timestamp::from_millisecond(ms).unwrap_or_default();
    let offset = Offset::from_seconds(offset_minutes.saturating_mul(60)).unwrap_or(Offset::UTC);
    let dt = ts.to_zoned_datetime(offset.to_time_zone());
    dt.strftime("%H:%M:%S").to_string()
}

fn format_date(ms: i64, offset_minutes: i32) -> String {
    let ts = Timestamp::from_millisecond(ms).unwrap_or_default();
    let offset = Offset::from_seconds(offset_minutes.saturating_mul(60)).unwrap_or(Offset::UTC);
    let dt = ts.to_zoned_datetime(offset.to_time_zone());
    dt.strftime("%Y-%m-%d").to_string()
}

fn format_duration(ms: i64) -> String {
    let total_secs = (ms.max(0)) / 1_000;
    let h = total_secs / 3_600;
    let m = (total_secs % 3_600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn marker_label(kind: MarkerKind, korean: bool) -> &'static str {
    match (kind, korean) {
        (MarkerKind::Bookmark, true) => "북마크",
        (MarkerKind::Decision, true) => "결정",
        (MarkerKind::Action, true) => "액션",
        (MarkerKind::Question, true) => "질문",
        (MarkerKind::Bookmark, false) => "Bookmark",
        (MarkerKind::Decision, false) => "Decision",
        (MarkerKind::Action, false) => "Action",
        (MarkerKind::Question, false) => "Question",
    }
}

/// 대화와 마커를 외부 LLM 붙여넣기용 텍스트로 변환한다.
pub fn format_transcript_for_copy(
    conv: &Conversation,
    markers: &[Marker],
    preset: CopyPreset,
    options: CopyOptions,
    tz_offset_minutes: i32,
) -> String {
    let mut rows: Vec<TimelineRow> = Vec::with_capacity(conv.segments.len() + markers.len());
    for seg in &conv.segments {
        let text = if options.use_corrected_text {
            seg.text.trim()
        } else {
            seg.raw_text.as_deref().unwrap_or(&seg.text).trim()
        };
        if text.is_empty() {
            continue;
        }
        let at_ms = seg
            .start_at
            .unwrap_or_else(|| conv.created_at + (seg.start * 1_000.0).round() as i64);
        if options.merge_consecutive_speaker
            && let Some(TimelineRow::Speech {
                speaker_id: prev_speaker,
                text: prev_text,
                ..
            }) = rows.last_mut()
            && *prev_speaker == seg.speaker_id
        {
            prev_text.push(' ');
            prev_text.push_str(text);
            continue;
        }
        rows.push(TimelineRow::Speech {
            at_ms,
            speaker_id: seg.speaker_id,
            text: text.to_owned(),
        });
    }

    if preset == CopyPreset::TranscriptOnly {
        return rows
            .into_iter()
            .filter_map(|row| match row {
                TimelineRow::Speech {
                    speaker_id, text, ..
                } => Some(format!(
                    "{}: {text}",
                    display_speaker_name(&conv.speaker_names, speaker_id, options.korean)
                )),
                TimelineRow::Mark { .. } => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
    }

    for marker in markers {
        rows.push(TimelineRow::Mark {
            at_ms: marker.at_ms,
            kind: marker.kind,
            note: marker.note.trim().to_owned(),
        });
    }
    rows.sort_by_key(TimelineRow::at_ms);

    let mut speakers = Vec::new();
    for seg in &conv.segments {
        if !speakers.contains(&seg.speaker_id) {
            speakers.push(seg.speaker_id);
        }
    }
    let speaker_list: Vec<String> = speakers
        .into_iter()
        .map(|id| display_speaker_name(&conv.speaker_names, id, options.korean))
        .collect();

    let dur = duration_ms(&conv.segments);
    let end_ms = conv
        .segments
        .last()
        .and_then(|s| s.end_at)
        .unwrap_or_else(|| conv.created_at + dur);
    let mut out = String::new();
    if !conv.title.trim().is_empty() {
        out.push_str(conv.title.trim());
        out.push('\n');
    }
    out.push_str(&format!(
        "{} {}–{} ({})\n",
        format_date(conv.created_at, tz_offset_minutes),
        format_clock(conv.created_at, tz_offset_minutes),
        format_clock(end_ms, tz_offset_minutes),
        format_duration(dur),
    ));
    if !speaker_list.is_empty() {
        let label = if options.korean {
            "참여 화자"
        } else {
            "Speakers"
        };
        out.push_str(&format!("{label}: {}\n", speaker_list.join(", ")));
    }
    if !rows.is_empty() {
        out.push('\n');
    }
    for (idx, row) in rows.into_iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        match row {
            TimelineRow::Speech {
                at_ms,
                speaker_id,
                text,
            } => {
                out.push_str(&format!(
                    "[{}] {}: {text}",
                    format_clock(at_ms, tz_offset_minutes),
                    display_speaker_name(&conv.speaker_names, speaker_id, options.korean),
                ));
            }
            TimelineRow::Mark { at_ms, kind, note } => {
                let tag = marker_label(kind, options.korean);
                let clock = format_clock(at_ms, tz_offset_minutes);
                if note.is_empty() {
                    out.push_str(&format!("[{clock}] [{tag}]"));
                } else {
                    out.push_str(&format!("[{clock}] [{tag}] {note}"));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::model::Segment;

    fn sample_conv() -> Conversation {
        let base = 1_782_000_000_000;
        let mut speaker_names = HashMap::new();
        speaker_names.insert(0, "나".into());
        speaker_names.insert(1, "김PM".into());
        Conversation {
            id: "c1".into(),
            created_at: base,
            title: "주간 배포 회의".into(),
            summary: String::new(),
            segments: vec![
                Segment {
                    text: "안녕하세요.".into(),
                    speaker_id: 0,
                    start: 0.0,
                    end: 2.0,
                    is_user: true,
                    start_at: Some(base),
                    end_at: Some(base + 2_000),
                    raw_text: None,
                    user_edited: false,
                },
                Segment {
                    text: "시작하겠습니다.".into(),
                    speaker_id: 0,
                    start: 2.0,
                    end: 4.0,
                    is_user: true,
                    start_at: Some(base + 2_000),
                    end_at: Some(base + 4_000),
                    raw_text: None,
                    user_edited: false,
                },
                Segment {
                    text: "화요일 배포로 확정할까요?".into(),
                    speaker_id: 1,
                    start: 5.0,
                    end: 9.0,
                    is_user: false,
                    start_at: Some(base + 5_000),
                    end_at: Some(base + 9_000),
                    raw_text: Some("화요일 배포로 확정할까?".into()),
                    user_edited: false,
                },
            ],
            source: None,
            stt_backend: None,
            llm_backend: None,
            topics: vec![],
            fragment: false,
            speaker_names,
        }
    }

    #[test]
    fn meeting_full_merges_speakers_and_interleaves_markers() {
        let conv = sample_conv();
        let markers = vec![Marker {
            id: 1,
            conversation_id: "c1".into(),
            at_ms: conv.created_at + 4_500,
            kind: MarkerKind::Decision,
            note: "배포 일정 논의".into(),
            created_at: conv.created_at + 4_500,
        }];
        let out = format_transcript_for_copy(
            &conv,
            &markers,
            CopyPreset::MeetingFull,
            CopyOptions::default(),
            0,
        );
        assert!(out.contains("주간 배포 회의\n"));
        assert!(out.contains("참여 화자: 나, 김PM\n"));
        assert!(out.contains("나: 안녕하세요. 시작하겠습니다."));
        let mark_pos = out.find("[결정] 배포 일정 논의").unwrap();
        let speech_pos = out.find("김PM: 화요일 배포로 확정할까요?").unwrap();
        assert!(mark_pos < speech_pos);
    }

    #[test]
    fn transcript_only_omits_meta_and_markers_and_can_use_raw_text() {
        let conv = sample_conv();
        let markers = vec![Marker {
            id: 1,
            conversation_id: "c1".into(),
            at_ms: conv.created_at + 4_500,
            kind: MarkerKind::Bookmark,
            note: "무시됨".into(),
            created_at: conv.created_at + 4_500,
        }];
        let out = format_transcript_for_copy(
            &conv,
            &markers,
            CopyPreset::TranscriptOnly,
            CopyOptions {
                merge_consecutive_speaker: false,
                use_corrected_text: false,
                korean: true,
            },
            0,
        );
        assert_eq!(
            out,
            "나: 안녕하세요.\n나: 시작하겠습니다.\n김PM: 화요일 배포로 확정할까?"
        );
    }
}
