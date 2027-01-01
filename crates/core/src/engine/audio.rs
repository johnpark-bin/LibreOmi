//! 전사기로 가는 오디오. 전사기가 준비되지 않은 동안은 모으고, 길어지면 녹음 파일로 넘긴다.

use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use super::lock;
use crate::{
    audio::{
        AudioTimelineSync, OpusDecoder, SAMPLE_RATE, WAV_HEADER_LEN, bytes_to_pcm, pcm_to_bytes,
        wav_header,
    },
    backend::{AudioFormat, LiveTranscriber},
    model::{Source, new_id},
    protocol::GapCounter,
    recording::{RecordingWriter, frame_ms},
    store::{Recording, Store},
};

/// 이보다 짧은 끊김은 이어 보내고, 길면 파일로 전사한다.
const REPLAY_MS: i64 = 10_000;
/// 끊김을 알아채기 전에 보낸 오디오를 되찾으려고 들고 있는 길이. 서버의 무응답 제한과 같다.
const RECENT_MS: i64 = 60_000;
/// 도착 시각이 이만큼 어긋나면 실제로 비었던 것이다. 그 안의 흔들림은 샘플 수로 센 시각을 쓴다.
const DRIFT_MS: i64 = 1_000;
const TEST_SAMPLES: usize = 30 * SAMPLE_RATE as usize;

struct Spool {
    recording: Recording,
    writer: RecordingWriter,
}

/// 진행 중인 대화의 원음을 숨김 dotfile(`.live-<id>.wav`)로 흘려 쓰는 스트림 기록기.
/// dotfile이므로 스윕과 `recover()`의 고아 전송 정리에서 구분되며 메모리는 O(1)만 쓴다.
pub(super) struct LiveCapture {
    conversation_id: String,
    path: PathBuf,
    format: AudioFormat,
    decoder: Option<OpusDecoder>,
    last_len: usize,
    writer: BufWriter<File>,
    data_len: u32,
    sync: AudioTimelineSync,
    decode_failures: u64,
}

impl LiveCapture {
    pub(super) fn create(
        dir: &Path,
        conversation_id: &str,
        format: AudioFormat,
    ) -> io::Result<Self> {
        let decoder = match format {
            AudioFormat::Opus => Some(OpusDecoder::new().map_err(io::Error::other)?),
            AudioFormat::Pcm16 => None,
        };
        let path = dir.join(format!(".live-{conversation_id}.wav"));
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)?;
        let mut writer = BufWriter::new(file);
        if let Err(e) = writer.write_all(&[0; WAV_HEADER_LEN]) {
            drop(writer);
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        Ok(Self {
            conversation_id: conversation_id.into(),
            path,
            format,
            decoder,
            last_len: SAMPLE_RATE as usize / 100,
            writer,
            data_len: 0,
            sync: AudioTimelineSync::default(),
            decode_failures: 0,
        })
    }

    pub fn conversation_id(&self) -> &str {
        &self.conversation_id
    }

    pub fn data_len(&self) -> u32 {
        self.data_len
    }

    #[cfg(test)]
    pub(super) fn decode_failures(&self) -> u64 {
        self.decode_failures
    }

    pub(super) fn write_frame(&mut self, frame: &[u8], started_wall_ms: i64) -> io::Result<()> {
        match self.format {
            AudioFormat::Pcm16 => {
                let len = frame.len() & !1;
                if len == 0 {
                    return Ok(());
                }
                let next_len = u32::try_from(len)
                    .ok()
                    .and_then(|n| self.data_len.checked_add(n))
                    .ok_or_else(|| io::Error::other("live recording is too long for a WAV file"))?;
                self.writer.write_all(&frame[..len])?;
                self.data_len = next_len;
                self.sync.record_chunk_at_start(len / 2, started_wall_ms);
            }
            AudioFormat::Opus => {
                if frame.is_empty() {
                    return Ok(());
                }
                let decoder = self
                    .decoder
                    .as_mut()
                    .ok_or_else(|| io::Error::other("missing opus decoder"))?;
                let pcm = match decoder.decode(frame) {
                    Ok(pcm) => pcm,
                    Err(e) => {
                        self.decode_failures = self.decode_failures.saturating_add(1);
                        if self.decode_failures == 1
                            || self.decode_failures == 10
                            || self.decode_failures.is_multiple_of(50)
                        {
                            log::warn!(
                                "task=recording.live_opus_decode result=failed conversation_id={} failures={} fallback_samples={} error={e}",
                                self.conversation_id,
                                self.decode_failures,
                                self.last_len
                            );
                        }
                        vec![0; self.last_len]
                    }
                };
                self.last_len = pcm.len();
                let bytes = pcm_to_bytes(&pcm);
                let next_len = u32::try_from(bytes.len())
                    .ok()
                    .and_then(|n| self.data_len.checked_add(n))
                    .ok_or_else(|| io::Error::other("live recording is too long for a WAV file"))?;
                self.writer.write_all(&bytes)?;
                self.data_len = next_len;
                self.sync.record_chunk_at_start(pcm.len(), started_wall_ms);
            }
        }
        Ok(())
    }

    /// WAV 헤더를 채우고 디스크 동기화한 뒤 임시 파일 경로와 타임라인 앵커를 돌려준다.
    pub fn finish_wav(mut self) -> io::Result<(PathBuf, AudioTimelineSync)> {
        if self.decode_failures > 0 {
            log::warn!(
                "task=recording.live_finish result=opus_decode_errors conversation_id={} decode_failures={}",
                self.conversation_id,
                self.decode_failures
            );
        }
        let result = (|| {
            self.writer.flush()?;
            self.writer.seek(SeekFrom::Start(0))?;
            self.writer.write_all(&wav_header(self.data_len))?;
            self.writer.flush()?;
            self.writer.get_ref().sync_all()
        })();
        drop(self.writer);
        if let Err(e) = result {
            let _ = fs::remove_file(&self.path);
            return Err(e);
        }
        Ok((self.path, self.sync))
    }

    pub fn discard(self) {
        drop(self.writer);
        let _ = fs::remove_file(&self.path);
    }
}

pub(super) struct AudioPath {
    dir: PathBuf,
    format: AudioFormat,
    decoder: Option<OpusDecoder>,
    gaps: GapCounter,
    next_at: Option<i64>,
    pending: VecDeque<(i64, Vec<u8>)>,
    /// 보냈지만 아직 조각으로 돌아오지 않은 오디오.
    recent: VecDeque<(i64, Vec<u8>)>,
    pending_ms: i64,
    pending_for: Option<String>,
    spool: Option<Spool>,
    live: Option<LiveCapture>,
    live_failed_for: Option<String>,
    fed_ms: i64,
}

impl AudioPath {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            format: AudioFormat::Opus,
            decoder: None,
            gaps: GapCounter::default(),
            next_at: None,
            pending: VecDeque::new(),
            recent: VecDeque::new(),
            pending_ms: 0,
            pending_for: None,
            spool: None,
            live: None,
            live_failed_for: None,
            fed_ms: 0,
        }
    }

    pub fn reset(&mut self, format: AudioFormat) {
        self.format = format;
        self.decoder = None;
        self.gaps = GapCounter::default();
        self.next_at = None;
        self.discard_pending();
        self.discard_live();
        self.live_failed_for = None;
        self.recent.clear();
        self.fed_ms = 0;
    }

    /// 도착한 오디오 프레임을 `Link::Ready`/`keep()` 분기 전에 한 번만 스트리밍 기록한다.
    pub fn record_live(
        &mut self,
        frame: &[u8],
        conversation_id: &str,
        started_wall_ms: i64,
    ) -> io::Result<()> {
        if frame.is_empty() || (self.format == AudioFormat::Pcm16 && frame.len() < 2) {
            return Ok(());
        }
        if self.live_failed_for.as_deref() == Some(conversation_id) {
            return Ok(());
        }
        if self
            .live
            .as_ref()
            .is_some_and(|cap| cap.conversation_id() != conversation_id)
        {
            self.discard_live();
        }
        if self.live.is_none() {
            self.live_failed_for = None;
            match LiveCapture::create(&self.dir, conversation_id, self.format) {
                Ok(cap) => self.live = Some(cap),
                Err(e) => {
                    self.live_failed_for = Some(conversation_id.into());
                    return Err(e);
                }
            }
        }
        if let Some(cap) = &mut self.live
            && let Err(e) = cap.write_frame(frame, started_wall_ms)
        {
            self.discard_live();
            self.live_failed_for = Some(conversation_id.into());
            return Err(e);
        }
        Ok(())
    }

    pub fn take_live(&mut self) -> Option<LiveCapture> {
        self.live.take()
    }

    pub fn discard_live(&mut self) {
        if let Some(live) = self.live.take() {
            live.discard();
        }
    }

    pub fn format(&self) -> AudioFormat {
        self.format
    }

    pub fn note_packet(&mut self, index: u16) {
        self.gaps.note(index);
    }

    pub fn packet_gaps(&self) -> u64 {
        self.gaps.gaps()
    }

    /// 프레임이 시작한 시각. `arrived`는 다 도착한 시각이다.
    pub fn stamp(&mut self, frame: &[u8], arrived: i64) -> i64 {
        let length = frame_ms(self.format, frame);
        let measured = arrived - length;
        let at = self
            .next_at
            .filter(|next| (measured - next).abs() < DRIFT_MS)
            .unwrap_or(measured);
        self.next_at = Some(at + length);
        at
    }

    fn decode(&mut self, frame: &[u8]) -> Option<Vec<i16>> {
        if self.format == AudioFormat::Pcm16 {
            return Some(bytes_to_pcm(frame));
        }
        if self.decoder.is_none() {
            self.decoder = OpusDecoder::new().ok();
        }
        self.decoder.as_mut()?.decode(frame).ok()
    }

    pub fn collect(&mut self, frame: &[u8], out: &mut Vec<i16>) {
        if out.len() < TEST_SAMPLES {
            out.extend(self.decode(frame).unwrap_or_default());
        }
    }

    pub fn feed(&mut self, transcriber: &mut dyn LiveTranscriber, frame: &[u8], at: i64) {
        self.fed_ms += frame_ms(self.format, frame);
        self.recent.push_back((at, frame.to_vec()));
        self.transcribed_until(at - RECENT_MS);
        if transcriber.format() == self.format {
            transcriber.feed(frame, at);
        } else if let Some(pcm) = self.decode(frame) {
            transcriber.feed(&pcm_to_bytes(&pcm), at);
        }
    }

    /// 이 시각까지는 조각을 받았다.
    pub fn transcribed_until(&mut self, at: i64) {
        while self.recent.front().is_some_and(|(start, _)| *start < at) {
            self.recent.pop_front();
        }
    }

    /// 전사기가 다 끝냈다. 남은 것은 말이 없던 구간이다.
    pub fn all_transcribed(&mut self) {
        self.recent.clear();
    }

    /// 전사기를 더 쓸 수 없다. 조각을 받지 못한 오디오를 다시 보낼 것으로 돌린다. 그 뒤의 오디오를 이미
    /// 파일에 쌓고 있으면 앞부분을 따로 파일로 닫고 그 녹음의 ID를 돌려준다.
    pub fn reclaim(
        &mut self,
        conversation_id: &str,
        source: Source,
        store: &Mutex<Store>,
    ) -> io::Result<Option<String>> {
        if self.recent.is_empty() {
            return Ok(None);
        }
        if let Some(later) = self.spool.take() {
            self.pending = std::mem::take(&mut self.recent);
            let closed = self.close(conversation_id, source, store);
            self.discard_pending();
            self.spool = Some(later);
            return closed;
        }
        for (at, frame) in std::mem::take(&mut self.recent).into_iter().rev() {
            self.pending_ms += frame_ms(self.format, &frame);
            self.pending.push_front((at, frame));
        }
        self.pending_for = Some(conversation_id.into());
        Ok(None)
    }

    pub fn take_fed_seconds(&mut self) -> f64 {
        std::mem::take(&mut self.fed_ms) as f64 / 1_000.0
    }

    pub fn is_spilled(&self) -> bool {
        self.spool.is_some()
    }

    /// 모아 둔 오디오가 속한 대화.
    pub fn conversation_id(&self) -> Option<String> {
        self.spool
            .as_ref()
            .map(|s| s.recording.conversation_id.clone())
            .or_else(|| self.pending_for.clone())
    }

    pub fn keep(
        &mut self,
        frame: &[u8],
        at: i64,
        conversation_id: &str,
        source: Source,
        store: &Mutex<Store>,
    ) -> io::Result<()> {
        if let Some(spool) = &mut self.spool {
            return spool.writer.write(frame);
        }
        self.pending_for = Some(conversation_id.into());
        self.pending.push_back((at, frame.to_vec()));
        self.pending_ms += frame_ms(self.format, frame);
        if self.pending_ms >= REPLAY_MS {
            self.spill(conversation_id, source, store)?;
        }
        Ok(())
    }

    /// 기록을 먼저 남긴다. 앱이 죽어도 다음 실행이 이 파일을 찾아 전사한다.
    fn spill(
        &mut self,
        conversation_id: &str,
        source: Source,
        store: &Mutex<Store>,
    ) -> io::Result<()> {
        let Some((started_at, _)) = self.pending.front() else {
            return Ok(());
        };
        let id = new_id();
        let recording = Recording {
            path: format!("{id}.rec"),
            id,
            conversation_id: conversation_id.into(),
            codec: self.format.as_str().into(),
            source,
            started_at: *started_at,
        };
        let mut writer = RecordingWriter::create(&self.dir.join(&recording.path))?;
        lock(store)
            .save_recording(&recording)
            .map_err(io::Error::other)?;
        for (_, frame) in self.pending.drain(..) {
            writer.write(&frame)?;
        }
        self.discard_pending();
        self.spool = Some(Spool { recording, writer });
        Ok(())
    }

    /// 모은 것을 전사기에 보낸다.
    pub fn replay(&mut self, transcriber: &mut dyn LiveTranscriber) {
        for (at, frame) in std::mem::take(&mut self.pending) {
            self.feed(transcriber, &frame, at);
        }
        self.discard_pending();
    }

    pub fn discard_pending(&mut self) {
        self.pending.clear();
        self.pending_ms = 0;
        self.pending_for = None;
    }

    /// 남은 오디오를 파일로 닫고 전사할 녹음의 ID를 돌려준다.
    pub fn close(
        &mut self,
        conversation_id: &str,
        source: Source,
        store: &Mutex<Store>,
    ) -> io::Result<Option<String>> {
        if self.spool.is_none() {
            self.spill(conversation_id, source, store)?;
        }
        let Some(spool) = self.spool.take() else {
            return Ok(None);
        };
        spool.writer.finish()?;
        Ok(Some(spool.recording.id))
    }
}
