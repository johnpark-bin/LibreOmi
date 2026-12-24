//! 링 저장소(펌웨어 3.0.20부터) 전송 상태 머신. 규약은 docs/05-omi-ble-protocol.md에 있다.
//!
//! 이 펌웨어는 읽어 간 만큼 기기에서 스스로 지운다. 그래서 받은 것은 어떤 경우에도 버리지 않는다.
//! 실패하거나 취소해도 받은 데까지를 녹음으로 넘기고, 앱이 죽으면 다음 실행이 조각 파일을 거둔다.

use std::{
    io,
    path::{Path, PathBuf},
};

use crate::{
    model::new_id,
    protocol::{RingCommand, RingPacket, parse_ring, storage_frames},
    recording::RecordingWriter,
    sdcard::{SdError, Step},
    session::SILENCE_MS,
};

pub const RECORD_LEN: usize = 444;
/// 한 번에 읽을 레코드 수. 알림이 하나 빠지면 그 요청의 나머지를 못 읽으므로 크게 잡지 않는다.
const CHUNK: u32 = 1_024;
/// 말이 이어져도 여기서 녹음을 나눈다.
const MAX_MS: i64 = 3_600_000;
const STALL_MS: i64 = 5_000;
const MAX_STALLS: u32 = 3;
/// 펌웨어는 시각이 이보다 앞이면 저장하지 않는다. 어긋난 레코드를 가려내는 데 쓴다.
const EARLIEST_S: i64 = 1_700_000_000;
const DAY_MS: i64 = 86_400_000;
const INVALID_COMMAND: u8 = 6;
const PART_PREFIX: &str = "ring-";

/// 조각 파일 이름에 적어 둔 시작 시각.
pub fn part_started_at(name: &str) -> Option<i64> {
    let (at, _) = name
        .strip_prefix(PART_PREFIX)?
        .strip_suffix(".part")?
        .split_once('-')?;
    at.parse().ok()
}

#[derive(Debug)]
struct Open {
    writer: RecordingWriter,
    path: PathBuf,
    started_at: i64,
    last_at: i64,
}

#[derive(Debug)]
pub struct Ring {
    dir: PathBuf,
    open: Option<Open>,
    /// 레코드 경계와 맞지 않게 오는 데이터.
    buffer: Vec<u8>,
    /// 다음에 받을 레코드 번호.
    next: Option<u64>,
    /// 지금 요청이 시작한 번호.
    asked: u64,
    first: u64,
    end: u64,
    stalls: u32,
    stall_at: i64,
    shown_percent: u32,
}

impl Ring {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            open: None,
            buffer: Vec::new(),
            next: None,
            asked: 0,
            first: 0,
            end: 0,
            stalls: 0,
            stall_at: 0,
            shown_percent: 0,
        }
    }

    /// 처음과 이어받기에 모두 쓴다. 어디부터 읽을지는 기기의 답을 보고 정한다.
    pub fn start(&mut self, now: i64) -> Vec<u8> {
        self.stalls = 0;
        self.stall_at = now + STALL_MS;
        RingCommand::Info.encode()
    }

    pub fn deadline(&self) -> i64 {
        self.stall_at
    }

    /// 1%마다 한 번만 값을 준다.
    pub fn progress_step(&mut self) -> Option<f32> {
        let done = self.next?.saturating_sub(self.first) as f32;
        let progress = (done / self.end.saturating_sub(self.first).max(1) as f32).min(1.0);
        let percent = (progress * 100.0) as u32;
        (std::mem::replace(&mut self.shown_percent, percent) != percent).then_some(progress)
    }

    pub fn packet(&mut self, raw: &[u8], now: i64) -> Vec<Step> {
        let mut steps = Vec::new();
        match parse_ring(raw) {
            RingPacket::Info { read, write } => self.info(read, write, now, &mut steps),
            RingPacket::Begin { start } => {
                self.buffer.clear();
                self.next = Some(start);
            }
            RingPacket::Data(bytes) => {
                self.stalls = 0;
                self.stall_at = now + STALL_MS;
                if self.data(bytes, now, &mut steps).is_err() {
                    self.fail(SdError::Disk, &mut steps);
                }
            }
            RingPacket::Done { status: 0, next } => self.done(next, now, &mut steps),
            RingPacket::Ack(INVALID_COMMAND) => {
                self.fail(SdError::Device(INVALID_COMMAND), &mut steps);
            }
            // 나머지 오류는 시간이 지나면 처음부터 다시 묻는다.
            RingPacket::Done { .. } | RingPacket::Ack(_) | RingPacket::Unknown => {}
        }
        steps
    }

    fn info(&mut self, read: u64, write: u64, now: i64, steps: &mut Vec<Step>) {
        // 끊긴 순간에 받은 몇 개는 기기가 지우지 못하고 다시 내놓는다.
        let start = match self.next {
            Some(next) if next <= write && (read..=read + u64::from(CHUNK)).contains(&next) => next,
            _ => read,
        };
        if self.next.is_none() {
            self.first = start;
        }
        self.end = write;
        self.read_from(start, now, steps);
    }

    fn read_from(&mut self, start: u64, now: i64, steps: &mut Vec<Step>) {
        self.buffer.clear();
        self.next = Some(start);
        if start >= self.end {
            self.close(steps);
            steps.push(Step::Finished);
            return;
        }
        self.asked = start;
        self.stall_at = now + STALL_MS;
        let count = u32::try_from(self.end - start).unwrap_or(CHUNK).min(CHUNK);
        steps.push(Step::Send(RingCommand::Read { start, count }.encode()));
    }

    fn data(&mut self, bytes: &[u8], now: i64, steps: &mut Vec<Step>) -> io::Result<()> {
        let Some(next) = &mut self.next else {
            return Ok(());
        };
        self.buffer.extend_from_slice(bytes);
        let whole = self.buffer.len() / RECORD_LEN * RECORD_LEN;
        let rest = self.buffer.split_off(whole);
        let records = std::mem::replace(&mut self.buffer, rest);
        for record in records.as_chunks::<RECORD_LEN>().0 {
            let (stamp, audio) = record.split_at(4);
            let seconds = stamp.iter().fold(0, |n, b| (n << 8) | i64::from(*b));
            let at = seconds * 1_000;
            if seconds < EARLIEST_S || at > now + DAY_MS {
                // 알림이 빠져 경계가 어긋났다. 다음 요청에서 다시 맞는다.
                log::warn!("task=sdcard.ring result=misaligned");
                self.next = None;
                self.buffer.clear();
                return Ok(());
            }
            *next += 1;
            let frames = storage_frames(audio);
            if frames.is_empty() {
                continue;
            }
            if self.open.as_ref().is_some_and(|o| {
                at.abs_diff(o.last_at) >= SILENCE_MS as u64 || at - o.started_at >= MAX_MS
            }) {
                close(&mut self.open, steps);
            }
            let open = match &mut self.open {
                Some(open) => open,
                None => {
                    let path = self
                        .dir
                        .join(format!("{PART_PREFIX}{at}-{}.part", new_id()));
                    self.open.insert(Open {
                        writer: RecordingWriter::create(&path)?,
                        path,
                        started_at: at,
                        last_at: at,
                    })
                }
            };
            open.last_at = at;
            for frame in frames {
                open.writer.write(frame)?;
            }
        }
        Ok(())
    }

    fn done(&mut self, next: u64, now: i64, steps: &mut Vec<Step>) {
        if next <= self.asked {
            return;
        }
        if self.next != Some(next) {
            log::warn!(
                "task=sdcard.ring result=lost got={:?} sent={next}",
                self.next
            );
        }
        if let Some(open) = &mut self.open
            && open.writer.sync().is_err()
        {
            self.fail(SdError::Disk, steps);
            return;
        }
        // 스스로 지우지 않는 새 펌웨어에도 어디까지 옮겼는지 알린다.
        steps.push(Step::Send(RingCommand::Advance { next }.encode()));
        self.read_from(next, now, steps);
    }

    pub fn tick(&mut self, now: i64) -> Vec<Step> {
        let mut steps = Vec::new();
        if now < self.stall_at {
            return steps;
        }
        self.stalls += 1;
        if self.stalls > MAX_STALLS {
            self.fail(SdError::Stalled, &mut steps);
            return steps;
        }
        self.stall_at = now + STALL_MS;
        steps.push(Step::Send(RingCommand::Stop.encode()));
        steps.push(Step::Send(RingCommand::Info.encode()));
        steps
    }

    fn fail(&mut self, error: SdError, steps: &mut Vec<Step>) {
        self.close(steps);
        steps.push(Step::Failed(error));
    }

    /// 받은 데까지를 녹음으로 넘긴다.
    pub fn close(&mut self, steps: &mut Vec<Step>) {
        close(&mut self.open, steps);
    }

    /// 연결이 끊겼다. 곧 이어받을 수 있으니 파일은 열어 둔다.
    pub fn pause(&mut self) {
        if let Some(open) = &mut self.open
            && let Err(e) = open.writer.sync()
        {
            log::error!("task=sdcard.ring result=failed error={}", e.kind());
        }
    }
}

fn close(open: &mut Option<Open>, steps: &mut Vec<Step>) {
    let Some(open) = open.take() else { return };
    // 못 닫아도 디스크에 닿은 데까지는 쓸 수 있다.
    if let Err(e) = open.writer.finish() {
        log::error!("task=sdcard.ring result=failed error={}", e.kind());
    }
    steps.push(Step::Recorded {
        path: open.path,
        started_at: open.started_at,
    });
}

/// 앱이 죽어 등록하지 못한 조각이면 시작 시각을 준다.
pub fn orphan(path: &Path) -> Option<i64> {
    part_started_at(path.file_name()?.to_str()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backend::AudioFormat, recording::RecordingFile};

    const T0: i64 = 1_790_000_000;
    const NOW: i64 = (T0 + 10_000) * 1_000;

    fn record(seconds: i64) -> Vec<u8> {
        let mut raw = (seconds as u32).to_be_bytes().to_vec();
        for i in 0..5 {
            raw.push(80);
            raw.extend([i; 80]);
        }
        // 다음 프레임의 길이만 적힌 자리.
        raw.push(80);
        raw.resize(RECORD_LEN, 7);
        raw
    }

    fn info(read: u64, write: u64) -> Vec<u8> {
        let mut raw = vec![2];
        raw.extend(read.to_be_bytes());
        raw.extend(write.to_be_bytes());
        raw.resize(31, 0);
        raw
    }

    fn begin(start: u64) -> Vec<u8> {
        [&[5][..], &start.to_be_bytes(), &[0; 4]].concat()
    }

    fn done(next: u64) -> Vec<u8> {
        [&[4, 0][..], &next.to_be_bytes()].concat()
    }

    fn data(records: &[Vec<u8>]) -> Vec<Vec<u8>> {
        records
            .concat()
            .chunks(200)
            .map(|c| [&[3], c].concat())
            .collect()
    }

    fn feed(ring: &mut Ring, packets: &[Vec<u8>]) -> Vec<Step> {
        packets.iter().flat_map(|p| ring.packet(p, NOW)).collect()
    }

    fn read(start: u64, count: u32) -> Step {
        Step::Send(RingCommand::Read { start, count }.encode())
    }

    fn frames(step: &Step) -> (i64, usize) {
        let Step::Recorded { path, started_at } = step else {
            panic!("{step:?}")
        };
        let file = RecordingFile {
            path: path.clone(),
            format: AudioFormat::Opus,
            started_at: 0,
        };
        assert_eq!(orphan(path), Some(*started_at));
        (*started_at, file.frames().unwrap().count())
    }

    #[test]
    fn records_split_into_recordings_at_gaps() {
        let dir = tempfile::tempdir().unwrap();
        let mut ring = Ring::new(dir.path().into());
        assert_eq!(ring.start(NOW), [0x10]);
        assert_eq!(ring.packet(&info(7, 10), NOW), [read(7, 3)]);
        ring.packet(&begin(7), NOW);
        let records = [record(T0), record(T0 + 1), record(T0 + 300)];
        let steps = feed(&mut ring, &data(&records));
        assert_eq!(steps.len(), 1);
        assert_eq!(frames(&steps[0]), (T0 * 1_000, 10));
        let steps = ring.packet(&done(10), NOW);
        assert_eq!(
            steps[0],
            Step::Send(RingCommand::Advance { next: 10 }.encode())
        );
        assert_eq!(frames(&steps[1]), ((T0 + 300) * 1_000, 5));
        assert_eq!(steps[2], Step::Finished);
        assert_eq!(ring.progress_step(), Some(1.0));
    }

    #[test]
    fn a_long_ring_is_read_in_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let mut ring = Ring::new(dir.path().into());
        ring.start(NOW);
        assert_eq!(ring.packet(&info(0, 1_500), NOW), [read(0, CHUNK)]);
        let steps = ring.packet(&done(u64::from(CHUNK)), NOW);
        assert_eq!(steps[1], read(1_024, 476));
        // 나아가지 않은 완료는 되풀이하지 않고 멈춤으로 다룬다.
        assert_eq!(ring.packet(&done(1_024), NOW), []);
    }

    #[test]
    fn a_lost_notification_costs_only_the_rest_of_the_chunk() {
        let dir = tempfile::tempdir().unwrap();
        let mut ring = Ring::new(dir.path().into());
        ring.start(NOW);
        ring.packet(&info(0, 2_000), NOW);
        ring.packet(&begin(0), NOW);
        let mut packets = data(&vec![record(T0); 6]);
        packets.remove(4);
        assert_eq!(feed(&mut ring, &packets), []);
        ring.packet(&done(1_024), NOW);
        ring.packet(&begin(1_024), NOW);
        feed(&mut ring, &data(&[record(T0 + 2)]));
        let mut steps = Vec::new();
        ring.close(&mut steps);
        // 온전한 레코드와 다음 요청의 것은 남는다. 빠진 자리가 섞인 하나는 조각날 수 있다.
        let (_, count) = frames(&steps[0]);
        assert!((10..5 * 6).contains(&count), "{count}");
    }

    #[test]
    fn what_was_received_survives_every_failure() {
        let dir = tempfile::tempdir().unwrap();
        let mut ring = Ring::new(dir.path().into());
        ring.start(NOW);
        ring.packet(&info(0, 2_000), NOW);
        ring.packet(&begin(0), NOW);
        feed(&mut ring, &data(&[record(T0), record(T0)]));
        // 끊겼다 돌아오면 받은 다음부터 잇는다. 다른 기기의 번호면 그 기기의 처음부터 읽는다.
        ring.pause();
        ring.start(NOW);
        assert_eq!(ring.packet(&info(1, 2_000), NOW), [read(2, CHUNK)]);
        assert_eq!(ring.packet(&info(50, 60), NOW), [read(50, 10)]);
        for _ in 0..MAX_STALLS {
            let steps = ring.tick(ring.deadline());
            assert_eq!(steps[1], Step::Send(vec![0x10]));
        }
        let steps = ring.tick(ring.deadline());
        assert_eq!(frames(&steps[0]), (T0 * 1_000, 10));
        assert_eq!(steps[1], Step::Failed(SdError::Stalled));
        assert_eq!(
            Ring::new(dir.path().into()).packet(&[1, 6], NOW),
            [Step::Failed(SdError::Device(6))]
        );
    }
}
