#![allow(dead_code)]
//! 메뉴 막대(`NSStatusItem`) 실시간 표시·팝업 메뉴(`NSMenu`)·위젯 URL 파싱(DT-61).
//! 전사 원문·제목·요약은 `WidgetSnapshot` 타입 레벨에서 배제된다.

use std::{
    borrow::Cow,
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject, NSObjectProtocol},
    sel,
};
use objc2_app_kit::{
    NSControlStateValueOff, NSControlStateValueOn, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength,
};
use objc2_foundation::NSString;
use serde::{Deserialize, Serialize};
use weft_core::{engine::QueueProgress, settings::EgressPolicy};

use crate::{
    i18n::{self, Lang},
    platform::system_audio::CaptureMode,
    prefs,
};

pub const MENU_CAPTURE_MODES: [CaptureMode; 4] = [
    CaptureMode::MicOnly,
    CaptureMode::SystemOnly,
    CaptureMode::MicAndSystem,
    CaptureMode::OmiBle,
];

pub fn source_menu_label(lang: Lang, mode: CaptureMode) -> &'static str {
    match mode {
        CaptureMode::MicOnly => i18n::tr(lang, "마이크", "Microphone"),
        CaptureMode::SystemOnly => i18n::tr(lang, "시스템 소리", "System Audio"),
        CaptureMode::MicAndSystem => i18n::tr(lang, "마이크+시스템", "Mic + System"),
        CaptureMode::OmiBle => i18n::tr(lang, "Omi BLE", "Omi BLE"),
    }
}

pub fn start_with_source_label(lang: Lang, mode: CaptureMode) -> &'static str {
    match mode {
        CaptureMode::MicOnly => i18n::tr(lang, "마이크로 녹음 시작", "Start with Microphone"),
        CaptureMode::SystemOnly => {
            i18n::tr(lang, "시스템 소리로 녹음 시작", "Start with System Audio")
        }
        CaptureMode::MicAndSystem => i18n::tr(
            lang,
            "마이크+시스템으로 녹음 시작",
            "Start with Mic + System",
        ),
        CaptureMode::OmiBle => i18n::tr(lang, "Omi BLE로 녹음 시작", "Start with Omi BLE"),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueCounts {
    pub active: u32,
    pub queued: u32,
    pub held: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_pct: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_seconds: Option<u64>,
}

impl QueueCounts {
    /// 진행률을 0–100으로 클램프하고 0초 ETA는 `None`으로 정규화한다.
    pub fn normalized(self) -> Self {
        Self {
            active: self.active,
            queued: self.queued,
            held: self.held,
            progress_pct: self.progress_pct.map(|p| p.min(100)),
            eta_seconds: self.eta_seconds.filter(|&s| s > 0),
        }
    }

    /// 코어 `QueueProgress`에서 비민감 건수·진행률(0–100)·ETA(초)만 추출한다.
    pub fn from_progress(qp: &QueueProgress) -> Self {
        let progress_pct = qp
            .progress
            .filter(|v| v.is_finite())
            .map(|v| (v.clamp(0.0, 1.0) * 100.0).round() as u8);
        let eta_seconds = qp
            .eta_ms
            .filter(|&ms| ms > 0)
            .map(|ms| (ms as u64).div_ceil(1_000));
        Self {
            active: qp.active,
            queued: qp.queued,
            held: qp.held,
            progress_pct,
            eta_seconds,
        }
        .normalized()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetSnapshot {
    pub recording: bool,
    pub paused: bool,
    pub elapsed_seconds: u64,
    pub egress_policy: Cow<'static, str>,
    pub input_source: Cow<'static, str>,
    pub app_language: Cow<'static, str>,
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
    SetInputSource(CaptureMode),
    StartRecordingWithSource(CaptureMode),
    OpenMainWindow,
    OpenQueue,
    Quit,
}

/// `WeftWidget`에서 오는 `weft://` URL을 명령으로 해석한다.
/// 제어 문자, 프래그먼트, 알 수 없는 쿼리 키, 중복 파라미터, 허용되지 않은 소스 값은 거부한다.
pub fn parse_weft_url(url: &str) -> Option<MenuCommand> {
    if url.chars().any(|c| c.is_control()) {
        return None;
    }
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let scheme_len = "weft://".len();
    if trimmed.len() < scheme_len || !trimmed[..scheme_len].eq_ignore_ascii_case("weft://") {
        return None;
    }
    let rest = &trimmed[scheme_len..];
    if rest.contains('#') {
        return None;
    }
    let (path_raw, query_opt) = match rest.split_once('?') {
        Some((p, q)) => {
            if q.contains('?') {
                return None;
            }
            (p, Some(q))
        }
        None => (rest, None),
    };
    let path = path_raw.trim_end_matches('/').to_ascii_lowercase();

    if let Some(query) = query_opt {
        if path != "action/start-recording" || query.is_empty() {
            return None;
        }
        if query.contains('&') || query.contains(';') {
            return None;
        }
        let (key, val) = query.split_once('=')?;
        if key != "source" || val.is_empty() {
            return None;
        }
        return prefs::parse_widget_input_source(val).map(MenuCommand::StartRecordingWithSource);
    }

    match path.as_str() {
        "action/toggle-recording" => Some(MenuCommand::ToggleRecording),
        "action/pause-resume" => Some(MenuCommand::PauseResume),
        "open/queue" => Some(MenuCommand::OpenQueue),
        "open/main" | "" => Some(MenuCommand::OpenMainWindow),
        _ => {
            let src = path.strip_prefix("action/set-source/")?;
            if src.contains('/') || src.is_empty() {
                return None;
            }
            prefs::parse_widget_input_source(src).map(MenuCommand::SetInputSource)
        }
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

        #[unsafe(method(selectSourceMic:))]
        fn select_source_mic(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::SetInputSource(CaptureMode::MicOnly));
            }
        }

        #[unsafe(method(selectSourceSystem:))]
        fn select_source_system(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::SetInputSource(CaptureMode::SystemOnly));
            }
        }

        #[unsafe(method(selectSourceMicAndSystem:))]
        fn select_source_mic_and_system(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::SetInputSource(CaptureMode::MicAndSystem));
            }
        }

        #[unsafe(method(selectSourceOmiBle:))]
        fn select_source_omi_ble(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::SetInputSource(CaptureMode::OmiBle));
            }
        }

        #[unsafe(method(startSourceMic:))]
        fn start_source_mic(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::StartRecordingWithSource(CaptureMode::MicOnly));
            }
        }

        #[unsafe(method(startSourceSystem:))]
        fn start_source_system(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::StartRecordingWithSource(
                    CaptureMode::SystemOnly,
                ));
            }
        }

        #[unsafe(method(startSourceMicAndSystem:))]
        fn start_source_mic_and_system(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::StartRecordingWithSource(
                    CaptureMode::MicAndSystem,
                ));
            }
        }

        #[unsafe(method(startSourceOmiBle:))]
        fn start_source_omi_ble(&self, _sender: Option<&AnyObject>) {
            if let Ok(mut q) = self.ivars().queue.lock() {
                q.push_back(MenuCommand::StartRecordingWithSource(CaptureMode::OmiBle));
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
    source_menu_item: Retained<NSMenuItem>,
    source_select_items: Vec<(CaptureMode, Retained<NSMenuItem>)>,
    source_start_items: Vec<(CaptureMode, Retained<NSMenuItem>)>,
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
            i18n::tr(
                lang,
                "선택한 소스로 녹음 시작",
                "Start Recording with Selected Source",
            ),
            sel!(toggleRecording:),
        );
        let pause_item = make_item(i18n::tr(lang, "일시정지", "Pause"), sel!(pauseResume:));

        let source_menu_item = {
            // SAFETY: 서브메뉴 컨테이너 항목으로 셀렉터가 없다.
            #[allow(unsafe_code)]
            unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(i18n::tr(lang, "입력 소스", "Input Source")),
                    None,
                    &NSString::from_str(""),
                )
            }
        };
        let source_submenu = NSMenu::new(mtm);
        let source_select_specs = [
            (CaptureMode::MicOnly, sel!(selectSourceMic:)),
            (CaptureMode::SystemOnly, sel!(selectSourceSystem:)),
            (CaptureMode::MicAndSystem, sel!(selectSourceMicAndSystem:)),
            (CaptureMode::OmiBle, sel!(selectSourceOmiBle:)),
        ];
        let mut source_select_items = Vec::with_capacity(source_select_specs.len());
        for (mode, action) in source_select_specs {
            let mi = make_item(source_menu_label(lang, mode), action);
            mi.setState(if mode == CaptureMode::MicOnly {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
            source_submenu.addItem(&mi);
            source_select_items.push((mode, mi));
        }
        source_submenu.addItem(&NSMenuItem::separatorItem(mtm));
        let source_start_specs = [
            (CaptureMode::MicOnly, sel!(startSourceMic:)),
            (CaptureMode::SystemOnly, sel!(startSourceSystem:)),
            (CaptureMode::MicAndSystem, sel!(startSourceMicAndSystem:)),
            (CaptureMode::OmiBle, sel!(startSourceOmiBle:)),
        ];
        let mut source_start_items = Vec::with_capacity(source_start_specs.len());
        for (mode, action) in source_start_specs {
            let mi = make_item(start_with_source_label(lang, mode), action);
            source_submenu.addItem(&mi);
            source_start_items.push((mode, mi));
        }
        source_menu_item.setSubmenu(Some(&source_submenu));

        let open_item = make_item(i18n::tr(lang, "Weft 열기", "Open Weft"), sel!(openMain:));
        let queue_item = make_item(
            i18n::tr(lang, "대기열 보기", "Show Queue"),
            sel!(openQueue:),
        );
        let quit_item = make_item(i18n::tr(lang, "Weft 종료", "Quit Weft"), sel!(quitApp:));

        menu.addItem(&toggle_item);
        menu.addItem(&pause_item);
        menu.addItem(&source_menu_item);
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
            source_menu_item,
            source_select_items,
            source_start_items,
            open_item,
            queue_item,
            quit_item,
            queue,
        })
    }

    pub fn update(
        &self,
        lang: Lang,
        recording: bool,
        paused: bool,
        elapsed_seconds: u64,
        selected_source: CaptureMode,
    ) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let label = menubar_title(recording, paused, elapsed_seconds);
        if let Some(btn) = self.item.button(mtm) {
            btn.setTitle(&NSString::from_str(&label));
        }
        let toggle_title = if recording {
            i18n::tr(lang, "녹음 중지", "Stop Recording").to_owned()
        } else {
            let src = source_menu_label(lang, selected_source);
            match lang {
                Lang::Ko => format!("선택한 소스로 녹음 시작 ({src})"),
                Lang::En => format!("Start with Selected ({src})"),
            }
        };
        self.toggle_item
            .setTitle(&NSString::from_str(&toggle_title));
        self.pause_item.setTitle(&NSString::from_str(if paused {
            i18n::tr(lang, "재개", "Resume")
        } else {
            i18n::tr(lang, "일시정지", "Pause")
        }));
        self.source_menu_item.setTitle(&NSString::from_str(i18n::tr(
            lang,
            "입력 소스",
            "Input Source",
        )));
        for (mode, mi) in &self.source_select_items {
            mi.setTitle(&NSString::from_str(source_menu_label(lang, *mode)));
            mi.setState(if *mode == selected_source {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
        }
        for (mode, mi) in &self.source_start_items {
            mi.setTitle(&NSString::from_str(start_with_source_label(lang, *mode)));
            mi.setEnabled(!recording);
        }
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
        input_source: &str,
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
        let input_source = prefs::capture_mode_to_key(prefs::normalize_widget_input_source(
            input_source,
            CaptureMode::MicOnly,
        ));
        Self {
            recording,
            paused,
            elapsed_seconds,
            egress_policy: Cow::Borrowed(egress_policy),
            input_source: Cow::Borrowed(input_source),
            app_language: Cow::Borrowed(app_language),
            queue: queue.normalized(),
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
                progress_pct: Some(42),
                eta_seconds: Some(180),
            },
        );
        let json = serde_json::to_string(&snap).unwrap();
        assert!(json.contains("\"device_only\""));
        assert!(json.contains("\"input_source\":\"mic\""));
        assert!(json.contains("\"app_language\":\"ko\""));
        assert!(json.contains("\"progress_pct\":42"));
        assert!(json.contains("\"eta_seconds\":180"));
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
                !json.contains(forbidden),
                "unexpected sensitive field {forbidden} in {json}"
            );
        }

        // 알 수 없는 소스는 항상 유효한 기본 소스("mic")로 정규화된다.
        let invalid = WidgetSnapshot::from_state(
            false,
            false,
            0,
            EgressPolicy::Standard,
            "phone_mic;evil",
            Lang::En,
            QueueCounts::default(),
        );
        assert_eq!(invalid.input_source, "mic");

        for expected in prefs::VALID_WIDGET_INPUT_SOURCES {
            let valid = WidgetSnapshot::from_state(
                false,
                false,
                0,
                EgressPolicy::Standard,
                expected,
                Lang::En,
                QueueCounts::default(),
            );
            assert_eq!(valid.input_source, expected);
        }

        assert_eq!(menubar_title(true, false, 65), "Weft ● 01:05");
        assert_eq!(menubar_title(true, true, 65), "Weft ⏸ 01:05");
        assert_eq!(menubar_title(false, false, 0), "Weft");
    }

    #[test]
    fn queue_counts_clamps_progress_and_preserves_legacy_json_compatibility() {
        let clamped = QueueCounts {
            active: 1,
            queued: 2,
            held: 1,
            progress_pct: Some(250),
            eta_seconds: Some(0),
        }
        .normalized();
        assert_eq!(clamped.progress_pct, Some(100));
        assert_eq!(clamped.eta_seconds, None);

        let qp_over = QueueProgress {
            active: 1,
            queued: 3,
            held: 2,
            progress: Some(1.4),
            eta_ms: Some(500),
            ..QueueProgress::default()
        };
        let from_over = QueueCounts::from_progress(&qp_over);
        assert_eq!(from_over.active, 1);
        assert_eq!(from_over.queued, 3);
        assert_eq!(from_over.held, 2);
        assert_eq!(from_over.progress_pct, Some(100));
        assert_eq!(from_over.eta_seconds, Some(1));

        let qp_neg_nan = QueueProgress {
            active: 1,
            queued: 0,
            held: 0,
            progress: Some(-0.5),
            eta_ms: Some(-20),
            ..QueueProgress::default()
        };
        assert_eq!(
            QueueCounts::from_progress(&qp_neg_nan),
            QueueCounts {
                active: 1,
                queued: 0,
                held: 0,
                progress_pct: Some(0),
                eta_seconds: None,
            }
        );

        let qp_nan = QueueProgress {
            active: 1,
            queued: 0,
            held: 0,
            progress: Some(f32::NAN),
            eta_ms: Some(0),
            ..QueueProgress::default()
        };
        assert_eq!(QueueCounts::from_progress(&qp_nan).progress_pct, None);
        assert_eq!(QueueCounts::from_progress(&qp_nan).eta_seconds, None);

        // None 선택 필드는 직렬화 시 생략되어 기존 스냅샷 형태와 동일하다.
        let idle = WidgetSnapshot::from_state(
            false,
            false,
            0,
            EgressPolicy::Standard,
            "mic",
            Lang::Ko,
            QueueCounts::default(),
        );
        let idle_json = serde_json::to_string(&idle).unwrap();
        assert!(!idle_json.contains("progress_pct"));
        assert!(!idle_json.contains("eta_seconds"));

        // progress_pct/eta_seconds 없는 구버전 JSON 역직렬화 하위 호환 확인
        let legacy_json = r#"{
            "recording": true,
            "paused": false,
            "elapsed_seconds": 33,
            "egress_policy": "private_only",
            "input_source": "system",
            "app_language": "en",
            "queue": { "active": 2, "queued": 1, "held": 0 }
        }"#;
        let decoded: WidgetSnapshot = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(decoded.queue.active, 2);
        assert_eq!(decoded.queue.queued, 1);
        assert_eq!(decoded.queue.held, 0);
        assert_eq!(decoded.queue.progress_pct, None);
        assert_eq!(decoded.queue.eta_seconds, None);

        // 알 수 없는 정책 값은 표준으로 폴백되지 않고 원문 그대로 보존된다.
        let unknown_policy_json = r#"{
            "recording": false,
            "paused": false,
            "elapsed_seconds": 0,
            "egress_policy": "future_policy",
            "input_source": "mic",
            "app_language": "ko",
            "queue": { "active": 0, "queued": 0, "held": 1 }
        }"#;
        let unknown_policy: WidgetSnapshot = serde_json::from_str(unknown_policy_json).unwrap();
        assert_eq!(unknown_policy.egress_policy, "future_policy");
    }

    #[test]
    fn parses_widget_deep_links() {
        // 기존 URL 하위 호환
        assert_eq!(
            parse_weft_url("weft://action/toggle-recording"),
            Some(MenuCommand::ToggleRecording)
        );
        assert_eq!(
            parse_weft_url("weft://action/toggle-recording/"),
            Some(MenuCommand::ToggleRecording)
        );
        assert_eq!(
            parse_weft_url("weft://action/pause-resume"),
            Some(MenuCommand::PauseResume)
        );
        assert_eq!(
            parse_weft_url("weft://open/queue/"),
            Some(MenuCommand::OpenQueue)
        );
        assert_eq!(
            parse_weft_url("weft://open/main"),
            Some(MenuCommand::OpenMainWindow)
        );
        assert_eq!(parse_weft_url("weft://"), Some(MenuCommand::OpenMainWindow));

        // PF-10 입력 소스 전환·즉시 시작 URL
        for (key, mode) in [
            ("mic", CaptureMode::MicOnly),
            ("system", CaptureMode::SystemOnly),
            ("mic_and_system", CaptureMode::MicAndSystem),
            ("omi_ble", CaptureMode::OmiBle),
        ] {
            assert_eq!(
                parse_weft_url(&format!("weft://action/set-source/{key}")),
                Some(MenuCommand::SetInputSource(mode))
            );
            assert_eq!(
                parse_weft_url(&format!(
                    "WEFT://action/set-source/{}/",
                    key.to_ascii_uppercase()
                )),
                Some(MenuCommand::SetInputSource(mode))
            );
            assert_eq!(
                parse_weft_url(&format!("weft://action/start-recording?source={key}")),
                Some(MenuCommand::StartRecordingWithSource(mode))
            );
            assert_eq!(
                parse_weft_url(&format!(
                    "weft://action/start-recording/?source={}",
                    key.to_ascii_uppercase()
                )),
                Some(MenuCommand::StartRecordingWithSource(mode))
            );
        }

        // 잘못된 소스·빈 쿼리·인젝션·중복/알 수 없는 파라미터 방어
        for bad in [
            "",
            "https://action/toggle-recording",
            "weft://unknown",
            "weft://action/set-source/",
            "weft://action/set-source/phone_mic",
            "weft://action/set-source/mic/extra",
            "weft://action/start-recording",
            "weft://action/start-recording?",
            "weft://action/start-recording?source=",
            "weft://action/start-recording?source=invalid",
            "weft://action/start-recording?source=phone_mic",
            "weft://action/start-recording?other=mic",
            "weft://action/start-recording?source=mic&source=system",
            "weft://action/start-recording?source=mic&extra=1",
            "weft://action/start-recording?source=mic;quit",
            "weft://action/start-recording?source=mic#frag",
            "weft://action/start-recording?source=mic?x=1",
            "weft://action/toggle-recording?source=mic",
            "weft://action/set-source/mic?foo=bar",
            "weft://action/set-source/mic\r\n",
            "weft://action/start-recording?source=mic\n",
        ] {
            assert_eq!(parse_weft_url(bad), None, "expected None for {bad:?}");
        }
    }

    #[test]
    fn menu_source_labels_cover_all_capture_modes_in_both_languages() {
        for mode in MENU_CAPTURE_MODES {
            let ko = source_menu_label(Lang::Ko, mode);
            let en = source_menu_label(Lang::En, mode);
            let start_ko = start_with_source_label(Lang::Ko, mode);
            let start_en = start_with_source_label(Lang::En, mode);
            assert!(!ko.is_empty() && !en.is_empty());
            assert!(!start_ko.is_empty() && !start_en.is_empty());
            assert!(!en.chars().any(|c| ('\u{ac00}'..='\u{d7a3}').contains(&c)));
            assert!(
                !start_en
                    .chars()
                    .any(|c| ('\u{ac00}'..='\u{d7a3}').contains(&c))
            );
        }
    }
}
