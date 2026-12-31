//! 다화자 분리 정렬 및 화자 표시명 규칙.
//! 스펙: docs/specs/diarization.md.

use std::collections::{BTreeMap, HashMap};

use crate::model::Segment;

pub const MAX_SPEAKER_NAME_CHARS: usize = 60;

/// 화자 분리 엔진이 내놓은 발화 구간.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeakerTurn {
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker_id: i64,
}

/// 화자 표시명을 정규화한다(제어 문자 제거, 앞뒤 공백 제거, 최대 60자).
pub fn normalize_speaker_name(raw: &str) -> String {
    raw.replace(char::is_control, " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_SPEAKER_NAME_CHARS)
        .collect()
}

/// 등록된 화자 이름이 있으면 반환하고, 없으면 `화자 N` / `Speaker N`을 돌려준다.
pub fn display_speaker_name(names: &HashMap<i64, String>, speaker_id: i64, korean: bool) -> String {
    if let Some(name) = names.get(&speaker_id).map(|s| s.trim())
        && !name.is_empty()
    {
        return name.to_owned();
    }
    let number = speaker_id.saturating_add(1).max(1);
    if korean {
        format!("화자 {number}")
    } else {
        format!("Speaker {number}")
    }
}

/// `MicAndSystem` 모드에서 시스템 채널의 화자 ID에 오프셋(+1)을 적용해 본인(0)과 충돌하지 않게 한다.
pub fn apply_channel_offset(turns: &mut [SpeakerTurn], offset: i64) {
    for turn in turns {
        turn.speaker_id = turn.speaker_id.saturating_add(offset);
    }
}

/// 각 전사 조각과 화자 구간의 겹침 시간을 합산해 가장 큰 `speaker_id`를 배정한다.
/// 겹침이 전혀 없으면 기존 `speaker_id`를 유지하고, 동률이면 먼저 등장하는 화자를 택한다.
pub fn assign_speakers_by_overlap(segments: &mut [Segment], turns: &[SpeakerTurn]) {
    if turns.is_empty() {
        return;
    }
    for seg in segments {
        let (Some(seg_start), Some(seg_end)) = (seg.start_at, seg.end_at) else {
            continue;
        };
        if seg_end <= seg_start {
            continue;
        }
        let mut overlaps: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
        for turn in turns {
            let start = seg_start.max(turn.start_ms);
            let end = seg_end.min(turn.end_ms);
            let overlap = end - start;
            if overlap > 0 {
                let entry = overlaps
                    .entry(turn.speaker_id)
                    .or_insert((0, turn.start_ms));
                entry.0 += overlap;
                entry.1 = entry.1.min(turn.start_ms);
            }
        }
        if let Some((&best_speaker, _)) = overlaps
            .iter()
            .max_by(|a, b| a.1.0.cmp(&b.1.0).then_with(|| b.1.1.cmp(&a.1.1)))
        {
            seg.speaker_id = best_speaker;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start_ms: i64, end_ms: i64, speaker_id: i64) -> Segment {
        Segment {
            text: "t".into(),
            speaker_id,
            start: 0.0,
            end: 0.0,
            is_user: false,
            start_at: Some(start_ms),
            end_at: Some(end_ms),
            raw_text: None,
            user_edited: false,
        }
    }

    #[test]
    fn assigns_speaker_by_summed_overlap_and_tie_breaks_by_earliest_start() {
        let mut segments = vec![seg(0, 1_000, 9), seg(2_000, 3_000, 9), seg(5_000, 6_000, 7)];
        let turns = vec![
            SpeakerTurn {
                start_ms: 0,
                end_ms: 300,
                speaker_id: 2,
            },
            SpeakerTurn {
                start_ms: 300,
                end_ms: 700,
                speaker_id: 1,
            },
            SpeakerTurn {
                start_ms: 700,
                end_ms: 1_000,
                speaker_id: 2,
            },
            // 동률(500ms씩): 먼저 시작한 화자 4가 선택돼야 한다.
            SpeakerTurn {
                start_ms: 2_500,
                end_ms: 3_000,
                speaker_id: 3,
            },
            SpeakerTurn {
                start_ms: 2_000,
                end_ms: 2_500,
                speaker_id: 4,
            },
        ];
        assign_speakers_by_overlap(&mut segments, &turns);
        assert_eq!(segments[0].speaker_id, 2);
        assert_eq!(segments[1].speaker_id, 4);
        assert_eq!(segments[2].speaker_id, 7);
    }

    #[test]
    fn applies_channel_offset_and_formats_names() {
        let mut turns = vec![SpeakerTurn {
            start_ms: 0,
            end_ms: 100,
            speaker_id: 0,
        }];
        apply_channel_offset(&mut turns, 1);
        assert_eq!(turns[0].speaker_id, 1);

        let mut names = HashMap::new();
        names.insert(0, normalize_speaker_name("  김\tPM  "));
        assert_eq!(display_speaker_name(&names, 0, true), "김 PM");
        assert_eq!(display_speaker_name(&names, 1, true), "화자 2");
        assert_eq!(display_speaker_name(&names, 1, false), "Speaker 2");
    }
}
