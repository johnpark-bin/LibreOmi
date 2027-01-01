//! macOS 통합 권한 상태 조회·요청 및 시스템 설정 딥링크 어댑터(WF-08).
//! 기존 `ble.rs`·`calendar.rs`·`system_audio.rs`의 안전한 조회/요청 헬퍼를 재사용하고,
//! `unsafe` 호출은 최소한으로 이 모듈 내부에만 격리한다.

use std::{process::Command, sync::Mutex};

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_avf_audio::{AVAudioApplication, AVAudioApplicationRecordPermission};
use objc2_foundation::{NSBundle, NSError};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNNotificationSettings, UNUserNotificationCenter,
};

use crate::{
    i18n::{self, Lang},
    platform::{
        ble::{BleAuthState, bluetooth_auth_state},
        calendar::{CalendarAuthState, query_calendar_auth_state, request_calendar_access},
        system_audio::process_tap_supported,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionKind {
    Microphone,
    Bluetooth,
    Calendar,
    SystemAudio,
    Notifications,
}

pub const ALL_PERMISSIONS: [PermissionKind; 5] = [
    PermissionKind::Microphone,
    PermissionKind::Bluetooth,
    PermissionKind::Calendar,
    PermissionKind::SystemAudio,
    PermissionKind::Notifications,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionStatus {
    Authorized,
    Denied,
    NotDetermined,
    Supported,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionEntry {
    pub kind: PermissionKind,
    pub status: PermissionStatus,
    pub required: bool,
}

pub fn permission_is_required(kind: PermissionKind) -> bool {
    matches!(kind, PermissionKind::Microphone)
}

pub fn system_settings_url(kind: PermissionKind) -> &'static str {
    match kind {
        PermissionKind::Microphone => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
        }
        PermissionKind::Bluetooth => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Bluetooth"
        }
        PermissionKind::Calendar => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars"
        }
        PermissionKind::SystemAudio => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture"
        }
        // 알림은 macOS 개인정보 보호 하위가 아니라 별도 알림 설정 패널에 있다.
        PermissionKind::Notifications => {
            "x-apple.systempreferences:com.apple.preference.notifications"
        }
    }
}

pub fn permission_status_label(status: PermissionStatus, lang: Lang) -> &'static str {
    match status {
        PermissionStatus::Authorized => i18n::tr(lang, "허용됨", "Authorized"),
        PermissionStatus::Denied => i18n::tr(lang, "미허용", "Denied"),
        PermissionStatus::NotDetermined => i18n::tr(lang, "미결정", "Not Determined"),
        PermissionStatus::Supported => i18n::tr(lang, "지원됨", "Supported"),
        PermissionStatus::Unsupported => i18n::tr(lang, "미지원", "Unsupported"),
    }
}

pub fn permission_requirement_label(required: bool, lang: Lang) -> &'static str {
    if required {
        i18n::tr(lang, "필수", "Required")
    } else {
        i18n::tr(lang, "선택", "Optional")
    }
}

pub fn permission_title(kind: PermissionKind, lang: Lang) -> &'static str {
    match kind {
        PermissionKind::Microphone => i18n::tr(lang, "마이크", "Microphone"),
        PermissionKind::Bluetooth => i18n::tr(lang, "블루투스", "Bluetooth"),
        PermissionKind::Calendar => i18n::tr(lang, "로컬 캘린더", "Local Calendars"),
        PermissionKind::SystemAudio => i18n::tr(lang, "시스템 오디오 캡처", "System Audio Capture"),
        PermissionKind::Notifications => i18n::tr(lang, "알림", "Notifications"),
    }
}

pub fn permission_purpose(kind: PermissionKind, lang: Lang) -> &'static str {
    match kind {
        PermissionKind::Microphone => i18n::tr(
            lang,
            "Mac 마이크 음성을 실시간 녹음하고 전사하는 데 필요합니다.",
            "Required to record and transcribe live speech from your Mac microphone.",
        ),
        PermissionKind::Bluetooth => i18n::tr(
            lang,
            "Omi BLE 웨어러블을 검색·연결해 음성과 밀린 녹음을 받는 데 사용합니다.",
            "Used to scan and connect Omi BLE wearables for live audio and backlog sync.",
        ),
        PermissionKind::Calendar => i18n::tr(
            lang,
            "로컬 캘린더 일정을 읽기 전용으로 캘린더 뷰에 표시할 때 사용합니다.",
            "Used to display local calendar events read-only inside the calendar view.",
        ),
        PermissionKind::SystemAudio => i18n::tr(
            lang,
            "macOS 14.4+ Core Audio Process Tap으로 화면 녹화 권한 없이 시스템 소리를 캡처합니다.",
            "Captures system audio via macOS 14.4+ Core Audio Process Tap without Screen Recording permission.",
        ),
        PermissionKind::Notifications => i18n::tr(
            lang,
            "녹음 잊음 방지나 백업 완료 같은 로컬 알림을 표시할 때 사용합니다.",
            "Used to show local notifications such as recording reminders and backup completion.",
        ),
    }
}

pub fn permission_can_request_directly(kind: PermissionKind, status: PermissionStatus) -> bool {
    status == PermissionStatus::NotDetermined
        && matches!(
            kind,
            PermissionKind::Microphone
                | PermissionKind::Bluetooth
                | PermissionKind::Calendar
                | PermissionKind::Notifications
        )
}

pub fn map_ble_auth(auth: BleAuthState) -> PermissionStatus {
    match auth {
        BleAuthState::AllowedAlways => PermissionStatus::Authorized,
        BleAuthState::NotDetermined => PermissionStatus::NotDetermined,
        BleAuthState::Denied | BleAuthState::Restricted => PermissionStatus::Denied,
    }
}

pub fn map_calendar_auth(auth: CalendarAuthState) -> PermissionStatus {
    match auth {
        CalendarAuthState::Authorized => PermissionStatus::Authorized,
        CalendarAuthState::NotDetermined => PermissionStatus::NotDetermined,
        CalendarAuthState::Denied => PermissionStatus::Denied,
    }
}

/// `.app` 번들 실행 여부. 미번들 바이너리에서 `UNUserNotificationCenter` 호출 예외를 막는다.
pub fn has_app_bundle() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

pub fn query_microphone_permission() -> PermissionStatus {
    // SAFETY: macOS 14+ AVAudioApplication 싱글턴의 recordPermission을 읽기 전용으로 조회한다.
    #[allow(unsafe_code)]
    let status = unsafe { AVAudioApplication::sharedInstance().recordPermission() };
    if status == AVAudioApplicationRecordPermission::Granted {
        PermissionStatus::Authorized
    } else if status == AVAudioApplicationRecordPermission::Denied {
        PermissionStatus::Denied
    } else {
        PermissionStatus::NotDetermined
    }
}

pub fn request_microphone_permission(on_done: impl FnOnce(PermissionStatus) + Send + 'static) {
    let cb = Mutex::new(Some(on_done));
    let block = RcBlock::new(move |granted: Bool| {
        let next = if granted.as_bool() {
            PermissionStatus::Authorized
        } else {
            PermissionStatus::Denied
        };
        if let Ok(mut slot) = cb.lock()
            && let Some(done) = slot.take()
        {
            done(next);
        }
    });
    // SAFETY: 유효한 RcBlock을 AVAudioApplication 마이크 권한 요청 API에 전달한다.
    #[allow(unsafe_code)]
    unsafe {
        AVAudioApplication::requestRecordPermissionWithCompletionHandler(&block);
    }
}

pub fn query_bluetooth_permission() -> PermissionStatus {
    map_ble_auth(bluetooth_auth_state())
}

pub fn query_calendar_permission() -> PermissionStatus {
    map_calendar_auth(query_calendar_auth_state())
}

pub fn request_calendar_permission() {
    request_calendar_access();
}

pub fn query_system_audio_permission() -> PermissionStatus {
    if process_tap_supported() {
        PermissionStatus::Supported
    } else {
        PermissionStatus::Unsupported
    }
}

pub fn query_notification_permission_async(
    on_done: impl FnOnce(PermissionStatus) + Send + 'static,
) {
    if !has_app_bundle() {
        on_done(PermissionStatus::Supported);
        return;
    }
    let cb = Mutex::new(Some(on_done));
    std::thread::spawn(move || {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let block = RcBlock::new(move |settings: std::ptr::NonNull<UNNotificationSettings>| {
            // SAFETY: 시스템 완료 핸들러가 전달한 유효한 UNNotificationSettings 포인터를 읽기 전용으로 조회한다.
            #[allow(unsafe_code)]
            let auth = unsafe { settings.as_ref().authorizationStatus() };
            let status = if auth == UNAuthorizationStatus::Authorized
                || auth == UNAuthorizationStatus::Provisional
                || auth == UNAuthorizationStatus::Ephemeral
            {
                PermissionStatus::Authorized
            } else if auth == UNAuthorizationStatus::Denied {
                PermissionStatus::Denied
            } else {
                PermissionStatus::NotDetermined
            };
            if let Ok(mut slot) = cb.lock()
                && let Some(done) = slot.take()
            {
                done(status);
            }
        });
        center.getNotificationSettingsWithCompletionHandler(&block);
    });
}

pub fn request_notification_permission(on_done: impl FnOnce(PermissionStatus) + Send + 'static) {
    if !has_app_bundle() {
        on_done(PermissionStatus::Supported);
        return;
    }
    let cb = Mutex::new(Some(on_done));
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let options = UNAuthorizationOptions::Alert
        | UNAuthorizationOptions::Sound
        | UNAuthorizationOptions::Badge;
    let block = RcBlock::new(move |granted: Bool, _err: *mut NSError| {
        let next = if granted.as_bool() {
            PermissionStatus::Authorized
        } else {
            PermissionStatus::Denied
        };
        if let Ok(mut slot) = cb.lock()
            && let Some(done) = slot.take()
        {
            done(next);
        }
    });
    center.requestAuthorizationWithOptions_completionHandler(options, &block);
}

pub fn query_sync_permissions(notifications: PermissionStatus) -> Vec<PermissionEntry> {
    build_permission_entries(
        query_microphone_permission(),
        query_bluetooth_permission(),
        query_calendar_permission(),
        query_system_audio_permission(),
        notifications,
    )
}

pub fn build_permission_entries(
    microphone: PermissionStatus,
    bluetooth: PermissionStatus,
    calendar: PermissionStatus,
    system_audio: PermissionStatus,
    notifications: PermissionStatus,
) -> Vec<PermissionEntry> {
    ALL_PERMISSIONS
        .into_iter()
        .map(|kind| {
            let status = match kind {
                PermissionKind::Microphone => microphone,
                PermissionKind::Bluetooth => bluetooth,
                PermissionKind::Calendar => calendar,
                PermissionKind::SystemAudio => system_audio,
                PermissionKind::Notifications => notifications,
            };
            PermissionEntry {
                kind,
                status,
                required: permission_is_required(kind),
            }
        })
        .collect()
}

/// 고정된 `x-apple.systempreferences:` URL만 `open`으로 연다(사용자 입력 미포함).
pub fn open_system_settings(kind: PermissionKind) -> Result<(), String> {
    Command::new("/usr/bin/open")
        .arg(system_settings_url(kind))
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains_hangul(s: &str) -> bool {
        s.chars().any(|c| {
            ('\u{ac00}'..='\u{d7a3}').contains(&c) || ('\u{3130}'..='\u{318f}').contains(&c)
        })
    }

    #[test]
    fn maps_every_permission_to_expected_system_settings_url() {
        assert_eq!(
            system_settings_url(PermissionKind::Microphone),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
        );
        assert_eq!(
            system_settings_url(PermissionKind::Bluetooth),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Bluetooth"
        );
        assert_eq!(
            system_settings_url(PermissionKind::Calendar),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars"
        );
        assert_eq!(
            system_settings_url(PermissionKind::SystemAudio),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture"
        );
        assert_eq!(
            system_settings_url(PermissionKind::Notifications),
            "x-apple.systempreferences:com.apple.preference.notifications"
        );
    }

    #[test]
    fn status_and_requirement_labels_localize_without_hangul_in_english() {
        for status in [
            PermissionStatus::Authorized,
            PermissionStatus::Denied,
            PermissionStatus::NotDetermined,
            PermissionStatus::Supported,
            PermissionStatus::Unsupported,
        ] {
            assert!(!permission_status_label(status, Lang::Ko).is_empty());
            assert!(!permission_status_label(status, Lang::En).is_empty());
            assert!(!contains_hangul(permission_status_label(status, Lang::En)));
        }
        for req in [true, false] {
            assert!(!permission_requirement_label(req, Lang::Ko).is_empty());
            assert!(!contains_hangul(permission_requirement_label(
                req,
                Lang::En
            )));
        }
        for kind in ALL_PERMISSIONS {
            assert!(!permission_title(kind, Lang::Ko).is_empty());
            assert!(!contains_hangul(permission_title(kind, Lang::En)));
            assert!(!permission_purpose(kind, Lang::Ko).is_empty());
            assert!(!contains_hangul(permission_purpose(kind, Lang::En)));
        }
    }

    #[test]
    fn auth_mappings_and_direct_request_rules_are_consistent() {
        assert_eq!(
            map_ble_auth(BleAuthState::AllowedAlways),
            PermissionStatus::Authorized
        );
        assert_eq!(
            map_ble_auth(BleAuthState::NotDetermined),
            PermissionStatus::NotDetermined
        );
        assert_eq!(map_ble_auth(BleAuthState::Denied), PermissionStatus::Denied);
        assert_eq!(
            map_ble_auth(BleAuthState::Restricted),
            PermissionStatus::Denied
        );
        assert_eq!(
            map_calendar_auth(CalendarAuthState::Authorized),
            PermissionStatus::Authorized
        );
        assert_eq!(
            map_calendar_auth(CalendarAuthState::NotDetermined),
            PermissionStatus::NotDetermined
        );
        assert_eq!(
            map_calendar_auth(CalendarAuthState::Denied),
            PermissionStatus::Denied
        );

        assert!(permission_can_request_directly(
            PermissionKind::Microphone,
            PermissionStatus::NotDetermined
        ));
        assert!(permission_can_request_directly(
            PermissionKind::Bluetooth,
            PermissionStatus::NotDetermined
        ));
        assert!(permission_can_request_directly(
            PermissionKind::Calendar,
            PermissionStatus::NotDetermined
        ));
        assert!(permission_can_request_directly(
            PermissionKind::Notifications,
            PermissionStatus::NotDetermined
        ));
        assert!(!permission_can_request_directly(
            PermissionKind::SystemAudio,
            PermissionStatus::NotDetermined
        ));
        assert!(!permission_can_request_directly(
            PermissionKind::Microphone,
            PermissionStatus::Denied
        ));
        assert!(!permission_can_request_directly(
            PermissionKind::Microphone,
            PermissionStatus::Authorized
        ));

        let entries = build_permission_entries(
            PermissionStatus::Authorized,
            PermissionStatus::NotDetermined,
            PermissionStatus::Denied,
            PermissionStatus::Supported,
            PermissionStatus::NotDetermined,
        );
        assert_eq!(entries.len(), 5);
        assert!(entries[0].required);
        assert_eq!(entries[0].status, PermissionStatus::Authorized);
        assert!(!entries[1].required);
        assert_eq!(entries[3].status, PermissionStatus::Supported);
    }
}
