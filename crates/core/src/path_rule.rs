//! 노트의 경로를 정하는 틀. 스펙: docs/specs/markdown-vault.md "경로 틀".

use jiff::civil::DateTime;

use crate::model::{Source, one_line};

const TITLE_MAX_BYTES: usize = 120;
/// 파일 시스템의 한도는 255바이트다. 충돌 번호와 확장자의 자리를 남긴다.
const PART_MAX_BYTES: usize = 240;
/// 파일 이름이나 Obsidian 링크에서 뜻이 있는 글자.
const RESERVED: &str = "\\/:*?\"<>|#^[]";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathRuleKind {
    Conversation,
    Daily,
}

impl PathRuleKind {
    pub fn default_rule(self) -> &'static str {
        match self {
            Self::Conversation => {
                "Conversations/{year}/{month}/{year}-{month}-{day} {time} {title}"
            }
            Self::Daily => "Daily/{year}/{year}-{month}-{day}",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathRuleError {
    #[error("the path must be relative to the folder")]
    Absolute,
    #[error("the path has an empty part")]
    EmptyPart,
    /// `..`도 여기에 든다.
    #[error("\"{part}\" starts or ends with a dot or a space")]
    BadPart { part: String },
    #[error("unknown token {token}")]
    UnknownToken { token: String },
    #[error("\"{character}\" cannot be used in a file name")]
    ForbiddenCharacter { character: String },
    #[error("\"{part}\" can be too long for a file name")]
    TooLong { part: String },
    #[error("a daily note needs {token}")]
    MissingDate { token: String },
    #[error("{token} cannot be used for a daily note")]
    NotForDaily { token: String },
}

/// 경로 틀 미리보기용 예시 날짜(2027-01-01 09:30)로 확장 결과를 돌려준다.
pub fn preview(kind: PathRuleKind, rule: &str, title: &str) -> Result<String, PathRuleError> {
    let dt = jiff::civil::date(2027, 1, 1).at(9, 30, 0, 0);
    expand(kind, rule, dt, title, Some(Source::PhoneMic))
}

/// 틀을 검사하고 확장자를 뺀 경로로 푼다. 빈 틀은 기본값이다.
pub fn expand(
    kind: PathRuleKind,
    rule: &str,
    at: DateTime,
    title: &str,
    source: Option<Source>,
) -> Result<String, PathRuleError> {
    let rule = if rule.is_empty() {
        kind.default_rule()
    } else {
        rule.strip_suffix(".md").unwrap_or(rule)
    };
    if rule.starts_with('/') {
        return Err(PathRuleError::Absolute);
    }
    let title = file_title(title);
    let mut parts = Vec::new();
    for part in rule.split('/') {
        if part.is_empty() {
            return Err(PathRuleError::EmptyPart);
        }
        if part.starts_with(['.', ' ']) || part.ends_with(['.', ' ']) {
            return Err(PathRuleError::BadPart { part: part.into() });
        }
        let (mut out, mut longest) = (String::new(), 0);
        let mut rest = part;
        while let Some(ch) = rest.chars().next() {
            if ch != '{' && ch != '}' {
                if ch.is_control() || RESERVED.contains(ch) {
                    return Err(PathRuleError::ForbiddenCharacter {
                        character: ch.into(),
                    });
                }
                out.push(ch);
                longest += ch.len_utf8();
                rest = &rest[ch.len_utf8()..];
                continue;
            }
            let token = &rest[..rest.find('}').map_or(rest.len(), |end| end + 1)];
            let (value, max) = match token {
                "{year}" => (at.strftime("%Y").to_string(), 4),
                "{month}" => (at.strftime("%m").to_string(), 2),
                "{day}" => (at.strftime("%d").to_string(), 2),
                "{time}" => (at.strftime("%H%M").to_string(), 4),
                "{title}" => (title.clone(), TITLE_MAX_BYTES),
                "{source}" => (source.map_or("unknown", Source::as_str).into(), 9),
                _ => {
                    return Err(PathRuleError::UnknownToken {
                        token: token.into(),
                    });
                }
            };
            out += &value;
            longest += max;
            rest = &rest[token.len()..];
        }
        if longest > PART_MAX_BYTES {
            return Err(PathRuleError::TooLong { part: part.into() });
        }
        parts.push(out);
    }
    if kind == PathRuleKind::Daily {
        for token in ["{year}", "{month}", "{day}"] {
            if !rule.contains(token) {
                return Err(PathRuleError::MissingDate {
                    token: token.into(),
                });
            }
        }
        for token in ["{time}", "{title}", "{source}"] {
            if rule.contains(token) {
                return Err(PathRuleError::NotForDaily {
                    token: token.into(),
                });
            }
        }
    }
    Ok(parts.join("/"))
}

fn file_title(title: &str) -> String {
    let spaced = title.replace(|ch: char| ch.is_control() || RESERVED.contains(ch), " ");
    let words = one_line(&spaced);
    let edge = |ch: char| ch == ' ' || ch == '.';
    let title = words.trim_matches(edge);
    let title = title[..title.floor_char_boundary(TITLE_MAX_BYTES)].trim_end_matches(edge);
    if title.is_empty() { "Untitled" } else { title }.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation(rule: &str) -> Result<String, PathRuleError> {
        let at = jiff::civil::date(2026, 6, 1).at(9, 5, 0, 0);
        expand(
            PathRuleKind::Conversation,
            rule,
            at,
            "주간/회의 {year}",
            Some(Source::PhoneMic),
        )
    }

    fn daily(rule: &str) -> Result<String, PathRuleError> {
        let at = jiff::civil::date(2026, 6, 1).at(0, 0, 0, 0);
        expand(PathRuleKind::Daily, rule, at, "", None)
    }

    #[test]
    fn tokens_are_filled_once() {
        for (rule, path) in [
            ("", "Conversations/2026/06/2026-06-01 0905 주간 회의 {year}"),
            (
                "녹음/{source}/{title}/{day}.{time}.md",
                "녹음/phone_mic/주간 회의 {year}/01.0905",
            ),
        ] {
            assert_eq!(conversation(rule).unwrap(), path);
        }
        assert_eq!(daily("").unwrap(), "Daily/2026/2026-06-01");
        assert_eq!(daily("{year}/{month}/{day}").unwrap(), "2026/06/01");
    }

    #[test]
    fn unsafe_rules_are_refused_with_the_reason() {
        use PathRuleError as E;
        let part = |part: &str| E::BadPart { part: part.into() };
        let token = |token: &str| E::UnknownToken {
            token: token.into(),
        };
        let long = "{title}{title}";
        for (rule, error) in [
            ("/a/{title}", E::Absolute),
            ("a//{title}", E::EmptyPart),
            ("a/{title}/", E::EmptyPart),
            (".md", E::EmptyPart),
            ("../{title}", part("..")),
            ("a/../../{title}", part("..")),
            ("./{title}", part(".")),
            (".obsidian/{title}", part(".obsidian")),
            ("a /{title}", part("a ")),
            (" ", part(" ")),
            ("{hour}", token("{hour}")),
            ("{Title}", token("{Title}")),
            ("{title", token("{title")),
            ("a}b", token("}")),
            ("{a/b}", token("{a")),
            (
                &format!("{long}{{day}}"),
                E::TooLong {
                    part: format!("{long}{{day}}"),
                },
            ),
        ] {
            assert_eq!(conversation(rule), Err(error), "{rule}");
        }
        for character in "\\:*?\"<>|#^[]\n\u{7f}".chars() {
            let character = character.to_string();
            let rule = format!("a{character}b");
            assert_eq!(
                conversation(&rule),
                Err(E::ForbiddenCharacter { character })
            );
        }
        let missing = |token: &str| E::MissingDate {
            token: token.into(),
        };
        assert_eq!(daily("{year}-{month}"), Err(missing("{day}")));
        assert_eq!(daily("{month}-{day}"), Err(missing("{year}")));
        for token in ["{time}", "{title}", "{source}"] {
            let rule = format!("{{year}}-{{month}}-{{day}} {token}");
            let token = token.into();
            assert_eq!(daily(&rule), Err(E::NotForDaily { token }));
        }
    }
}
