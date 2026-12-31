//! TO-BE 라이트/다크 색 토큰(docs/18-desktop-ui-guide.md).
//! Linear/Craft/Raycast 및 Apple macOS Tahoe Liquid Glass(Navigation-Only) 절제 원칙을 따른다.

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
    pub accent_soft: Rgba,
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
            bg: rgb(0x0B0D12),
            sidebar: rgb(0x11141B),
            surface: rgb(0x161A23),
            elevated: rgb(0x1E2430),
            border: rgb(0x252C3B),
            text: rgb(0xF2F4F8),
            muted: rgb(0x9CA6BA),
            subtle: rgb(0x6D778C),
            accent: rgb(0x5B8DEF),
            accent_soft: rgb(0x1C2942),
            danger: rgb(0xEF6461),
            warn: rgb(0xF0B44C),
            ok: rgb(0x2EC48A),
        }
    } else {
        Palette {
            bg: rgb(0xF5F6F8),
            sidebar: rgb(0xECEEF2),
            surface: rgb(0xFFFFFF),
            elevated: rgb(0xF0F2F6),
            border: rgb(0xDFE3EB),
            text: rgb(0x141821),
            muted: rgb(0x535D72),
            subtle: rgb(0x7A8499),
            accent: rgb(0x2563EB),
            accent_soft: rgb(0xE8F0FE),
            danger: rgb(0xDC2626),
            warn: rgb(0xB45309),
            ok: rgb(0x059669),
        }
    }
}
