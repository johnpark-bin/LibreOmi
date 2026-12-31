#![allow(dead_code)]
//! 메뉴 막대(`NSStatusItem`) 실시간 표시·팝업 메뉴(`NSMenu`)·위젯 URL 파싱(DT-61).
//! 전사 원문·제목·요약은 `WidgetSnapshot` 타입 레벨에서 배제된다.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject, NSObjectProtocol},
    sel,
};
use objc2_app_kit::{NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength};
use objc2_foundation::NSString;
use serde::Serialize;
use weft_core::settings::EgressPolicy;

use crate::i18n::{self, Lang};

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
    pub app_language: &'static str,
    pub queue: QueueCounts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenubarIconState {
    Idle,
    Recording,
    Paused,
}

/// 메뉴 막대(`NSMenu`) 및 `weft://` 위젯 딥링크가 전달하는 명령.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCommand {
    ToggleRecording,
    PauseResume,
    OpenMainWindow,
    OpenQueue,
    Quit,
}

/// `WeftWidget`에서 오는 `weft://` URL을 명령으로 해석한다.
pub fn parse_weft_url(url: &str) -> Option<MenuCommand> {
    let normalized = url.trim().trim_end_matches('/');
    match normalized {
        "weft://action/toggle-recording" => Some(MenuCommand::ToggleRecording),
        "weft://action/pause-resume" => Some(MenuCommand::PauseResume),
        "weft://open/queue" => Some(MenuCommand::OpenQueue),
        "weft://open/main" | "weft://" => Some(MenuCommand::OpenMainWindow),
        _ => None,
    }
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

struct MenuTargetIvars {
    queue: Arc<Mutex<VecDeque<MenuCommand>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WeftMenuTarget"]
    #[ivars = MenuTargetIvars]
    struct WeftMenuTarget;

    #[allow(unsafe_code)]
    unsafe impl NSObjectProtocol for WeftMenuTarget {}

    impl WeftMenuTarget {
        #[unsafe(method(toggleRecording:))]
        fn toggle_recording(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::ToggleRecording);
            }
        }

        #[unsafe(method(pauseResume:))]
        fn pause_resume(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::PauseResume);
            }
        }

        #[unsafe(method(openMain:))]
        fn open_main(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::OpenMainWindow);
            }
        }

        #[unsafe(method(openQueue:))]
        fn open_queue(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::OpenQueue);
            }
        }

        #[unsafe(method(quitApp:))]
        fn quit_app(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::Quit);
            }
        }
    }
);

/// AppKit 메인 스레드 전용 실제 메뉴 막대 상주 아이템(`NSStatusItem` + `NSMenu`).
pub struct StatusBarItem {
    item: Retained<NSStatusItem>,
    _target: Retained<WeftMenuTarget>,
    toggle_item: Retained<NSMenuItem>,
    pause_item: Retained<NSMenuItem>,
    open_item: Retained<NSMenuItem>,
    queue_item: Retained<NSMenuItem>,
    quit_item: Retained<NSMenuItem>,
    queue: Arc<Mutex<VecDeque<MenuCommand>>>,
}

impl StatusBarItem {
    pub fn install(lang: Lang) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let target = WeftMenuTarget::alloc(mtm).set_ivars(MenuTargetIvars {
            queue: queue.clone(),
        });
        // SAFETY: MainThreadOnly NSObject subclass 기본 초기화.
        #[allow(unsafe_code)]
        let target: Retained<WeftMenuTarget> = unsafe { msg_send![super(target), init] };

        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(NSVariableStatusItemLength);
        if let Some(btn) = item.button(mtm) {
            btn.setTitle(&NSString::from_str("Weft"));
        }

        let menu = NSMenu::new(mtm);
        let make_item = |title: &str, action: objc2::runtime::Sel| -> Retained<NSMenuItem> {
            // SAFETY: 셀렉터는 WeftMenuTarget에 정의된 유효 메서드다.
            #[allow(unsafe_code)]
            let mi = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(title),
                    Some(action),
                    &NSString::from_str(""),
                )
            };
            // SAFETY: target은 StatusBarItem이 소유하며 NSMenuItem보다 오래 유지된다.
            #[allow(unsafe_code)]
            unsafe {
                let target_obj: &AnyObject = target.as_ref();
                mi.setTarget(Some(target_obj));
            }
            mi
        };

        let toggle_item = make_item(
            i18n::tr(lang, "녹음 시작", "Start Recording"),
            sel!(toggleRecording:),
        );
        let pause_item = make_item(i18n::tr(lang, "일시정지", "Pause"), sel!(pauseResume:));
        let open_item = make_item(i18n::tr(lang, "Weft 열기", "Open Weft"), sel!(openMain:));
        let queue_item = make_item(
            i18n::tr(lang, "대기열 보기", "Show Queue"),
            sel!(openQueue:),
        );
        let quit_item = make_item(i18n::tr(lang, "Weft 종료", "Quit Weft"), sel!(quitApp:));

        menu.addItem(&toggle_item);
        menu.addItem(&pause_item);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&open_item);
        menu.addItem(&queue_item);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&quit_item);
        item.setMenu(Some(&menu));

        Some(Self {
            item,
            _target: target,
            toggle_item,
            pause_item,
            open_item,
            queue_item,
            quit_item,
            queue,
        })
    }

    pub fn update(&self, lang: Lang, recording: bool, paused: bool, elapsed_seconds: u64) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let label = menubar_title(recording, paused, elapsed_seconds);
        if let Some(btn) = self.item.button(mtm) {
            btn.setTitle(&NSString::from_str(&label));
        }
        self.toggle_item.setTitle(&NSString::from_str(if recording {
            i18n::tr(lang, "녹음 중지", "Stop Recording")
        } else {
            i18n::tr(lang, "녹음 시작", "Start Recording")
        }));
        self.pause_item.setTitle(&NSString::from_str(if paused {
            i18n::tr(lang, "재개", "Resume")
        } else {
            i18n::tr(lang, "일시정지", "Pause")
        }));
        self.open_item.setTitle(&NSString::from_str(i18n::tr(
            lang,
            "Weft 열기",
            "Open Weft",
        )));
        self.queue_item.setTitle(&NSString::from_str(i18n::tr(
            lang,
            "대기열 보기",
            "Show Queue",
        )));
        self.quit_item.setTitle(&NSString::from_str(i18n::tr(
            lang,
            "Weft 종료",
            "Quit Weft",
        )));
    }

    pub fn drain_commands(&self) -> Vec<MenuCommand> {
        let mut out = Vec::new();
        if let Ok(mut q) = self.queue.lock() {
            while let Some(cmd) = q.pop_front() {
                out.push(cmd);
            }
        }
        out
    }
}

impl WidgetSnapshot {
    pub fn from_state(
        recording: bool,
        paused: bool,
        elapsed_seconds: u64,
        policy: EgressPolicy,
        input_source: &'static str,
        app_language: Lang,
        queue: QueueCounts,
    ) -> Self {
        let egress_policy = match policy {
            EgressPolicy::Standard => "standard",
            EgressPolicy::PrivateOnly => "private_only",
            EgressPolicy::DeviceOnly => "device_only",
        };
        let app_language = match app_language {
            Lang::Ko => "ko",
            Lang::En => "en",
        };
        Self {
            recording,
            paused,
            elapsed_seconds,
            egress_policy,
            input_source,
            app_language,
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
            Lang::Ko,
            QueueCounts {
                active: 1,
                queued: 2,
                held: 0,
            },
        );
        let json = serde_json::to_string(&snap).unwrap();
        assert!(json.contains("\"device_only\""));
        assert!(json.contains("\"app_language\":\"ko\""));
        assert!(!json.contains("transcript"));
        assert!(!json.contains("title"));
        assert!(!json.contains("summary"));
        assert_eq!(menubar_title(true, false, 65), "Weft ● 01:05");
        assert_eq!(menubar_title(true, true, 65), "Weft ⏸ 01:05");
        assert_eq!(menubar_title(false, false, 0), "Weft");
    }

    #[test]
    fn parses_widget_deep_links() {
        assert_eq!(
            parse_weft_url("weft://action/toggle-recording"),
            Some(MenuCommand::ToggleRecording)
        );
        assert_eq!(
            parse_weft_url("weft://open/queue/"),
            Some(MenuCommand::OpenQueue)
        );
        assert_eq!(
            parse_weft_url("weft://open/main"),
            Some(MenuCommand::OpenMainWindow)
        );
        assert_eq!(parse_weft_url("weft://unknown"), None);
    }
}
