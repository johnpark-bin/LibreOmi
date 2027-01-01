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
    pub thumb: Rgba,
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
    pub today_ring: Rgba,
    pub cal_badge_muted: Rgba,
    pub search_match_bg: Rgba,
    pub on_search_match: Rgba,
    pub search_active_bg: Rgba,
    pub on_search_active: Rgba,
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
            thumb: rgb(0x45475A),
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
            today_ring: rgb(0xF9E2AF),
            cal_badge_muted: rgb(0x313244),
            search_match_bg: rgb(0x4A3E1D),
            on_search_match: rgb(0xF9E2AF),
            search_active_bg: rgb(0xF9E2AF),
            on_search_active: rgb(0x11111B),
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
            thumb: rgb(0xFFFFFF),
            border: rgb(0xCCD0DA),
            text: rgb(0x4C4F69),
            muted: rgb(0x5C5F77),
            subtle: rgb(0x55586E),
            accent: rgb(0x7227D6),
            on_accent: rgb(0xFFFFFF),
            accent_soft: rgb(0xE8DCF9),
            on_accent_soft: rgb(0x5C1CB8),
            recording: rgb(0xD20F39),
            on_recording: rgb(0xFFFFFF),
            danger: rgb(0xB80D32),
            warn: rgb(0x805000),
            today_ring: rgb(0xB46B00),
            cal_badge_muted: rgb(0xDCE0E8),
            search_match_bg: rgb(0xF6E1A8),
            on_search_match: rgb(0x4C4F69),
            search_active_bg: rgb(0xF2BF49),
            on_search_active: rgb(0x1E1E2E),
            ok: rgb(0x266B1A),
            on_ok: rgb(0xFFFFFF),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel_luminance(c: Rgba) -> f64 {
        fn ch(v: f32) -> f64 {
            let v = f64::from(v);
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
    }

    fn contrast(fg: Rgba, bg: Rgba) -> f64 {
        let (l1, l2) = (rel_luminance(fg), rel_luminance(bg));
        (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
    }

    #[test]
    fn latte_and_mocha_semantic_pairs_meet_wcag_aa() {
        for (name, p) in [
            ("Mocha", palette(WindowAppearance::Dark)),
            ("Latte", palette(WindowAppearance::Light)),
        ] {
            let pairs = [
                ("text/bg", p.text, p.bg),
                ("text/surface", p.text, p.surface),
                ("text/thumb", p.text, p.thumb),
                ("muted/bg", p.muted, p.bg),
                ("muted/thumb", p.muted, p.thumb),
                ("muted/sidebar", p.muted, p.sidebar),
                ("muted/elevated", p.muted, p.elevated),
                ("subtle/bg", p.subtle, p.bg),
                ("subtle/sidebar", p.subtle, p.sidebar),
                ("subtle/elevated", p.subtle, p.elevated),
                ("on_accent/accent", p.on_accent, p.accent),
                (
                    "on_accent_soft/accent_soft",
                    p.on_accent_soft,
                    p.accent_soft,
                ),
                ("on_recording/recording", p.on_recording, p.recording),
                ("on_ok/ok", p.on_ok, p.ok),
                ("danger/surface", p.danger, p.surface),
                ("warn/surface", p.warn, p.surface),
                ("warn/elevated", p.warn, p.elevated),
                ("ok/surface", p.ok, p.surface),
                ("warn/accent_soft", p.warn, p.accent_soft),
                ("subtle/surface", p.subtle, p.surface),
                ("muted/cal_badge_muted", p.muted, p.cal_badge_muted),
                (
                    "on_search_match/search_match_bg",
                    p.on_search_match,
                    p.search_match_bg,
                ),
                (
                    "on_search_active/search_active_bg",
                    p.on_search_active,
                    p.search_active_bg,
                ),
            ];
            for (label, fg, bg) in pairs {
                let ratio = contrast(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "{name} {label} contrast {ratio:.2}:1 is below WCAG AA 4.5:1"
                );
            }
            for (label, fg, bg) in [
                ("today_ring/surface", p.today_ring, p.surface),
                ("today_ring/bg", p.today_ring, p.bg),
                ("today_ring/accent_soft", p.today_ring, p.accent_soft),
            ] {
                let ratio = contrast(fg, bg);
                assert!(
                    ratio >= 3.0,
                    "{name} {label} contrast {ratio:.2}:1 is below WCAG non-text 3.0:1"
                );
            }
        }
    }
}
