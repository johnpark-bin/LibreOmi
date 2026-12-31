#![allow(dead_code)]
//! CoreAudio 입력 장치 열거 및 16 kHz 모노 리샘플러(DT-21).

use std::process::Command;

use weft_core::audio::SAMPLE_RATE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioInputDevice {
    pub uid: String,
    pub name: String,
    pub sample_rate: u32,
    pub input_channels: u16,
    pub is_default: bool,
}

/// macOS `system_profiler SPAudioDataType -json`으로 연결된 입력 장치를 안전하게(`unsafe` 0) 열거한다.
pub fn list_input_devices() -> Vec<AudioInputDevice> {
    let Ok(output) = Command::new("system_profiler")
        .args(["SPAudioDataType", "-json"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_system_profiler_audio(&String::from_utf8_lossy(&output.stdout))
}

pub fn parse_system_profiler_audio(json: &str) -> Vec<AudioInputDevice> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let Some(groups) = value.get("SPAudioDataType").and_then(|v| v.as_array()) else {
        return out;
    };
    for group in groups {
        let Some(items) = group.get("_items").and_then(|v| v.as_array()) else {
            continue;
        };
        for item in items {
            let inputs = item
                .get("coreaudio_device_input")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if inputs == 0 {
                continue;
            }
            let name = item
                .get("_name")
                .and_then(|v| v.as_str())
                .unwrap_or("Unknown Mic")
                .trim()
                .to_owned();
            let uid = item
                .get("coreaudio_device_uid")
                .and_then(|v| v.as_str())
                .unwrap_or(&name)
                .to_owned();
            let sample_rate = item
                .get("coreaudio_device_srate")
                .and_then(|v| v.as_u64())
                .unwrap_or(u64::from(SAMPLE_RATE)) as u32;
            let is_default = item
                .get("coreaudio_default_audio_input_device")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s == "spaudio_yes");
            out.push(AudioInputDevice {
                uid,
                name,
                sample_rate,
                input_channels: inputs.min(u64::from(u16::MAX)) as u16,
                is_default,
            });
        }
    }
    out.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// 인터리브된 `f32` PCM을 모노 16 kHz `i16` PCM으로 선형 리샘플링한다.
pub fn resample_f32_to_16k_mono(input: &[f32], src_rate: u32, channels: u16) -> Vec<i16> {
    let ch = usize::from(channels.max(1));
    if input.is_empty() || src_rate == 0 {
        return Vec::new();
    }
    let frames = input.len() / ch;
    if frames == 0 {
        return Vec::new();
    }
    let out_len = ((frames as u64 * u64::from(SAMPLE_RATE)) / u64::from(src_rate)) as usize;
    let mut out = Vec::with_capacity(out_len);
    let ratio = f64::from(src_rate) / f64::from(SAMPLE_RATE);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let sample_at = |f: usize| -> f32 {
            let f = f.min(frames - 1);
            let mut sum = 0.0_f32;
            for c in 0..ch {
                sum += input[f * ch + c];
            }
            sum / ch as f32
        };
        let a = sample_at(idx);
        let b = sample_at(idx + 1);
        let v = (a + (b - a) * frac).clamp(-1.0, 1.0);
        out.push((v * 32_767.0).round() as i16);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_system_profiler_input_devices_and_resamples_48k_stereo() {
        let json = r#"{
            "SPAudioDataType": [{
                "_items": [
                    {
                        "_name": "Built-in Output",
                        "coreaudio_device_output": 2,
                        "coreaudio_device_srate": 48000
                    },
                    {
                        "_name": "MacBook Pro Microphone",
                        "coreaudio_device_uid": "mic-builtin",
                        "coreaudio_device_input": 1,
                        "coreaudio_device_srate": 48000,
                        "coreaudio_default_audio_input_device": "spaudio_yes"
                    },
                    {
                        "_name": "USB Mic",
                        "coreaudio_device_uid": "mic-usb",
                        "coreaudio_device_input": 2,
                        "coreaudio_device_srate": 44100
                    }
                ]
            }]
        }"#;
        let devs = parse_system_profiler_audio(json);
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].uid, "mic-builtin");
        assert!(devs[0].is_default);

        // 48kHz stereo 480 frames (10 ms) -> 16kHz mono 160 samples.
        let src: Vec<f32> = (0..480).flat_map(|_| [0.5_f32, 0.5_f32]).collect();
        let out = resample_f32_to_16k_mono(&src, 48_000, 2);
        assert_eq!(out.len(), 160);
        assert!((out[0] - 16_384).abs() <= 2);
    }
}
