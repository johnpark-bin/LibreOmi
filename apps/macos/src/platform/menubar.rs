#![allow(dead_code)]
//! 메뉴 막대(`NSStatusItem`) 실시간 표시 및 위젯 상태 스냅샷 변환(DT-61).
//! 전사 원문·제목·요약은 `WidgetSnapshot` 타입 레벨에서 배제된다.

use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{NSStatusBar, NSStatusItem, NSVariableStatusItemLength};
use objc2_foundation::NSString;
use serde::Serialize;
use weft_core::settings::EgressPolicy;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct QueueCounts {
    pub active: u32,
    pub queued: u32,
    pub held: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WidgetSnapshot {
    pub recording: bool,
    pub paused: bool,
    pub elapsed_seconds: u64,
    pub egress_policy: &'static str,
    pub input_source: &'static str,
    pub queue: QueueCounts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenubarIconState {
    Idle,
    Recording,
    Paused,
}

pub fn menubar_icon_state(recording: bool, paused: bool) -> MenubarIconState {
    if paused {
        MenubarIconState::Paused
    } else if recording {
        MenubarIconState::Recording
    } else {
        MenubarIconState::Idle
    }
}

pub fn menubar_title(recording: bool, paused: bool, elapsed_seconds: u64) -> String {
    if !recording {
        return "Weft".into();
    }
    let m = elapsed_seconds / 60;
    let s = elapsed_seconds % 60;
    if paused {
        format!("Weft ⏸ {m:02}:{s:02}")
    } else {
        format!("Weft ● {m:02}:{s:02}")
    }
}

/// AppKit 메인 스레드 전용 실제 메뉴 막대 상주 아이템(`NSStatusItem`).
pub struct StatusBarItem {
    item: Retained<NSStatusItem>,
}

impl StatusBarItem {
    pub fn install() -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(NSVariableStatusItemLength);
        if let Some(btn) = item.button(mtm) {
            btn.setTitle(&NSString::from_str("Weft"));
        }
        Some(Self { item })
    }

    pub fn update(&self, recording: bool, paused: bool, elapsed_seconds: u64) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let label = menubar_title(recording, paused, elapsed_seconds);
        if let Some(btn) = self.item.button(mtm) {
            btn.setTitle(&NSString::from_str(&label));
        }
    }
}

impl WidgetSnapshot {
    pub fn from_state(
        recording: bool,
        paused: bool,
        elapsed_seconds: u64,
        policy: EgressPolicy,
        input_source: &'static str,
        queue: QueueCounts,
    ) -> Self {
        let egress_policy = match policy {
            EgressPolicy::Standard => "standard",
            EgressPolicy::PrivateOnly => "private_only",
            EgressPolicy::DeviceOnly => "device_only",
        };
        Self {
            recording,
            paused,
            elapsed_seconds,
            egress_policy,
            input_source,
            queue,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_snapshot_contains_no_sensitive_text_fields() {
        let snap = WidgetSnapshot::from_state(
            true,
            false,
            125,
            EgressPolicy::DeviceOnly,
            "mic",
            QueueCounts {
                active: 1,
                queued: 2,
                held: 0,
            },
        );
        let json = serde_json::to_string(&snap).unwrap();
        assert!(json.contains("\"device_only\""));
        assert!(!json.contains("transcript"));
        assert!(!json.contains("title"));
        assert!(!json.contains("summary"));
        assert_eq!(menubar_title(true, false, 65), "Weft ● 01:05");
        assert_eq!(menubar_title(true, true, 65), "Weft ⏸ 01:05");
        assert_eq!(menubar_title(false, false, 0), "Weft");
    }
}
