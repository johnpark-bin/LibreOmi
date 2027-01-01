//! 16 kHz 모노 PCM16: Opus 디코드와 WAV.

use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};

pub const SAMPLE_RATE: u32 = 16_000;
pub const WAV_HEADER_LEN: usize = 44;
/// Opus 패킷 하나의 최대 길이 120 ms.
const MAX_FRAME_SAMPLES: usize = 1_920;
const ANCHOR_DRIFT_MS: i64 = 250;
const MAX_TIMELINE_ANCHORS: usize = 1_024;
const SLICE_COPY_BUF_BYTES: usize = 16 * 1024;

/// 연속한 Opus 프레임을 푼다. 디코더는 앞 프레임의 상태를 쓰므로 스트림마다 하나를 둔다.
pub struct OpusDecoder(opus::Decoder);

impl OpusDecoder {
    pub fn new() -> Result<Self, opus::Error> {
        opus::Decoder::new(SAMPLE_RATE, opus::Channels::Mono).map(Self)
    }

    pub fn decode(&mut self, frame: &[u8]) -> Result<Vec<i16>, opus::Error> {
        let mut out = vec![0; MAX_FRAME_SAMPLES];
        let samples = self.0.decode(frame, &mut out, false)?;
        out.truncate(samples);
        Ok(out)
    }
}

pub fn pcm_to_bytes(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

pub fn bytes_to_pcm(bytes: &[u8]) -> Vec<i16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect()
}

/// PCM 바이트 수에 맞는 44바이트 헤더. 파일을 흘려 쓴 뒤 길이만 다시 쓸 때도 이것을 쓴다.
pub fn wav_header(data_len: u32) -> [u8; WAV_HEADER_LEN] {
    let mut h = [0; WAV_HEADER_LEN];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&data_len.saturating_add(36).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    h[22..24].copy_from_slice(&1u16.to_le_bytes()); // 모노
    h[24..28].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    h[28..32].copy_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_len.to_le_bytes());
    h
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum WavError {
    #[error("not a RIFF/WAVE file")]
    NotWav,
    #[error("truncated `fmt ` chunk")]
    TruncatedFormat,
    #[error("unsupported WAV format tag {0}")]
    UnsupportedFormat(u16),
    #[error("`data` chunk before `fmt `")]
    DataBeforeFormat,
    #[error("no `data` chunk")]
    NoData,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Wav<'a> {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub pcm: &'a [u8],
}

impl Wav<'_> {
    pub fn duration_seconds(&self) -> f64 {
        let rate = f64::from(self.sample_rate)
            * f64::from(self.channels)
            * f64::from(self.bits_per_sample / 8);
        if rate > 0.0 {
            self.pcm.len() as f64 / rate
        } else {
            0.0
        }
    }
}

/// 청크를 차례로 훑는다. 다른 도구가 쓴 파일은 `fmt `와 `data` 사이에 다른 청크가 있다.
pub fn parse_wav(bytes: &[u8]) -> Result<Wav<'_>, WavError> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(WavError::NotWav);
    }
    let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let u32_at =
        |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let mut format = None;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let size = u32_at(at + 4) as usize;
        let body = at + 8;
        match &bytes[at..at + 4] {
            b"fmt " => {
                if size < 16 || body + 16 > bytes.len() {
                    return Err(WavError::TruncatedFormat);
                }
                let tag = u16_at(body);
                if tag != 1 {
                    return Err(WavError::UnsupportedFormat(tag));
                }
                format = Some((u32_at(body + 4), u16_at(body + 2), u16_at(body + 14)));
            }
            b"data" => {
                let (sample_rate, channels, bits_per_sample) =
                    format.ok_or(WavError::DataBeforeFormat)?;
                // 녹음이 중간에 끊긴 파일은 있는 만큼 쓴다.
                let end = body.saturating_add(size).min(bytes.len());
                return Ok(Wav {
                    sample_rate,
                    channels,
                    bits_per_sample,
                    pcm: &bytes[body..end],
                });
            }
            _ => {}
        }
        at = body.saturating_add(size).saturating_add(size % 2);
    }
    Err(WavError::NoData)
}

/// 표준 재생 가능한 오디오 확장자인지 판별한다. 커스텀 컨테이너(`.rec`)는 제외한다.
pub fn is_playable_audio_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("wav" | "opus" | "m4a" | "caf" | "flac" | "mp3" | "ogg" | "aac")
    )
}

/// WAV 파일의 `data` 청크 위치·길이·포맷 정보(전체 PCM을 메모리에 올리지 않는다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavFileInfo {
    pub data_offset: u64,
    pub data_len: u64,
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
}

impl WavFileInfo {
    pub fn frame_bytes(&self) -> u64 {
        u64::from(self.channels) * u64::from(self.bits_per_sample / 8)
    }

    pub fn total_frames(&self) -> u64 {
        self.data_len.checked_div(self.frame_bytes()).unwrap_or(0)
    }

    pub fn duration_ms(&self) -> i64 {
        let rate = u64::from(self.sample_rate);
        if rate == 0 {
            return 0;
        }
        ((u128::from(self.total_frames()) * 1_000) / u128::from(rate)) as i64
    }
}

/// WAV 파일의 청크를 스트리밍으로 훑어 포맷과 실제 `data` 길이를 읽는다.
pub fn read_wav_info(path: &Path) -> Option<WavFileInfo> {
    let mut file = File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    if file_len < 12 {
        return None;
    }
    let mut riff = [0u8; 12];
    file.read_exact(&mut riff).ok()?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
        return None;
    }
    let mut format: Option<(u32, u16, u16)> = None;
    let mut at = 12u64;
    let mut chunk_hdr = [0u8; 8];
    while at.saturating_add(8) <= file_len {
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut chunk_hdr).ok()?;
        let id = &chunk_hdr[0..4];
        let size = u64::from(u32::from_le_bytes([
            chunk_hdr[4],
            chunk_hdr[5],
            chunk_hdr[6],
            chunk_hdr[7],
        ]));
        let body = at.saturating_add(8);
        match id {
            b"fmt " => {
                if size < 16 || body.saturating_add(16) > file_len {
                    return None;
                }
                let mut fmt = [0u8; 16];
                file.read_exact(&mut fmt).ok()?;
                let tag = u16::from_le_bytes([fmt[0], fmt[1]]);
                if tag != 1 {
                    return None;
                }
                let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
                let sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                let bits_per_sample = u16::from_le_bytes([fmt[14], fmt[15]]);
                if channels == 0 || sample_rate == 0 || bits_per_sample == 0 {
                    return None;
                }
                format = Some((sample_rate, channels, bits_per_sample));
            }
            b"data" => {
                let (sample_rate, channels, bits_per_sample) = format?;
                let avail = file_len.saturating_sub(body);
                let data_len = if size > 0 && size <= avail {
                    size
                } else {
                    avail
                };
                return Some(WavFileInfo {
                    data_offset: body,
                    data_len,
                    sample_rate,
                    channels,
                    bits_per_sample,
                });
            }
            _ => {}
        }
        at = body.saturating_add(size).saturating_add(size % 2);
    }
    None
}

/// 표준 PCM WAV 파일의 실제 재생 길이(ms)를 헤더에서 계산한다.
pub fn wav_duration_ms(path: &Path) -> Option<i64> {
    Some(read_wav_info(path)?.duration_ms())
}

/// 16 kHz 모노 PCM16 WAV의 `[start_ms, end_ms]` 구간을 임시 파일 경유 원자적으로 잘라 쓴다.
/// 구간이 오디오 범위를 완전히 벗어나면 파일을 만들지 않고 `Ok(None)`을 돌려준다.
pub fn slice_pcm16_wav(
    src: &Path,
    dst: &Path,
    start_ms: i64,
    end_ms: i64,
) -> io::Result<Option<(u64, i64, i64)>> {
    let Some(info) = read_wav_info(src) else {
        return Ok(None);
    };
    if info.sample_rate != SAMPLE_RATE || info.channels != 1 || info.bits_per_sample != 16 {
        return Ok(None);
    }
    let total_frames = info.total_frames();
    if total_frames == 0 || end_ms <= start_ms {
        return Ok(None);
    }
    let rate_ms = u64::from(SAMPLE_RATE) / 1_000;
    let start_frame = u64::try_from(start_ms.max(0))
        .unwrap_or(0)
        .saturating_mul(rate_ms)
        .min(total_frames);
    let end_frame = u64::try_from(end_ms.max(0))
        .unwrap_or(0)
        .saturating_mul(rate_ms)
        .min(total_frames);
    if end_frame <= start_frame {
        return Ok(None);
    }
    let slice_frames = end_frame - start_frame;
    let slice_bytes_u64 = slice_frames.saturating_mul(2);
    let slice_bytes = u32::try_from(slice_bytes_u64)
        .map_err(|_| io::Error::other("WAV slice exceeds u32 size"))?;

    let tmp_name = format!(
        ".{}.tmp",
        dst.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("wav_slice")
    );
    let tmp = dst.with_file_name(tmp_name);
    let copy_result = (|| -> io::Result<()> {
        let mut reader = BufReader::new(File::open(src)?);
        reader.seek(SeekFrom::Start(
            info.data_offset
                .saturating_add(start_frame.saturating_mul(2)),
        ))?;
        let mut writer = BufWriter::new(File::create(&tmp)?);
        writer.write_all(&wav_header(slice_bytes))?;
        let mut remaining = slice_bytes_u64;
        let mut buf = [0u8; SLICE_COPY_BUF_BYTES];
        while remaining > 0 {
            let want = buf.len().min(remaining as usize);
            reader.read_exact(&mut buf[..want])?;
            writer.write_all(&buf[..want])?;
            remaining -= want as u64;
        }
        writer.flush()?;
        writer.get_ref().sync_all()
    })();
    if let Err(e) = copy_result {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    let actual_start_ms = (start_frame / rate_ms) as i64;
    let actual_end_ms = (end_frame / rate_ms) as i64;
    Ok(Some((slice_frames, actual_start_ms, actual_end_ms)))
}

/// 녹음 오디오 프레임(`stream_ms`)과 벽시계(`wall_ms`) 사이의 동기화 앵커.
/// `apps/macos`의 `retained_audio_anchors:<id>` JSON 포맷(`anchors: [[stream_ms, wall_ms], ...]`,
/// `total_samples: u64`)과 동일하게 유지한다.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AudioTimelineSync {
    pub anchors: Vec<(i64, i64)>,
    pub total_samples: u64,
}

impl AudioTimelineSync {
    /// 청크 도착 시각(`arrived_wall_ms`) 기준으로 앵커와 샘플 수를 기록한다.
    pub fn record_chunk(&mut self, samples: usize, arrived_wall_ms: i64) {
        if samples == 0 {
            return;
        }
        let rate_ms = i64::from(SAMPLE_RATE) / 1_000;
        let chunk_ms = (samples as i64) / rate_ms;
        let started_wall_ms = arrived_wall_ms.saturating_sub(chunk_ms);
        self.record_chunk_at_start(samples, started_wall_ms);
    }

    /// 청크 시작 시각(`started_wall_ms`) 기준으로 앵커와 샘플 수를 기록한다.
    pub fn record_chunk_at_start(&mut self, samples: usize, started_wall_ms: i64) {
        if samples == 0 {
            return;
        }
        let rate_ms = i64::from(SAMPLE_RATE) / 1_000;
        let stream_ms = (self.total_samples as i64) / rate_ms;
        let needs_anchor = match self.expected_wall_ms(stream_ms) {
            Some(expected) => (expected - started_wall_ms).abs() > ANCHOR_DRIFT_MS,
            None => true,
        };
        if needs_anchor {
            if self.anchors.len() >= MAX_TIMELINE_ANCHORS {
                self.anchors.remove(1);
            }
            self.anchors.push((stream_ms, started_wall_ms));
        }
        self.total_samples = self.total_samples.saturating_add(samples as u64);
    }

    fn expected_wall_ms(&self, stream_ms: i64) -> Option<i64> {
        let &(s, w) = self.anchors.last()?;
        Some(w.saturating_add(stream_ms.saturating_sub(s)))
    }

    /// 주어진 벽시계 시각(ms)에 해당하는 원음 오프셋(ms)을 길이 클램핑 없이 돌려준다.
    pub fn stream_ms_unclamped_for_wall_ms(&self, wall_ms: i64) -> Option<i64> {
        if self.anchors.is_empty() {
            return None;
        }
        let idx = self.anchors.partition_point(|&(_, w)| w <= wall_ms);
        let stream_ms = if idx == 0 {
            0
        } else {
            let (s, w) = self.anchors[idx - 1];
            let mut pos = s.saturating_add(wall_ms.saturating_sub(w));
            // 일시중지 공백 안에 있는 시각이면 다음 앵커(재개 지점)로 고정한다.
            if let Some(&(next_s, _)) = self.anchors.get(idx) {
                pos = pos.min(next_s);
            }
            pos
        };
        Some(stream_ms.max(0))
    }

    /// 주어진 벽시계 시각(ms)에 해당하는 원음 재생 위치(ms)를 길이로 클램핑해 돌려준다.
    pub fn stream_ms_for_wall_ms(&self, wall_ms: i64) -> Option<i64> {
        let mut ms = self.stream_ms_unclamped_for_wall_ms(wall_ms)?;
        if self.total_samples > 0 {
            let dur_ms =
                ((u128::from(self.total_samples) * 1_000) / u128::from(SAMPLE_RATE)) as i64;
            ms = ms.min(dur_ms);
        }
        Some(ms)
    }

    /// 주어진 벽시계 시각(ms)에 해당하는 원음 재생 위치(초)를 돌려준다.
    pub fn stream_seconds_for_wall_ms(&self, wall_ms: i64) -> Option<f64> {
        Some(self.stream_ms_for_wall_ms(wall_ms)? as f64 / 1_000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(pcm: &[u8]) -> Vec<u8> {
        [&wav_header(pcm.len() as u32)[..], pcm].concat()
    }

    #[test]
    fn opus_round_trip_keeps_the_tone() {
        let mut encoder =
            opus::Encoder::new(SAMPLE_RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let mut decoder = OpusDecoder::new().unwrap();
        for frame_samples in [160usize, 320] {
            let tone: Vec<i16> = (0..frame_samples * 20)
                .map(|i| {
                    ((i as f32 * 440.0 * std::f32::consts::TAU / 16_000.0).sin() * 8_000.0) as i16
                })
                .collect();
            let mut out = Vec::new();
            for frame in tone.chunks(frame_samples) {
                let packet = encoder.encode_vec(frame, 400).unwrap();
                let decoded = decoder.decode(&packet).unwrap();
                assert_eq!(decoded.len(), frame_samples);
                out.extend(decoded);
            }
            let rms = |s: &[i16]| {
                (s.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / s.len() as f64).sqrt()
            };
            let half = tone.len() / 2;
            let ratio = rms(&out[half..]) / rms(&tone[half..]);
            assert!((0.7..1.3).contains(&ratio), "{frame_samples}: {ratio}");
        }
    }

    #[test]
    fn corrupt_opus_is_an_error_and_the_decoder_survives() {
        let mut decoder = OpusDecoder::new().unwrap();
        // 코드 3 패킷인데 프레임 수 바이트가 없다.
        assert!(decoder.decode(&[0xFF]).is_err());
        let mut encoder =
            opus::Encoder::new(SAMPLE_RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let packet = encoder.encode_vec(&[0; 160], 400).unwrap();
        assert_eq!(decoder.decode(&packet).unwrap().len(), 160);
    }

    #[test]
    fn pcm_bytes_round_trip() {
        let samples = [0, 1, -1, i16::MIN, i16::MAX];
        assert_eq!(bytes_to_pcm(&pcm_to_bytes(&samples)), samples);
        assert_eq!(bytes_to_pcm(&[1, 0, 9]), [1]);
    }

    #[test]
    fn header_layout_and_round_trip() {
        let pcm = vec![1u8; 32_000];
        let bytes = wav(&pcm);
        assert_eq!(&bytes[4..8], &32_036u32.to_le_bytes());
        assert_eq!(&bytes[28..32], &32_000u32.to_le_bytes());
        let parsed = parse_wav(&bytes).unwrap();
        assert_eq!((parsed.sample_rate, parsed.channels), (16_000, 1));
        assert_eq!(parsed.bits_per_sample, 16);
        assert_eq!(parsed.pcm, pcm);
        assert_eq!(parsed.duration_seconds(), 1.0);
        assert!(parse_wav(&wav(&[])).unwrap().pcm.is_empty());
    }

    #[test]
    fn skips_other_chunks_including_odd_sized_ones() {
        let base = wav(&[5, 6]);
        let bytes = [&base[..36], b"LIST\x03\0\0\0abc\0", &base[36..]].concat();
        assert_eq!(parse_wav(&bytes).unwrap().pcm, [5, 6]);
    }

    #[test]
    fn truncated_data_keeps_what_is_there() {
        let mut bytes = wav(&[1, 2, 3, 4]);
        bytes[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(parse_wav(&bytes).unwrap().pcm, [1, 2, 3, 4]);
    }

    #[test]
    fn rejects_what_it_cannot_read() {
        let good = wav(&[1, 2]);
        assert_eq!(parse_wav(&good[..11]), Err(WavError::NotWav));
        assert_eq!(parse_wav(&[0; 64]), Err(WavError::NotWav));
        assert_eq!(parse_wav(&good[..30]), Err(WavError::TruncatedFormat));
        assert_eq!(parse_wav(&good[..36]), Err(WavError::NoData));
        let no_format = [&good[..12], &good[36..]].concat();
        assert_eq!(parse_wav(&no_format), Err(WavError::DataBeforeFormat));
        let mut float = good;
        float[20] = 3;
        assert_eq!(parse_wav(&float), Err(WavError::UnsupportedFormat(3)));
    }

    #[test]
    fn mic_dsp_amplifies_quiet_signal_and_soft_limits_peaks() {
        let mut dsp = MicDsp::new(MicDspConfig {
            gain_db: 18.0,
            agc_enabled: false,
            ..MicDspConfig::default()
        });
        let mut quiet = [200i16; 320];
        let level = dsp.process_frame(&mut quiet);
        assert!(quiet[0] > 1_400, "quiet={}", quiet[0]);
        assert!(!level.clipped);
        assert!(level.rms_dbfs > -30.0 && level.rms_dbfs < 0.0);

        let mut loud = [25_000i16; 320];
        let loud_level = dsp.process_frame(&mut loud);
        assert!(loud[0] >= 28_000, "loud={}", loud[0]);
        assert!(loud_level.peak_dbfs <= 0.1);
    }

    #[test]
    fn mic_dsp_clamps_gain_and_suppresses_crosstalk() {
        let mut dsp = MicDsp::new(MicDspConfig {
            gain_db: 99.0,
            ..MicDspConfig::default()
        });
        assert!((dsp.config().gain_db - MAX_GAIN_DB).abs() < f32::EPSILON);
        dsp.set_gain_db(0.0);

        let mut mic = [150i16; 320];
        let sys = [4_000i16; 320];
        suppress_crosstalk(&mut mic, &sys, 0.15);
        assert!(mic.iter().all(|&s| s.abs() < 20));
    }

    #[test]
    fn audio_timeline_sync_matches_macos_json_schema_and_maps_offsets() {
        let mut sync = AudioTimelineSync::default();
        sync.record_chunk_at_start(16_000 * 2, 10_000);
        sync.record_chunk_at_start(16_000, 17_000);
        let json = serde_json::to_value(&sync).unwrap();
        assert_eq!(
            json["anchors"],
            serde_json::json!([[0, 10_000], [2_000, 17_000]])
        );
        assert_eq!(json["total_samples"], serde_json::json!(48_000));
        assert_eq!(sync.stream_ms_for_wall_ms(9_000), Some(0));
        assert_eq!(sync.stream_ms_for_wall_ms(11_500), Some(1_500));
        assert_eq!(sync.stream_ms_for_wall_ms(14_000), Some(2_000));
        assert_eq!(sync.stream_ms_for_wall_ms(17_500), Some(2_500));
        assert_eq!(sync.stream_ms_for_wall_ms(99_000), Some(3_000));
    }

    #[test]
    fn wav_info_and_slice_handle_extra_chunks_and_exclude_rec() {
        assert!(is_playable_audio_path(Path::new("a.wav")));
        assert!(is_playable_audio_path(Path::new("a.OPUS")));
        assert!(!is_playable_audio_path(Path::new("a.rec")));
        assert!(!is_playable_audio_path(Path::new("a.REC")));

        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("full.wav");
        // 3초 16 kHz 모노 PCM16(초당 32,000 바이트). LIST 청크를 끼워 넣어 스트리밍 스캔을 검증한다.
        let mut pcm = Vec::with_capacity(3 * 32_000);
        for sec in 0i16..3 {
            pcm.extend(std::iter::repeat_n(sec + 1, 16_000).flat_map(i16::to_le_bytes));
        }
        let base = wav(&pcm);
        let bytes = [&base[..36], b"LIST\x03\0\0\0abc\0", &base[36..]].concat();
        fs::write(&src, bytes).unwrap();
        assert_eq!(wav_duration_ms(&src), Some(3_000));

        let dst = dir.path().join("slice.wav");
        let sliced = slice_pcm16_wav(&src, &dst, 1_000, 2_500).unwrap().unwrap();
        assert_eq!(sliced, (24_000, 1_000, 2_500));
        assert_eq!(wav_duration_ms(&dst), Some(1_500));
        let dst_bytes = fs::read(&dst).unwrap();
        let parsed = parse_wav(&dst_bytes).unwrap();
        assert_eq!(i16::from_le_bytes([parsed.pcm[0], parsed.pcm[1]]), 2);

        let oob = dir.path().join("oob.wav");
        assert_eq!(slice_pcm16_wav(&src, &oob, 5_000, 6_000).unwrap(), None);
        assert!(!oob.exists());
    }
}

// --- 마이크 DSP (DT-21) -------------------------------------------------------

pub const MIN_GAIN_DB: f32 = -12.0;
pub const MAX_GAIN_DB: f32 = 24.0;
const SOFT_KNEE: f32 = 0.85;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioLevel {
    pub rms_dbfs: f32,
    pub peak_dbfs: f32,
    pub clipped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MicDspConfig {
    /// 디지털 Gain (`-12.0..=+24.0 dB`).
    pub gain_db: f32,
    /// 선택적 자동 게인(기본 꺼짐).
    pub agc_enabled: bool,
    pub target_rms_dbfs: f32,
    pub max_agc_gain_db: f32,
    pub noise_gate_dbfs: f32,
}

impl Default for MicDspConfig {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            agc_enabled: false,
            target_rms_dbfs: -18.0,
            max_agc_gain_db: 12.0,
            noise_gate_dbfs: -52.0,
        }
    }
}

/// 실시간 콜백 밖 워커 스레드에서 프레임 단위로 실행하는 할당 0 마이크 DSP.
pub struct MicDsp {
    config: MicDspConfig,
    agc_gain_db: f32,
}

impl MicDsp {
    pub fn new(mut config: MicDspConfig) -> Self {
        config.gain_db = config.gain_db.clamp(MIN_GAIN_DB, MAX_GAIN_DB);
        Self {
            config,
            agc_gain_db: 0.0,
        }
    }

    pub fn config(&self) -> MicDspConfig {
        self.config
    }

    pub fn set_gain_db(&mut self, gain_db: f32) {
        self.config.gain_db = gain_db.clamp(MIN_GAIN_DB, MAX_GAIN_DB);
    }

    pub fn set_agc_enabled(&mut self, enabled: bool) {
        self.config.agc_enabled = enabled;
        if !enabled {
            self.agc_gain_db = 0.0;
        }
    }

    /// Gain + 선택적 AGC + 소프트 리미터(tanh)를 적용하고 RMS/Peak/클리핑을 돌려준다.
    pub fn process_frame(&mut self, samples: &mut [i16]) -> AudioLevel {
        if samples.is_empty() {
            return AudioLevel {
                rms_dbfs: -96.0,
                peak_dbfs: -96.0,
                clipped: false,
            };
        }
        let in_rms = rms_dbfs(samples);
        if self.config.agc_enabled && in_rms > self.config.noise_gate_dbfs {
            let desired = (self.config.target_rms_dbfs - in_rms)
                .clamp(0.0, self.config.max_agc_gain_db.max(0.0));
            self.agc_gain_db = self.agc_gain_db * 0.9 + desired * 0.1;
        }
        let total_db = (self.config.gain_db + self.agc_gain_db).clamp(MIN_GAIN_DB, MAX_GAIN_DB);
        let linear = 10.0_f32.powf(total_db / 20.0);

        let mut sum_sq = 0.0_f64;
        let mut peak = 0.0_f32;
        let mut clipped = false;
        for sample in samples.iter_mut() {
            let x = (f32::from(*sample) / 32_768.0) * linear;
            let limited = soft_limit(x);
            if limited.abs() >= 0.999 {
                clipped = true;
            }
            let out = (limited * 32_767.0).round().clamp(-32_768.0, 32_767.0) as i16;
            *sample = out;
            let norm = f32::from(out) / 32_768.0;
            peak = peak.max(norm.abs());
            sum_sq += f64::from(norm) * f64::from(norm);
        }
        let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
        AudioLevel {
            rms_dbfs: to_dbfs(rms),
            peak_dbfs: to_dbfs(peak),
            clipped,
        }
    }
}

fn soft_limit(x: f32) -> f32 {
    let abs = x.abs();
    if abs <= SOFT_KNEE {
        return x;
    }
    let excess = (abs - SOFT_KNEE) / (1.0 - SOFT_KNEE);
    let shaped = SOFT_KNEE + (1.0 - SOFT_KNEE) * excess.tanh();
    shaped.copysign(x).clamp(-1.0, 1.0)
}

fn to_dbfs(amplitude: f32) -> f32 {
    if amplitude <= 1e-5 {
        -96.0
    } else {
        (20.0 * amplitude.log10()).max(-96.0)
    }
}

fn rms_dbfs(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return -96.0;
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&s| {
            let n = f64::from(s) / 32_768.0;
            n * n
        })
        .sum();
    to_dbfs((sum_sq / samples.len() as f64).sqrt() as f32)
}

/// 스피커 출력으로 인한 마이크 에코 잔향을 완화하는 간단한 에너지 기반 크로스톡 억제.
pub fn suppress_crosstalk(mic_frame: &mut [i16], system_frame: &[i16], threshold_ratio: f32) {
    if mic_frame.is_empty() || system_frame.is_empty() {
        return;
    }
    let len = mic_frame.len().min(system_frame.len());
    let mic_rms: f32 = (mic_frame[..len]
        .iter()
        .map(|&s| f32::from(s) * f32::from(s))
        .sum::<f32>()
        / len as f32)
        .sqrt();
    let sys_rms: f32 = (system_frame[..len]
        .iter()
        .map(|&s| f32::from(s) * f32::from(s))
        .sum::<f32>()
        / len as f32)
        .sqrt();
    if sys_rms > 300.0 && mic_rms < sys_rms * threshold_ratio {
        for sample in &mut mic_frame[..len] {
            *sample /= 16;
        }
    }
}
