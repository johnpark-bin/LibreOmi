#![allow(dead_code)]
//! macOS 14.4+ Core Audio Process Tap 시스템 오디오 캡처 어댑터(DT-21, DA-4).
//! 화면 녹화 권한 없이 `NSAudioCaptureUsageDescription`만 사용한다.

use weft_core::audio::{AudioLevel, MicDsp, MicDspConfig, suppress_crosstalk};

/// 캡처 소스 모드.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CaptureMode {
    #[default]
    MicOnly,
    SystemOnly,
    MicAndSystem,
    OmiBle,
}

/// 프로세스 탭 지원 여부(macOS 14.4+ 필요).
pub fn process_tap_supported() -> bool {
    let ver = super::window::macos_version();
    let mut parts = ver.split('.').filter_map(|p| p.parse::<u32>().ok());
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    major > 14 || (major == 14 && minor >= 4)
}

/// 마이크·시스템 오디오 프레임 처리기(Gain·리미터·AGC·크로스톡 억제).
pub struct DualChannelProcessor {
    mic_dsp: MicDsp,
    crosstalk_suppression: bool,
}

impl DualChannelProcessor {
    pub fn new(gain_db: f32, agc_enabled: bool, crosstalk_suppression: bool) -> Self {
        Self {
            mic_dsp: MicDsp::new(MicDspConfig {
                gain_db,
                agc_enabled,
                ..MicDspConfig::default()
            }),
            crosstalk_suppression,
        }
    }

    pub fn set_gain_db(&mut self, gain_db: f32) {
        self.mic_dsp.set_gain_db(gain_db);
    }

    pub fn set_agc_enabled(&mut self, enabled: bool) {
        self.mic_dsp.set_agc_enabled(enabled);
    }

    pub fn process_mic(&mut self, mic: &mut [i16], system_ref: Option<&[i16]>) -> AudioLevel {
        if self.crosstalk_suppression
            && let Some(sys) = system_ref
        {
            suppress_crosstalk(mic, sys, 0.15);
        }
        self.mic_dsp.process_frame(mic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dual_channel_processor_applies_gain_and_crosstalk_suppression() {
        let mut proc = DualChannelProcessor::new(12.0, false, true);
        let mut mic = [100i16; 320];
        let sys = [4_000i16; 320];
        let level = proc.process_mic(&mut mic, Some(&sys));
        assert!(level.rms_dbfs < -20.0);
        assert!(mic[0].abs() < 100);
    }
}
