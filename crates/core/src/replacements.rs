//! 전사 교정 사전 규칙, 단일 패스 치환, 제안 저장소 키, TinyASR 힌트 병합.
//! 계약: docs/specs/replacements.md.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::model::Segment;

/// 저장할 수 있는 전사 교정 규칙 상한.
pub const MAX_RULES: usize = 500;

/// 대화별 교정 제안을 담는 `kv` 키 접두사.
pub const SUGGESTIONS_KEY_PREFIX: &str = "correction_suggestions:";

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacementRule {
    pub from: String,
    pub to: String,
    #[serde(default = "default_true")]
    pub ignore_case: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorrectionSuggestion {
    pub from: String,
    pub to: String,
}

/// 대화 ID에 대응하는 교정 제안 `kv` 키.
pub fn suggestions_key(conversation_id: &str) -> String {
    format!("{SUGGESTIONS_KEY_PREFIX}{conversation_id}")
}

/// 앞뒤 공백을 다듬고, 빈 `from`과 소문자 기준 중복(첫 항목 유지)을 제거하며 `MAX_RULES`로 제한한다.
pub fn clean_rules(rules: &[ReplacementRule]) -> Vec<ReplacementRule> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(rules.len().min(MAX_RULES));
    for rule in rules {
        let from = rule.from.trim();
        if from.is_empty() {
            continue;
        }
        let key = from.to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        out.push(ReplacementRule {
            from: from.to_owned(),
            to: rule.to.trim().to_owned(),
            ignore_case: rule.ignore_case,
        });
        if out.len() == MAX_RULES {
            break;
        }
    }
    out
}

/// 교정 규칙에서 TinyASR 바이어싱에 넘길 `from` 힌트 목록을 뽑는다.
pub fn replacement_hints(rules: &[ReplacementRule]) -> Vec<String> {
    rules.iter().map(|r| r.from.clone()).collect()
}

/// `terms`와 `replacement_hints`를 trim·빈 값 제거·소문자 기준 중복 제거해 합친다.
pub fn merge_tinyasr_bias_terms(terms: &[String], replacement_hints: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(terms.len() + replacement_hints.len());
    for term in terms.iter().chain(replacement_hints.iter()) {
        let trimmed = term.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_lowercase()) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

struct CompiledRule<'a> {
    to: &'a str,
    ignore_case: bool,
    exact: Vec<char>,
    lower: Vec<char>,
    char_len: usize,
    byte_len: usize,
}

impl<'a> CompiledRule<'a> {
    fn first_bucket(&self) -> char {
        if self.ignore_case {
            self.lower[0]
        } else {
            self.exact[0].to_lowercase().next().unwrap_or(self.exact[0])
        }
    }

    /// `chars[start..]` 앞에서 매칭되면 소비한 원본 `char` 개수를 돌려준다.
    fn match_len(&self, chars: &[char], start: usize) -> Option<usize> {
        let slice = &chars[start..];
        if !self.ignore_case {
            if slice.len() < self.exact.len() {
                return None;
            }
            return slice
                .iter()
                .zip(&self.exact)
                .all(|(a, b)| a == b)
                .then_some(self.exact.len());
        }

        // `char::to_lowercase()`는 `İ`처럼 2문자로 늘어날 수 있으므로 원본 문자 단위로 비교한다.
        let mut needle_idx = 0usize;
        for (offset, ch) in slice.iter().enumerate() {
            for lc in ch.to_lowercase() {
                if needle_idx >= self.lower.len() || self.lower[needle_idx] != lc {
                    return None;
                }
                needle_idx += 1;
            }
            if needle_idx == self.lower.len() {
                return Some(offset + 1);
            }
        }
        None
    }
}

/// 긴 `from` 우선, 단일 패스 비중복 스캔으로 치환한다. 단어 경계는 강제하지 않는다.
pub fn apply_replacements(text: &str, rules: &[ReplacementRule]) -> String {
    if text.is_empty() || rules.is_empty() {
        return text.to_owned();
    }
    let mut compiled: Vec<CompiledRule<'_>> = rules
        .iter()
        .filter(|r| !r.from.is_empty())
        .map(|r| {
            let exact: Vec<char> = r.from.chars().collect();
            let lower: Vec<char> = if r.ignore_case {
                exact.iter().flat_map(|c| c.to_lowercase()).collect()
            } else {
                Vec::new()
            };
            CompiledRule {
                to: r.to.as_str(),
                ignore_case: r.ignore_case,
                char_len: exact.len(),
                byte_len: r.from.len(),
                exact,
                lower,
            }
        })
        .collect();
    if compiled.is_empty() {
        return text.to_owned();
    }
    // 긴 문자 수 → 긴 바이트 수 내림차순(동률은 입력 순서 유지).
    compiled.sort_by_key(|a| std::cmp::Reverse((a.char_len, a.byte_len)));

    let mut buckets: HashMap<char, Vec<usize>> = HashMap::new();
    for (idx, rule) in compiled.iter().enumerate() {
        buckets.entry(rule.first_bucket()).or_default().push(idx);
    }

    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut changed = false;
    while i < chars.len() {
        let ch = chars[i];
        let bucket_key = ch.to_lowercase().next().unwrap_or(ch);
        let matched = buckets.get(&bucket_key).and_then(|indices| {
            indices
                .iter()
                .find_map(|&idx| compiled[idx].match_len(&chars, i).map(|len| (idx, len)))
        });
        if let Some((idx, len)) = matched {
            out.push_str(compiled[idx].to);
            i += len;
            changed = true;
        } else {
            out.push(ch);
            i += 1;
        }
    }
    if changed { out } else { text.to_owned() }
}

/// 각 조각에 교정 규칙을 적용하고, 실제로 바뀐 조각만 최초 원문을 `raw_text`에 보존한다.
/// 바뀐 조각 수를 돌려준다.
pub fn apply_to_segments(segments: &mut [Segment], rules: &[ReplacementRule]) -> usize {
    if rules.is_empty() {
        return 0;
    }
    let mut changed = 0;
    for segment in segments {
        // 사용자가 직접 편집·마스킹한 조각은 자동 교정이 덮어쓰지 않는다.
        if segment.user_edited {
            continue;
        }
        let next = apply_replacements(&segment.text, rules);
        if next != segment.text {
            if segment.raw_text.is_none() {
                segment.raw_text = Some(segment.text.clone());
            }
            segment.text = next;
            changed += 1;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(from: &str, to: &str, ignore_case: bool) -> ReplacementRule {
        ReplacementRule {
            from: from.into(),
            to: to.into(),
            ignore_case,
        }
    }

    fn seg(text: &str, raw_text: Option<&str>) -> Segment {
        Segment {
            text: text.into(),
            speaker_id: 0,
            start: 0.0,
            end: 1.0,
            is_user: false,
            start_at: Some(1_000),
            end_at: Some(2_000),
            raw_text: raw_text.map(str::to_owned),
            user_edited: false,
        }
    }

    #[test]
    fn clean_rules_trims_dedups_and_caps() {
        let input = [
            rule("  리버 오미 ", " LibreOmi ", true),
            rule("", "빈값", true),
            rule("   ", "공백", true),
            rule("Foo", "First", false),
            rule("foo", "Second", true),
            rule("FOO", "Third", false),
        ];
        assert_eq!(
            clean_rules(&input),
            [
                rule("리버 오미", "LibreOmi", true),
                rule("Foo", "First", false),
            ]
        );

        let many: Vec<_> = (0..MAX_RULES + 50)
            .map(|n| rule(&format!("term{n}"), "ok", true))
            .collect();
        let cleaned = clean_rules(&many);
        assert_eq!(cleaned.len(), MAX_RULES);
        assert_eq!(cleaned[0].from, "term0");
        assert_eq!(
            cleaned[MAX_RULES - 1].from,
            format!("term{}", MAX_RULES - 1)
        );
    }

    #[test]
    fn longest_pattern_wins_and_single_pass_prevents_chaining() {
        let rules = [
            rule("오미", "Omi", true),
            rule("리버오미", "LibreOmi", true),
            rule("A", "B", false),
            rule("B", "C", false),
            rule("LibreOmi", "X", true),
        ];
        assert_eq!(
            apply_replacements("리버오미와 오미 A B", &rules),
            "LibreOmi와 Omi B C"
        );
    }

    #[test]
    fn preserves_korean_particles_and_respects_ignore_case() {
        let rules = [
            rule("리버오미", "LibreOmi", true),
            rule("Rust", "러스트", false),
            rule("api", "API", true),
        ];
        assert_eq!(
            apply_replacements("리버오미의 rust와 Rust 그리고 ApI를", &rules),
            "LibreOmi의 rust와 러스트 그리고 API를"
        );
    }

    #[test]
    fn unicode_case_folding_and_emoji_are_safe() {
        let rules = [
            rule("i\u{0307}stanbul", "İstanbul", true),
            rule("i", "X", true),
            rule("안녕", "Hello", true),
            rule("🙂", "😀", false),
            rule("strasse", "Straße", true),
        ];
        // `İ`는 소문자화 시 2문자(`i\u{0307}`)로 늘어나므로 `i\u{0307}stanbul`에는 정확히 매칭되고,
        // 단독 `İ`는 `i` 규칙에 부분 매칭되지 않고 원본 문자 경계를 유지한다.
        assert_eq!(apply_replacements("İSTANBUL과 İ", &rules), "İstanbul과 İ");
        assert_eq!(
            apply_replacements("안녕🙂 STRASSE", &rules),
            "Hello😀 Straße"
        );
    }

    #[test]
    fn empty_rules_or_no_match_returns_original_text() {
        assert_eq!(apply_replacements("그대로", &[]), "그대로");
        assert_eq!(
            apply_replacements("그대로", &[rule("", "X", true)]),
            "그대로"
        );
        assert_eq!(
            apply_replacements("그대로", &[rule("없음", "X", true)]),
            "그대로"
        );
    }

    #[test]
    fn apply_to_segments_preserves_first_raw_text_only_when_changed() {
        let mut segments = vec![
            seg("리버오미 테스트", None),
            seg("변화 없음", None),
            seg("중간값", Some("최초 원문")),
        ];
        let rules = [
            rule("리버오미", "LibreOmi", true),
            rule("중간값", "최종값", true),
        ];
        let changed = apply_to_segments(&mut segments, &rules);
        assert_eq!(changed, 2);
        assert_eq!(segments[0].text, "LibreOmi 테스트");
        assert_eq!(segments[0].raw_text.as_deref(), Some("리버오미 테스트"));
        assert_eq!(segments[1].text, "변화 없음");
        assert_eq!(segments[1].raw_text, None);
        assert_eq!(segments[2].text, "최종값");
        assert_eq!(segments[2].raw_text.as_deref(), Some("최초 원문"));

        // 다시 적용해도 최초 raw_text는 유지된다.
        let changed_again = apply_to_segments(&mut segments, &[rule("LibreOmi", "LO", false)]);
        assert_eq!(changed_again, 1);
        assert_eq!(segments[0].text, "LO 테스트");
        assert_eq!(segments[0].raw_text.as_deref(), Some("리버오미 테스트"));
    }

    #[test]
    fn merge_tinyasr_bias_terms_trims_and_dedups() {
        let terms = ["  LibreOmi ".into(), "".into(), "Rust".into()];
        let hints = [
            "rust".into(),
            "리버 오미".into(),
            "  ".into(),
            "libreoMi".into(),
        ];
        assert_eq!(
            merge_tinyasr_bias_terms(&terms, &hints),
            ["LibreOmi", "Rust", "리버 오미"]
        );
    }

    #[test]
    fn rule_json_defaults_ignore_case_to_true() {
        let parsed: ReplacementRule = serde_json::from_str(r#"{"from":"a","to":"b"}"#).unwrap();
        assert_eq!(parsed, rule("a", "b", true));
    }
}
