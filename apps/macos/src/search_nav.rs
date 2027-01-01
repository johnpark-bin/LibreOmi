//! 대화 내 검색 인덱스·하이라이트 분할·순환 점프 순수 헬퍼.
//!
//! 매칭·토큰화·건수·스니펫 생성은 모두 `weft_core::search`를 그대로 재사용한다.

use std::{collections::BTreeSet, ops::Range};

use weft_core::{
    model::{Conversation, Marker},
    search::{MatchRange, Snippet, count_matches, find_matches, make_snippet, tokenize_query},
};

/// 목록 카드 스니펫 최대 문자 수.
pub const LIST_SNIPPET_MAX_CHARS: usize = 110;

/// 대화 상세 내 검색 매칭이 속한 UI 필드.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchTarget {
    Title,
    Summary,
    Marker(usize),
    Segment { index: usize, showing_raw: bool },
}

/// 대화 상세 내 단일 매칭 지점(전역 순환 점프용).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchOccurrence {
    pub target: MatchTarget,
    /// 해당 필드 매칭 배열 안에서의 0-기반 순번.
    pub local_index: usize,
    pub start_byte: usize,
    pub end_byte: usize,
}

/// 현재 표시 중인 대화의 검색 매칭 인덱스.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConversationSearchIndex {
    pub query: String,
    pub total: usize,
    pub occurrences: Vec<MatchOccurrence>,
    pub title_ranges: Vec<MatchRange>,
    pub summary_ranges: Vec<MatchRange>,
    pub marker_ranges: Vec<Vec<MatchRange>>,
    pub segment_ranges: Vec<Vec<MatchRange>>,
}

/// 현재 페이지와 대화 열림 상태에 따른 `Cmd+F` 동작 분기.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindTarget {
    /// 현재 열려 있는 대화 상세(`History` 또는 `Calendar` 인라인) 검색 바 토글/포커스.
    ConversationSearch,
    /// `History` 목록 검색창 포커스(필요 시 `History` 페이지로 이동).
    HistoryListSearch,
}

/// `Cmd+F` 단축키 실행 대상을 판정한다.
pub fn resolve_find_target(
    on_history_page: bool,
    has_history_conversation: bool,
    on_calendar_page: bool,
    has_calendar_inline_conversation: bool,
) -> FindTarget {
    if (on_history_page && has_history_conversation)
        || (on_calendar_page && has_calendar_inline_conversation)
    {
        FindTarget::ConversationSearch
    } else {
        FindTarget::HistoryListSearch
    }
}

/// 현재 활성 매칭 지점을 이전/다음으로 순환 이동한다.
pub fn step_match_index(current: usize, total: usize, forward: bool) -> usize {
    if total == 0 {
        return 0;
    }
    let clamped = current.min(total - 1);
    if forward {
        (clamped + 1) % total
    } else if clamped == 0 {
        total - 1
    } else {
        clamped - 1
    }
}

/// 검색어·대상 대화가 바뀌었을 때 활성 매칭 인덱스를 첫 매칭(0)으로 초기화한다.
pub fn reset_match_index() -> usize {
    0
}

/// `N / M` 건수 표기 문자열을 만든다(결과가 없으면 `"0 / 0"`).
pub fn format_match_counter(active_index: usize, total: usize) -> String {
    if total == 0 {
        "0 / 0".to_owned()
    } else {
        format!("{} / {}", active_index.min(total - 1) + 1, total)
    }
}

/// `MatchRange` 목록에 표시 접두사 바이트 오프셋을 더해 GPUI `StyledText` 하이라이트 구간을 만든다.
/// 반환 값은 `(바이트 범위, 활성 매칭 여부)` 목록이며 항상 유효한 UTF-8 문자 경계를 유지한다.
pub fn build_highlight_spans(
    rendered_text: &str,
    matches: &[MatchRange],
    prefix_bytes: usize,
    active_local_index: Option<usize>,
) -> Vec<(Range<usize>, bool)> {
    let mut spans = Vec::with_capacity(matches.len());
    for (local_idx, m) in matches.iter().enumerate() {
        let start = prefix_bytes.saturating_add(m.start_byte);
        let end = prefix_bytes.saturating_add(m.end_byte);
        if start < end
            && end <= rendered_text.len()
            && rendered_text.is_char_boundary(start)
            && rendered_text.is_char_boundary(end)
        {
            spans.push((start..end, active_local_index == Some(local_idx)));
        }
    }
    spans
}

/// 대화(제목·요약·마커·전사 조각)에 검색어의 모든 토큰이 각각 최소 한 번 이상 나타나는지 검사한다.
pub fn conversation_matches_all_tokens(
    conv: &Conversation,
    markers: &[Marker],
    query: &str,
) -> bool {
    let tokens = tokenize_query(query);
    if tokens.is_empty() {
        return true;
    }
    tokens.iter().all(|tok| {
        !find_matches(&conv.title, tok).is_empty()
            || !find_matches(&conv.summary, tok).is_empty()
            || markers
                .iter()
                .any(|m| !find_matches(&m.note, tok).is_empty())
            || conv.segments.iter().any(|s| {
                !find_matches(&s.text, tok).is_empty()
                    || s.raw_text
                        .as_deref()
                        .is_some_and(|raw| !find_matches(raw, tok).is_empty())
            })
    })
}

/// 목록 카드에 표시할 검색 스니펫을 고른다(전사 조각 → 요약 → 마커 순 우선순위).
pub fn best_search_snippet(
    conv: &Conversation,
    markers: &[Marker],
    query: &str,
    max_chars: usize,
) -> Option<Snippet> {
    if tokenize_query(query).is_empty() {
        return None;
    }
    for seg in &conv.segments {
        if !find_matches(&seg.text, query).is_empty() {
            return Some(make_snippet(&seg.text, query, max_chars));
        }
    }
    if !conv.summary.trim().is_empty() && !find_matches(&conv.summary, query).is_empty() {
        return Some(make_snippet(&conv.summary, query, max_chars));
    }
    for marker in markers {
        if !find_matches(&marker.note, query).is_empty() {
            return Some(make_snippet(&marker.note, query, max_chars));
        }
    }
    None
}

/// 현재 화면에 노출된 대화 필드들을 순회해 전역 매칭 인덱스를 생성한다.
/// 건수 집계와 매칭은 `weft_core::search::{count_matches, find_matches}`를 그대로 사용한다.
pub fn build_conversation_search_index(
    conv: &Conversation,
    markers: &[Marker],
    show_raw_segments: &BTreeSet<(String, usize)>,
    include_summary: bool,
    query: &str,
) -> ConversationSearchIndex {
    let trimmed = query.trim();
    if tokenize_query(trimmed).is_empty() {
        return ConversationSearchIndex {
            query: String::new(),
            marker_ranges: vec![Vec::new(); markers.len()],
            segment_ranges: vec![Vec::new(); conv.segments.len()],
            ..ConversationSearchIndex::default()
        };
    }

    let title_src = if conv.title.trim().is_empty() {
        ""
    } else {
        conv.title.as_str()
    };
    let summary_src = if include_summary && !conv.summary.trim().is_empty() {
        conv.summary.as_str()
    } else {
        ""
    };

    let mut all_fields: Vec<&str> = Vec::with_capacity(2 + markers.len() + conv.segments.len());
    all_fields.push(title_src);
    all_fields.push(summary_src);
    for m in markers {
        all_fields.push(m.note.as_str());
    }
    let seg_texts: Vec<(&str, bool)> = conv
        .segments
        .iter()
        .enumerate()
        .map(|(idx, seg)| {
            let showing_raw =
                show_raw_segments.contains(&(conv.id.clone(), idx)) && seg.raw_text.is_some();
            let text = if showing_raw {
                seg.raw_text.as_deref().unwrap_or(&seg.text)
            } else {
                seg.text.as_str()
            };
            (text, showing_raw)
        })
        .collect();
    for (seg_text, _) in &seg_texts {
        all_fields.push(seg_text);
    }

    let total = count_matches(&all_fields, trimmed);
    let title_ranges = find_matches(title_src, trimmed);
    let summary_ranges = find_matches(summary_src, trimmed);
    let marker_ranges: Vec<Vec<MatchRange>> = markers
        .iter()
        .map(|m| find_matches(&m.note, trimmed))
        .collect();
    let segment_ranges: Vec<Vec<MatchRange>> = seg_texts
        .iter()
        .map(|(text, _)| find_matches(text, trimmed))
        .collect();

    let mut occurrences = Vec::with_capacity(total);
    for (local_index, r) in title_ranges.iter().enumerate() {
        occurrences.push(MatchOccurrence {
            target: MatchTarget::Title,
            local_index,
            start_byte: r.start_byte,
            end_byte: r.end_byte,
        });
    }
    for (local_index, r) in summary_ranges.iter().enumerate() {
        occurrences.push(MatchOccurrence {
            target: MatchTarget::Summary,
            local_index,
            start_byte: r.start_byte,
            end_byte: r.end_byte,
        });
    }
    for (mi, ranges) in marker_ranges.iter().enumerate() {
        for (local_index, r) in ranges.iter().enumerate() {
            occurrences.push(MatchOccurrence {
                target: MatchTarget::Marker(mi),
                local_index,
                start_byte: r.start_byte,
                end_byte: r.end_byte,
            });
        }
    }
    for (si, ranges) in segment_ranges.iter().enumerate() {
        let showing_raw = seg_texts[si].1;
        for (local_index, r) in ranges.iter().enumerate() {
            occurrences.push(MatchOccurrence {
                target: MatchTarget::Segment {
                    index: si,
                    showing_raw,
                },
                local_index,
                start_byte: r.start_byte,
                end_byte: r.end_byte,
            });
        }
    }

    ConversationSearchIndex {
        query: trimmed.to_owned(),
        total,
        occurrences,
        title_ranges,
        summary_ranges,
        marker_ranges,
        segment_ranges,
    }
}

impl ConversationSearchIndex {
    /// 특정 필드에 대한 활성 매칭의 필드 내 0-기반 순번을 돌려준다.
    pub fn active_local_for(&self, active_global: usize, target: &MatchTarget) -> Option<usize> {
        let occ = self
            .occurrences
            .get(active_global.min(self.total.saturating_sub(1)))?;
        (&occ.target == target).then_some(occ.local_index)
    }

    /// 현재 활성 매칭 지점의 `MatchOccurrence`를 돌려준다.
    pub fn active_occurrence(&self, active_global: usize) -> Option<&MatchOccurrence> {
        if self.total == 0 {
            return None;
        }
        self.occurrences.get(active_global.min(self.total - 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weft_core::model::{Backend, MarkerKind, Segment, Source};

    fn sample_conversation() -> Conversation {
        Conversation {
            id: "c1".into(),
            created_at: 1_700_000_000_000,
            title: "Weft Weekly Sync".into(),
            summary: "Discussed Weft search and roadmap.".into(),
            segments: vec![
                Segment {
                    speaker_id: 0,
                    text: "첫 번째 발화에서 weft 검색 하이라이트를 논의했습니다.".into(),
                    start: 0.0,
                    end: 4.0,
                    start_at: None,
                    end_at: None,
                    raw_text: Some("첫 번째 원문 weft 검색 초안".into()),
                    is_user: false,
                    user_edited: false,
                },
                Segment {
                    speaker_id: 1,
                    text: "두 번째 발화는 일정 확인입니다.".into(),
                    start: 4.0,
                    end: 8.0,
                    start_at: None,
                    end_at: None,
                    raw_text: None,
                    is_user: false,
                    user_edited: false,
                },
            ],
            source: Some(Source::PhoneMic),
            stt_backend: Some(Backend::OnDevice),
            llm_backend: Some(Backend::Disabled),
            topics: vec![],
            fragment: false,
            speaker_names: Default::default(),
        }
    }

    fn sample_markers() -> Vec<Marker> {
        vec![Marker {
            id: 1,
            conversation_id: "c1".into(),
            at_ms: 1_700_000_001_000,
            kind: MarkerKind::Bookmark,
            note: "weft 체크포인트".into(),
            created_at: 1_700_000_001_000,
        }]
    }

    #[test]
    fn steps_and_formats_match_indices_cyclically() {
        assert_eq!(step_match_index(0, 0, true), 0);
        assert_eq!(step_match_index(0, 0, false), 0);
        assert_eq!(format_match_counter(0, 0), "0 / 0");

        assert_eq!(step_match_index(0, 3, true), 1);
        assert_eq!(step_match_index(2, 3, true), 0);
        assert_eq!(step_match_index(0, 3, false), 2);
        assert_eq!(step_match_index(2, 3, false), 1);
        assert_eq!(format_match_counter(0, 3), "1 / 3");
        assert_eq!(format_match_counter(99, 3), "3 / 3");
        assert_eq!(reset_match_index(), 0);
    }

    #[test]
    fn builds_index_with_core_counts_and_raw_segment_awareness() {
        let conv = sample_conversation();
        let markers = sample_markers();
        let mut raw_set = BTreeSet::new();

        let idx = build_conversation_search_index(&conv, &markers, &raw_set, true, "WEFT 검색");
        // title(1) + summary(1) + marker(1) + seg0(2: weft, 검색) = 5
        assert_eq!(idx.total, 5);
        assert_eq!(idx.occurrences.len(), idx.total);
        assert_eq!(idx.occurrences[0].target, MatchTarget::Title);
        assert_eq!(idx.occurrences[1].target, MatchTarget::Summary);
        assert_eq!(idx.occurrences[2].target, MatchTarget::Marker(0));
        assert_eq!(
            idx.occurrences[3].target,
            MatchTarget::Segment {
                index: 0,
                showing_raw: false
            }
        );
        assert_eq!(
            idx.active_local_for(
                4,
                &MatchTarget::Segment {
                    index: 0,
                    showing_raw: false
                }
            ),
            Some(1)
        );

        // 편집 중(요약 숨김)에는 요약 매칭을 건수에서 제외한다.
        let editing_idx =
            build_conversation_search_index(&conv, &markers, &raw_set, false, "WEFT 검색");
        assert_eq!(editing_idx.total, 4);
        assert!(editing_idx.summary_ranges.is_empty());

        // 원문 보기 토글 시 원문 기준으로 매칭한다.
        raw_set.insert(("c1".into(), 0));
        let raw_idx = build_conversation_search_index(&conv, &markers, &raw_set, true, "원문");
        assert_eq!(raw_idx.total, 1);
        assert_eq!(
            raw_idx.occurrences[0].target,
            MatchTarget::Segment {
                index: 0,
                showing_raw: true
            }
        );
    }

    #[test]
    fn builds_utf8_safe_highlight_spans_with_speaker_prefix_offset() {
        let speaker_prefix = "화자 1 (원문): ";
        let body = "안녕하세요 Weft 😀 검색 테스트 weft";
        let full = format!("{speaker_prefix}{body}");
        let matches = find_matches(body, "weft 검색");
        let spans = build_highlight_spans(&full, &matches, speaker_prefix.len(), Some(1));
        assert_eq!(spans.len(), 3);
        let extracted: Vec<(&str, bool)> = spans
            .iter()
            .map(|(r, active)| (&full[r.clone()], *active))
            .collect();
        assert_eq!(
            extracted,
            vec![("Weft", false), ("검색", true), ("weft", false)]
        );
    }

    #[test]
    fn picks_best_snippet_and_matches_multi_token_across_fields() {
        let conv = sample_conversation();
        let markers = sample_markers();
        assert!(conversation_matches_all_tokens(
            &conv,
            &markers,
            "roadmap 일정"
        ));
        assert!(!conversation_matches_all_tokens(
            &conv,
            &markers,
            "roadmap 없는단어"
        ));

        let seg_snip = best_search_snippet(&conv, &markers, "하이라이트", 40).unwrap();
        assert!(!seg_snip.matches.is_empty());
        assert!(seg_snip.text.contains("하이라이트"));

        let sum_snip = best_search_snippet(&conv, &markers, "roadmap", 40).unwrap();
        assert!(sum_snip.text.contains("roadmap"));

        let mk_snip = best_search_snippet(&conv, &markers, "체크포인트", 40).unwrap();
        assert!(mk_snip.text.contains("체크포인트"));

        assert!(best_search_snippet(&conv, &markers, "   ", 40).is_none());
    }

    #[test]
    fn resolves_find_target_for_history_and_calendar_inline_detail() {
        assert_eq!(
            resolve_find_target(true, true, false, false),
            FindTarget::ConversationSearch
        );
        assert_eq!(
            resolve_find_target(false, true, true, true),
            FindTarget::ConversationSearch
        );
        assert_eq!(
            resolve_find_target(true, false, false, false),
            FindTarget::HistoryListSearch
        );
        assert_eq!(
            resolve_find_target(false, true, true, false),
            FindTarget::HistoryListSearch
        );
    }
}
