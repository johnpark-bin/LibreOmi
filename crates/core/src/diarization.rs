//! 다화자 분리 정렬 및 화자 표시명 규칙.
//! 스펙: docs/specs/diarization.md.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::{model::Segment, settings::Settings};

pub const MAX_SPEAKER_NAME_CHARS: usize = 60;

/// 화자 분리 엔진이 내놓은 발화 구간.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeakerTurn {
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker_id: i64,
}

/// [`SpeakerTurn`]의 호환 별칭(UM-02).
pub type SpeakerSegment = SpeakerTurn;

/// 해당 온디바이스 STT 모델이 자체 화자 분리를 내장하는지 반환한다.
/// 현재 6대 온디바이스 STT 군(`tinyasr`·`sensevoice`·`cohere`·`qwen3-asr`·`whisper`·`nemotron`)은
/// 모두 자체 화자 분리가 없으므로 공용 화자 구분(`pyannote-segmentation-3.0`) 대상이다.
pub fn stt_model_has_native_diarization(_model_id: &str) -> bool {
    false
}

/// 현재 설정과 선택된 온디바이스 STT 모델에서 공용 화자 구분을 실행해야 하는지 반환한다.
pub fn should_run_on_device_diarization(settings: &Settings, model_id: &str) -> bool {
    settings.diarization_enabled && !stt_model_has_native_diarization(model_id)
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

/// 화자 구간의 `speaker_id`를 시간순(`start_ms`, `end_ms`) 첫 등장 순서에 따라 `0, 1, 2, …`로 압축 재정렬한다.
/// `sherpa-onnx`가 `speaker_02`, `speaker_01` 같은 비연속/역순 ID를 돌려줘도 `화자 1, 화자 2, …`로 일관 표시된다.
pub fn compact_speaker_turns(turns: &mut [SpeakerTurn]) {
    if turns.is_empty() {
        return;
    }
    let mut order: Vec<usize> = (0..turns.len()).collect();
    order.sort_by_key(|&i| (turns[i].start_ms, turns[i].end_ms, turns[i].speaker_id));
    let mut remap: HashMap<i64, i64> = HashMap::new();
    let mut next_id: i64 = 0;
    for idx in order {
        let raw = turns[idx].speaker_id;
        remap.entry(raw).or_insert_with(|| {
            let assigned = next_id;
            next_id = next_id.saturating_add(1);
            assigned
        });
    }
    for turn in turns {
        if let Some(&mapped) = remap.get(&turn.speaker_id) {
            turn.speaker_id = mapped;
        }
    }
}

/// 전사 조각의 `speaker_id`를 첫 등장 순서에 따라 `0, 1, 2, …`로 압축 재정렬한다.
/// `is_user == true` 조각이 하나라도 있으면 `is_user`는 `0`("나")으로 보존하고 나머지 화자는 `1, 2, …`로 매핑한다.
pub fn compact_segment_speakers(segments: &mut [Segment]) {
    if segments.is_empty() {
        return;
    }
    let has_user = segments.iter().any(|s| s.is_user);
    let mut remap: HashMap<i64, i64> = HashMap::new();
    let mut next_id: i64 = if has_user { 1 } else { 0 };
    for seg in segments.iter_mut() {
        if seg.is_user {
            seg.speaker_id = 0;
            continue;
        }
        let assigned = *remap.entry(seg.speaker_id).or_insert_with(|| {
            let id = next_id;
            next_id = next_id.saturating_add(1);
            id
        });
        seg.speaker_id = assigned;
    }
}

/// `is_user == true` 조각을 건드리지 않고 나머지 조각에 화자 구간을 겹침 배정·압축한다.
/// `all_absolute`가 `true`이면 절대 시각(`start_at`/`end_at`), `false`이면 상대 시각(`start`/`end`, 초)으로 매핑한다.
/// 미매칭 조각이나 제외된 기존 화자 ID가 새 `turns` 번호(`0, 1, …`)와 충돌해 병합되지 않도록
/// 배정 전 `turns`에 `max_existing_id + 1` 오프셋을 적용한 뒤 최종 압축한다.
pub fn apply_turns_preserving_user(
    segments: &mut [Segment],
    turns: &[SpeakerTurn],
    all_absolute: bool,
) {
    if segments.is_empty() || turns.is_empty() {
        return;
    }
    let non_user_indices: Vec<usize> = segments
        .iter()
        .enumerate()
        .filter_map(|(i, seg)| (!seg.is_user).then_some(i))
        .collect();
    if non_user_indices.is_empty() {
        return;
    }
    let max_existing_id = segments
        .iter()
        .map(|s| s.speaker_id)
        .max()
        .unwrap_or(0)
        .max(0);
    let offset = max_existing_id.saturating_add(1);
    let offset_turns: Vec<SpeakerTurn> = turns
        .iter()
        .map(|t| SpeakerTurn {
            start_ms: t.start_ms,
            end_ms: t.end_ms,
            speaker_id: t.speaker_id.max(0).saturating_add(offset),
        })
        .collect();
    let mut target: Vec<Segment> = non_user_indices
        .iter()
        .map(|&i| segments[i].clone())
        .collect();
    if all_absolute {
        assign_speakers_by_overlap(&mut target, &offset_turns);
    } else {
        assign_speakers_by_relative_overlap(&mut target, &offset_turns);
    }
    for (&i, seg) in non_user_indices.iter().zip(target) {
        segments[i].speaker_id = seg.speaker_id;
    }
    compact_segment_speakers(segments);
}

/// 화자 ID 재할당/압축 시 기존 수동 `speaker_names`를 세그먼트 **발화 길이(ms) 가중 겹침**으로 재매핑한다.
/// 양방향 모두 동률 충돌(`old_id -> 복수 new_id` 또는 `복수 old_id -> 같은 new_id`)이 생기거나
/// 대응 세그먼트가 사라진 이름은 잘못된 화자에게 붙지 않도록 폐기한다.
pub fn remap_speaker_names_by_segments(
    old_ids: &[i64],
    new_segments: &[Segment],
    old_names: &HashMap<i64, String>,
) -> HashMap<i64, String> {
    if old_names.is_empty() || old_ids.len() != new_segments.len() {
        return HashMap::new();
    }
    let seg_weight = |seg: &Segment| -> u64 {
        if let (Some(s), Some(e)) = (seg.start_at, seg.end_at)
            && e > s
        {
            return e.saturating_sub(s) as u64;
        }
        let rel_ms = ((seg.end - seg.start) * 1_000.0).round();
        if rel_ms.is_finite() && rel_ms >= 1.0 {
            rel_ms as u64
        } else {
            1
        }
    };
    let mut weights: BTreeMap<(i64, i64), u64> = BTreeMap::new();
    for (&old_id, seg) in old_ids.iter().zip(new_segments.iter()) {
        // `is_user == true` 조각은 별도 본인 채널이므로 비-사용자 화자 이름 매핑에 섞지 않는다.
        if seg.is_user {
            continue;
        }
        if let Some(raw_name) = old_names.get(&old_id)
            && !normalize_speaker_name(raw_name).is_empty()
        {
            *weights.entry((old_id, seg.speaker_id)).or_default() += seg_weight(seg);
        }
    }
    let mut by_old: BTreeMap<i64, Vec<(i64, u64)>> = BTreeMap::new();
    for ((old_id, new_id), w) in weights {
        by_old.entry(old_id).or_default().push((new_id, w));
    }
    let mut new_candidates: BTreeMap<i64, Vec<(i64, u64)>> = BTreeMap::new();
    for (old_id, mut cands) in by_old {
        cands.sort_by_key(|a| std::cmp::Reverse(a.1));
        if cands.len() > 1 && cands[0].1 == cands[1].1 {
            continue;
        }
        if let Some((new_id, w)) = cands.first().copied() {
            new_candidates.entry(new_id).or_default().push((old_id, w));
        }
    }
    let mut out = HashMap::new();
    for (new_id, mut cands) in new_candidates {
        cands.sort_by_key(|a| std::cmp::Reverse(a.1));
        if cands.len() > 1 && cands[0].1 == cands[1].1 {
            continue;
        }
        if let Some((winner_old, _)) = cands.first()
            && let Some(name) = old_names.get(winner_old)
        {
            let clean = normalize_speaker_name(name);
            if !clean.is_empty() {
                out.insert(new_id, clean);
            }
        }
    }
    out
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
        assign_segment_span(seg, seg_start, seg_end, turns);
    }
}

/// 절대 시각(`start_at`/`end_at`)이 없거나 오디오 파일 상대 구간으로 정렬할 때
/// `seg.start`..`seg.end`(초)를 밀리초로 환산해 화자 구간과 겹침 매핑한다.
/// 절대 시각이 있는 조각은 절대 시각을 쓰지 않고, 호출자가 선택해 사용한다.
pub fn assign_speakers_by_relative_overlap(segments: &mut [Segment], turns: &[SpeakerTurn]) {
    if turns.is_empty() {
        return;
    }
    for seg in segments {
        let seg_start = (seg.start * 1_000.0).round() as i64;
        let seg_end = (seg.end * 1_000.0).round() as i64;
        assign_segment_span(seg, seg_start, seg_end, turns);
    }
}

fn assign_segment_span(seg: &mut Segment, seg_start: i64, seg_end: i64, turns: &[SpeakerTurn]) {
    if seg_end <= seg_start {
        return;
    }
    let mut overlaps: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
    for turn in turns {
        if turn.end_ms <= turn.start_ms {
            continue;
        }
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

    #[test]
    fn speaker_profile_matching_enforces_threshold_and_margin() {
        let profiles = vec![
            SpeakerProfile {
                id: "p1".into(),
                name: "김PM".into(),
                embedding: vec![1.0, 0.0, 0.0],
                sample_count: 2,
                updated_at: 100,
            },
            SpeakerProfile {
                id: "p2".into(),
                name: "박개발".into(),
                embedding: vec![0.0, 1.0, 0.0],
                sample_count: 1,
                updated_at: 100,
            },
        ];
        // 명확한 매칭
        let hit = match_speaker_profile(
            &[0.95, 0.05, 0.0],
            &profiles,
            DEFAULT_MATCH_THRESHOLD,
            DEFAULT_MATCH_MARGIN,
        );
        assert_eq!(hit.map(|p| p.id.as_str()), Some("p1"));
        // 마진 부족(동점 근방) → 자동 확정 거부
        let ambiguous = match_speaker_profile(
            &[0.71, 0.70, 0.0],
            &profiles,
            DEFAULT_MATCH_THRESHOLD,
            DEFAULT_MATCH_MARGIN,
        );
        assert!(ambiguous.is_none());
        // 임베딩 직렬화 왕복
        let blob = encode_embedding(&[0.5, -0.25, 1.0]);
        assert_eq!(decode_embedding(&blob), vec![0.5, -0.25, 1.0]);
    }

    #[test]
    fn relative_overlap_skips_invalid_turns_and_honors_diarization_policy() {
        let mut segments = vec![
            Segment {
                text: "a".into(),
                speaker_id: 0,
                start: 0.0,
                end: 1.5,
                is_user: false,
                start_at: None,
                end_at: None,
                raw_text: None,
                user_edited: false,
            },
            Segment {
                text: "b".into(),
                speaker_id: 5,
                start: 3.0,
                end: 4.0,
                is_user: false,
                start_at: None,
                end_at: None,
                raw_text: None,
                user_edited: false,
            },
        ];
        let turns: Vec<SpeakerSegment> = vec![
            SpeakerTurn {
                start_ms: 1_000,
                end_ms: 1_000, // 무효 길이
                speaker_id: 9,
            },
            SpeakerTurn {
                start_ms: 200,
                end_ms: 1_400,
                speaker_id: 1,
            },
        ];
        assign_speakers_by_relative_overlap(&mut segments, &turns);
        assert_eq!(segments[0].speaker_id, 1);
        assert_eq!(segments[1].speaker_id, 5);

        let json = serde_json::to_string(&turns[1]).unwrap();
        let decoded: SpeakerTurn = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, turns[1]);

        let mut settings = Settings::default();
        assert!(should_run_on_device_diarization(&settings, "tinyasr"));
        assert!(should_run_on_device_diarization(&settings, "sensevoice"));
        assert!(should_run_on_device_diarization(
            &settings,
            "qwen3-asr-0.6b"
        ));
        assert!(should_run_on_device_diarization(&settings, "whisper-small"));
        assert!(should_run_on_device_diarization(&settings, "nemotron"));
        settings.diarization_enabled = false;
        assert!(!should_run_on_device_diarization(&settings, "cohere-nano"));
    }

    #[test]
    fn compacts_non_contiguous_speaker_turns_and_segments_by_first_appearance() {
        let mut turns = vec![
            SpeakerTurn {
                start_ms: 4_000,
                end_ms: 7_000,
                speaker_id: 1,
            },
            SpeakerTurn {
                start_ms: 100,
                end_ms: 3_500,
                speaker_id: 2,
            },
            SpeakerTurn {
                start_ms: 8_000,
                end_ms: 10_000,
                speaker_id: 2,
            },
        ];
        compact_speaker_turns(&mut turns);
        // 시간순 첫 등장: raw 2 -> 0, raw 1 -> 1.
        assert_eq!(turns[0].speaker_id, 1);
        assert_eq!(turns[1].speaker_id, 0);
        assert_eq!(turns[2].speaker_id, 0);

        let mut segs = vec![seg(0, 1_000, 5), seg(1_000, 2_000, 2), seg(2_000, 3_000, 5)];
        compact_segment_speakers(&mut segs);
        assert_eq!(
            segs.iter().map(|s| s.speaker_id).collect::<Vec<_>>(),
            vec![0, 1, 0]
        );
        // is_user 조각이 섞여 있으면 본인(0)을 보존하고 나머지는 1, 2, ...로 매핑한다.
        segs[0].is_user = true;
        segs[0].speaker_id = 0;
        segs[1].speaker_id = 9;
        segs[2].speaker_id = 3;
        compact_segment_speakers(&mut segs);
        assert_eq!(
            segs.iter().map(|s| s.speaker_id).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn remaps_speaker_names_without_swapping_or_keeping_orphans() {
        let mut names = HashMap::new();
        names.insert(0, "김PM".into());
        names.insert(2, "박개발".into());
        names.insert(9, "사라진화자".into());
        let old_ids = vec![0, 0, 2];
        // old 0 -> new 1, old 2 -> new 0, old 9 -> 없음(고아 제거)
        let new_segs = vec![seg(0, 1_000, 1), seg(1_000, 2_000, 1), seg(2_000, 3_000, 0)];
        let remapped = remap_speaker_names_by_segments(&old_ids, &new_segs, &names);
        assert_eq!(remapped.get(&1).map(String::as_str), Some("김PM"));
        assert_eq!(remapped.get(&0).map(String::as_str), Some("박개발"));
        assert!(!remapped.contains_key(&9));
        // 동률 충돌 시 잘못된 이름 스왑을 막기 위해 해당 new_id는 버린다.
        let tie_segs = vec![seg(0, 1_000, 0), seg(1_000, 2_000, 0)];
        let tie_remapped = remap_speaker_names_by_segments(&[0, 2], &tie_segs, &names);
        assert!(tie_remapped.is_empty());
        // 반대로 1개의 named old_id가 두 new_id로 동률 분할돼도 임의 귀속하지 않고 폐기한다.
        let split_segs = vec![seg(0, 1_000, 0), seg(1_000, 2_000, 1)];
        let split_remapped = remap_speaker_names_by_segments(&[0, 0], &split_segs, &names);
        assert!(split_remapped.is_empty());
        // 짧은 추임새(100ms) 다수보다 긴 본 발언(5000ms) 가중치가 우선한다.
        let weighted_segs = vec![seg(0, 100, 1), seg(100, 200, 1), seg(200, 5_200, 0)];
        let weighted_remapped = remap_speaker_names_by_segments(&[0, 0, 0], &weighted_segs, &names);
        assert_eq!(weighted_remapped.get(&0).map(String::as_str), Some("김PM"));
    }
}

// --- 2차 로컬 화자 음성 프로필 (DT-52, DA-15) ----------------------------------

pub const DEFAULT_MATCH_THRESHOLD: f32 = 0.72;
pub const DEFAULT_MATCH_MARGIN: f32 = 0.05;

/// 로컬 SQLite 전용 화자 음성 프로필(원본 오디오·백업·외부 전송 제외).
#[derive(Debug, Clone, PartialEq)]
pub struct SpeakerProfile {
    pub id: String,
    pub name: String,
    pub embedding: Vec<f32>,
    pub sample_count: u32,
    pub updated_at: i64,
}

pub fn encode_embedding(embedding: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(embedding.len() * 4);
    for &v in embedding {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn decode_embedding(blob: &[u8]) -> Vec<f32> {
    blob.as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect()
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (&x, &y) in a.iter().zip(b.iter()) {
        let (x, y) = (f64::from(x), f64::from(y));
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom <= 1e-12 {
        0.0
    } else {
        (dot / denom) as f32
    }
}

/// 타임라인 앵커 `(stream_ms, wall_ms)` 목록을 기준으로 상대 시각 구간 `turns`를
/// 일시중지 공백에서 분할해 `wall_ms`로 변환하고 시간순 `0, 1, 2, …`로 압축한다.
pub fn map_turns_to_wall_ms(
    turns: &[SpeakerTurn],
    anchors: &[(i64, i64)],
    origin_ms: i64,
) -> Vec<SpeakerTurn> {
    let mut out = Vec::new();
    for t in turns {
        let raw_s = t.start_ms.max(0);
        let raw_e = t.end_ms.max(0);
        if raw_e <= raw_s {
            continue;
        }
        if anchors.is_empty() {
            out.push(SpeakerTurn {
                start_ms: origin_ms.saturating_add(raw_s),
                end_ms: origin_ms.saturating_add(raw_e),
                speaker_id: t.speaker_id,
            });
            continue;
        }
        let mut cursor = raw_s;
        while cursor < raw_e {
            let idx = anchors.partition_point(|&(s, _)| s <= cursor);
            let (anchor_s, anchor_w) = if idx == 0 {
                anchors[0]
            } else {
                anchors[idx - 1]
            };
            let next_boundary = anchors
                .get(idx)
                .map(|&(s, _)| s)
                .unwrap_or(raw_e)
                .min(raw_e);
            if next_boundary <= cursor {
                break;
            }
            let ws = anchor_w.saturating_add(cursor.saturating_sub(anchor_s));
            let we = anchor_w.saturating_add(next_boundary.saturating_sub(anchor_s));
            if we > ws {
                out.push(SpeakerTurn {
                    start_ms: ws,
                    end_ms: we,
                    speaker_id: t.speaker_id,
                });
            }
            cursor = next_boundary;
        }
    }
    compact_speaker_turns(&mut out);
    out
}

/// 상대 ms(`0..duration_ms`) 기준 화자 구간 `turns`를 압축해 `is_user == true` 조각을 보존하며 배정한다.
/// 혼합 시각에서는 절대 시각 보유 조각에만 `recording_started_at` 보정 + ID 오프셋 후 배정·압축한다.
pub fn apply_relative_turns_preserving_user(
    segments: &mut [Segment],
    turns: &[SpeakerTurn],
    recording_started_at: i64,
) {
    if segments.is_empty() || turns.is_empty() {
        return;
    }
    let mut compacted = turns.to_vec();
    compact_speaker_turns(&mut compacted);
    let abs_indices: Vec<usize> = segments
        .iter()
        .enumerate()
        .filter_map(|(i, seg)| {
            (!seg.is_user && seg.start_at.is_some() && seg.end_at.is_some()).then_some(i)
        })
        .collect();
    let non_user_count = segments.iter().filter(|seg| !seg.is_user).count();
    if non_user_count == 0 {
        return;
    }
    let all_non_user_abs = abs_indices.len() == non_user_count;
    if all_non_user_abs {
        for turn in &mut compacted {
            turn.start_ms = recording_started_at.saturating_add(turn.start_ms);
            turn.end_ms = recording_started_at.saturating_add(turn.end_ms);
        }
        apply_turns_preserving_user(segments, &compacted, true);
    } else if !abs_indices.is_empty() {
        for turn in &mut compacted {
            turn.start_ms = recording_started_at.saturating_add(turn.start_ms);
            turn.end_ms = recording_started_at.saturating_add(turn.end_ms);
        }
        let max_existing = segments
            .iter()
            .map(|s| s.speaker_id)
            .max()
            .unwrap_or(0)
            .max(0);
        let offset = max_existing.saturating_add(1);
        for turn in &mut compacted {
            turn.speaker_id = turn.speaker_id.max(0).saturating_add(offset);
        }
        let mut target: Vec<Segment> = abs_indices.iter().map(|&i| segments[i].clone()).collect();
        assign_speakers_by_overlap(&mut target, &compacted);
        for (&i, seg) in abs_indices.iter().zip(target) {
            segments[i].speaker_id = seg.speaker_id;
        }
        compact_segment_speakers(segments);
    } else {
        apply_turns_preserving_user(segments, &compacted, false);
    }
}

/// 최고 후보가 `threshold` 이상이고 2위 후보와 `margin` 이상 차이날 때만 자동 확정한다.
pub fn match_speaker_profile<'a>(
    embedding: &[f32],
    profiles: &'a [SpeakerProfile],
    threshold: f32,
    margin: f32,
) -> Option<&'a SpeakerProfile> {
    let mut best: Option<(f32, &'a SpeakerProfile)> = None;
    let mut second: f32 = f32::NEG_INFINITY;
    for profile in profiles {
        let score = cosine_similarity(embedding, &profile.embedding);
        match best {
            None => best = Some((score, profile)),
            Some((best_score, _)) if score > best_score => {
                second = best_score;
                best = Some((score, profile));
            }
            Some(_) if score > second => second = score,
            _ => {}
        }
    }
    let (best_score, profile) = best?;
    if best_score < threshold {
        return None;
    }
    if profiles.len() > 1 && (best_score - second) < margin {
        return None;
    }
    Some(profile)
}

#[cfg(test)]
mod wall_ms_tests {
    use super::*;

    #[test]
    fn map_turns_to_wall_ms_splits_across_pause_anchors_and_compacts_ids() {
        let turns = vec![
            SpeakerTurn {
                start_ms: 0,
                end_ms: 4_000,
                speaker_id: 9,
            },
            SpeakerTurn {
                start_ms: 4_000,
                end_ms: 5_000,
                speaker_id: 2,
            },
        ];
        // 2_000ms 스트림 지점에서 10_000ms 일시중지가 있었다고 가정한다.
        let anchors = vec![(0, 1_000), (2_000, 13_000)];
        let mapped = map_turns_to_wall_ms(&turns, &anchors, 1_000);
        assert_eq!(
            mapped,
            vec![
                SpeakerTurn {
                    start_ms: 1_000,
                    end_ms: 3_000,
                    speaker_id: 0,
                },
                SpeakerTurn {
                    start_ms: 13_000,
                    end_ms: 15_000,
                    speaker_id: 0,
                },
                SpeakerTurn {
                    start_ms: 15_000,
                    end_ms: 16_000,
                    speaker_id: 1,
                },
            ]
        );
    }

    #[test]
    fn apply_relative_turns_preserving_user_handles_mixed_and_compacts() {
        let mut segs = vec![
            Segment {
                text: "user".into(),
                speaker_id: 0,
                start: 0.0,
                end: 1.0,
                is_user: true,
                start_at: Some(10_000),
                end_at: Some(11_000),
                raw_text: None,
                user_edited: false,
            },
            Segment {
                text: "rel".into(),
                speaker_id: 1,
                start: 1.0,
                end: 2.0,
                is_user: false,
                start_at: None,
                end_at: None,
                raw_text: None,
                user_edited: false,
            },
            Segment {
                text: "abs".into(),
                speaker_id: 1,
                start: 2.0,
                end: 4.0,
                is_user: false,
                start_at: Some(12_000),
                end_at: Some(14_000),
                raw_text: None,
                user_edited: false,
            },
        ];
        let turns = vec![SpeakerTurn {
            start_ms: 2_000,
            end_ms: 4_000,
            speaker_id: 7,
        }];
        apply_relative_turns_preserving_user(&mut segs, &turns, 10_000);
        assert!(segs[0].is_user);
        assert_eq!(segs[0].speaker_id, 0);
        assert_eq!(segs[1].speaker_id, 1);
        assert_eq!(segs[2].speaker_id, 2);
    }
}
