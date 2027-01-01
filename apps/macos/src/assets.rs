//! 바이너리 내장 Lucide SVG 아이콘(`apps/macos/assets/icons/`).
//! Android(`docs/11-ui-guide.md` §7)와 동일한 24×24 stroke-2 Lucide 아이콘 체계를 공유한다.

use std::borrow::Cow;

use gpui::{AssetSource, Result, Rgba, SharedString, Styled, px, svg};

const ICONS: &[(&str, &[u8])] = &[
    (
        "icons/arrow-down.svg",
        include_bytes!("../assets/icons/arrow-down.svg"),
    ),
    (
        "icons/arrow-up.svg",
        include_bytes!("../assets/icons/arrow-up.svg"),
    ),
    (
        "icons/audio-lines.svg",
        include_bytes!("../assets/icons/audio-lines.svg"),
    ),
    (
        "icons/bluetooth.svg",
        include_bytes!("../assets/icons/bluetooth.svg"),
    ),
    (
        "icons/bookmark.svg",
        include_bytes!("../assets/icons/bookmark.svg"),
    ),
    ("icons/box.svg", include_bytes!("../assets/icons/box.svg")),
    (
        "icons/calendar.svg",
        include_bytes!("../assets/icons/calendar.svg"),
    ),
    (
        "icons/check.svg",
        include_bytes!("../assets/icons/check.svg"),
    ),
    (
        "icons/circle-check.svg",
        include_bytes!("../assets/icons/circle-check.svg"),
    ),
    (
        "icons/circle-stop.svg",
        include_bytes!("../assets/icons/circle-stop.svg"),
    ),
    (
        "icons/cloud.svg",
        include_bytes!("../assets/icons/cloud.svg"),
    ),
    ("icons/copy.svg", include_bytes!("../assets/icons/copy.svg")),
    (
        "icons/download.svg",
        include_bytes!("../assets/icons/download.svg"),
    ),
    (
        "icons/eye-off.svg",
        include_bytes!("../assets/icons/eye-off.svg"),
    ),
    (
        "icons/file-text.svg",
        include_bytes!("../assets/icons/file-text.svg"),
    ),
    ("icons/flag.svg", include_bytes!("../assets/icons/flag.svg")),
    (
        "icons/folder-open.svg",
        include_bytes!("../assets/icons/folder-open.svg"),
    ),
    (
        "icons/headphones.svg",
        include_bytes!("../assets/icons/headphones.svg"),
    ),
    (
        "icons/history.svg",
        include_bytes!("../assets/icons/history.svg"),
    ),
    (
        "icons/hourglass.svg",
        include_bytes!("../assets/icons/hourglass.svg"),
    ),
    ("icons/info.svg", include_bytes!("../assets/icons/info.svg")),
    (
        "icons/lightbulb.svg",
        include_bytes!("../assets/icons/lightbulb.svg"),
    ),
    (
        "icons/list-checks.svg",
        include_bytes!("../assets/icons/list-checks.svg"),
    ),
    (
        "icons/message-circle.svg",
        include_bytes!("../assets/icons/message-circle.svg"),
    ),
    (
        "icons/mic-off.svg",
        include_bytes!("../assets/icons/mic-off.svg"),
    ),
    ("icons/mic.svg", include_bytes!("../assets/icons/mic.svg")),
    (
        "icons/monitor.svg",
        include_bytes!("../assets/icons/monitor.svg"),
    ),
    (
        "icons/panel-left-close.svg",
        include_bytes!("../assets/icons/panel-left-close.svg"),
    ),
    (
        "icons/panel-left-open.svg",
        include_bytes!("../assets/icons/panel-left-open.svg"),
    ),
    (
        "icons/pause.svg",
        include_bytes!("../assets/icons/pause.svg"),
    ),
    (
        "icons/pencil.svg",
        include_bytes!("../assets/icons/pencil.svg"),
    ),
    ("icons/pin.svg", include_bytes!("../assets/icons/pin.svg")),
    ("icons/play.svg", include_bytes!("../assets/icons/play.svg")),
    ("icons/plug.svg", include_bytes!("../assets/icons/plug.svg")),
    ("icons/plus.svg", include_bytes!("../assets/icons/plus.svg")),
    (
        "icons/refresh-cw.svg",
        include_bytes!("../assets/icons/refresh-cw.svg"),
    ),
    (
        "icons/scissors.svg",
        include_bytes!("../assets/icons/scissors.svg"),
    ),
    (
        "icons/search.svg",
        include_bytes!("../assets/icons/search.svg"),
    ),
    (
        "icons/server.svg",
        include_bytes!("../assets/icons/server.svg"),
    ),
    (
        "icons/settings.svg",
        include_bytes!("../assets/icons/settings.svg"),
    ),
    (
        "icons/shield-check.svg",
        include_bytes!("../assets/icons/shield-check.svg"),
    ),
    (
        "icons/sliders-horizontal.svg",
        include_bytes!("../assets/icons/sliders-horizontal.svg"),
    ),
    (
        "icons/square.svg",
        include_bytes!("../assets/icons/square.svg"),
    ),
    (
        "icons/trash.svg",
        include_bytes!("../assets/icons/trash.svg"),
    ),
    (
        "icons/users.svg",
        include_bytes!("../assets/icons/users.svg"),
    ),
    (
        "icons/weft-mark.svg",
        include_bytes!("../assets/icons/weft-mark.svg"),
    ),
    ("icons/x.svg", include_bytes!("../assets/icons/x.svg")),
];

pub struct EmbeddedAssets;

impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

/// 지정한 이름의 Lucide 아이콘 SVG 요소를 반환한다(색상·크기 일관화).
pub fn icon(name: &'static str, size_px: f32, color: Rgba) -> impl gpui::IntoElement {
    svg()
        .path(name)
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(color)
}
