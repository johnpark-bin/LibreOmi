//! 16 kHz 모노 PCM16: Opus 디코드와 WAV.

pub const SAMPLE_RATE: u32 = 16_000;
pub const WAV_HEADER_LEN: usize = 44;
/// Opus 패킷 하나의 최대 길이 120 ms.
const MAX_FRAME_SAMPLES: usize = 1_920;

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
