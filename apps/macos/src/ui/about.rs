//! Weft 정보(About) 페이지 및 빌드 메타데이터 표시(DD-17, DAC-20).

use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};

use crate::{
    assets,
    i18n::{Key, Lang, t},
    platform::window,
    theme::Palette,
};

#[derive(Debug, Clone)]
pub struct BuildInfo {
    pub version: &'static str,
    pub build_code: &'static str,
    pub build_commit: &'static str,
    pub build_date: &'static str,
    pub bundle_id: &'static str,
    pub build_type: &'static str,
    pub macos_version: String,
    pub arch: &'static str,
}

impl BuildInfo {
    pub fn current() -> Self {
        let build_type = env!("WEFT_BUILD_KIND");
        let bundle_id = if build_type == "release" {
            "org.weft.app"
        } else {
            "org.weft.app.next"
        };
        Self {
            version: env!("WEFT_VERSION"),
            build_code: env!("WEFT_BUILD_CODE"),
            build_commit: env!("WEFT_BUILD_COMMIT"),
            build_date: env!("WEFT_BUILD_DATE"),
            bundle_id,
            build_type,
            macos_version: window::macos_version(),
            arch: window::cpu_arch(),
        }
    }

    pub fn format_copyable(&self) -> String {
        let commit = if self.build_commit.is_empty() {
            "-"
        } else {
            self.build_commit
        };
        let date = if self.build_date.is_empty() {
            "-"
        } else {
            self.build_date
        };
        format!(
            "Weft {} ({})\nCommit: {}\nDate: {}\nBundle ID: {} ({})\nmacOS: {} ({})",
            self.version,
            self.build_code,
            commit,
            date,
            self.bundle_id,
            self.build_type,
            self.macos_version,
            self.arch,
        )
    }
}

pub fn render_about(
    info: &BuildInfo,
    lang: Lang,
    p: Palette,
    copied: bool,
    on_copy: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    let tr = |k: Key| t(lang, k);
    let rows = [
        (tr(Key::AboutVersion), info.version.to_owned()),
        (tr(Key::AboutBuildCode), info.build_code.to_owned()),
        (
            tr(Key::AboutBuildCommit),
            if info.build_commit.is_empty() {
                "-".into()
            } else {
                info.build_commit.to_owned()
            },
        ),
        (
            tr(Key::AboutBuildDate),
            if info.build_date.is_empty() {
                "-".into()
            } else {
                info.build_date.to_owned()
            },
        ),
        (tr(Key::AboutBundleId), info.bundle_id.to_owned()),
        (tr(Key::AboutBuildType), info.build_type.to_owned()),
        (tr(Key::AboutOsVersion), info.macos_version.clone()),
        (tr(Key::AboutArch), info.arch.to_owned()),
    ];

    let mut table = div()
        .flex()
        .flex_col()
        .w_full()
        .overflow_hidden()
        .rounded(px(12.))
        .border_1()
        .border_color(p.border)
        .bg(p.surface);
    let last_idx = rows.len().saturating_sub(1);
    for (idx, (label, value)) in rows.into_iter().enumerate() {
        let mut row = div().flex().justify_between().px(px(16.)).py(px(10.));
        if idx < last_idx {
            row = row.border_b_1().border_color(p.border);
        }
        table = table.child(
            row.child(div().text_sm().text_color(p.muted).child(label))
                .child(div().text_sm().text_color(p.text).child(value)),
        );
    }

    let copy_btn = div()
        .id("about-copy-btn")
        .px(px(14.))
        .py(px(8.))
        .rounded(px(8.))
        .bg(p.accent)
        .text_color(p.on_accent)
        .text_sm()
        .on_click(move |_, _, cx| {
            on_copy(cx);
        })
        .child(if copied {
            tr(Key::AboutCopied)
        } else {
            tr(Key::AboutCopyInfo)
        });

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .max_w(px(640.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(assets::icon("icons/info.svg", 20., p.accent))
                        .child(
                            div()
                                .text_xl()
                                .text_color(p.text)
                                .child(tr(Key::AboutTitle)),
                        ),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr(Key::AboutSubtitle)),
                ),
        )
        .child(table)
        .child(div().flex().gap(px(10.)).child(copy_btn))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(14.))
                .rounded(px(10.))
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .child(
                    div()
                        .text_sm()
                        .text_color(p.text)
                        .child(tr(Key::AboutLicenses)),
                )
                .child(div().text_xs().text_color(p.muted).child(
                    "Weft — MIT License (forked from kbdevs/omibutfree, MIT)\n\
                     GPUI — Apache-2.0 | Telegram TinyASR — Apache-2.0 | Lucide — ISC | jiff — MIT OR Apache-2.0\n\
                     Optional local models: Cohere Transcribe 2 (Apache-2.0) | Whisper large-v3-turbo (MIT) | Gemma 4 (Apache-2.0)",
                )),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copyable_build_info_contains_all_required_fields() {
        let info = BuildInfo {
            version: "0.1.0",
            build_code: "1",
            build_commit: "abc12345",
            build_date: "2026-12-31",
            bundle_id: "org.weft.app.next",
            build_type: "dev",
            macos_version: "27.3.1".into(),
            arch: "arm64",
        };
        let text = info.format_copyable();
        assert!(text.contains("Weft 0.1.0 (1)"));
        assert!(text.contains("abc12345"));
        assert!(text.contains("2026-12-31"));
        assert!(text.contains("org.weft.app.next (dev)"));
        assert!(text.contains("27.3.1 (arm64)"));
    }
}
