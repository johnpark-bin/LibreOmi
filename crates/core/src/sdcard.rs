//! SD 카드 전송 상태 머신. 받은 프레임은 바로 파일에 쓰고 메모리에 쌓지 않는다.
//! 다 받은 것을 확인하기 전에는 기기의 데이터를 지우라고 하지 않는다.

use std::{fs, io, path::PathBuf};

use crate::{
    protocol::{Codec, StorageCommand, StoragePacket, StorageStatus, parse_storage},
    recording::RecordingWriter,
};

/// 이 펌웨어는 녹음을 1번 파일 하나에 둔다.
const FILE: u8 = 1;
/// 이보다 짧은 데이터는 옮길 만한 녹음이 아니다.
const MIN_SECONDS: u32 = 10;
/// 데이터가 이만큼 끊기면 받은 곳부터 다시 요청한다.
const STALL_MS: i64 = 5_000;
const MAX_STALLS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    pub codec: Codec,
    pub offset: u32,
    pub total: u32,
    pub seconds: u32,
}

impl Pending {
    /// `list`는 저장소 제어 특성의 값이다. 옮길 것이 없으면 `None`.
    pub fn from_list(list: &[i32], codec: Codec) -> Option<Self> {
        let total = u32::try_from(*list.first()?).ok()?;
        let offset = u32::try_from(list.get(1).copied().unwrap_or(0)).ok()?;
        let seconds =
            total.checked_sub(offset)? / (codec.frame_bytes() * codec.frames_per_second());
        (seconds >= MIN_SECONDS).then_some(Self {
            codec,
            offset,
            total,
            seconds,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SdError {
    /// 재촉해도 데이터가 오지 않는다.
    Stalled,
    /// 완료라고 했지만 받은 양이 모자라거나 모르는 패킷이 섞였다.
    Incomplete {
        received: u32,
        expected: u32,
    },
    Empty,
    Device(u8),
    Disk,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Continue,
    /// 기기에 쓸 명령.
    Send(Vec<u8>),
    /// 파일을 닫았다. 저장소에 등록한 뒤 기기에서 지운다.
    Done(PathBuf),
    Failed(SdError),
}

#[derive(Debug)]
pub struct Transfer {
    pub pending: Pending,
    path: PathBuf,
    writer: Option<RecordingWriter>,
    received: u32,
    unknown: u32,
    stalls: u32,
    stall_at: i64,
    shown_percent: u32,
}

impl Transfer {
    pub fn new(pending: Pending, path: PathBuf, now: i64) -> io::Result<Self> {
        Ok(Self {
            pending,
            writer: Some(RecordingWriter::create(&path)?),
            path,
            received: 0,
            unknown: 0,
            stalls: 0,
            stall_at: now + STALL_MS,
            shown_percent: 0,
        })
    }

    /// 연결이 끊겼다 돌아온 뒤에도 같은 데이터면 받은 곳부터 잇는다.
    pub fn continues(&self, pending: &Pending) -> bool {
        self.writer.is_some()
            && self.pending.codec == pending.codec
            && self.pending.offset == pending.offset
            && self.pending.total <= pending.total
    }

    /// 처음과 이어받기에 모두 쓴다.
    pub fn read_command(&mut self, now: i64) -> Vec<u8> {
        self.stall_at = now + STALL_MS;
        StorageCommand::Read {
            file: FILE,
            offset: self.pending.offset + self.received,
        }
        .encode()
    }

    pub fn clear_command() -> Vec<u8> {
        StorageCommand::Clear { file: FILE }.encode()
    }

    fn expected(&self) -> u32 {
        self.pending.total - self.pending.offset
    }

    /// 0에서 1.
    pub fn progress(&self) -> f32 {
        (self.received as f32 / self.expected() as f32).min(1.0)
    }

    /// 1%마다 한 번만 값을 준다. 패킷마다 화면을 깨우지 않는다.
    pub fn progress_step(&mut self) -> Option<f32> {
        let percent = (self.progress() * 100.0) as u32;
        (std::mem::replace(&mut self.shown_percent, percent) != percent).then(|| self.progress())
    }

    pub fn deadline(&self) -> i64 {
        self.stall_at
    }

    pub fn packet(&mut self, raw: &[u8], now: i64) -> Step {
        let frames = match parse_storage(raw) {
            StoragePacket::Status(status) => return self.status(status),
            StoragePacket::Unknown => {
                self.unknown += 1;
                return Step::Continue;
            }
            // 기기의 오프셋은 프레임 길이가 아니라 데이터 구역의 크기로 나아간다.
            StoragePacket::Frame(frame) => {
                self.received += 80;
                vec![frame]
            }
            StoragePacket::Frames(frames) => {
                self.received += 440;
                frames
            }
        };
        self.stalls = 0;
        self.stall_at = now + STALL_MS;
        let Some(writer) = &mut self.writer else {
            return Step::Failed(SdError::Disk);
        };
        for frame in frames {
            if writer.write(frame).is_err() {
                return self.fail(SdError::Disk);
            }
        }
        Step::Continue
    }

    fn status(&mut self, status: StorageStatus) -> Step {
        match status {
            StorageStatus::Ready => Step::Continue,
            StorageStatus::TransferComplete => {
                if self.received < self.expected() || self.unknown > 0 {
                    return self.fail(SdError::Incomplete {
                        received: self.received,
                        expected: self.expected(),
                    });
                }
                match self.writer.take().map(RecordingWriter::finish) {
                    Some(Ok(())) => Step::Done(self.path.clone()),
                    _ => self.fail(SdError::Disk),
                }
            }
            StorageStatus::FileEmpty => self.fail(SdError::Empty),
            StorageStatus::BadFileSize => self.fail(SdError::Device(3)),
            StorageStatus::Error(code) => self.fail(SdError::Device(code)),
        }
    }

    pub fn tick(&mut self, now: i64) -> Step {
        if now < self.stall_at {
            return Step::Continue;
        }
        self.stalls += 1;
        if self.stalls > MAX_STALLS {
            return self.fail(SdError::Stalled);
        }
        Step::Send(self.read_command(now))
    }

    fn fail(&mut self, error: SdError) -> Step {
        self.discard();
        Step::Failed(error)
    }

    /// 받던 파일을 지운다. 기기에는 원본이 그대로 있다.
    pub fn discard(&mut self) {
        self.writer = None;
        // 못 지운 조각 파일은 다음 실행이 치운다.
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backend::AudioFormat, recording::RecordingFile};

    const TOTAL: i32 = 88_000;

    fn block(frames: u8) -> Vec<u8> {
        let mut raw = Vec::new();
        for i in 0..frames {
            raw.push(80);
            raw.extend([i; 80]);
        }
        raw.resize(440, 0);
        raw
    }

    fn transfer(dir: &tempfile::TempDir) -> Transfer {
        let pending = Pending::from_list(&[TOTAL, 0], Codec::Opus).unwrap();
        Transfer::new(pending, dir.path().join("a.part"), 0).unwrap()
    }

    #[test]
    fn pending_data() {
        let pending = |list: &[i32]| Pending::from_list(list, Codec::Opus).map(|p| p.seconds);
        assert_eq!(pending(&[TOTAL, 0]), Some(11));
        assert_eq!(pending(&[TOTAL]), Some(11));
        assert_eq!(pending(&[TOTAL, 8_000]), Some(10));
        for none in [
            &[][..],
            &[0, 0],
            &[-1, 0],
            &[79_999, 0],
            &[TOTAL, TOTAL + 1],
            &[TOTAL, -1],
        ] {
            assert_eq!(pending(none), None, "{none:?}");
        }
    }

    #[test]
    fn a_full_transfer_writes_every_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut t = transfer(&dir);
        assert_eq!(t.read_command(0), [0, 1, 0, 0, 0, 0]);
        assert_eq!(t.packet(&[0], 0), Step::Continue);
        for _ in 0..TOTAL / 440 {
            assert_eq!(t.packet(&block(5), 0), Step::Continue);
        }
        assert_eq!(t.progress(), 1.0);
        let Step::Done(path) = t.packet(&[100], 0) else {
            panic!()
        };
        let recording = RecordingFile {
            path,
            format: AudioFormat::Opus,
            started_at: 0,
        };
        assert_eq!(recording.frames().unwrap().count(), 1_000);
    }

    #[test]
    fn an_incomplete_transfer_is_a_failure() {
        for (packets, extra) in [(199, None), (200, Some(vec![0; 7]))] {
            let dir = tempfile::tempdir().unwrap();
            let mut t = transfer(&dir);
            for _ in 0..packets {
                t.packet(&block(5), 0);
            }
            if let Some(raw) = extra {
                t.packet(&raw, 0);
            }
            assert!(matches!(
                t.packet(&[100], 0),
                Step::Failed(SdError::Incomplete { .. })
            ));
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        }
        for (code, error) in [(4, SdError::Empty), (9, SdError::Device(9))] {
            let dir = tempfile::tempdir().unwrap();
            assert_eq!(transfer(&dir).packet(&[code], 0), Step::Failed(error));
        }
    }

    #[test]
    fn a_stall_resumes_from_the_received_offset() {
        let dir = tempfile::tempdir().unwrap();
        let mut t = transfer(&dir);
        t.packet(&block(5), 1_000);
        assert_eq!(t.tick(1_000 + STALL_MS - 1), Step::Continue);
        let mut now = t.deadline();
        assert_eq!(t.tick(now), Step::Send(vec![0, 1, 0, 0, 1, 184]));
        // 다시 연결돼도 같은 데이터면 이어진다.
        let same = Pending::from_list(&[TOTAL + 440, 0], Codec::Opus).unwrap();
        let other = Pending::from_list(&[TOTAL, 440], Codec::Opus).unwrap();
        assert!(t.continues(&same) && !t.continues(&other));
        for _ in 1..MAX_STALLS {
            now = t.deadline();
            assert!(matches!(t.tick(now), Step::Send(_)));
        }
        assert_eq!(t.tick(t.deadline()), Step::Failed(SdError::Stalled));
        assert!(!t.continues(&same));
    }
}
