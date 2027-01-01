#![allow(dead_code)]
//! Apple macOS HIG 기본 텍스트 편집 동작 및 한글 IME(`EntityInputHandler`) 위젯(DT-32, DD-16).

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, FocusHandle,
    Focusable, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, Point, Render,
    Styled, UTF16Selection, Window, canvas, div, px,
};

use crate::{
    menus::{Copy, Cut, Paste, Redo, SelectAll, Undo},
    theme::palette,
};

/// UTF-8 문자열과 UTF-16 인덱스(macOS IME 계약) 변환 + Undo/Redo + 단어/줄 이동을 지원하는 순수 버퍼.
#[derive(Debug, Clone, Default)]
pub struct TextBuffer {
    pub text: String,
    pub selected: Range<usize>,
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

    pub fn clear(&mut self) {
        if !self.text.is_empty() {
            self.set_text(String::new());
        }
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

    pub fn move_left(&mut self) {
        let pos = prev_char_boundary(&self.text, self.selected.start);
        self.selected = pos..pos;
    }

    pub fn move_right(&mut self) {
        let pos = next_char_boundary(&self.text, self.selected.end);
        self.selected = pos..pos;
    }

    pub fn move_word_left(&mut self) {
        let pos = word_boundary_left(&self.text, self.selected.start);
        self.selected = pos..pos;
    }

    pub fn move_word_right(&mut self) {
        let pos = word_boundary_right(&self.text, self.selected.end);
        self.selected = pos..pos;
    }

    pub fn move_home(&mut self) {
        self.selected = 0..0;
    }

    pub fn move_end(&mut self) {
        let end = self.text.len();
        self.selected = end..end;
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

/// 실제 포커스·한글 IME 조합·복사/붙여넣기/잘라내기/Undo/Redo를 지원하는 GPUI 텍스트 입력 위젯.
pub struct TextInput {
    pub buffer: TextBuffer,
    pub placeholder: String,
    pub masked: bool,
    pub focus_handle: FocusHandle,
}

impl TextInput {
    pub fn new(placeholder: impl Into<String>, masked: bool, cx: &mut Context<Self>) -> Self {
        Self {
            buffer: TextBuffer::default(),
            placeholder: placeholder.into(),
            masked,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn value(&self) -> &str {
        &self.buffer.text
    }

    pub fn set_value(&mut self, value: String, cx: &mut Context<Self>) {
        self.buffer.set_text(value);
        cx.notify();
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<String>, cx: &mut Context<Self>) {
        let next = placeholder.into();
        if self.placeholder != next {
            self.placeholder = next;
            cx.notify();
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.buffer.clear();
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if mods.platform {
            match key {
                "left" => {
                    self.buffer.move_home();
                    cx.notify();
                }
                "right" => {
                    self.buffer.move_end();
                    cx.notify();
                }
                "backspace" => {
                    self.buffer.replace_utf8(0..self.buffer.selected.end, "");
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if mods.alt {
            match key {
                "left" => {
                    self.buffer.move_word_left();
                    cx.notify();
                }
                "right" => {
                    self.buffer.move_word_right();
                    cx.notify();
                }
                "backspace" => {
                    self.buffer.delete_word_backward();
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        match key {
            "backspace" => {
                self.buffer.backspace();
                cx.notify();
            }
            "left" => {
                self.buffer.move_left();
                cx.notify();
            }
            "right" => {
                self.buffer.move_right();
                cx.notify();
            }
            "home" => {
                self.buffer.move_home();
                cx.notify();
            }
            "end" => {
                self.buffer.move_end();
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.buffer.utf16_to_utf8(range_utf16);
        *actual_range = Some(self.buffer.utf8_to_utf16(range.clone()));
        self.buffer.text.get(range).map(str::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.utf8_to_utf16(self.buffer.selected.clone()),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.buffer
            .marked
            .clone()
            .map(|r| self.buffer.utf8_to_utf16(r))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.unmark();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = range_utf16
            .map(|r| self.buffer.utf16_to_utf8(r))
            .or_else(|| self.buffer.marked.clone())
            .unwrap_or_else(|| self.buffer.selected.clone());
        self.buffer.replace_utf8(target, new_text);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer
            .replace_and_mark_utf16(range_utf16, new_text, new_selected_utf16);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(utf16_len(&self.buffer.text))
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(window.appearance());
        let focused = self.focus_handle.is_focused(window);
        let entity = cx.entity().clone();
        let display = if self.buffer.text.is_empty() {
            self.placeholder.clone()
        } else if self.masked {
            "•".repeat(self.buffer.text.chars().count().min(32))
        } else if focused {
            format!("{}|", self.buffer.text)
        } else {
            self.buffer.text.clone()
        };

        let text_color = if self.buffer.text.is_empty() {
            p.muted
        } else {
            p.text
        };

        // macOS IME 등록은 GPUI `DrawPhase::Paint` 단계에서 실제 레이아웃 bounds로 수행한다.
        let focus_handle = self.focus_handle.clone();

        div()
            .relative()
            .track_focus(&self.focus_handle)
            .flex()
            .items_center()
            .w_full()
            .min_h(px(32.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(if focused { p.accent } else { p.border })
            .bg(p.bg)
            .text_sm()
            .text_color(text_color)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                // 마스킹(API 키·토큰) 입력란은 저장 원문 복사를 막는다(DD-16).
                if !this.masked {
                    let s = if this.buffer.selected.is_empty() {
                        this.buffer.text.as_str()
                    } else {
                        this.buffer.selected_text()
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(s.to_owned()));
                }
            }))
            .on_action(cx.listener(|this, _: &Cut, _, cx| {
                if !this.masked {
                    let s = this.buffer.selected_text().to_owned();
                    cx.write_to_clipboard(ClipboardItem::new_string(s));
                }
                this.buffer.replace_utf8(this.buffer.selected.clone(), "");
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Paste, _, cx| {
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                {
                    let clean = text.replace(['\r', '\n'], " ");
                    this.buffer
                        .replace_utf8(this.buffer.selected.clone(), &clean);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                this.buffer.select_all();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Undo, _, cx| {
                this.buffer.undo();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Redo, _, cx| {
                this.buffer.redo();
                cx.notify();
            }))
            .child(
                div().absolute().inset_0().child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, cx| {
                            window.handle_input(
                                &focus_handle,
                                ElementInputHandler::new(bounds, entity),
                                cx,
                            );
                        },
                    )
                    .size_full(),
                ),
            )
            .child(display)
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

fn next_char_boundary(s: &str, idx: usize) -> usize {
    let mut p = idx.min(s.len());
    if p < s.len() {
        p += 1;
        while p < s.len() && !s.is_char_boundary(p) {
            p += 1;
        }
    }
    p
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
