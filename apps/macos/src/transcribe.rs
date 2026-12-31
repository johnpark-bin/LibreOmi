#![allow(dead_code)]
//! 녹음 중 동시 실시간 전사 지표 및 이중 채널 병합(DT-23, §5.4).

use std::path::{Path, PathBuf};

use weft_core::model::Segment;

/// 실측 기반 실시간 전사 진행 지표(가짜 진행률 금지).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LiveMetrics {
    pub recorded_ms: u64,
    pub transcribed_ms: u64,
    pub processing_ms: u64,
    pub processed_audio_ms: u64,
}

impl LiveMetrics {
    pub fn backlog_ms(&self) -> u64 {
        self.recorded_ms.saturating_sub(self.transcribed_ms)
    }

    /// 실측 처리 속도 배수(`×RT`). 측정 데이터가 없으면 `None`.
    pub fn realtime_factor(&self) -> Option<f64> {
        if self.processing_ms == 0 || self.processed_audio_ms == 0 {
            return None;
        }
        Some(self.processed_audio_ms as f64 / self.processing_ms as f64)
    }
}

/// `MicAndSystem` 모드에서 마이크("나", `speaker_id = 0`)와 시스템("상대방", `speaker_id >= 1`)
/// 세그먼트를 타임스탬프 순으로 병합한다.
pub fn merge_dual_channel_segments(mic: Vec<Segment>, system: Vec<Segment>) -> Vec<Segment> {
    let mut out = Vec::with_capacity(mic.len() + system.len());
    for mut seg in mic {
        seg.is_user = true;
        seg.speaker_id = 0;
        out.push(seg);
    }
    for mut seg in system {
        seg.is_user = false;
        seg.speaker_id = seg.speaker_id.saturating_add(1).max(1);
        out.push(seg);
    }
    out.sort_by_key(|s| (s.start_at.unwrap_or(i64::MAX), !s.is_user));
    out
}

pub fn tinyasr_models_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("models")
}

/// `DeviceOnly` 모드에서는 자동 다운로드를 막고, 사용자 명시 요청(`allow_download_in_device_only = true`)만 허용한다.
pub fn can_download_tinyasr(
    policy: weft_core::settings::EgressPolicy,
    allow_download_in_device_only: bool,
) -> bool {
    match policy {
        weft_core::settings::EgressPolicy::DeviceOnly => allow_download_in_device_only,
        _ => true,
    }
}

/// `models_root`(예: `.../Weft/models`) 또는 구 레이아웃(`models/tinyasr/`) 안에
/// 언어 모델(`.tzf`)이 하나 이상 설치됐는지 정확히 확인한다.
pub fn tinyasr_language_pack_count(models_root: &Path) -> usize {
    let mut count = 0usize;
    let Ok(entries) = std::fs::read_dir(models_root) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("tzf") {
            count += 1;
            continue;
        }
        if path.is_dir()
            && let Ok(sub) = std::fs::read_dir(&path)
        {
            for item in sub.flatten() {
                let p = item.path();
                if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("tzf") {
                    count += 1;
                }
            }
        }
    }
    count
}

/// 언어 전사 모델(`.tzf`)이 설치돼 있는지 확인한다.
pub fn tinyasr_installed(models_root: &Path) -> bool {
    tinyasr_language_pack_count(models_root) > 0
}

pub fn format_clock_ms(ms: u64) -> String {
    let secs = ms / 1_000;
    let h = secs / 3_600;
    let m = (secs % 3_600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(text: &str, start_at: i64, speaker_id: i64) -> Segment {
        Segment {
            text: text.into(),
            speaker_id,
            start: 0.0,
            end: 1.0,
            is_user: false,
            start_at: Some(start_at),
            end_at: Some(start_at + 1_000),
            raw_text: None,
            user_edited: false,
        }
    }

    #[test]
    fn detects_tinyasr_language_packs_in_store_and_flat_layouts() {
        let dir = std::env::temp_dir().join(format!("weft-tiny-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ko_dir = dir.join("tinyasr-ko");
        std::fs::create_dir_all(&ko_dir).unwrap();
        assert!(!tinyasr_installed(&dir));
        // 기능성 모델(silero_vad.onnx)만 있으면 언어 모델 미설치로 판정한다.
        let vad_dir = dir.join("tinyasr-vad");
        std::fs::create_dir_all(&vad_dir).unwrap();
        std::fs::write(vad_dir.join("silero_vad.onnx"), b"vad").unwrap();
        assert!(!tinyasr_installed(&dir));
        // 한국어 모델(.tzf) 설치 즉시 인식한다.
        std::fs::write(ko_dir.join("ko.tzf"), b"ko").unwrap();
        assert!(tinyasr_installed(&dir));
        assert_eq!(tinyasr_language_pack_count(&dir), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn computes_real_backlog_and_rt_factor_without_fake_values() {
        assert_eq!(LiveMetrics::default().realtime_factor(), None);
        let m = LiveMetrics {
            recorded_ms: 15_000,
            transcribed_ms: 12_000,
            processing_ms: 500,
            processed_audio_ms: 6_000,
        };
        assert_eq!(m.backlog_ms(), 3_000);
        assert!((m.realtime_factor().unwrap() - 12.0).abs() < 1e-6);
    }

    #[test]
    fn merges_mic_and_system_channels_chronologically_without_speaker_collision() {
        let merged = merge_dual_channel_segments(
            vec![seg("나1", 1_000, 3), seg("나2", 5_000, 0)],
            vec![seg("상대1", 2_000, 0), seg("상대2", 6_000, 1)],
        );
        let summary: Vec<(&str, i64, bool)> = merged
            .iter()
            .map(|s| (s.text.as_str(), s.speaker_id, s.is_user))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("나1", 0, true),
                ("상대1", 1, false),
                ("나2", 0, true),
                ("상대2", 2, false),
            ]
        );
    }
}
