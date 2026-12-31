#![allow(dead_code)]
//! macOS 직접 Omi BLE 어댑터(`objc2-core-bluetooth`, DT-22).
//! GATT UUID 상수와 패킷 파싱은 반드시 `weft_core::protocol` 단일 원본을 재사용한다.

use std::sync::{Arc, Mutex};

use objc2::{
    AnyThread, DefinedClass, Message, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_core_bluetooth::{
    CBCentralManager, CBCentralManagerDelegate, CBCharacteristic, CBManagerAuthorization,
    CBManagerState, CBPeripheral, CBPeripheralDelegate, CBService, CBUUID,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString};
use weft_core::protocol;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BleAuthState {
    NotDetermined,
    AllowedAlways,
    Denied,
    Restricted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredPeripheral {
    pub id: String,
    pub name: String,
    pub rssi: i32,
}

#[derive(Debug, Clone, Default)]
pub struct BleSnapshot {
    pub powered_on: bool,
    pub scanning: bool,
    pub discovered: Vec<DiscoveredPeripheral>,
    pub connected_id: Option<String>,
    pub connected_name: Option<String>,
    pub battery_pct: Option<u8>,
    pub audio_packets: u64,
    pub last_error: Option<String>,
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

type AudioPacketCallback = Arc<Mutex<Option<Box<dyn FnMut(&[u8]) + Send>>>>;

struct BleDelegateIvars {
    snapshot: Arc<Mutex<BleSnapshot>>,
    peripherals: Mutex<Vec<Retained<CBPeripheral>>>,
    audio_cb: AudioPacketCallback,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "WeftBleDelegate"]
    #[ivars = BleDelegateIvars]
    struct WeftBleDelegate;

    #[allow(unsafe_code)]
    unsafe impl NSObjectProtocol for WeftBleDelegate {}

    #[allow(unsafe_code)]
    unsafe impl CBCentralManagerDelegate for WeftBleDelegate {
        #[allow(non_snake_case)]
        #[unsafe(method(centralManagerDidUpdateState:))]
        unsafe fn centralManagerDidUpdateState(&self, central: &CBCentralManager) {
            let state = unsafe { central.state() };
            if let Ok(mut snap) = self.ivars().snapshot.lock() {
                snap.powered_on = state == CBManagerState::PoweredOn;
                if !snap.powered_on {
                    snap.scanning = false;
                }
            }
        }

        #[unsafe(method(centralManager:didDiscoverPeripheral:advertisementData:RSSI:))]
        unsafe fn did_discover_peripheral(
            &self,
            _central: &CBCentralManager,
            peripheral: &CBPeripheral,
            _advertisement_data: &NSDictionary<NSString, objc2::runtime::AnyObject>,
            rssi: &NSNumber,
        ) {
            let id = unsafe { peripheral.identifier() }.UUIDString().to_string();
            let name = unsafe { peripheral.name() }
                .map(|n| n.to_string())
                .unwrap_or_else(|| "Omi".into());
            let rssi_val = rssi.intValue();
            if let Ok(mut list) = self.ivars().peripherals.lock()
                && !list
                    .iter()
                    .any(|p| unsafe { p.identifier() }.UUIDString().to_string() == id)
            {
                list.push(peripheral.retain());
            }
            if let Ok(mut snap) = self.ivars().snapshot.lock() {
                if let Some(existing) = snap.discovered.iter_mut().find(|d| d.id == id) {
                    existing.name = name;
                    existing.rssi = rssi_val;
                } else {
                    snap.discovered.push(DiscoveredPeripheral {
                        id,
                        name,
                        rssi: rssi_val,
                    });
                }
            }
        }

        #[unsafe(method(centralManager:didConnectPeripheral:))]
        unsafe fn did_connect_peripheral(
            &self,
            _central: &CBCentralManager,
            peripheral: &CBPeripheral,
        ) {
            let id = unsafe { peripheral.identifier() }.UUIDString().to_string();
            let name = unsafe { peripheral.name() }
                .map(|n| n.to_string())
                .unwrap_or_else(|| "Omi".into());
            if let Ok(mut snap) = self.ivars().snapshot.lock() {
                snap.connected_id = Some(id);
                snap.connected_name = Some(name);
                snap.last_error = None;
            }
            let delegate_proto = ProtocolObject::from_ref(self);
            unsafe {
                peripheral.setDelegate(Some(delegate_proto));
                let svc_uuid = CBUUID::UUIDWithString(&NSString::from_str(protocol::OMI_SERVICE));
                let bat_svc = CBUUID::UUIDWithString(&NSString::from_str("180F"));
                let services = NSArray::from_retained_slice(&[svc_uuid, bat_svc]);
                peripheral.discoverServices(Some(&services));
            }
        }

        #[unsafe(method(centralManager:didDisconnectPeripheral:error:))]
        unsafe fn did_disconnect_peripheral(
            &self,
            _central: &CBCentralManager,
            _peripheral: &CBPeripheral,
            error: Option<&NSError>,
        ) {
            if let Ok(mut snap) = self.ivars().snapshot.lock() {
                snap.connected_id = None;
                snap.connected_name = None;
                snap.battery_pct = None;
                if let Some(err) = error {
                    snap.last_error = Some(err.localizedDescription().to_string());
                }
            }
        }
    }

    #[allow(unsafe_code)]
    unsafe impl CBPeripheralDelegate for WeftBleDelegate {
        #[unsafe(method(peripheral:didDiscoverServices:))]
        unsafe fn did_discover_services(&self, peripheral: &CBPeripheral, error: Option<&NSError>) {
            if let Some(err) = error {
                if let Ok(mut snap) = self.ivars().snapshot.lock() {
                    snap.last_error = Some(err.localizedDescription().to_string());
                }
                return;
            }
            let Some(services) = (unsafe { peripheral.services() }) else {
                return;
            };
            for svc in services.iter() {
                unsafe { peripheral.discoverCharacteristics_forService(None, &svc) };
            }
        }

        #[unsafe(method(peripheral:didDiscoverCharacteristicsForService:error:))]
        unsafe fn did_discover_characteristics(
            &self,
            peripheral: &CBPeripheral,
            service: &CBService,
            error: Option<&NSError>,
        ) {
            if let Some(err) = error {
                if let Ok(mut snap) = self.ivars().snapshot.lock() {
                    snap.last_error = Some(err.localizedDescription().to_string());
                }
                return;
            }
            let Some(chars) = (unsafe { service.characteristics() }) else {
                return;
            };
            let audio_uuid = protocol::AUDIO_DATA.to_ascii_lowercase();
            let bat_uuid = protocol::BATTERY_LEVEL.to_ascii_lowercase();
            let stor_uuid = protocol::STORAGE_DATA.to_ascii_lowercase();
            for ch in chars.iter() {
                let uuid = unsafe { ch.UUID().UUIDString() }
                    .to_string()
                    .to_ascii_lowercase();
                if uuid == audio_uuid || uuid == stor_uuid {
                    unsafe { peripheral.setNotifyValue_forCharacteristic(true, &ch) };
                } else if uuid == bat_uuid || uuid.ends_with("2a19") {
                    unsafe {
                        peripheral.readValueForCharacteristic(&ch);
                        peripheral.setNotifyValue_forCharacteristic(true, &ch);
                    }
                }
            }
        }

        #[unsafe(method(peripheral:didUpdateValueForCharacteristic:error:))]
        unsafe fn did_update_value(
            &self,
            _peripheral: &CBPeripheral,
            characteristic: &CBCharacteristic,
            error: Option<&NSError>,
        ) {
            if error.is_some() {
                return;
            }
            let Some(data) = (unsafe { characteristic.value() }) else {
                return;
            };
            let bytes = unsafe { data.as_bytes_unchecked() };
            let uuid = unsafe { characteristic.UUID().UUIDString() }
                .to_string()
                .to_ascii_lowercase();
            if uuid == protocol::BATTERY_LEVEL.to_ascii_lowercase() || uuid.ends_with("2a19") {
                if let Some(&pct) = bytes.first()
                    && let Ok(mut snap) = self.ivars().snapshot.lock()
                {
                    snap.battery_pct = Some(pct);
                }
            } else if uuid == protocol::AUDIO_DATA.to_ascii_lowercase() {
                if let Ok(mut snap) = self.ivars().snapshot.lock() {
                    snap.audio_packets = snap.audio_packets.saturating_add(1);
                }
                if let Ok(mut slot) = self.ivars().audio_cb.lock()
                    && let Some(cb) = slot.as_mut()
                {
                    cb(bytes);
                }
            }
        }
    }
);

/// `weft_core::protocol::OMI_SERVICE`를 대상으로 스캔·연결·구독하는 실제 CoreBluetooth 중앙 매니저.
pub struct OmiCentralManager {
    manager: Retained<CBCentralManager>,
    delegate: Retained<WeftBleDelegate>,
    snapshot: Arc<Mutex<BleSnapshot>>,
    audio_cb: AudioPacketCallback,
}

impl OmiCentralManager {
    pub fn new() -> Self {
        let snapshot = Arc::new(Mutex::new(BleSnapshot::default()));
        let audio_cb: AudioPacketCallback = Arc::new(Mutex::new(None));
        let delegate = WeftBleDelegate::alloc().set_ivars(BleDelegateIvars {
            snapshot: snapshot.clone(),
            peripherals: Mutex::new(Vec::new()),
            audio_cb: audio_cb.clone(),
        });
        // SAFETY: NSObject super init 후 ProtocolObject로 CBCentralManager delegate에 전달한다.
        #[allow(unsafe_code)]
        let delegate: Retained<WeftBleDelegate> = unsafe { msg_send![super(delegate), init] };
        let delegate_proto: &ProtocolObject<dyn CBCentralManagerDelegate> =
            ProtocolObject::from_ref(&*delegate);
        // SAFETY: delegate는 OmiCentralManager가 소유하며 매니저보다 오래 유지된다.
        #[allow(unsafe_code)]
        let manager: Retained<CBCentralManager> = unsafe {
            objc2::msg_send![
                CBCentralManager::alloc(),
                initWithDelegate: delegate_proto,
                queue: std::ptr::null::<NSObject>()
            ]
        };
        Self {
            manager,
            delegate,
            snapshot,
            audio_cb,
        }
    }

    pub fn set_audio_callback<F>(&self, cb: F)
    where
        F: FnMut(&[u8]) + Send + 'static,
    {
        if let Ok(mut slot) = self.audio_cb.lock() {
            *slot = Some(Box::new(cb));
        }
    }

    pub fn snapshot(&self) -> BleSnapshot {
        self.snapshot.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn start_scan(&self) {
        if let Ok(mut snap) = self.snapshot.lock() {
            snap.scanning = true;
            snap.last_error = None;
        }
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
        if let Ok(mut snap) = self.snapshot.lock() {
            snap.scanning = false;
        }
        // SAFETY: 진행 중인 CoreBluetooth 스캔을 안전하게 중지한다.
        #[allow(unsafe_code)]
        unsafe {
            self.manager.stopScan();
        }
    }

    #[allow(unsafe_code)]
    pub fn connect_peripheral(&self, id: &str) -> bool {
        let target = self
            .delegate
            .ivars()
            .peripherals
            .lock()
            .ok()
            .and_then(|list| {
                list.iter()
                    .find(|p| unsafe { p.identifier() }.UUIDString().to_string() == id)
                    .cloned()
            });
        let Some(peripheral) = target else {
            return false;
        };
        // SAFETY: 스캔으로 retain된 유효 CBPeripheral 인스턴스에 연결을 요청한다.
        unsafe {
            self.manager.connectPeripheral_options(&peripheral, None);
        }
        true
    }

    #[allow(unsafe_code)]
    pub fn disconnect(&self) {
        let connected_id = self.snapshot().connected_id;
        let Some(id) = connected_id else {
            return;
        };
        let target = self
            .delegate
            .ivars()
            .peripherals
            .lock()
            .ok()
            .and_then(|list| {
                list.iter()
                    .find(|p| unsafe { p.identifier() }.UUIDString().to_string() == id)
                    .cloned()
            });
        if let Some(peripheral) = target {
            // SAFETY: 유효한 CBPeripheral 연결을 해제한다.
            unsafe {
                self.manager.cancelPeripheralConnection(&peripheral);
            }
        }
    }
}

impl Drop for OmiCentralManager {
    fn drop(&mut self) {
        self.stop_scan();
        self.disconnect();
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
