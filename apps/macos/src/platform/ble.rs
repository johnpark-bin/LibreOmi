#![allow(dead_code)]
//! macOS 직접 Omi BLE 어댑터(`objc2-core-bluetooth`, DT-22).
//! GATT UUID 상수와 패킷 파싱은 반드시 `weft_core::protocol` 단일 원본을 재사용한다.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use objc2::{
    AnyThread, DefinedClass, Message, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_core_bluetooth::{
    CBCentralManager, CBCentralManagerDelegate, CBCharacteristic, CBCharacteristicProperties,
    CBCharacteristicWriteType, CBManagerAuthorization, CBManagerState, CBPeripheral,
    CBPeripheralDelegate, CBService, CBUUID,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSNumber, NSString};
use weft_core::protocol;

/// Omi CV1 펌웨어·Android `BleController` 기준 마이크 게인 범위(`0..=8`).
/// 참고: `docs/05-omi-ble-protocol.md`의 원시 바이트 사양은 0–100(u8)이다.
pub const OMI_MIC_GAIN_MAX: u8 = 8;
/// Omi LED 밝기 범위(`0..=100%`, `docs/05-omi-ble-protocol.md`).
pub const OMI_LED_DIM_MAX: u8 = 100;

pub fn clamp_omi_mic_gain(level: u8) -> u8 {
    level.min(OMI_MIC_GAIN_MAX)
}

pub fn clamp_omi_led_dim(percent: u8) -> u8 {
    percent.min(OMI_LED_DIM_MAX)
}

/// Omi 시간 동기화 특성(`TIME_SYNC`)에 쓰는 uint32 LE 유닉스 초 인코딩.
pub fn encode_time_sync(unix_secs: u64) -> [u8; 4] {
    (unix_secs as u32).to_le_bytes()
}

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BleSnapshot {
    pub powered_on: bool,
    pub scanning: bool,
    pub discovered: Vec<DiscoveredPeripheral>,
    pub connected_id: Option<String>,
    pub connected_name: Option<String>,
    pub battery_pct: Option<u8>,
    pub codec_id: Option<u8>,
    pub led_dim: Option<u8>,
    pub mic_gain: Option<u8>,
    pub has_button: bool,
    pub has_storage: bool,
    pub storage_control_raw: Option<Vec<u8>>,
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

type PacketCallback = Arc<Mutex<Option<Box<dyn FnMut(&[u8]) + Send>>>>;
type DisconnectCallback = Arc<Mutex<Option<Box<dyn FnMut() + Send>>>>;

struct BleDelegateIvars {
    snapshot: Arc<Mutex<BleSnapshot>>,
    peripherals: Mutex<Vec<Retained<CBPeripheral>>>,
    active_peripheral: Mutex<Option<Retained<CBPeripheral>>>,
    characteristics: Mutex<HashMap<String, Retained<CBCharacteristic>>>,
    audio_cb: PacketCallback,
    button_cb: PacketCallback,
    sd_packet_cb: PacketCallback,
    disconnect_cb: DisconnectCallback,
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
            if let Ok(mut active) = self.ivars().active_peripheral.lock() {
                *active = Some(peripheral.retain());
            }
            if let Ok(mut chars) = self.ivars().characteristics.lock() {
                chars.clear();
            }
            if let Ok(mut snap) = self.ivars().snapshot.lock() {
                snap.connected_id = Some(id);
                snap.connected_name = Some(name);
                snap.codec_id = None;
                snap.led_dim = None;
                snap.mic_gain = None;
                snap.has_button = false;
                snap.has_storage = false;
                snap.storage_control_raw = None;
                snap.last_error = None;
            }
            let delegate_proto = ProtocolObject::from_ref(self);
            unsafe {
                peripheral.setDelegate(Some(delegate_proto));
                // 모든 서비스를 탐색해 오디오·설정·버튼·저장소·배터리·시간 동기화 특성을 한 번에 확보한다.
                peripheral.discoverServices(None);
            }
        }

        #[unsafe(method(centralManager:didDisconnectPeripheral:error:))]
        unsafe fn did_disconnect_peripheral(
            &self,
            _central: &CBCentralManager,
            _peripheral: &CBPeripheral,
            error: Option<&NSError>,
        ) {
            if let Ok(mut active) = self.ivars().active_peripheral.lock() {
                *active = None;
            }
            if let Ok(mut chars) = self.ivars().characteristics.lock() {
                chars.clear();
            }
            if let Ok(mut snap) = self.ivars().snapshot.lock() {
                snap.connected_id = None;
                snap.connected_name = None;
                snap.battery_pct = None;
                snap.codec_id = None;
                snap.led_dim = None;
                snap.mic_gain = None;
                snap.has_button = false;
                snap.has_storage = false;
                snap.storage_control_raw = None;
                if let Some(err) = error {
                    snap.last_error = Some(err.localizedDescription().to_string());
                }
            }
            if let Ok(mut slot) = self.ivars().disconnect_cb.lock()
                && let Some(cb) = slot.as_mut()
            {
                cb();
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
            let codec_uuid = protocol::AUDIO_CODEC.to_ascii_lowercase();
            let bat_uuid = protocol::BATTERY_LEVEL.to_ascii_lowercase();
            let led_uuid = protocol::LED_DIM.to_ascii_lowercase();
            let gain_uuid = protocol::MIC_GAIN.to_ascii_lowercase();
            let button_uuid = protocol::BUTTON_TRIGGER.to_ascii_lowercase();
            let stor_uuid = protocol::STORAGE_DATA.to_ascii_lowercase();
            let stor_ctrl_uuid = protocol::STORAGE_CONTROL.to_ascii_lowercase();
            let time_uuid = protocol::TIME_SYNC.to_ascii_lowercase();
            for ch in chars.iter() {
                let uuid = unsafe { ch.UUID().UUIDString() }
                    .to_string()
                    .to_ascii_lowercase();
                if let Ok(mut map) = self.ivars().characteristics.lock() {
                    map.insert(uuid.clone(), ch.retain());
                }
                if uuid == audio_uuid {
                    unsafe { peripheral.setNotifyValue_forCharacteristic(true, &ch) };
                } else if uuid == codec_uuid {
                    unsafe { peripheral.readValueForCharacteristic(&ch) };
                } else if uuid == bat_uuid || uuid.ends_with("2a19") {
                    unsafe {
                        peripheral.readValueForCharacteristic(&ch);
                        peripheral.setNotifyValue_forCharacteristic(true, &ch);
                    }
                } else if uuid == led_uuid || uuid == gain_uuid {
                    unsafe { peripheral.readValueForCharacteristic(&ch) };
                } else if uuid == button_uuid {
                    if let Ok(mut snap) = self.ivars().snapshot.lock() {
                        snap.has_button = true;
                    }
                    unsafe { peripheral.setNotifyValue_forCharacteristic(true, &ch) };
                } else if uuid == stor_ctrl_uuid {
                    unsafe { peripheral.readValueForCharacteristic(&ch) };
                } else if uuid == stor_uuid {
                    // STORAGE_DATA 알림은 SD 동기화 시작 시 명시적으로 구독한다.
                    if let Ok(mut snap) = self.ivars().snapshot.lock() {
                        snap.has_storage = true;
                    }
                } else if uuid == time_uuid {
                    let secs = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let payload = encode_time_sync(secs);
                    let data = NSData::with_bytes(&payload);
                    let props = unsafe { ch.properties() };
                    let write_type = if props.contains(CBCharacteristicProperties::Write) {
                        CBCharacteristicWriteType::WithResponse
                    } else {
                        CBCharacteristicWriteType::WithoutResponse
                    };
                    unsafe { peripheral.writeValue_forCharacteristic_type(&data, &ch, write_type) };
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
            if let Some(err) = error {
                if let Ok(mut snap) = self.ivars().snapshot.lock() {
                    snap.last_error = Some(err.localizedDescription().to_string());
                }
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
            } else if uuid == protocol::AUDIO_CODEC.to_ascii_lowercase() {
                if let Some(&codec) = bytes.first()
                    && let Ok(mut snap) = self.ivars().snapshot.lock()
                {
                    snap.codec_id = Some(codec);
                }
            } else if uuid == protocol::LED_DIM.to_ascii_lowercase() {
                if let Some(&val) = bytes.first()
                    && let Ok(mut snap) = self.ivars().snapshot.lock()
                {
                    snap.led_dim = Some(val);
                }
            } else if uuid == protocol::MIC_GAIN.to_ascii_lowercase() {
                if let Some(&val) = bytes.first()
                    && let Ok(mut snap) = self.ivars().snapshot.lock()
                {
                    snap.mic_gain = Some(val);
                }
            } else if uuid == protocol::STORAGE_CONTROL.to_ascii_lowercase() {
                if let Ok(mut snap) = self.ivars().snapshot.lock() {
                    snap.has_storage = !bytes.is_empty();
                    snap.storage_control_raw = Some(bytes.to_vec());
                }
            } else if uuid == protocol::BUTTON_TRIGGER.to_ascii_lowercase() {
                if let Ok(mut slot) = self.ivars().button_cb.lock()
                    && let Some(cb) = slot.as_mut()
                {
                    cb(bytes);
                }
            } else if uuid == protocol::STORAGE_DATA.to_ascii_lowercase() {
                if let Ok(mut slot) = self.ivars().sd_packet_cb.lock()
                    && let Some(cb) = slot.as_mut()
                {
                    cb(bytes);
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
    audio_cb: PacketCallback,
    button_cb: PacketCallback,
    sd_packet_cb: PacketCallback,
    disconnect_cb: DisconnectCallback,
}

impl OmiCentralManager {
    pub fn new() -> Self {
        let snapshot = Arc::new(Mutex::new(BleSnapshot::default()));
        let audio_cb: PacketCallback = Arc::new(Mutex::new(None));
        let button_cb: PacketCallback = Arc::new(Mutex::new(None));
        let sd_packet_cb: PacketCallback = Arc::new(Mutex::new(None));
        let disconnect_cb: DisconnectCallback = Arc::new(Mutex::new(None));
        let delegate = WeftBleDelegate::alloc().set_ivars(BleDelegateIvars {
            snapshot: snapshot.clone(),
            peripherals: Mutex::new(Vec::new()),
            active_peripheral: Mutex::new(None),
            characteristics: Mutex::new(HashMap::new()),
            audio_cb: audio_cb.clone(),
            button_cb: button_cb.clone(),
            sd_packet_cb: sd_packet_cb.clone(),
            disconnect_cb: disconnect_cb.clone(),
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
            button_cb,
            sd_packet_cb,
            disconnect_cb,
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

    pub fn set_button_callback<F>(&self, cb: F)
    where
        F: FnMut(&[u8]) + Send + 'static,
    {
        if let Ok(mut slot) = self.button_cb.lock() {
            *slot = Some(Box::new(cb));
        }
    }

    pub fn set_sd_packet_callback<F>(&self, cb: F)
    where
        F: FnMut(&[u8]) + Send + 'static,
    {
        if let Ok(mut slot) = self.sd_packet_cb.lock() {
            *slot = Some(Box::new(cb));
        }
    }

    pub fn set_disconnect_callback<F>(&self, cb: F)
    where
        F: FnMut() + Send + 'static,
    {
        if let Ok(mut slot) = self.disconnect_cb.lock() {
            *slot = Some(Box::new(cb));
        }
    }

    fn characteristic_target(
        &self,
        uuid: &str,
    ) -> Option<(Retained<CBPeripheral>, Retained<CBCharacteristic>)> {
        let lower = uuid.to_ascii_lowercase();
        let peripheral = self
            .delegate
            .ivars()
            .active_peripheral
            .lock()
            .ok()?
            .clone()?;
        let ch = self
            .delegate
            .ivars()
            .characteristics
            .lock()
            .ok()
            .and_then(|map| {
                map.get(&lower).cloned().or_else(|| {
                    if lower == protocol::BATTERY_LEVEL.to_ascii_lowercase() {
                        map.get("2a19").cloned()
                    } else {
                        None
                    }
                })
            })?;
        Some((peripheral, ch))
    }

    #[allow(unsafe_code)]
    pub fn read_characteristic(&self, uuid: &str) -> bool {
        let Some((peripheral, ch)) = self.characteristic_target(uuid) else {
            return false;
        };
        // SAFETY: 연결 중 retain된 CBPeripheral과 발견된 CBCharacteristic을 읽는다.
        unsafe { peripheral.readValueForCharacteristic(&ch) };
        true
    }

    #[allow(unsafe_code)]
    pub fn write_characteristic(&self, uuid: &str, bytes: &[u8]) -> bool {
        let Some((peripheral, ch)) = self.characteristic_target(uuid) else {
            return false;
        };
        let data = NSData::with_bytes(bytes);
        // SAFETY: 특성 properties에 맞는 write type으로 쓰기를 요청한다.
        unsafe {
            let props = ch.properties();
            let write_type = if props.contains(CBCharacteristicProperties::Write) {
                CBCharacteristicWriteType::WithResponse
            } else {
                CBCharacteristicWriteType::WithoutResponse
            };
            peripheral.writeValue_forCharacteristic_type(&data, &ch, write_type);
        }
        true
    }

    #[allow(unsafe_code)]
    pub fn set_notify(&self, uuid: &str, enabled: bool) -> bool {
        let Some((peripheral, ch)) = self.characteristic_target(uuid) else {
            return false;
        };
        // SAFETY: 연결 중 retain된 CBPeripheral과 발견된 CBCharacteristic의 알림을 설정한다.
        unsafe { peripheral.setNotifyValue_forCharacteristic(enabled, &ch) };
        true
    }

    pub fn write_led_dim(&self, percent: u8) -> bool {
        let value = clamp_omi_led_dim(percent);
        if !self.write_characteristic(protocol::LED_DIM, &[value]) {
            return false;
        }
        if let Ok(mut snap) = self.snapshot.lock() {
            snap.led_dim = Some(value);
        }
        true
    }

    pub fn write_mic_gain(&self, level: u8) -> bool {
        let value = clamp_omi_mic_gain(level);
        if !self.write_characteristic(protocol::MIC_GAIN, &[value]) {
            return false;
        }
        if let Ok(mut snap) = self.snapshot.lock() {
            snap.mic_gain = Some(value);
        }
        true
    }

    pub fn refresh_device_settings(&self) -> bool {
        let mut any = false;
        for uuid in [
            protocol::BATTERY_LEVEL,
            protocol::AUDIO_CODEC,
            protocol::LED_DIM,
            protocol::MIC_GAIN,
            protocol::STORAGE_CONTROL,
        ] {
            any |= self.read_characteristic(uuid);
        }
        any
    }

    pub fn refresh_storage_control(&self) -> bool {
        self.read_characteristic(protocol::STORAGE_CONTROL)
    }

    pub fn set_storage_notify(&self, enabled: bool) -> bool {
        self.set_notify(protocol::STORAGE_DATA, enabled)
    }

    pub fn send_storage_command(&self, bytes: &[u8]) -> bool {
        self.write_characteristic(protocol::STORAGE_DATA, bytes)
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
    pub settings_service: &'static str,
    pub led_dim: &'static str,
    pub mic_gain: &'static str,
    pub time_sync: &'static str,
    pub battery_level: &'static str,
    pub button_service: &'static str,
    pub button_trigger: &'static str,
    pub storage_service: &'static str,
    pub storage_control: &'static str,
    pub storage_data: &'static str,
}

pub fn omi_gatt_ids() -> OmiGattIds {
    OmiGattIds {
        omi_service: protocol::OMI_SERVICE,
        audio_data: protocol::AUDIO_DATA,
        audio_codec: protocol::AUDIO_CODEC,
        settings_service: protocol::SETTINGS_SERVICE,
        led_dim: protocol::LED_DIM,
        mic_gain: protocol::MIC_GAIN,
        time_sync: protocol::TIME_SYNC,
        battery_level: protocol::BATTERY_LEVEL,
        button_service: protocol::BUTTON_SERVICE,
        button_trigger: protocol::BUTTON_TRIGGER,
        storage_service: protocol::STORAGE_SERVICE,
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
        assert_eq!(ids.settings_service, protocol::SETTINGS_SERVICE);
        assert_eq!(ids.led_dim, protocol::LED_DIM);
        assert_eq!(ids.mic_gain, protocol::MIC_GAIN);
        assert_eq!(ids.time_sync, protocol::TIME_SYNC);
        assert_eq!(ids.button_service, protocol::BUTTON_SERVICE);
        assert_eq!(ids.button_trigger, protocol::BUTTON_TRIGGER);
        assert_eq!(ids.storage_service, protocol::STORAGE_SERVICE);
        assert!(!ids.storage_control.is_empty());
    }

    #[test]
    fn clamps_omi_gain_led_and_encodes_time_sync_le() {
        assert_eq!(clamp_omi_mic_gain(0), 0);
        assert_eq!(clamp_omi_mic_gain(4), 4);
        assert_eq!(clamp_omi_mic_gain(99), 8);
        assert_eq!(clamp_omi_led_dim(0), 0);
        assert_eq!(clamp_omi_led_dim(55), 55);
        assert_eq!(clamp_omi_led_dim(250), 100);
        assert_eq!(
            encode_time_sync(1_735_689_600),
            1_735_689_600u32.to_le_bytes()
        );
    }
}
