#![allow(dead_code)]
//! macOS 직접 Omi BLE 어댑터(DT-22).
//! GATT UUID 상수와 패킷 파싱은 반드시 `weft_core::protocol` 단일 원본을 재사용한다.

use weft_core::protocol;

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

/// CoreBluetooth 스캔·연결 시 참조하는 Omi GATT UUID 집합(`weft_core::protocol` 원본).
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
