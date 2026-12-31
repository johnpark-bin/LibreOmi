#![allow(dead_code)]
//! macOS 로컬 오디오 전체/구간 시점 재생기(DT-34, `afplay` 기반, `unsafe` 0).
//! WAV 파일은 순수 Rust로 요청 시점부터 슬라이스해 즉시 구간 점프 재생을 지원한다.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
};

#[derive(Default)]
pub struct AudioPlayer {
    child: Option<Child>,
    temp_slice: Option<PathBuf>,
}

/// PCM WAV 바이트를 지정한 시작 시각(초)부터 자른 새 WAV 바이트로 돌려준다.
pub fn slice_wav_from(bytes: &[u8], start_seconds: f64) -> Option<Vec<u8>> {
    if start_seconds <= 0.05
        || bytes.len() < 44
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WAVE"
    {
        return None;
    }
    let wav = weft_core::audio::parse_wav(bytes).ok()?;
    let frame_bytes = (wav.channels as usize).checked_mul((wav.bits_per_sample as usize) / 8)?;
    if frame_bytes == 0 || wav.sample_rate == 0 {
        return None;
    }
    let frame_offset = (start_seconds.max(0.0) * wav.sample_rate as f64).floor() as usize;
    let byte_offset = frame_offset.checked_mul(frame_bytes)?;
    if byte_offset >= wav.pcm.len() {
        return Some(Vec::new());
    }
    let tail = &wav.pcm[byte_offset..];
    let mut out = Vec::with_capacity(44 + tail.len());
    out.extend_from_slice(&weft_core::audio::wav_header(tail.len() as u32));
    // 원본 WAV의 sample_rate / channels / bits_per_sample 헤더 필드를 그대로 유지한다.
    let byte_rate = wav.sample_rate.saturating_mul(frame_bytes as u32);
    out[22..24].copy_from_slice(&wav.channels.to_le_bytes());
    out[24..28].copy_from_slice(&wav.sample_rate.to_le_bytes());
    out[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    out[32..34].copy_from_slice(&(frame_bytes as u16).to_le_bytes());
    out[34..36].copy_from_slice(&wav.bits_per_sample.to_le_bytes());
    out.extend_from_slice(tail);
    Some(out)
}

impl AudioPlayer {
    pub fn play(&mut self, path: &Path) -> Result<(), String> {
        self.play_from(path, 0.0)
    }

    /// 지정한 시각(초)부터 오디오를 재생한다. WAV가 아니거나 0초면 원본 파일을 바로 재생한다.
    pub fn play_from(&mut self, path: &Path, start_seconds: f64) -> Result<(), String> {
        self.stop();
        if !path.is_file() {
            return Err("audio file not found".into());
        }
        let target_path = if start_seconds > 0.05
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
        {
            let bytes = fs::read(path).map_err(|e| format!("read wav: {e}"))?;
            match slice_wav_from(&bytes, start_seconds) {
                Some(sliced) if sliced.is_empty() => {
                    return Err("seek position is past end of audio".into());
                }
                Some(sliced) => {
                    let tmp = std::env::temp_dir().join(format!(
                        "weft-seek-{}-{}.wav",
                        std::process::id(),
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis())
                            .unwrap_or(0)
                    ));
                    fs::write(&tmp, sliced).map_err(|e| format!("write slice: {e}"))?;
                    self.temp_slice = Some(tmp.clone());
                    tmp
                }
                None => path.to_path_buf(),
            }
        } else {
            path.to_path_buf()
        };

        let child = Command::new("/usr/bin/afplay")
            .arg(&target_path)
            .spawn()
            .map_err(|e| format!("afplay spawn: {e}"))?;
        self.child = Some(child);
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(tmp) = self.temp_slice.take() {
            let _ = fs::remove_file(tmp);
        }
    }

    pub fn is_playing(&mut self) -> bool {
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(None) => return true,
                _ => {
                    self.child = None;
                    if let Some(tmp) = self.temp_slice.take() {
                        let _ = fs::remove_file(tmp);
                    }
                }
            }
        }
        false
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_pcm_wav_from_requested_second() {
        // 16 kHz mono 16-bit PCM 2 seconds (32,000 samples)
        let samples: Vec<i16> = (0..32_000).map(|i| (i % 1_000) as i16).collect();
        let data = weft_core::audio::pcm_to_bytes(&samples);
        let mut wav = weft_core::audio::wav_header(data.len() as u32).to_vec();
        wav.extend_from_slice(&data);

        assert!(slice_wav_from(&wav, 0.0).is_none());
        let sliced = slice_wav_from(&wav, 1.0).unwrap();
        let parsed = weft_core::audio::parse_wav(&sliced).unwrap();
        assert_eq!(parsed.sample_rate, 16_000);
        assert_eq!(parsed.channels, 1);
        assert_eq!(parsed.pcm.len(), 32_000); // 1s remaining * 16000 * 2 bytes
        let first_sample = i16::from_le_bytes([parsed.pcm[0], parsed.pcm[1]]);
        assert_eq!(first_sample, (16_000 % 1_000) as i16);
        assert!(slice_wav_from(&wav, 5.0).unwrap().is_empty());
    }
}
