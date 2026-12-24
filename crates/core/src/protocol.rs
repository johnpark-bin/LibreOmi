//! Omi GATT 프로토콜의 상수와 파서. 값의 원본 설명은 docs/05-omi-ble-protocol.md이고,
//! 코드에서는 이 모듈만 그 값을 가진다.

pub const OMI_SERVICE: &str = "19b10000-e8f2-537e-4f6c-d104768a1214";
pub const AUDIO_DATA: &str = "19b10001-e8f2-537e-4f6c-d104768a1214";
pub const AUDIO_CODEC: &str = "19b10002-e8f2-537e-4f6c-d104768a1214";
pub const SETTINGS_SERVICE: &str = "19b10010-e8f2-537e-4f6c-d104768a1214";
pub const LED_DIM: &str = "19b10011-e8f2-537e-4f6c-d104768a1214";
pub const MIC_GAIN: &str = "19b10012-e8f2-537e-4f6c-d104768a1214";
pub const SPEAKER_SERVICE: &str = "cab1ab95-2ea5-4f4d-bb56-874b72cfc984";
pub const SPEAKER_DATA: &str = "cab1ab96-2ea5-4f4d-bb56-874b72cfc984";
pub const BUTTON_SERVICE: &str = "23ba7924-0000-1000-7450-346eac492e92";
pub const BUTTON_TRIGGER: &str = "23ba7925-0000-1000-7450-346eac492e92";
pub const STORAGE_SERVICE: &str = "30295780-4301-eabd-2904-2849adfeae43";
pub const STORAGE_DATA: &str = "30295781-4301-eabd-2904-2849adfeae43";
pub const STORAGE_CONTROL: &str = "30295782-4301-eabd-2904-2849adfeae43";
/// 유닉스 초 u32 LE를 쓰면 기기의 시계가 맞는다.
pub const TIME_SYNC: &str = "19b10031-e8f2-537e-4f6c-d104768a1214";
pub const BATTERY_SERVICE: &str = "0000180f-0000-1000-8000-00805f9b34fb";
pub const BATTERY_LEVEL: &str = "00002a19-0000-1000-8000-00805f9b34fb";
pub const DEVICE_INFO_SERVICE: &str = "0000180a-0000-1000-8000-00805f9b34fb";
pub const MODEL_NUMBER: &str = "00002a24-0000-1000-8000-00805f9b34fb";
pub const FIRMWARE_REVISION: &str = "00002a26-0000-1000-8000-00805f9b34fb";
pub const HARDWARE_REVISION: &str = "00002a27-0000-1000-8000-00805f9b34fb";
pub const MANUFACTURER_NAME: &str = "00002a29-0000-1000-8000-00805f9b34fb";

/// 오디오 알림 하나(헤더 3 + Opus 80)가 잘리지 않으려면 ATT 헤더 3바이트를 더한 86이 필요하다.
pub const MINIMUM_USABLE_MTU: u32 = 86;

pub fn is_mtu_sufficient(mtu: u32) -> bool {
    mtu >= MINIMUM_USABLE_MTU
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Pcm8,
    Opus,
    OpusFs320,
}

impl Codec {
    /// 모르는 ID는 `None`이다. 추측해서 재생하면 잡음이 그럴듯한 전사로 바뀐다.
    pub fn from_id(id: u8) -> Option<Self> {
        match id {
            1 => Some(Self::Pcm8),
            20 => Some(Self::Opus),
            21 => Some(Self::OpusFs320),
            _ => None,
        }
    }

    pub fn id(self) -> u8 {
        match self {
            Self::Pcm8 => 1,
            Self::Opus => 20,
            Self::OpusFs320 => 21,
        }
    }

    pub fn frames_per_second(self) -> u32 {
        match self {
            Self::Pcm8 | Self::Opus => 100,
            Self::OpusFs320 => 50,
        }
    }

    /// 프레임 하나의 페이로드 바이트 수.
    pub fn frame_bytes(self) -> u32 {
        match self {
            Self::Pcm8 => 160,
            Self::Opus => 80,
            Self::OpusFs320 => 120,
        }
    }

    pub fn is_opus(self) -> bool {
        self != Self::Pcm8
    }
}

/// 오디오 알림: `[index lo][index hi][frame][payload…]`.
#[derive(Debug, PartialEq, Eq)]
pub struct AudioPacket<'a> {
    pub index: u16,
    pub frame: u8,
    pub payload: &'a [u8],
}

pub fn parse_audio(raw: &[u8]) -> Option<AudioPacket<'_>> {
    match raw {
        [lo, hi, frame, payload @ ..] if !payload.is_empty() => Some(AudioPacket {
            index: u16::from_le_bytes([*lo, *hi]),
            frame: *frame,
            payload,
        }),
        _ => None,
    }
}

/// 패킷 번호가 건너뛴 횟수. BLE 상태를 보는 지표다. 번호는 65535 다음에 0으로 돈다.
#[derive(Debug, Default)]
pub struct GapCounter {
    last: Option<u16>,
    gaps: u64,
}

impl GapCounter {
    /// 이 패킷 앞에서 번호가 건너뛰었으면 `true`.
    pub fn note(&mut self, index: u16) -> bool {
        let gap = self
            .last
            .replace(index)
            .is_some_and(|last| last.wrapping_add(1) != index);
        self.gaps += u64::from(gap);
        gap
    }

    pub fn gaps(&self) -> u64 {
        self.gaps
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonEvent {
    SingleTap,
    DoubleTap,
    LongPressStart,
    SingleTapRelease,
    LongPressEnd,
    Unknown,
}

pub fn parse_button(raw: &[u8]) -> Option<ButtonEvent> {
    let code = u32::from_le_bytes(*raw.first_chunk()?);
    Some(match code {
        1 => ButtonEvent::SingleTap,
        2 => ButtonEvent::DoubleTap,
        3 => ButtonEvent::LongPressStart,
        4 => ButtonEvent::SingleTapRelease,
        5 => ButtonEvent::LongPressEnd,
        _ => ButtonEvent::Unknown,
    })
}

/// 저장소 제어 특성 값: 연속한 i32 LE `[전체 바이트, 오프셋, …]`. 4바이트가 안 되는 꼬리는 버린다.
pub fn parse_storage_list(raw: &[u8]) -> Vec<i32> {
    raw.as_chunks::<4>()
        .0
        .iter()
        .map(|b| i32::from_le_bytes(*b))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageCommand {
    Read { file: u8, offset: u32 },
    Clear { file: u8 },
    Stop,
}

impl StorageCommand {
    /// 읽기와 지우기는 오프셋이 빅엔디언인 6바이트, 멈춤만 1바이트다.
    pub fn encode(self) -> Vec<u8> {
        let six = |command: u8, file: u8, offset: u32| {
            let o = offset.to_be_bytes();
            vec![command, file, o[0], o[1], o[2], o[3]]
        };
        match self {
            Self::Read { file, offset } => six(0, file, offset),
            Self::Clear { file } => six(1, file, 0),
            Self::Stop => vec![3],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageStatus {
    Ready,
    BadFileSize,
    FileEmpty,
    TransferComplete,
    Error(u8),
}

#[derive(Debug, PartialEq, Eq)]
pub enum StoragePacket<'a> {
    Status(StorageStatus),
    /// 83바이트 패킷의 프레임 하나.
    Frame(&'a [u8]),
    /// 440바이트 패킷의 프레임들.
    Frames(Vec<&'a [u8]>),
    Unknown,
}

pub fn parse_storage(raw: &[u8]) -> StoragePacket<'_> {
    match raw.len() {
        1 => StoragePacket::Status(match raw[0] {
            0 => StorageStatus::Ready,
            3 => StorageStatus::BadFileSize,
            4 => StorageStatus::FileEmpty,
            100 => StorageStatus::TransferComplete,
            code => StorageStatus::Error(code),
        }),
        // 펌웨어가 적은 길이가 실제보다 크면 있는 만큼만 쓴다.
        83 => StoragePacket::Frame(&raw[4..4 + usize::from(raw[3]).min(79)]),
        440 => StoragePacket::Frames(storage_frames(raw)),
        _ => StoragePacket::Unknown,
    }
}

/// 440바이트 묶음: `[길이][프레임]`의 반복이고 길이 0은 채움이다.
pub fn storage_frames(raw: &[u8]) -> Vec<&[u8]> {
    let mut frames = Vec::new();
    let mut at = 0;
    while at + 1 < raw.len() {
        let len = usize::from(raw[at]);
        if len == 0 {
            at += 1;
            continue;
        }
        // 다 들어가지 못한 프레임은 길이만 적히고 다음 묶음에 다시 온다. 펌웨어는 마지막 바이트까지
        // 채우지 않으므로 거기서 딱 끝나는 것도 버린다.
        if at + 1 + len >= raw.len() {
            break;
        }
        frames.push(&raw[at + 1..at + 1 + len]);
        at += len + 1;
    }
    frames
}

/// 링 저장소의 명령. 여러 바이트 값은 빅엔디언이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingCommand {
    Info,
    Read { start: u64, count: u32 },
    Advance { next: u64 },
    Clear,
    Stop,
}

impl RingCommand {
    pub fn encode(self) -> Vec<u8> {
        match self {
            Self::Info => vec![0x10],
            Self::Read { start, count } => {
                [&[0x11][..], &start.to_be_bytes(), &count.to_be_bytes()].concat()
            }
            Self::Advance { next } => [&[0x12][..], &next.to_be_bytes()].concat(),
            Self::Clear => vec![0x13],
            Self::Stop => vec![3],
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RingPacket<'a> {
    Ack(u8),
    Info {
        read: u64,
        write: u64,
    },
    /// 레코드 경계와 맞지 않는 바이트.
    Data(&'a [u8]),
    Done {
        status: u8,
        next: u64,
    },
    Begin {
        start: u64,
    },
    Unknown,
}

pub fn parse_ring(raw: &[u8]) -> RingPacket<'_> {
    let long = |at: usize| {
        raw.get(at..)
            .and_then(|b| b.first_chunk())
            .map(|b| u64::from_be_bytes(*b))
    };
    let parsed = match raw {
        [1, status, ..] => Some(RingPacket::Ack(*status)),
        [2, ..] => long(1)
            .zip(long(9))
            .map(|(read, write)| RingPacket::Info { read, write }),
        [3, bytes @ ..] => Some(RingPacket::Data(bytes)),
        [4, status, ..] => long(2).map(|next| RingPacket::Done {
            status: *status,
            next,
        }),
        [5, ..] => long(1).map(|start| RingPacket::Begin { start }),
        _ => None,
    };
    parsed.unwrap_or(RingPacket::Unknown)
}

/// 위치 응답이 이 펌웨어는 앱이 지우라고 할 때까지 녹음을 갖고 있는다고 알리는지.
pub fn ring_keeps_records(info: &[u8]) -> bool {
    info.get(31).is_some_and(|caps| caps & 1 != 0)
}

/// 레코드 머리의 시각 값이 켜진 뒤의 초이면 그 초.
pub fn ring_uptime(stamp: u32) -> Option<u32> {
    (stamp & 0x8000_0000 != 0).then_some(stamp & 0x7FFF_FFFF)
}

/// 기기 정보 문자열. 깨진 바이트는 치환하고 끝의 NUL과 공백을 뗀다.
pub fn decode_device_info(raw: &[u8]) -> String {
    let end = raw.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
    String::from_utf8_lossy(&raw[..end]).trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_ids() {
        assert_eq!(Codec::from_id(1), Some(Codec::Pcm8));
        assert_eq!(Codec::from_id(20), Some(Codec::Opus));
        assert_eq!(Codec::from_id(21), Some(Codec::OpusFs320));
        for id in [0, 2, 255] {
            assert_eq!(Codec::from_id(id), None);
        }
    }

    #[test]
    fn mtu_boundary() {
        for (mtu, ok) in [(23, false), (85, false), (86, true), (512, true)] {
            assert_eq!(is_mtu_sufficient(mtu), ok, "{mtu}");
        }
    }

    #[test]
    fn audio_header() {
        for short in [&[][..], &[1], &[1, 2, 3]] {
            assert_eq!(parse_audio(short), None);
        }
        let one = parse_audio(&[1, 0, 5, 0xAB]).unwrap();
        assert_eq!((one.index, one.frame, one.payload), (1, 5, &[0xAB][..]));

        let mut raw = vec![0x34, 0x12, 7];
        raw.extend(0..80u8);
        let packet = parse_audio(&raw).unwrap();
        assert_eq!(packet.index, 0x1234);
        assert_eq!(packet.payload, (0..80u8).collect::<Vec<_>>());
    }

    #[test]
    fn gaps_ignore_first_packet_and_wraparound() {
        let mut counter = GapCounter::default();
        let seen: Vec<_> = [65534, 65535, 0, 1, 3, 3]
            .into_iter()
            .map(|i| counter.note(i))
            .collect();
        assert_eq!(seen, [false, false, false, false, true, true]);
        assert_eq!(counter.gaps(), 2);
    }

    #[test]
    fn button_reads_whole_le_u32() {
        assert_eq!(parse_button(&[]), None);
        assert_eq!(parse_button(&[1, 0, 0]), None);
        let expected = [
            (0, ButtonEvent::Unknown),
            (1, ButtonEvent::SingleTap),
            (2, ButtonEvent::DoubleTap),
            (3, ButtonEvent::LongPressStart),
            (4, ButtonEvent::SingleTapRelease),
            (5, ButtonEvent::LongPressEnd),
            (6, ButtonEvent::Unknown),
            (255, ButtonEvent::Unknown),
        ];
        for (code, event) in expected {
            assert_eq!(parse_button(&[code, 0, 0, 0, 0xFF]), Some(event), "{code}");
        }
        assert_eq!(parse_button(&[1, 1, 0, 0]), Some(ButtonEvent::Unknown));
        assert_eq!(parse_button(&[0, 0, 0, 1]), Some(ButtonEvent::Unknown));
    }

    #[test]
    fn storage_list_is_signed_le_and_drops_partial_tail() {
        assert!(parse_storage_list(&[]).is_empty());
        assert_eq!(
            parse_storage_list(&[0x2C, 1, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 9, 9]),
            [300, -1]
        );
    }

    #[test]
    fn storage_commands() {
        let read = StorageCommand::Read {
            file: 1,
            offset: 0x0102_0304,
        };
        assert_eq!(read.encode(), [0, 1, 1, 2, 3, 4]);
        assert_eq!(
            StorageCommand::Clear { file: 2 }.encode(),
            [1, 2, 0, 0, 0, 0]
        );
        assert_eq!(StorageCommand::Stop.encode(), [3]);
    }

    #[test]
    fn storage_status_codes() {
        for (code, status) in [
            (0, StorageStatus::Ready),
            (3, StorageStatus::BadFileSize),
            (4, StorageStatus::FileEmpty),
            (100, StorageStatus::TransferComplete),
            (77, StorageStatus::Error(77)),
        ] {
            assert_eq!(parse_storage(&[code]), StoragePacket::Status(status));
        }
    }

    #[test]
    fn storage_single_frame_clamps_declared_length() {
        for (declared, actual) in [(0, 0), (10, 10), (79, 79), (200, 79)] {
            let mut raw = [7u8; 83];
            raw[3] = declared;
            assert_eq!(
                parse_storage(&raw),
                StoragePacket::Frame(&[7; 79][..actual]),
                "{declared}"
            );
        }
    }

    #[test]
    fn storage_multi_frame() {
        let mut raw = [0u8; 440];
        raw[..8].copy_from_slice(&[3, 0xAA, 0xBB, 0xCC, 0, 2, 1, 2]);
        assert_eq!(
            parse_storage(&raw),
            StoragePacket::Frames(vec![&[0xAA, 0xBB, 0xCC], &[1, 2]])
        );
        // 끝을 넘는 레코드와, 관찰된 대로 마지막 바이트에서 딱 끝나는 레코드.
        for (at, len) in [(438, 5), (437, 2)] {
            let mut raw = [0u8; 440];
            raw[at] = len;
            assert_eq!(parse_storage(&raw), StoragePacket::Frames(vec![]));
        }
    }

    #[test]
    fn ring_commands_and_packets() {
        let read = RingCommand::Read {
            start: 258,
            count: 3,
        };
        assert_eq!(read.encode(), [0x11, 0, 0, 0, 0, 0, 0, 1, 2, 0, 0, 0, 3]);
        let advance = RingCommand::Advance { next: 1 };
        assert_eq!(advance.encode(), [0x12, 0, 0, 0, 0, 0, 0, 0, 1]);

        let mut info = vec![2];
        info.extend(7u64.to_be_bytes());
        info.extend(9u64.to_be_bytes());
        info.resize(31, 0);
        assert_eq!(parse_ring(&info), RingPacket::Info { read: 7, write: 9 });
        assert_eq!(parse_ring(&[1, 9]), RingPacket::Ack(9));
        assert_eq!(parse_ring(&[3, 5, 6]), RingPacket::Data(&[5, 6]));
        let done = RingPacket::Done { status: 0, next: 5 };
        assert_eq!(parse_ring(&[4, 0, 0, 0, 0, 0, 0, 0, 0, 5]), done);
        for short in [&[][..], &[1], &[2, 0], &[4, 0, 1], &[5], &[6, 0]] {
            assert_eq!(parse_ring(short), RingPacket::Unknown, "{short:?}");
        }
    }

    #[test]
    fn storage_other_lengths_are_unknown() {
        for len in [0, 2, 10, 82, 84, 439, 441] {
            assert_eq!(parse_storage(&vec![0; len]), StoragePacket::Unknown);
        }
    }

    #[test]
    fn device_info_strings() {
        for (raw, text) in [
            (&b""[..], ""),
            (b"\0\0", ""),
            (b"Omi DevKit\0\0", "Omi DevKit"),
            (b"  1.0.4  ", "1.0.4"),
            (b"\xFFA", "\u{FFFD}A"),
        ] {
            assert_eq!(decode_device_info(raw), text);
        }
    }
}
