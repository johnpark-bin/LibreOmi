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
                queued: 2,
                held: 1,
                progress_pct: Some(150),
                eta_seconds: Some(125),
            },
        );
        write_widget_snapshot(&path, &snap).unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("\"private_only\""));
        assert!(content.contains("\"input_source\": \"mic_and_system\""));
        assert!(content.contains("\"progress_pct\": 100"));
        assert!(content.contains("\"eta_seconds\": 125"));
        let decoded: WidgetSnapshot = serde_json::from_str(&content).unwrap();
        assert_eq!(decoded.queue.progress_pct, Some(100));
        assert_eq!(decoded.queue.eta_seconds, Some(125));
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
            "api_key",
        ] {
            assert!(
                !content.contains(forbidden),
                "unexpected sensitive field {forbidden} in {content}"
            );
        }
        // 구버전 JSON 파일(progress_pct·eta_seconds 누락)도 하위 호환 역직렬화된다.
        let legacy = r#"{
            "recording": false,
            "paused": false,
            "elapsed_seconds": 0,
            "egress_policy": "standard",
            "input_source": "omi_ble",
            "app_language": "ko",
            "queue": { "active": 0, "queued": 3, "held": 1 }
        }"#;
        fs::write(&path, legacy).unwrap();
        let legacy_decoded: WidgetSnapshot =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(legacy_decoded.queue.queued, 3);
        assert_eq!(legacy_decoded.queue.held, 1);
        assert_eq!(legacy_decoded.queue.progress_pct, None);
        assert_eq!(legacy_decoded.queue.eta_seconds, None);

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
        assert!(!rewritten.contains("progress_pct"));
        assert!(!rewritten.contains("eta_seconds"));
        let _ = fs::remove_dir_all(&dir);
    }
}
