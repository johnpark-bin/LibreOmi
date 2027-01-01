#![allow(dead_code)]
//! TO-BE macOS 공통 UI 부품(docs/18-desktop-ui-guide.md).
//! Apple macOS System Settings·Linear·Craft 원칙에 따라 중첩 테두리를 없애고
//! 톤 계층(`bg` → `surface` → `elevated`)과 단일 헤어라인으로 정리한다.

use gpui::{
    AnyElement, Div, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Styled, Window, div, px,
};

use crate::{assets, theme::Palette};

/// 섹션 상단 소제목.
pub fn section_label(title: impl Into<String>, p: Palette) -> Div {
    div()
        .px(px(4.))
        .pt(px(8.))
        .text_xs()
        .text_color(p.subtle)
        .child(title.into())
}

/// 불투명 단일 카드 그룹(안쪽 행은 헤어라인으로만 구분해 테두리 중첩을 피한다).
pub fn inset_group(p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .rounded(px(14.))
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
}

/// 그룹 내부 1px 헤어라인 구분선.
pub fn hairline(p: Palette) -> Div {
    div().w_full().h(px(1.)).bg(p.border)
}

/// Apple System Settings 스타일 행: 왼쪽(제목 + 1줄 동작 설명) / 오른쪽(컨트롤).
pub fn setting_row(
    title: impl Into<String>,
    description: impl Into<String>,
    control: impl IntoElement,
    p: Palette,
) -> Div {
    let desc = description.into();
    div()
        .flex()
        .items_center()
        .justify_between()
        .w_full()
        .min_w_0()
        .gap(px(16.))
        .px(px(18.))
        .py(px(14.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .flex_1()
                .min_w_0()
                .child(div().text_sm().text_color(p.text).child(title.into()))
                .when_non_empty(desc, |d, text| {
                    d.child(div().text_xs().text_color(p.muted).child(text))
                }),
        )
        .child(div().flex_shrink_0().child(control))
}

/// 칩이 많거나 가로 폭이 넓은 컨트롤용 세로 적층 설정 행(제목·설명 위, 전체 폭 줄바꿈 컨트롤 아래).
pub fn setting_row_stacked(
    title: impl Into<String>,
    description: impl Into<String>,
    control: impl IntoElement,
    p: Palette,
) -> Div {
    let desc = description.into();
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(px(10.))
        .px(px(18.))
        .py(px(14.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .w_full()
                .min_w_0()
                .child(div().text_sm().text_color(p.text).child(title.into()))
                .when_non_empty(desc, |d, text| {
                    d.child(div().text_xs().text_color(p.muted).child(text))
                }),
        )
        .child(div().w_full().min_w_0().child(control))
}

trait WhenNonEmpty: Sized {
    fn when_non_empty(self, text: String, f: impl FnOnce(Self, String) -> Self) -> Self;
}
impl WhenNonEmpty for Div {
    fn when_non_empty(self, text: String, f: impl FnOnce(Self, String) -> Self) -> Self {
        if text.is_empty() { self } else { f(self, text) }
    }
}

/// Apple 스타일 슬라이딩 토글 스위치(알약 트랙 + 흰색 노브).
pub fn toggle_switch(
    checked: bool,
    p: Palette,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .w(px(40.))
        .h(px(22.))
        .p(px(2.))
        .rounded(px(999.))
        .bg(if checked { p.accent } else { p.elevated })
        .border_1()
        .border_color(if checked { p.accent } else { p.border })
        .when_justify(checked)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, on_click)
        .child(
            div()
                .w(px(16.))
                .h(px(16.))
                .rounded(px(999.))
                .bg(if checked { p.on_accent } else { p.subtle }),
        )
}

trait WhenJustify: Sized {
    fn when_justify(self, end: bool) -> Self;
}
impl WhenJustify for Div {
    fn when_justify(self, end: bool) -> Self {
        if end {
            self.justify_end()
        } else {
            self.justify_start()
        }
    }
}

/// 중립 트랙 + lifted active thumb 세그먼트 컨트롤(테두리 남발 방지).
pub fn segmented_track(p: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(3.))
        .rounded(px(9.))
        .bg(p.elevated)
}

/// 세그먼트 컨트롤 내부 버튼 하나.
pub fn segmented_item(
    label: impl Into<String>,
    icon_path: Option<&'static str>,
    active: bool,
    p: Palette,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> Div {
    let fg = if active { p.text } else { p.muted };
    let mut el = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(11.))
        .py(px(5.))
        .rounded(px(6.))
        .bg(if active { p.thumb } else { p.elevated })
        .text_xs()
        .text_color(fg)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, on_click);
    if let Some(ic) = icon_path {
        el = el.child(assets::icon(
            ic,
            13.,
            if active { p.accent } else { p.muted },
        ));
    }
    el.child(label.into())
}

/// 차분한 빈 상태 카드(중앙 Lucide 아이콘 + 제목 + 다음 행동 안내).
pub fn empty_state(
    icon_path: &'static str,
    title: impl Into<String>,
    hint: impl Into<String>,
    p: Palette,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .w_full()
        .py(px(40.))
        .px(px(20.))
        .child(assets::icon(icon_path, 28., p.subtle))
        .child(div().text_sm().text_color(p.text).child(title.into()))
        .child(div().text_xs().text_color(p.muted).child(hint.into()))
        .into_any_element()
}

/// 간결한 보조 액션 버튼(무거운 테두리 대신 은은한 `elevated` 표면).
pub fn soft_button(
    label: impl Into<String>,
    icon_path: Option<&'static str>,
    danger: bool,
    p: Palette,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> Div {
    let fg = if danger { p.danger } else { p.text };
    let mut el = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .py(px(6.))
        .rounded(px(8.))
        .bg(p.elevated)
        .text_xs()
        .text_color(fg)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, on_click);
    if let Some(ic) = icon_path {
        el = el.child(assets::icon(
            ic,
            13.,
            if danger { p.danger } else { p.muted },
        ));
    }
    el.child(label.into())
}

/// 단일 주 강조 버튼(한 화면에 하나, Android `primary`/`onPrimary` 대비 준수).
pub fn primary_button(
    label: impl Into<String>,
    icon_path: Option<&'static str>,
    p: Palette,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> Div {
    let mut el = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(14.))
        .py(px(7.))
        .rounded(px(8.))
        .bg(p.accent)
        .text_xs()
        .text_color(p.on_accent)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, on_click);
    if let Some(ic) = icon_path {
        el = el.child(assets::icon(ic, 13., p.on_accent));
    }
    el.child(label.into())
}

/// 비활성화된 액션 버튼(클릭 불가, 시각적으로 비활성 상태를 구분한다).
pub fn disabled_button(
    label: impl Into<String>,
    icon_path: Option<&'static str>,
    p: Palette,
) -> Div {
    let mut el = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(14.))
        .py(px(7.))
        .rounded(px(8.))
        .bg(p.elevated)
        .border_1()
        .border_color(p.border)
        .text_xs()
        .text_color(p.subtle)
        .opacity(0.65);
    if let Some(ic) = icon_path {
        el = el.child(assets::icon(ic, 13., p.subtle));
    }
    el.child(label.into())
}
