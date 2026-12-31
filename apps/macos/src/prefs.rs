//! macOS 앱 UI·장치 선택 영속화 키와 순수 복원/회귀 헬퍼(UX-02, UXD-11).

use weft_core::audio::{MAX_GAIN_DB, MIN_GAIN_DB};

use crate::platform::{audio_input::AudioInputDevice, system_audio::CaptureMode};

pub const KEY_SELECTED_MIC_UID: &str = "selected_mic_uid";
pub const KEY_SELECTED_MIC_NAME: &str = "selected_mic_name";
pub const KEY_CAPTURE_MODE: &str = "macos_capture_mode";
pub const KEY_GAIN_DB: &str = "macos_gain_db";
pub const KEY_SIDEBAR_OPEN: &str = "macos_sidebar_open";
pub const KEY_ZOOM_LEVEL: &str = "macos_zoom_level";
pub const KEY_SHOW_OMI_DIAGNOSTICS: &str = "macos_show_omi_diagnostics";

pub const MIN_ZOOM_LEVEL: f32 = 0.8;
pub const MAX_ZOOM_LEVEL: f32 = 1.6;

/// 입력 장치 복원·회귀 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceResolution {
    pub selected_uid: Option<String>,
    pub selected_name: Option<String>,
    /// 저장된 장치가 현재 목록에 없어 기본/첫 번째 장치로 회귀했을 때의 이전 식별자/이름.
    pub fell_back_from: Option<String>,
}

/// 저장된 UID/이름(구버전 `selected_mic_name`에 저장된 UID 포함)을 기준으로 입력 장치를 결정한다.
/// 우선순위: UID 일치 → 이름(또는 구버전 UID) 일치 → 시스템 기본 장치 → 첫 번째 장치.
pub fn resolve_input_device(
    devices: &[AudioInputDevice],
    saved_uid: Option<&str>,
    saved_name: Option<&str>,
) -> DeviceResolution {
    let saved_uid = saved_uid.map(str::trim).filter(|s| !s.is_empty());
    let saved_name = saved_name.map(str::trim).filter(|s| !s.is_empty());

    if let Some(uid) = saved_uid
        && let Some(dev) = devices.iter().find(|d| d.uid == uid)
    {
        return DeviceResolution {
            selected_uid: Some(dev.uid.clone()),
            selected_name: Some(dev.name.clone()),
            fell_back_from: None,
        };
    }

    if let Some(name) = saved_name
        && let Some(dev) = devices.iter().find(|d| d.name == name || d.uid == name)
    {
        return DeviceResolution {
            selected_uid: Some(dev.uid.clone()),
            selected_name: Some(dev.name.clone()),
            fell_back_from: None,
        };
    }

    let fallback = devices
        .iter()
        .find(|d| d.is_default)
        .or_else(|| devices.first());
    let missing = saved_name
        .or(saved_uid)
        .filter(|_| !devices.is_empty())
        .map(str::to_owned);

    DeviceResolution {
        selected_uid: fallback.map(|d| d.uid.clone()),
        selected_name: fallback.map(|d| d.name.clone()),
        fell_back_from: missing,
    }
}

pub fn capture_mode_to_key(mode: CaptureMode) -> &'static str {
    match mode {
        CaptureMode::MicOnly => "mic",
        CaptureMode::SystemOnly => "system",
        CaptureMode::MicAndSystem => "mic_and_system",
        CaptureMode::OmiBle => "omi_ble",
    }
}

pub fn capture_mode_from_key(raw: &str) -> CaptureMode {
    match raw.trim() {
        "system" => CaptureMode::SystemOnly,
        "mic_and_system" => CaptureMode::MicAndSystem,
        "omi_ble" => CaptureMode::OmiBle,
        _ => CaptureMode::MicOnly,
    }
}

pub fn clamp_gain_db(raw: Option<f32>) -> f32 {
    match raw {
        Some(v) if v.is_finite() => v.clamp(MIN_GAIN_DB, MAX_GAIN_DB),
        _ => 0.0,
    }
}

pub fn clamp_zoom_level(raw: Option<f32>) -> f32 {
    match raw {
        Some(v) if v.is_finite() => v.clamp(MIN_ZOOM_LEVEL, MAX_ZOOM_LEVEL),
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(uid: &str, name: &str, is_default: bool) -> AudioInputDevice {
        AudioInputDevice {
            uid: uid.into(),
            name: name.into(),
            sample_rate: 48_000,
            input_channels: 1,
            is_default,
        }
    }

    #[test]
    fn resolves_by_uid_then_legacy_name_then_default_with_fallback_flag() {
        let devices = vec![
            dev("uid-builtin", "MacBook Mic", true),
            dev("uid-usb", "USB Podcast Mic", false),
        ];

        // UID 우선 매칭
        let r = resolve_input_device(&devices, Some("uid-usb"), Some("Old Name"));
        assert_eq!(r.selected_uid.as_deref(), Some("uid-usb"));
        assert_eq!(r.fell_back_from, None);

        // 구버전: selected_mic_name에 UID가 저장돼 있던 경로 호환
        let r = resolve_input_device(&devices, None, Some("uid-usb"));
        assert_eq!(r.selected_uid.as_deref(), Some("uid-usb"));
        assert_eq!(r.fell_back_from, None);

        // 이름으로 폴백 매칭(UID가 변경된 경우)
        let r = resolve_input_device(&devices, Some("uid-changed"), Some("USB Podcast Mic"));
        assert_eq!(r.selected_uid.as_deref(), Some("uid-usb"));
        assert_eq!(r.fell_back_from, None);

        // 사라진 장치 → 기본 입력 장치 회귀 및 안내 사유 반환
        let r = resolve_input_device(&devices, Some("uid-gone"), Some("Detached Headset"));
        assert_eq!(r.selected_uid.as_deref(), Some("uid-builtin"));
        assert_eq!(r.selected_name.as_deref(), Some("MacBook Mic"));
        assert_eq!(r.fell_back_from.as_deref(), Some("Detached Headset"));

        // 기본 표시 없는 목록 → 첫 번째 장치 회귀
        let no_default = vec![dev("u1", "First Mic", false)];
        let r = resolve_input_device(&no_default, Some("uid-gone"), None);
        assert_eq!(r.selected_uid.as_deref(), Some("u1"));
        assert_eq!(r.fell_back_from.as_deref(), Some("uid-gone"));

        // 빈 목록
        let r = resolve_input_device(&[], Some("uid-gone"), None);
        assert_eq!(r.selected_uid, None);
        assert_eq!(r.fell_back_from, None);
    }

    #[test]
    fn round_trips_capture_mode_and_clamps_gain_and_zoom() {
        for mode in [
            CaptureMode::MicOnly,
            CaptureMode::SystemOnly,
            CaptureMode::MicAndSystem,
            CaptureMode::OmiBle,
        ] {
            assert_eq!(capture_mode_from_key(capture_mode_to_key(mode)), mode);
        }
        assert_eq!(capture_mode_from_key("unknown"), CaptureMode::MicOnly);

        assert!((clamp_gain_db(Some(99.0)) - MAX_GAIN_DB).abs() < f32::EPSILON);
        assert!((clamp_gain_db(Some(-99.0)) - MIN_GAIN_DB).abs() < f32::EPSILON);
        assert!((clamp_gain_db(Some(f32::NAN)) - 0.0).abs() < f32::EPSILON);
        assert!((clamp_gain_db(None) - 0.0).abs() < f32::EPSILON);

        assert!((clamp_zoom_level(Some(2.5)) - MAX_ZOOM_LEVEL).abs() < f32::EPSILON);
        assert!((clamp_zoom_level(Some(0.3)) - MIN_ZOOM_LEVEL).abs() < f32::EPSILON);
        assert!((clamp_zoom_level(Some(f32::INFINITY)) - 1.0).abs() < f32::EPSILON);
        assert!((clamp_zoom_level(None) - 1.0).abs() < f32::EPSILON);
    }
}
