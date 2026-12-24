//! 기기에서 마지막으로 읽은 상태. 끊긴 뒤에도 보이려고 남긴다. 스펙: docs/specs/device-status.md.

use serde::{Deserialize, Serialize};

use crate::{
    protocol::{Codec, parse_storage_list},
    sdcard::{Pending, ring_status},
    settings::Settings,
    store::{Result, Store},
};

const KEY: &str = "device_status";

/// 기기 저장소의 용량.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceStorage {
    pub used_bytes: u64,
    /// 옮길 녹음의 길이. 옮길 만큼 쌓이지 않았으면 0이다.
    pub pending_seconds: u32,
    /// 펌웨어 3.0.20 전에는 알 수 없다.
    pub free_bytes: Option<u64>,
    /// 더 녹음할 수 있는 시간.
    pub free_seconds: Option<u32>,
    /// `false`면 기기가 녹음을 저장하지 않는다.
    pub clock_valid: Option<bool>,
}

impl DeviceStorage {
    /// `raw`는 저장소 제어 특성의 값이다. 저장소가 없거나 코덱을 모르면 `None`.
    pub fn parse(raw: &[u8], codec: Option<u8>) -> Option<Self> {
        let list = parse_storage_list(raw);
        let codec = codec.and_then(Codec::from_id).filter(|c| c.is_opus())?;
        let pending_seconds = Pending::from_list(&list, codec).map_or(0, |p| p.seconds);
        if let Some(ring) = ring_status(&list) {
            return Some(Self {
                used_bytes: ring.used.into(),
                pending_seconds,
                free_bytes: Some(ring.free.into()),
                free_seconds: Some(ring.seconds(ring.free, codec)),
                clock_valid: Some(ring.clock_valid),
            });
        }
        let total = u64::try_from(*list.first()?).ok()?;
        let offset = u64::try_from(list.get(1).copied().unwrap_or(0)).ok()?;
        Some(Self {
            used_bytes: total.saturating_sub(offset),
            pending_seconds,
            free_bytes: None,
            free_seconds: None,
            clock_valid: None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceStatus {
    /// 기기와 마지막으로 이어져 있던 때.
    pub checked_at: i64,
    pub battery: Option<u8>,
    pub storage: Option<DeviceStorage>,
}

/// 저장한 기기가 바뀌면 옛 기기의 값은 버린다.
#[derive(Serialize, Deserialize)]
struct Saved {
    device: String,
    status: DeviceStatus,
}

impl DeviceStatus {
    pub fn load(store: &Store) -> Result<Option<Self>> {
        let device = Settings::load(store)?.saved_device_id;
        let saved: Option<Saved> = store.get(KEY)?;
        Ok(saved
            .filter(|s| !device.is_empty() && s.device == device)
            .map(|s| s.status))
    }

    pub fn save(self, store: &Store) -> Result<()> {
        let device = Settings::load(store)?.saved_device_id;
        store.put(
            KEY,
            &Saved {
                device,
                status: self,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn a_ring_reports_free_space_and_clock() {
        // 레코드 36,000개는 한 시간이다. 빈 공간은 i32를 넘는다.
        let status =
            DeviceStorage::parse(&raw(&[36_000 * 444, 36_000, 3_000_000_000, 0]), Some(21));
        assert_eq!(
            status,
            Some(DeviceStorage {
                used_bytes: 15_984_000,
                pending_seconds: 3_600,
                free_bytes: Some(3_000_000_000),
                free_seconds: Some(675_675),
                clock_valid: Some(false),
            })
        );
        let empty = DeviceStorage::parse(&raw(&[0, 0, 4_440, 1]), Some(21)).unwrap();
        assert_eq!((empty.used_bytes, empty.pending_seconds), (0, 0));
        assert_eq!(empty.clock_valid, Some(true));
    }

    #[test]
    fn old_firmware_does_not_know_the_free_space() {
        let status = DeviceStorage::parse(&raw(&[88_000, 8_000]), Some(20)).unwrap();
        assert_eq!((status.used_bytes, status.pending_seconds), (80_000, 10));
        assert_eq!((status.free_bytes, status.clock_valid), (None, None));
    }

    #[test]
    fn no_storage_or_an_unknown_codec_is_none() {
        assert_eq!(DeviceStorage::parse(&[], Some(21)), None);
        assert_eq!(DeviceStorage::parse(&raw(&[88_000, 0]), None), None);
    }

    #[test]
    fn the_last_value_belongs_to_the_saved_device() {
        let store = Store::open_in_memory().unwrap();
        let status = DeviceStatus {
            checked_at: 5,
            battery: Some(80),
            storage: None,
        };
        let device = |id: &str| {
            let settings = Settings {
                saved_device_id: id.into(),
                ..Settings::default()
            };
            settings.save(&store).unwrap();
        };
        assert_eq!(DeviceStatus::load(&store).unwrap(), None);
        device("a");
        status.save(&store).unwrap();
        assert_eq!(DeviceStatus::load(&store).unwrap(), Some(status));
        device("b");
        assert_eq!(DeviceStatus::load(&store).unwrap(), None);
        device("");
        status.save(&store).unwrap();
        assert_eq!(DeviceStatus::load(&store).unwrap(), None);
    }
}
