//! 라이트/다크 색 토큰 — Catppuccin Latte(라이트) / Mocha(다크) · Mauve 보라 강조.
//! 기준: docs/11-ui-guide.md, docs/18-desktop-ui-guide.md.
//! `recording`(#D20F39)은 녹음 중 표시·중지 버튼에만 쓰고, `danger`(error)는 실패·삭제에만 쓴다.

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
    pub on_ok: Rgba,
}

pub fn palette(appearance: WindowAppearance) -> Palette {
    let dark = matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    if dark {
        // Catppuccin Mocha + Mauve
        Palette {
            bg: rgb(0x1E1E2E),
            sidebar: rgb(0x181825),
            surface: rgb(0x252636),
            elevated: rgb(0x313244),
            border: rgb(0x45475A),
            text: rgb(0xCDD6F4),
            muted: rgb(0xBAC2DE),
            subtle: rgb(0xA6ADC8),
            accent: rgb(0xCBA6F7),
            on_accent: rgb(0x11111B),
            accent_soft: rgb(0x3D2C59),
            on_accent_soft: rgb(0xEFE2FE),
            recording: rgb(0xD20F39),
            on_recording: rgb(0xFFFFFF),
            danger: rgb(0xF38BA8),
            warn: rgb(0xF9E2AF),
            ok: rgb(0xA6E3A1),
            on_ok: rgb(0x11111B),
        }
    } else {
        // Catppuccin Latte (AA 4.5:1 보정) + Mauve
        Palette {
            bg: rgb(0xEFF1F5),
            sidebar: rgb(0xE6E9EF),
            surface: rgb(0xFFFFFF),
            elevated: rgb(0xE6E9EF),
            border: rgb(0xCCD0DA),
            text: rgb(0x4C4F69),
            muted: rgb(0x5C5F77),
            subtle: rgb(0x6C6F85),
            accent: rgb(0x7227D6),
            on_accent: rgb(0xFFFFFF),
            accent_soft: rgb(0xE8DCF9),
            on_accent_soft: rgb(0x5C1CB8),
            recording: rgb(0xD20F39),
            on_recording: rgb(0xFFFFFF),
            danger: rgb(0xB80D32),
            warn: rgb(0x805000),
            ok: rgb(0x266B1A),
            on_ok: rgb(0xFFFFFF),
        }
    }
}
