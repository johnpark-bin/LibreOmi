//! 링 저장소(펌웨어 3.0.20부터) 전송 상태 머신. 규약은 docs/05-omi-ble-protocol.md에 있다.
//!
//! 3.0.21까지는 읽어 간 만큼 기기에서 스스로 지운다. 그래서 받은 것은 어떤 경우에도 버리지 않는다.
//! 3.0.23부터는 앱이 지우라고 할 때까지 갖고 있으므로, 온전히 받은 데까지만 지우라고 하고 나머지는 다시 읽는다.
//! 실패하거나 취소해도 받은 데까지를 녹음으로 넘기고, 앱이 죽으면 다음 실행이 조각 파일을 거둔다.

use std::{
    io,
    path::{Path, PathBuf},
};

use crate::{
    model::new_id,
    protocol::{
        RingCommand, RingPacket, parse_ring, ring_keeps_records, ring_uptime, storage_frames,
    },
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
/// 켜진 지 이보다 오래됐다는 값은 어긋난 데이터로 본다.
const MAX_UPTIME_MS: i64 = 30 * DAY_MS;
/// 레코드 하나의 길이. 실기기에서 잰 평균이고 시각을 추정할 때만 쓴다.
const RECORD_MS: i64 = 100;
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

/// 레코드에 적힌 시각.
#[derive(Clone, Copy)]
enum Stamp {
    /// 유닉스 밀리초.
    At(i64),
    /// 기기가 켜진 뒤의 밀리초. 시계가 맞지 않은 동안의 녹음이다.
    Uptime(i64),
    /// 다시 읽어도 같은, 뜻을 모르는 값.
    Unknown,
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
    /// 앱이 지우라고 할 때까지 녹음을 갖고 있는 펌웨어다.
    keeps: bool,
    /// 어긋난 데이터를 만났다. 이 요청의 나머지는 다시 읽는다.
    skip: bool,
    /// 읽을 수 없던 시각의 레코드 번호와 값.
    odd: Option<(u64, u32)>,
    /// 한 레코드도 나아가지 못한 요청이 이어진 횟수.
    tries: u32,
    /// 시계 없이 이어지는 녹음에서 기기가 켜진 때의 추정값과 마지막 레코드의 켜진 뒤 시간.
    uptime: Option<(i64, i64)>,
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
            keeps: false,
            skip: false,
            odd: None,
            tries: 0,
            uptime: None,
        }
    }

    /// 처음과 이어받기에 모두 쓴다. 어디부터 읽을지는 기기의 답을 보고 정한다.
    pub fn start(&mut self, now: i64) -> Vec<u8> {
        self.stalls = 0;
        self.tries = 0;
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
            RingPacket::Info { read, write } => {
                self.keeps = ring_keeps_records(raw);
                self.info(read, write, now, &mut steps);
            }
            RingPacket::Begin { start } => {
                self.buffer.clear();
                self.skip = false;
                self.next = Some(start);
            }
            RingPacket::Data(bytes) => {
                self.stalls = 0;
                self.stall_at = now + STALL_MS;
                let saved = if self.keeps {
                    self.kept_data(bytes, now, &mut steps)
                } else {
                    self.data(bytes, now, &mut steps)
                };
                if saved.is_err() {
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
        self.skip = false;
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
        let Some(mut next) = self.next else {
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
            next += 1;
            self.next = Some(next);
            self.save(at, false, audio, steps)?;
        }
        Ok(())
    }

    /// 알림이 빠지면 그 자리가 든 레코드의 다음 시각부터 어긋난다. 그래서 다음 시각까지 읽히는 레코드만
    /// 저장하고, 어긋나면 그 레코드부터 다시 읽는다. 다시 읽어도 같은 값이면 빠진 것이 아니라 정말 그렇게
    /// 적힌 것이므로 모르는 시각으로 저장한다.
    // ponytail: 값이 저마다 다른 깨진 레코드가 이어지면 하나마다 요청을 다시 한다. 실제로 보이면 값 대신
    // 받은 바이트 수로 어긋남을 가린다.
    fn kept_data(&mut self, bytes: &[u8], now: i64, steps: &mut Vec<Step>) -> io::Result<()> {
        if self.skip {
            return Ok(());
        }
        self.buffer.extend_from_slice(bytes);
        while !self.skip && self.buffer.len() >= RECORD_LEN + 4 {
            if self.stamp(1, now).is_none() {
                self.skip = true;
            } else {
                self.save_front(now, steps)?;
            }
        }
        Ok(())
    }

    /// `buffer`의 `ahead`번째 레코드의 시각. 읽을 수 없으면 `None`.
    fn stamp(&mut self, ahead: usize, now: i64) -> Option<Stamp> {
        let raw = u32::from_be_bytes(*self.buffer.get(ahead * RECORD_LEN..)?.first_chunk()?);
        if let Some(seconds) = ring_uptime(raw) {
            let ms = i64::from(seconds) * 1_000;
            if ms <= MAX_UPTIME_MS {
                return Some(Stamp::Uptime(ms));
            }
        } else if i64::from(raw) >= EARLIEST_S && i64::from(raw) * 1_000 <= now + DAY_MS {
            return Some(Stamp::At(i64::from(raw) * 1_000));
        }
        let index = self.next? + ahead as u64;
        // 같은 값이 이어지는 레코드는 한 번만 확인한다.
        if self.odd.is_some_and(|(at, odd)| index >= at && raw == odd) {
            return Some(Stamp::Unknown);
        }
        log::warn!("task=sdcard.ring result=misaligned");
        self.odd = Some((index, raw));
        None
    }

    /// `buffer`의 첫 레코드를 저장한다.
    fn save_front(&mut self, now: i64, steps: &mut Vec<Step>) -> io::Result<()> {
        let (Some(stamp), Some(next)) = (self.stamp(0, now), self.next) else {
            self.skip = true;
            return Ok(());
        };
        let rest = self.buffer.split_off(RECORD_LEN);
        let record = std::mem::replace(&mut self.buffer, rest);
        // 실제 시각을 모르면 기기에 남은 것이 쉬지 않고 방금까지 이어졌다고 본다. 켜진 뒤의 시간은 한
        // 녹음 안의 간격에만 쓴다. 녹음 사이에 쉰 시간은 끝까지 읽기 전에는 알 수 없어 셈하지 않는다.
        let guess = now - self.end.saturating_sub(next) as i64 * RECORD_MS;
        let (at, split) = match stamp {
            Stamp::At(at) => {
                self.uptime = None;
                (at, false)
            }
            Stamp::Uptime(up) => {
                let same = self
                    .uptime
                    .filter(|(_, last)| (0..SILENCE_MS).contains(&(up - last)));
                let boot = same.map_or(guess - up, |(boot, _)| boot);
                self.uptime = Some((boot, up));
                (boot + up, same.is_none())
            }
            Stamp::Unknown => (
                self.open.as_ref().map_or(guess, |o| o.last_at + RECORD_MS),
                false,
            ),
        };
        self.save(at, split, &record[4..], steps)?;
        self.next = Some(next + 1);
        Ok(())
    }

    /// `split`이면 앞 녹음과 잇지 않는다.
    fn save(
        &mut self,
        at: i64,
        split: bool,
        audio: &[u8],
        steps: &mut Vec<Step>,
    ) -> io::Result<()> {
        let frames = storage_frames(audio);
        if frames.is_empty() {
            return Ok(());
        }
        if split
            || self.open.as_ref().is_some_and(|o| {
                at.abs_diff(o.last_at) >= SILENCE_MS as u64 || at - o.started_at >= MAX_MS
            })
        {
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
        Ok(())
    }

    fn done(&mut self, mut next: u64, now: i64, steps: &mut Vec<Step>) {
        if next <= self.asked {
            return;
        }
        // 마지막 레코드는 뒤에 견줄 시각이 없다. 수와 길이가 맞으면 온전하다.
        if self.keeps
            && !self.skip
            && self.buffer.len() == RECORD_LEN
            && self.next == Some(next - 1)
            && self.save_front(now, steps).is_err()
        {
            self.fail(SdError::Disk, steps);
            return;
        }
        if self.next != Some(next) {
            log::warn!(
                "task=sdcard.ring result=lost got={:?} sent={next}",
                self.next
            );
        }
        if self.keeps {
            next = self.next.unwrap_or(self.asked);
            if next <= self.asked {
                self.tries += 1;
                if self.tries > MAX_STALLS {
                    self.fail(SdError::Stalled, steps);
                } else {
                    self.read_from(self.asked, now, steps);
                }
                return;
            }
            self.tries = 0;
        }
        if let Some(open) = &mut self.open
            && open.writer.sync().is_err()
        {
            self.fail(SdError::Disk, steps);
            return;
        }
        // 스스로 지우지 않는 펌웨어는 이 명령을 받아야 지운다. 디스크에 닿은 데까지만 알린다.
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

    /// 앱이 지우라고 할 때까지 갖고 있는 펌웨어의 답.
    fn kept(read: u64, write: u64) -> Vec<u8> {
        let mut raw = info(read, write);
        raw.push(0x0F);
        raw.resize(41, 1);
        raw
    }

    fn stamped(stamp: u32) -> Vec<u8> {
        let mut raw = record(T0);
        raw[..4].copy_from_slice(&stamp.to_be_bytes());
        raw
    }

    fn uptime(seconds: u32) -> Vec<u8> {
        stamped(0x8000_0000 | seconds)
    }

    fn advance(next: u64) -> Step {
        Step::Send(RingCommand::Advance { next }.encode())
    }

    /// `records[start..]`를 보내고 끝났다고 알린다.
    fn send(ring: &mut Ring, records: &[Vec<u8>], start: u64) -> Vec<Step> {
        ring.packet(&begin(start), NOW);
        let mut steps = feed(ring, &data(&records[start as usize..]));
        steps.extend(ring.packet(&done(records.len() as u64), NOW));
        steps
    }

    fn keeping(dir: &Path, write: usize) -> Ring {
        let mut ring = Ring::new(dir.into());
        ring.start(NOW);
        ring.packet(&kept(0, write as u64), NOW);
        ring
    }

    #[test]
    fn records_without_a_clock_are_saved_next_to_dated_ones() {
        let dir = tempfile::tempdir().unwrap();
        let records = [
            record(T0),
            uptime(50),
            uptime(50),
            record(T0 + 600),
            record(T0 + 600),
        ];
        let mut ring = keeping(dir.path(), records.len());
        let steps = send(&mut ring, &records, 0);
        assert_eq!(frames(&steps[0]), (T0 * 1_000, 5));
        // 남은 레코드 넷이 0.1초씩 방금까지 이어졌다고 본다.
        assert_eq!(frames(&steps[1]), (NOW - 400, 10));
        assert_eq!(steps[2], advance(5));
        assert_eq!(frames(&steps[3]), ((T0 + 600) * 1_000, 10));
        assert_eq!(steps[4], Step::Finished);
    }

    #[test]
    fn a_ring_without_any_clock_splits_at_silence_and_reboots() {
        let dir = tempfile::tempdir().unwrap();
        let records = [uptime(50), uptime(51), uptime(400), uptime(3)];
        let mut ring = keeping(dir.path(), records.len());
        let steps = send(&mut ring, &records, 0);
        assert_eq!(frames(&steps[0]), (NOW - 400, 10));
        assert_eq!(frames(&steps[1]), (NOW - 200, 5));
        assert_eq!(steps[2], advance(4));
        assert_eq!(frames(&steps[3]), (NOW - 100, 5));
        assert_eq!(steps[4], Step::Finished);
    }

    #[test]
    fn an_unreadable_stamp_is_read_again_then_kept_with_a_guessed_time() {
        for stamp in [0, 0xDEAD_BEEF] {
            let dir = tempfile::tempdir().unwrap();
            let records = [
                record(T0),
                record(T0),
                stamped(stamp),
                stamped(stamp),
                record(T0 + 1),
            ];
            let mut ring = keeping(dir.path(), records.len());
            // 바로 앞 레코드도 빠진 자리가 섞였을 수 있어 함께 다시 읽는다.
            assert_eq!(send(&mut ring, &records, 0), [advance(1), read(1, 4)]);
            let steps = send(&mut ring, &records, 1);
            assert_eq!(steps[0], advance(5));
            assert_eq!(frames(&steps[1]), (T0 * 1_000, 25));
            assert_eq!(steps[2], Step::Finished);
        }
    }

    #[test]
    fn an_unreadable_first_record_does_not_stop_the_transfer() {
        let dir = tempfile::tempdir().unwrap();
        let records = [stamped(7)];
        let mut ring = keeping(dir.path(), 1);
        assert_eq!(send(&mut ring, &records, 0), [read(0, 1)]);
        let steps = send(&mut ring, &records, 0);
        assert_eq!(steps[0], advance(1));
        assert_eq!(frames(&steps[1]), (NOW - 100, 5));
        assert_eq!(steps[2], Step::Finished);
    }

    #[test]
    fn what_a_lost_notification_held_is_read_again() {
        let records = vec![record(T0); 6];
        for lost in 0..data(&records).len() {
            let dir = tempfile::tempdir().unwrap();
            let mut ring = keeping(dir.path(), records.len());
            ring.packet(&begin(0), NOW);
            let mut packets = data(&records);
            packets.remove(lost);
            assert_eq!(feed(&mut ring, &packets), []);
            let steps = ring.packet(&done(6), NOW);
            // 빠진 자리가 든 레코드부터 다시 읽고, 그 앞까지만 지우라고 한다.
            let hole = (lost * 200 / RECORD_LEN) as u64;
            assert_eq!(steps.last(), Some(&read(hole, 6 - hole as u32)));
            assert_eq!(steps.len(), 1 + usize::from(hole > 0));
            if hole > 0 {
                assert_eq!(steps[0], advance(hole));
            }
            let steps = send(&mut ring, &records, hole);
            assert_eq!(steps[0], advance(6));
            assert_eq!(frames(&steps[1]), (T0 * 1_000, 30));
        }
    }

    #[test]
    fn a_request_that_never_delivers_fails_without_deleting() {
        let dir = tempfile::tempdir().unwrap();
        let mut ring = keeping(dir.path(), 5);
        for _ in 0..MAX_STALLS {
            assert_eq!(ring.packet(&done(5), NOW), [read(0, 5)]);
        }
        assert_eq!(ring.packet(&done(5), NOW), [Step::Failed(SdError::Stalled)]);
    }

    #[test]
    fn a_resumed_transfer_neither_repeats_nor_skips_records() {
        let dir = tempfile::tempdir().unwrap();
        let records = [uptime(50), uptime(50), uptime(51), uptime(52)];
        let mut ring = keeping(dir.path(), records.len());
        ring.packet(&begin(0), NOW);
        assert_eq!(feed(&mut ring, &data(&records[..3])), []);
        ring.pause();
        ring.start(NOW);
        // 마지막에 받은 것은 온전한지 알 수 없어 다시 읽는다. 기기는 아무것도 지우지 않았다.
        assert_eq!(ring.packet(&kept(0, 4), NOW), [read(2, 2)]);
        let steps = send(&mut ring, &records, 2);
        assert_eq!(steps[0], advance(4));
        assert_eq!(frames(&steps[1]), (NOW - 400, 20));
        assert_eq!(steps[2], Step::Finished);
    }
}
