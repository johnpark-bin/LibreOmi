//! 대화 내 검색 매칭과 스니펫 생성 순수 헬퍼.
//!
//! 대소문자 무시(유니코드 폴딩)·한글·다중 공백 구분 토큰·리터럴 부분 문자열 매칭을 지원하며,
//! 모든 범위는 유효한 UTF-8 바이트 경계와 UTF-16 코드 유닛 오프셋을 함께 돌려준다.

use serde::{Deserialize, Serialize};

/// 원문(또는 스니펫) 내 단일 매칭 범위. 끝 오프셋은 미포함(half-open)이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchRange {
    pub start_byte: usize,
    pub end_byte: usize,
    pub start_utf16: usize,
    pub end_utf16: usize,
}

/// 목록 카드 등에 표시할 잘린 발췌문과 그 안의 매칭 범위.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub text: String,
    pub matches: Vec<MatchRange>,
}

/// 공백으로 구분한 검색어 토큰을 소문자 폴딩·중복 제거해 순서대로 돌려준다.
pub fn tokenize_query(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for raw in query.split_whitespace() {
        let folded: String = raw.chars().flat_map(char::to_lowercase).collect();
        if !folded.is_empty() && !tokens.contains(&folded) {
            tokens.push(folded);
        }
    }
    tokens
}

struct FoldedText {
    lower: String,
    /// `lower`의 각 문자에 대응하는 `(lower_start_byte, orig_start_byte, orig_end_byte)`.
    spans: Vec<(usize, usize, usize)>,
}

impl FoldedText {
    fn from_str(text: &str) -> Self {
        let mut lower = String::with_capacity(text.len());
        let mut spans = Vec::with_capacity(text.len());
        for (orig_start, ch) in text.char_indices() {
            let orig_end = orig_start + ch.len_utf8();
            for low_ch in ch.to_lowercase() {
                let low_start = lower.len();
                lower.push(low_ch);
                spans.push((low_start, orig_start, orig_end));
            }
        }
        Self { lower, spans }
    }

    fn orig_range(&self, lower_start: usize, lower_end: usize) -> Option<(usize, usize)> {
        let first_idx = self
            .spans
            .binary_search_by_key(&lower_start, |&(ls, _, _)| ls)
            .ok()?;
        let mut last_idx = first_idx;
        while last_idx + 1 < self.spans.len() && self.spans[last_idx + 1].0 < lower_end {
            last_idx += 1;
        }
        Some((self.spans[first_idx].1, self.spans[last_idx].2))
    }
}

/// 바이트 범위를 정렬·병합(겹치거나 맞닿은 범위 통합)한 뒤 UTF-16 오프셋을 한 번의 선형 스캔으로 채운다.
fn finalize_ranges(text: &str, mut byte_ranges: Vec<(usize, usize)>) -> Vec<MatchRange> {
    if byte_ranges.is_empty() {
        return Vec::new();
    }
    byte_ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(byte_ranges.len());
    for (start, end) in byte_ranges {
        if start >= end {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    let mut out = Vec::with_capacity(merged.len());
    let mut chars = text.char_indices().peekable();
    let mut cur_byte = 0usize;
    let mut cur_utf16 = 0usize;
    let mut advance_to = |target_byte: usize| -> usize {
        while cur_byte < target_byte {
            let Some((_, ch)) = chars.next() else {
                break;
            };
            cur_byte += ch.len_utf8();
            cur_utf16 += ch.len_utf16();
        }
        cur_utf16
    };
    for (start_byte, end_byte) in merged {
        let start_utf16 = advance_to(start_byte);
        let end_utf16 = advance_to(end_byte);
        out.push(MatchRange {
            start_byte,
            end_byte,
            start_utf16,
            end_utf16,
        });
    }
    out
}

/// `text` 안에서 `query`의 모든 공백 구분 토큰이 매칭되는 병합·정렬된 범위를 돌려준다.
pub fn find_matches(text: &str, query: &str) -> Vec<MatchRange> {
    if text.is_empty() {
        return Vec::new();
    }
    let tokens = tokenize_query(query);
    if tokens.is_empty() {
        return Vec::new();
    }
    let folded = FoldedText::from_str(text);
    let mut ranges = Vec::new();
    for token in &tokens {
        let mut from = 0usize;
        while from <= folded.lower.len() {
            let Some(rel) = folded.lower[from..].find(token.as_str()) else {
                break;
            };
            let start = from + rel;
            let end = start + token.len();
            if let Some(orig) = folded.orig_range(start, end) {
                ranges.push(orig);
            }
            let Some(ch) = folded.lower[start..].chars().next() else {
                break;
            };
            from = start + ch.len_utf8();
        }
    }
    finalize_ranges(text, ranges)
}

/// 여러 필드(제목, 요약, 전사 조각, 마커 등)의 전체 매칭 건수.
pub fn count_matches(texts: &[&str], query: &str) -> usize {
    if tokenize_query(query).is_empty() {
        return 0;
    }
    texts
        .iter()
        .map(|text| find_matches(text, query).len())
        .sum()
}

fn normalize_snippet_source(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 목록 카드용 단일 줄 스니펫과 스니펫 내부 매칭 범위를 만든다.
/// `max_chars`가 원문 길이보다 작으면 안전 문자 경계에서 자르고 양끝 또는 끝에 `…`를 붙인다.
pub fn make_snippet(text: &str, query: &str, max_chars: usize) -> Snippet {
    if max_chars == 0 {
        return Snippet {
            text: String::new(),
            matches: Vec::new(),
        };
    }
    let cleaned = normalize_snippet_source(text);
    if cleaned.is_empty() {
        return Snippet {
            text: String::new(),
            matches: Vec::new(),
        };
    }
    let full_matches = find_matches(&cleaned, query);
    let char_bounds: Vec<usize> = cleaned
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(cleaned.len()))
        .collect();
    let total_chars = char_bounds.len() - 1;
    if total_chars <= max_chars {
        return Snippet {
            text: cleaned,
            matches: full_matches,
        };
    }
    if full_matches.is_empty() {
        let body_chars = max_chars.saturating_sub(1);
        let mut snippet_text = cleaned[..char_bounds[body_chars]].to_owned();
        snippet_text.push('…');
        return Snippet {
            text: snippet_text,
            matches: Vec::new(),
        };
    }

    let first = &full_matches[0];
    let match_start_char = char_bounds
        .binary_search(&first.start_byte)
        .unwrap_or_else(|i| i.saturating_sub(1));
    let match_end_char = char_bounds
        .binary_search(&first.end_byte)
        .unwrap_or_else(|i| i.min(total_chars));

    // 첫 매칭 앞에 최대 1/3 정도의 문맥을 두고, 매칭 자체가 창에 들어오면 시작이 잘리지 않게 조정한다.
    let lead_context = max_chars / 3;
    let body_budget = if max_chars >= 3 {
        max_chars - 2
    } else {
        max_chars
    };
    let mut win_start = match_start_char.saturating_sub(lead_context);
    let match_len = match_end_char.saturating_sub(match_start_char);
    if match_len <= body_budget && match_end_char > win_start + body_budget {
        win_start = match_end_char.saturating_sub(body_budget);
    }
    let mut has_lead = win_start > 0;
    let mut available = if max_chars >= 3 {
        max_chars
            .saturating_sub(usize::from(has_lead))
            .saturating_sub(1)
    } else {
        max_chars
    };
    let mut win_end = (win_start + available).min(total_chars);
    if win_end == total_chars && max_chars >= 3 {
        // 끝이 잘리지 않으면 앞쪽 여유를 1자 더 쓴다.
        let need_win = total_chars.saturating_sub(max_chars.saturating_sub(1));
        if need_win == 0 {
            win_start = 0;
            has_lead = false;
        } else {
            win_start = win_start.min(need_win);
            has_lead = win_start > 0;
            available = max_chars.saturating_sub(usize::from(has_lead));
            win_end = (win_start + available).min(total_chars);
        }
    }
    let has_trail = win_end < total_chars && max_chars >= 2;
    if max_chars < 3 {
        // 아주 작은 한도에서는 말줄임표보다 매칭 문자 보존을 우선한다.
        has_lead = false;
        win_end = (win_start + max_chars).min(total_chars);
    } else {
        let final_body = max_chars
            .saturating_sub(usize::from(has_lead))
            .saturating_sub(usize::from(has_trail));
        win_end = (win_start + final_body).min(total_chars);
    }

    let win_start_byte = char_bounds[win_start];
    let win_end_byte = char_bounds[win_end];
    let mut snippet_text = String::with_capacity((win_end_byte - win_start_byte) + 6);
    if has_lead {
        snippet_text.push('…');
    }
    snippet_text.push_str(&cleaned[win_start_byte..win_end_byte]);
    if has_trail {
        snippet_text.push('…');
    }
    let prefix_bytes = if has_lead { '…'.len_utf8() } else { 0 };
    let clipped: Vec<(usize, usize)> = full_matches
        .into_iter()
        .filter_map(|m| {
            let s = m.start_byte.max(win_start_byte);
            let e = m.end_byte.min(win_end_byte);
            (s < e).then_some((
                s - win_start_byte + prefix_bytes,
                e - win_start_byte + prefix_bytes,
            ))
        })
        .collect();
    let matches = finalize_ranges(&snippet_text, clipped);
    Snippet {
        text: snippet_text,
        matches,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice_utf16(text: &str, range: &MatchRange) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        String::from_utf16(&units[range.start_utf16..range.end_utf16]).unwrap()
    }

    fn assert_ranges_valid(text: &str, ranges: &[MatchRange]) {
        let mut prev_end = 0;
        for r in ranges {
            assert!(r.start_byte < r.end_byte, "{r:?}");
            assert!(r.start_byte >= prev_end, "not sorted/merged: {ranges:?}");
            assert!(text.is_char_boundary(r.start_byte), "{r:?}");
            assert!(text.is_char_boundary(r.end_byte), "{r:?}");
            assert_eq!(&text[r.start_byte..r.end_byte], slice_utf16(text, r));
            prev_end = r.end_byte;
        }
    }

    #[test]
    fn empty_and_whitespace_queries_match_nothing() {
        assert!(tokenize_query("").is_empty());
        assert!(tokenize_query("   \t\n  ").is_empty());
        assert!(find_matches("안녕하세요 hello", "").is_empty());
        assert!(find_matches("안녕하세요 hello", "  \t  ").is_empty());
        assert!(find_matches("", "hello").is_empty());
        assert_eq!(count_matches(&["a", "b"], "  "), 0);
    }

    #[test]
    fn matches_korean_and_case_insensitive_english_tokens() {
        let text = "오늘 Weft 회의에서 weft와 프로젝트 일정을 점검했습니다.";
        let ranges = find_matches(text, "WEFT 프로젝트");
        assert_ranges_valid(text, &ranges);
        assert_eq!(ranges.len(), 3);
        let hits: Vec<&str> = ranges
            .iter()
            .map(|r| &text[r.start_byte..r.end_byte])
            .collect();
        assert_eq!(hits, vec!["Weft", "weft", "프로젝트"]);
        assert_eq!(count_matches(&["제목 weft", text, "기타"], "weft 일정"), 4);
    }

    #[test]
    fn merges_overlapping_and_duplicate_ranges() {
        let text = "ababa";
        let dup = find_matches(text, "aba ABA");
        assert_ranges_valid(text, &dup);
        assert_eq!(dup.len(), 1);
        assert_eq!(&text[dup[0].start_byte..dup[0].end_byte], "ababa");

        let adj = find_matches("abcdef", "abc cde");
        assert_ranges_valid("abcdef", &adj);
        assert_eq!(adj.len(), 1);
        assert_eq!(&"abcdef"[adj[0].start_byte..adj[0].end_byte], "abcde");

        let touch = find_matches("hello world", "hel lo");
        assert_ranges_valid("hello world", &touch);
        assert_eq!(touch.len(), 1);
        assert_eq!(
            &"hello world"[touch[0].start_byte..touch[0].end_byte],
            "hello"
        );
    }

    #[test]
    fn handles_special_characters_literally() {
        let text = "정규식 [a-z]+ (test) $100.00? C++/Rust";
        let ranges = find_matches(text, "[a-z]+ $100.00? c++/rust");
        assert_ranges_valid(text, &ranges);
        let hits: Vec<&str> = ranges
            .iter()
            .map(|r| &text[r.start_byte..r.end_byte])
            .collect();
        assert_eq!(hits, vec!["[a-z]+", "$100.00?", "C++/Rust"]);
    }

    #[test]
    fn computes_exact_utf16_offsets_across_surrogate_pairs_and_unicode_folding() {
        let text = "😀a🎉 한글 Needle 😀";
        let ranges = find_matches(text, "needle 한글");
        assert_ranges_valid(text, &ranges);
        assert_eq!(ranges.len(), 2);
        // '😀'(2) + 'a'(1) + '🎉'(2) + ' '(1) = 6 UTF-16 units before "한글".
        assert_eq!(ranges[0].start_utf16, 6);
        assert_eq!(ranges[0].end_utf16, 8);
        assert_eq!(ranges[1].start_utf16, 9);
        assert_eq!(ranges[1].end_utf16, 15);

        // 'İ'는 소문자 폴딩 시 2개의 스칼라('i' + '\u{0307}')로 펼쳐지지만 원문 문자 경계를 지킨다.
        let turkish = "İstanbul city";
        let tr_ranges = find_matches(turkish, "İSTANBUL");
        assert_ranges_valid(turkish, &tr_ranges);
        assert_eq!(tr_ranges.len(), 1);
        assert_eq!(
            &turkish[tr_ranges[0].start_byte..tr_ranges[0].end_byte],
            "İstanbul"
        );
        // 펼침 스칼라 앞부분만 매칭돼도 원문 문자 경계(0..2)로 안전하게 확장된다.
        let partial_fold = find_matches("İstanbul", "i");
        assert_ranges_valid("İstanbul", &partial_fold);
        assert_eq!(partial_fold.len(), 1);
        assert_eq!(
            &"İstanbul"[partial_fold[0].start_byte..partial_fold[0].end_byte],
            "İ"
        );
    }

    #[test]
    fn snippet_centers_on_match_and_respects_char_boundaries() {
        let text = "앞쪽의 매우 긴 배경 설명 텍스트가 계속 이어집니다.\n중간에 😀 핵심 키워드 Weft와 함께 한글 메모를 남겼습니다.\n뒤쪽에도 많은 설명이 이어집니다.";
        let snippet = make_snippet(text, "weft", 28);
        assert!(snippet.text.chars().count() <= 28, "{}", snippet.text);
        assert!(snippet.text.starts_with('…'), "{}", snippet.text);
        assert!(snippet.text.ends_with('…'), "{}", snippet.text);
        assert_ranges_valid(&snippet.text, &snippet.matches);
        assert_eq!(snippet.matches.len(), 1);
        let m = &snippet.matches[0];
        assert_eq!(&snippet.text[m.start_byte..m.end_byte], "Weft");

        // 매칭이 없는 경우 앞부분에서 안전하게 자른다.
        let miss = make_snippet(text, "없는토큰", 12);
        assert!(miss.matches.is_empty());
        assert!(miss.text.ends_with('…'));
        assert!(miss.text.chars().count() <= 12);

        // 원문이 한도보다 짧으면 말줄임표를 붙이지 않는다.
        let short = make_snippet("짧은 문장 테스트", "문장", 40);
        assert_eq!(short.text, "짧은 문장 테스트");
        assert_ranges_valid(&short.text, &short.matches);
        assert_eq!(short.matches.len(), 1);

        // 아주 긴 매칭이 창보다 길어도 보이는 구간을 안전하게 강조한다.
        let long_hit = make_snippet(
            "prefix abcdefghijklmnopqrstuvwxyz suffix",
            "abcdefghijklmnopqrstuvwxyz",
            12,
        );
        assert!(long_hit.text.chars().count() <= 12);
        assert_ranges_valid(&long_hit.text, &long_hit.matches);
        assert_eq!(long_hit.matches.len(), 1);

        // max_chars == 0 방어.
        let zero = make_snippet("abc", "a", 0);
        assert!(zero.text.is_empty() && zero.matches.is_empty());
    }
}
