//! 라이트/다크 색 토큰 — Android `Theme.kt` 기준선 정렬(docs/11-ui-guide.md, docs/18-desktop-ui-guide.md).
//! `recording`(#C62828)은 녹음 중 표시·중지 버튼에만 쓰고, `danger`(error)는 실패·삭제에만 쓴다.

use gpui::{Rgba, WindowAppearance, rgb};

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: Rgba,
    pub sidebar: Rgba,
    pub surface: Rgba,
    pub elevated: Rgba,
    pub border: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub subtle: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub accent_soft: Rgba,
    pub on_accent_soft: Rgba,
    pub recording: Rgba,
    pub on_recording: Rgba,
    pub danger: Rgba,
    pub warn: Rgba,
    pub ok: Rgba,
}

pub fn palette(appearance: WindowAppearance) -> Palette {
    let dark = matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    if dark {
        Palette {
            bg: rgb(0x131318),
            sidebar: rgb(0x1C1B20),
            surface: rgb(0x201F25),
            elevated: rgb(0x2A292F),
            border: rgb(0x35343A),
            text: rgb(0xE5E1E9),
            muted: rgb(0xC9C5D0),
            subtle: rgb(0x928F99),
            accent: rgb(0xC6BFFF),
            on_accent: rgb(0x2E295F),
            accent_soft: rgb(0x3D2BA8),
            on_accent_soft: rgb(0xE4DFFF),
            recording: rgb(0xC62828),
            on_recording: rgb(0xFFFFFF),
            danger: rgb(0xFFB4AB),
            warn: rgb(0xFFB95C),
            ok: rgb(0x7EDB8A),
        }
    } else {
        Palette {
            bg: rgb(0xFCF8FF),
            sidebar: rgb(0xF1ECF4),
            surface: rgb(0xFFFFFF),
            elevated: rgb(0xEBE6EF),
            border: rgb(0xC9C5D0),
            text: rgb(0x1C1B20),
            muted: rgb(0x47464F),
            subtle: rgb(0x787680),
            accent: rgb(0x5341CD),
            on_accent: rgb(0xFFFFFF),
            accent_soft: rgb(0xE4DFFF),
            on_accent_soft: rgb(0x3A22B5),
            recording: rgb(0xC62828),
            on_recording: rgb(0xFFFFFF),
            danger: rgb(0xBA1A1A),
            warn: rgb(0x8A5100),
            ok: rgb(0x1B6E2D),
        }
    }
}
