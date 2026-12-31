#![allow(dead_code)]
//! 외부 오디오/영상 파일 가져오기(DT-32): WAV 직접 파싱 + macOS `afconvert` 기반 16 kHz mono 변환.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use weft_core::audio::{SAMPLE_RATE, parse_wav};

pub const SUPPORTED_EXTENSIONS: &[&str] =
    &["wav", "m4a", "mp3", "mp4", "mov", "aac", "flac", "caf"];

pub fn is_supported_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| SUPPORTED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// 입력 파일을 16 kHz 모노 PCM16 샘플로 변환해 반환한다. 임시 파일은 즉시 삭제한다.
pub fn decode_to_16k_mono_pcm(path: &Path) -> Result<Vec<i16>, String> {
    if !path.exists() {
        return Err("file not found".into());
    }
    if !is_supported_audio_file(path) {
        return Err("unsupported audio/video format".into());
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if ext == "wav"
        && let Ok(bytes) = fs::read(path)
        && let Ok(wav) = parse_wav(&bytes)
        && wav.sample_rate == SAMPLE_RATE
        && wav.channels == 1
        && wav.bits_per_sample == 16
    {
        return Ok(weft_core::audio::bytes_to_pcm(wav.pcm));
    }

    let tmp: PathBuf = std::env::temp_dir().join(format!("weft-import-{}.wav", std::process::id()));
    let status = Command::new("/usr/bin/afconvert")
        .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
        .arg(path)
        .arg(&tmp)
        .status()
        .map_err(|e| format!("afconvert failed: {e}"))?;
    if !status.success() {
        let _ = fs::remove_file(&tmp);
        return Err("afconvert could not decode file".into());
    }
    let result = fs::read(&tmp)
        .map_err(|e| format!("temp wav read: {e}"))
        .and_then(|bytes| {
            let wav = parse_wav(&bytes).map_err(|e| format!("wav parse: {e}"))?;
            Ok(weft_core::audio::bytes_to_pcm(wav.pcm))
        });
    let _ = fs::remove_file(&tmp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_supported_extensions_case_insensitively() {
        assert!(is_supported_audio_file(Path::new("meeting.M4A")));
        assert!(is_supported_audio_file(Path::new("zoom.mp4")));
        assert!(!is_supported_audio_file(Path::new("notes.pdf")));
    }

    #[test]
    fn decodes_16k_mono_wav_directly() {
        let dir = std::env::temp_dir().join(format!("weft-wav-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("sample.wav");
        let pcm = weft_core::audio::pcm_to_bytes(&[0, 1000, -1000, 500]);
        let mut bytes = weft_core::audio::wav_header(pcm.len() as u32).to_vec();
        bytes.extend_from_slice(&pcm);
        fs::write(&path, bytes).unwrap();
        assert_eq!(
            decode_to_16k_mono_pcm(&path).unwrap(),
            vec![0, 1000, -1000, 500]
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
