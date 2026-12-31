//! 라이트/다크 색 토큰(docs/11-ui-guide.md 및 docs/18-desktop-ui-guide.md 정렬).

use gpui::{Rgba, WindowAppearance, rgb};

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: Rgba,
    pub sidebar: Rgba,
    pub surface: Rgba,
    pub border: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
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
            bg: rgb(0x0E111A),
            sidebar: rgb(0x131724),
            surface: rgb(0x1A2030),
            border: rgb(0x283148),
            text: rgb(0xEEF2FF),
            muted: rgb(0x9BA6C1),
            accent: rgb(0x7B9BFF),
            accent_soft: rgb(0x212D4F),
            danger: rgb(0xF87171),
            warn: rgb(0xF7BA5B),
            ok: rgb(0x34D399),
        }
    } else {
        Palette {
            bg: rgb(0xF7F8FC),
            sidebar: rgb(0xEEF1F8),
            surface: rgb(0xFFFFFF),
            border: rgb(0xD8DFEE),
            text: rgb(0x162044),
            muted: rgb(0x55607A),
            accent: rgb(0x293F7A),
            accent_soft: rgb(0xE6ECFA),
            danger: rgb(0xDC2626),
            warn: rgb(0xB45309),
            ok: rgb(0x059669),
        }
    }
}
