#![allow(dead_code)]
//! macOS 직접 Omi BLE 어댑터(`objc2-core-bluetooth`, DT-22).
//! GATT UUID 상수와 패킷 파싱은 반드시 `weft_core::protocol` 단일 원본을 재사용한다.

use objc2::{AnyThread, rc::Retained};
use objc2_core_bluetooth::{CBCentralManager, CBManagerAuthorization, CBUUID};
use objc2_foundation::{NSArray, NSString};
use weft_core::protocol;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BleAuthState {
    NotDetermined,
    AllowedAlways,
    Denied,
    Restricted,
}

/// CoreBluetooth 실제 권한 상태 조회(`CBManager.authorization` 클래스 메서드).
pub fn bluetooth_auth_state() -> BleAuthState {
    // SAFETY: CBManager.authorization은 스레드 안전한 클래스 프로퍼티다.
    #[allow(unsafe_code)]
    let auth: CBManagerAuthorization =
        unsafe { objc2::msg_send![objc2::class!(CBManager), authorization] };
    match auth {
        a if a == CBManagerAuthorization::AllowedAlways => BleAuthState::AllowedAlways,
        a if a == CBManagerAuthorization::NotDetermined => BleAuthState::NotDetermined,
        a if a == CBManagerAuthorization::Restricted => BleAuthState::Restricted,
        _ => BleAuthState::Denied,
    }
}

/// `weft_core::protocol::OMI_SERVICE`를 대상으로 스캔하는 실제 CoreBluetooth 중앙 매니저.
pub struct OmiCentralManager {
    manager: Retained<CBCentralManager>,
}

impl OmiCentralManager {
    pub fn new() -> Self {
        // SAFETY: 델리게이트 없는 기본 CBCentralManager 인스턴스를 안전하게 초기화한다.
        #[allow(unsafe_code)]
        let manager: Retained<CBCentralManager> =
            unsafe { objc2::msg_send![CBCentralManager::alloc(), init] };
        Self { manager }
    }

    pub fn start_scan(&self) {
        // SAFETY: `weft_core::protocol::OMI_SERVICE` 유효 UUID로 CoreBluetooth 스캔을 시작한다.
        #[allow(unsafe_code)]
        unsafe {
            let uuid = CBUUID::UUIDWithString(&NSString::from_str(protocol::OMI_SERVICE));
            let services = NSArray::from_retained_slice(&[uuid]);
            self.manager
                .scanForPeripheralsWithServices_options(Some(&services), None);
        }
    }

    pub fn stop_scan(&self) {
        // SAFETY: 진행 중인 CoreBluetooth 스캔을 안전하게 중지한다.
        #[allow(unsafe_code)]
        unsafe {
            self.manager.stopScan();
        }
    }
}

impl Drop for OmiCentralManager {
    fn drop(&mut self) {
        self.stop_scan();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BleConnectionState {
    Disconnected,
    Scanning,
    Connecting,
    Connected {
        name: String,
        battery_pct: Option<u8>,
    },
}

pub struct OmiGattIds {
    pub omi_service: &'static str,
    pub audio_data: &'static str,
    pub audio_codec: &'static str,
    pub battery_level: &'static str,
    pub button_trigger: &'static str,
    pub storage_control: &'static str,
    pub storage_data: &'static str,
}

pub fn omi_gatt_ids() -> OmiGattIds {
    OmiGattIds {
        omi_service: protocol::OMI_SERVICE,
        audio_data: protocol::AUDIO_DATA,
        audio_codec: protocol::AUDIO_CODEC,
        battery_level: protocol::BATTERY_LEVEL,
        button_trigger: protocol::BUTTON_TRIGGER,
        storage_control: protocol::STORAGE_CONTROL,
        storage_data: protocol::STORAGE_DATA,
    }
}

#[derive(Debug, Clone)]
pub struct OmiBleAdapter {
    pub state: BleConnectionState,
    pub negotiated_mtu: Option<u16>,
    pub pending_recordings: u32,
}

impl Default for OmiBleAdapter {
    fn default() -> Self {
        Self {
            state: BleConnectionState::Disconnected,
            negotiated_mtu: None,
            pending_recordings: 0,
        }
    }
}

impl OmiBleAdapter {
    pub fn start_scan(&mut self) {
        self.state = BleConnectionState::Scanning;
    }

    pub fn connecting(&mut self) {
        self.state = BleConnectionState::Connecting;
    }

    pub fn connected(&mut self, name: String, battery_pct: Option<u8>, mtu: Option<u16>) {
        self.state = BleConnectionState::Connected { name, battery_pct };
        self.negotiated_mtu = mtu;
    }

    pub fn disconnect(&mut self) {
        self.state = BleConnectionState::Disconnected;
        self.negotiated_mtu = None;
    }

    pub fn update_storage(
        &mut self,
        storage_list: &[u8],
        codec: Option<u8>,
    ) -> Option<weft_core::device::DeviceStorage> {
        let info = weft_core::device::DeviceStorage::parse(storage_list, codec)?;
        self.pending_recordings = info.pending_seconds;
        Some(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuses_core_protocol_uuids_without_duplication() {
        let ids = omi_gatt_ids();
        assert_eq!(ids.omi_service, protocol::OMI_SERVICE);
        assert_eq!(ids.audio_data, protocol::AUDIO_DATA);
        assert!(!ids.storage_control.is_empty());
    }
}
