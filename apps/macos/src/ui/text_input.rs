#![allow(dead_code)]
//! Apple macOS HIG 기본 텍스트 편집 동작 및 한글 IME(`EntityInputHandler`) 버퍼(DT-32, DD-16).

use std::ops::Range;

/// UTF-8 문자열과 UTF-16 인덱스(macOS IME 계약) 변환 + Undo/Redo + 단어/줄 이동을 지원하는 순수 버퍼.
#[derive(Debug, Clone, Default)]
pub struct TextBuffer {
    pub text: String,
    /// UTF-8 바이트 오프셋 기준 선택 구간.
    pub selected: Range<usize>,
    /// 한글 IME 등 조합 중인 구간(UTF-8 바이트 오프셋).
    pub marked: Option<Range<usize>>,
    undo_stack: Vec<(String, Range<usize>)>,
    redo_stack: Vec<(String, Range<usize>)>,
}

impl TextBuffer {
    pub fn new(initial: impl Into<String>) -> Self {
        let text = initial.into();
        let end = text.len();
        Self {
            text,
            selected: end..end,
            marked: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn set_text(&mut self, next: String) {
        self.push_undo();
        let end = next.len();
        self.text = next;
        self.selected = end..end;
        self.marked = None;
    }

    pub fn selected_text(&self) -> &str {
        self.text.get(self.selected.clone()).unwrap_or("")
    }

    pub fn select_all(&mut self) {
        self.selected = 0..self.text.len();
    }

    pub fn utf16_to_utf8(&self, range_utf16: Range<usize>) -> Range<usize> {
        let start = offset_from_utf16(&self.text, range_utf16.start);
        let end = offset_from_utf16(&self.text, range_utf16.end).max(start);
        start..end
    }

    pub fn utf8_to_utf16(&self, range_utf8: Range<usize>) -> Range<usize> {
        let start = utf16_len(&self.text[..range_utf8.start.min(self.text.len())]);
        let end = utf16_len(&self.text[..range_utf8.end.min(self.text.len())]);
        start..end
    }

    pub fn replace_utf8(&mut self, range: Range<usize>, new_text: &str) {
        self.push_undo();
        let start = clamp_char_boundary(&self.text, range.start);
        let end = clamp_char_boundary(&self.text, range.end).max(start);
        self.text.replace_range(start..end, new_text);
        let cursor = start + new_text.len();
        self.selected = cursor..cursor;
        self.marked = None;
    }

    /// 한글 IME 조합 텍스트 갱신(`replace_and_mark_text_in_range`).
    pub fn replace_and_mark_utf16(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_utf16: Option<Range<usize>>,
    ) {
        let target = range_utf16
            .map(|r| self.utf16_to_utf8(r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selected.clone());
        let start = clamp_char_boundary(&self.text, target.start);
        let end = clamp_char_boundary(&self.text, target.end).max(start);
        self.text.replace_range(start..end, new_text);
        let mark_end = start + new_text.len();
        self.marked = if new_text.is_empty() {
            None
        } else {
            Some(start..mark_end)
        };
        if let Some(rel) = new_selected_utf16 {
            let s = start + offset_from_utf16(new_text, rel.start);
            let e = start
                + offset_from_utf16(new_text, rel.end).max(offset_from_utf16(new_text, rel.start));
            self.selected = s..e;
        } else {
            self.selected = mark_end..mark_end;
        }
    }

    pub fn unmark(&mut self) {
        self.marked = None;
    }

    pub fn backspace(&mut self) {
        if !self.selected.is_empty() {
            self.replace_utf8(self.selected.clone(), "");
            return;
        }
        let cursor = self.selected.start;
        if cursor == 0 {
            return;
        }
        let prev = prev_char_boundary(&self.text, cursor);
        self.replace_utf8(prev..cursor, "");
    }

    pub fn delete_word_backward(&mut self) {
        let cursor = self.selected.start;
        let start = word_boundary_left(&self.text, cursor);
        self.replace_utf8(start..self.selected.end, "");
    }

    pub fn move_word_left(&mut self) {
        let pos = word_boundary_left(&self.text, self.selected.start);
        self.selected = pos..pos;
    }

    pub fn move_word_right(&mut self) {
        let pos = word_boundary_right(&self.text, self.selected.end);
        self.selected = pos..pos;
    }

    pub fn undo(&mut self) -> bool {
        let Some((prev_text, prev_sel)) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack
            .push((self.text.clone(), self.selected.clone()));
        self.text = prev_text;
        self.selected = prev_sel;
        self.marked = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((next_text, next_sel)) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack
            .push((self.text.clone(), self.selected.clone()));
        self.text = next_text;
        self.selected = next_sel;
        self.marked = None;
        true
    }

    fn push_undo(&mut self) {
        self.undo_stack
            .push((self.text.clone(), self.selected.clone()));
        if self.undo_stack.len() > 64 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn offset_from_utf16(s: &str, target_utf16: usize) -> usize {
    let mut seen = 0;
    for (byte_idx, ch) in s.char_indices() {
        if seen >= target_utf16 {
            return byte_idx;
        }
        seen += ch.len_utf16();
    }
    s.len()
}

fn clamp_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let mut p = idx.min(s.len());
    while p > 0 {
        p -= 1;
        if s.is_char_boundary(p) {
            return p;
        }
    }
    0
}

fn word_boundary_left(s: &str, idx: usize) -> usize {
    let prefix = &s[..clamp_char_boundary(s, idx)];
    let trimmed = prefix.trim_end_matches(char::is_whitespace);
    trimmed.rfind(char::is_whitespace).map_or(0, |pos| {
        pos + s[pos..].chars().next().map_or(0, char::len_utf8)
    })
}

fn word_boundary_right(s: &str, idx: usize) -> usize {
    let start = clamp_char_boundary(s, idx);
    let suffix = &s[start..];
    let after_ws = suffix.trim_start_matches(char::is_whitespace);
    let ws_len = suffix.len() - after_ws.len();
    let word_len = after_ws.find(char::is_whitespace).unwrap_or(after_ws.len());
    start + ws_len + word_len
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_korean_ime_composition_undo_redo_and_word_nav() {
        let mut buf = TextBuffer::new("");
        buf.replace_and_mark_utf16(None, "ㅎ", None);
        assert!(buf.marked.is_some());
        buf.replace_and_mark_utf16(None, "한", None);
        assert_eq!(buf.text, "한");
        buf.unmark();
        buf.replace_utf8(buf.selected.clone(), "글 회의");
        assert_eq!(buf.text, "한글 회의");

        buf.move_word_left();
        assert_eq!(buf.selected.start, "한글 ".len());
        buf.delete_word_backward();
        assert_eq!(buf.text, "회의");

        assert!(buf.undo());
        assert_eq!(buf.text, "한글 회의");
        assert!(buf.redo());
        assert_eq!(buf.text, "회의");

        buf.select_all();
        assert_eq!(buf.selected_text(), "회의");
    }
}
