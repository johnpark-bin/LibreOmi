//! App Group 공유 컨테이너 `widget_state.json` 원자적 쓰기(DT-61/DT-62).
//! 민감 텍스트(전사 원문, 제목, 요약, 캘린더 일정)는 `WidgetSnapshot` 타입 레벨에서 배제된다.

use std::{
    fs,
    path::{Path, PathBuf},
};

use super::menubar::WidgetSnapshot;

pub fn widget_state_path(app_data_dir: &Path) -> PathBuf {
    if let Some(home) = std::env::var_os("HOME") {
        let group = PathBuf::from(home).join("Library/Group Containers/group.org.weft.app");
        if group.exists() {
            return group.join("widget_state.json");
        }
    }
    app_data_dir.join("widget_state.json")
}

pub fn write_widget_snapshot(path: &Path, snapshot: &WidgetSnapshot) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("widget mkdir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(snapshot).map_err(|e| format!("widget json: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("widget write: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("widget rename: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::menubar::QueueCounts;
    use weft_core::settings::EgressPolicy;

    #[test]
    fn writes_widget_snapshot_atomically_without_sensitive_fields() {
        let dir = std::env::temp_dir().join(format!("weft-widget-{}", std::process::id()));
        let path = dir.join("widget_state.json");
        let snap = WidgetSnapshot::from_state(
            true,
            false,
            42,
            EgressPolicy::PrivateOnly,
            "mic_and_system",
            crate::i18n::Lang::En,
            QueueCounts {
                active: 1,
                queued: 0,
                held: 0,
            },
        );
        write_widget_snapshot(&path, &snap).unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("\"private_only\""));
        assert!(content.contains("\"input_source\": \"mic_and_system\""));
        for forbidden in [
            "transcript",
            "title",
            "summary",
            "calendar",
            "event",
            "serial",
            "address",
            "device_id",
            "device_name",
            "mac",
            "token",
            "secret",
        ] {
            assert!(
                !content.contains(forbidden),
                "unexpected sensitive field {forbidden} in {content}"
            );
        }
        // 알 수 없는 입력 소스는 파일 기록 시에도 유효한 기본 소스("mic")로 정규화된다.
        let invalid = WidgetSnapshot::from_state(
            false,
            false,
            0,
            EgressPolicy::Standard,
            "unknown_source",
            crate::i18n::Lang::Ko,
            QueueCounts::default(),
        );
        write_widget_snapshot(&path, &invalid).unwrap();
        let rewritten = fs::read_to_string(&path).unwrap();
        assert!(rewritten.contains("\"input_source\": \"mic\""));
        let _ = fs::remove_dir_all(&dir);
    }
}
