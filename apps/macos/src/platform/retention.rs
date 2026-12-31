#![allow(dead_code)]
//! 원본 오디오 선택 보관·만료 자동 파기 정책(DT-34, DQ-3).

use std::{
    fs,
    io::{Read, Write},
    path::Path,
    time::UNIX_EPOCH,
};

use weft_core::{audio::SAMPLE_RATE, settings::AudioRetention};

const DAY_MS: i64 = 86_400_000;
const ANCHOR_DRIFT_MS: i64 = 250;
const MIN_RECOVERY_PCM_BYTES: u64 = 3_200;

pub const RECOVERY_PCM_FILE: &str = ".recovery_session.pcm";
pub const RECOVERY_META_FILE: &str = ".recovery_session.meta";

/// 비정상 종료 후 재시작 시 `.recovery_session.pcm`을 복구된 대화와 다시 연결하기 위한 메타데이터.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecoveryMeta {
    pub conversation_id: Option<String>,
    pub started_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryOutcome {
    None,
    Linked {
        conversation_id: String,
        wav_path: std::path::PathBuf,
    },
    Unlinked {
        wav_path: std::path::PathBuf,
    },
}

pub fn write_recovery_meta(dir: &Path, meta: &RecoveryMeta) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("recovery meta dir: {e}"))?;
    let payload = serde_json::to_vec(meta).map_err(|e| format!("recovery meta serialize: {e}"))?;
    let tmp = dir.join(".recovery_session.meta.tmp");
    let dst = dir.join(RECOVERY_META_FILE);
    fs::write(&tmp, payload).map_err(|e| format!("recovery meta write: {e}"))?;
    fs::rename(&tmp, &dst).map_err(|e| format!("recovery meta rename: {e}"))?;
    Ok(())
}

pub fn read_recovery_meta(dir: &Path) -> Option<RecoveryMeta> {
    let bytes = fs::read(dir.join(RECOVERY_META_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn remove_recovery_files(dir: &Path) {
    let _ = fs::remove_file(dir.join(RECOVERY_PCM_FILE));
    let _ = fs::remove_file(dir.join(RECOVERY_META_FILE));
    let _ = fs::remove_file(dir.join(".recovery_session.meta.tmp"));
}

/// 비정상 종료로 남은 `.recovery_session.pcm`을 `.recovery_session.meta`와 대조해
/// 복구된 기존 대화의 `<conv_id>.wav`로 자동 연결하거나, 연결 대상이 없으면 `recovered-*.wav`로 보존한다.
pub fn recover_interrupted_session(
    recordings_dir: &Path,
    now_ms: i64,
    find_matching_conv: impl FnOnce(Option<&str>, i64) -> Option<String>,
) -> RecoveryOutcome {
    let raw = recordings_dir.join(RECOVERY_PCM_FILE);
    let meta = read_recovery_meta(recordings_dir).unwrap_or_default();
    if !raw.is_file() {
        let _ = fs::remove_file(recordings_dir.join(RECOVERY_META_FILE));
        let _ = fs::remove_file(recordings_dir.join(".recovery_session.meta.tmp"));
        return RecoveryOutcome::None;
    }
    let pcm_len = fs::metadata(&raw).map(|m| m.len()).unwrap_or(0);
    if pcm_len < MIN_RECOVERY_PCM_BYTES {
        remove_recovery_files(recordings_dir);
        return RecoveryOutcome::None;
    }
    if let Some(cid) = find_matching_conv(meta.conversation_id.as_deref(), meta.started_at_ms)
        && find_retained_audio(recordings_dir, &cid).is_none()
    {
        let out = recordings_dir.join(format!("{cid}.wav"));
        if write_pcm_file_as_wav(&raw, &out).is_some() {
            remove_recovery_files(recordings_dir);
            return RecoveryOutcome::Linked {
                conversation_id: cid,
                wav_path: out,
            };
        }
    }
    let out = recordings_dir.join(format!("recovered-{now_ms}.wav"));
    if write_pcm_file_as_wav(&raw, &out).is_some() {
        remove_recovery_files(recordings_dir);
        RecoveryOutcome::Unlinked { wav_path: out }
    } else {
        remove_recovery_files(recordings_dir);
        RecoveryOutcome::None
    }
}

/// 녹음 오디오 프레임(`stream_ms`)과 벽시계(`wall_ms`) 사이의 동기화 앵커.
/// 녹음 시작 직후 무음·일시중지·클럭 드리프트가 있어도 발화 시점으로 정확히 시크한다.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AudioTimelineSync {
    pub anchors: Vec<(i64, i64)>,
    pub total_samples: u64,
}

impl AudioTimelineSync {
    pub fn record_chunk(&mut self, samples: usize, arrived_wall_ms: i64) {
        if samples == 0 {
            return;
        }
        let rate_ms = i64::from(SAMPLE_RATE) / 1_000;
        let stream_ms = (self.total_samples as i64) / rate_ms;
        let chunk_ms = (samples as i64) / rate_ms;
        let started_wall_ms = arrived_wall_ms.saturating_sub(chunk_ms);
        let needs_anchor = match self.expected_wall_ms(stream_ms) {
            Some(expected) => (expected - started_wall_ms).abs() > ANCHOR_DRIFT_MS,
            None => true,
        };
        if needs_anchor {
            if self.anchors.len() >= 1_024 {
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

    /// 주어진 벽시계 시각(ms)에 해당하는 원음 오프셋(초)을 길이 클램핑 없이 돌려준다(화면 표시용).
    pub fn stream_seconds_unclamped_for_wall_ms(&self, wall_ms: i64) -> Option<f64> {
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
        Some((stream_ms.max(0) as f64) / 1_000.0)
    }

    /// 주어진 벽시계 시각(ms)에 해당하는 원음 재생 위치(초)를 돌려준다(원음 길이로 클램핑).
    pub fn stream_seconds_for_wall_ms(&self, wall_ms: i64) -> Option<f64> {
        let mut secs = self.stream_seconds_unclamped_for_wall_ms(wall_ms)?;
        if self.total_samples > 0 {
            let dur = (self.total_samples as f64) / f64::from(SAMPLE_RATE);
            secs = secs.min(dur);
        }
        Some(secs)
    }
}

/// 원시 16 kHz 모노 PCM16 파일을 원자적으로 WAV 파일로 저장하고 총 샘플 수를 반환한다.
pub fn write_pcm_file_as_wav(raw_pcm_path: &Path, wav_target: &Path) -> Option<u64> {
    let mut pcm_bytes = fs::read(raw_pcm_path).ok()?;
    if pcm_bytes.len() % 2 != 0 {
        pcm_bytes.pop();
    }
    if pcm_bytes.is_empty() {
        return None;
    }
    let data_len = u32::try_from(pcm_bytes.len()).ok()?;
    let tmp_path = wav_target.with_extension("wav.tmp");
    let mut file = fs::File::create(&tmp_path).ok()?;
    file.write_all(&weft_core::audio::wav_header(data_len))
        .ok()?;
    file.write_all(&pcm_bytes).ok()?;
    file.sync_all().ok()?;
    drop(file);
    fs::rename(&tmp_path, wav_target).ok()?;
    Some((pcm_bytes.len() / 2) as u64)
}

/// 표준 PCM WAV 파일의 재생 길이(초)를 전체 버퍼 적재 없이 헤더에서 계산한다.
pub fn wav_duration_seconds(path: &Path) -> Option<f64> {
    let mut file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let mut header = [0u8; 44];
    if file.read_exact(&mut header).is_err() {
        return None;
    }
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" || &header[36..40] != b"data" {
        return None;
    }
    let channels = u16::from_le_bytes([header[22], header[23]]) as f64;
    let sample_rate = u32::from_le_bytes([header[24], header[25], header[26], header[27]]) as f64;
    let bits_per_sample = u16::from_le_bytes([header[34], header[35]]) as f64;
    let byte_rate = sample_rate * channels * (bits_per_sample / 8.0);
    if byte_rate <= 0.0 {
        return None;
    }
    let header_data_len =
        u32::from_le_bytes([header[40], header[41], header[42], header[43]]) as u64;
    let actual_data_len = meta.len().saturating_sub(44);
    let data_len = if header_data_len > 0 && header_data_len <= actual_data_len {
        header_data_len
    } else {
        actual_data_len
    };
    Some(data_len as f64 / byte_rate)
}

/// 지정한 보관 정책에 따라 만료된 오디오 파일인지 판정한다.
pub fn is_expired(policy: AudioRetention, created_at_ms: i64, now_ms: i64) -> bool {
    let age_ms = now_ms.saturating_sub(created_at_ms);
    match policy {
        AudioRetention::DeleteAfterTranscribe => true,
        AudioRetention::Keep1Day => age_ms >= DAY_MS,
        AudioRetention::Keep7Days => age_ms >= 7 * DAY_MS,
        AudioRetention::Keep30Days => age_ms >= 30 * DAY_MS,
        AudioRetention::KeepUntilDeleted => false,
    }
}

/// 대화별 보관 오디오를 즉시 완전 삭제한다(없어도 성공).
pub fn delete_audio_immediately(path: &Path) -> Result<bool, String> {
    if !path.exists() {
        return Ok(false);
    }
    fs::remove_file(path).map_err(|e| format!("audio delete: {e}"))?;
    Ok(true)
}

/// 지정한 대화 ID와 일치하는 로컬 보관 오디오 파일 경로를 찾는다.
pub fn find_retained_audio(dir: &Path, conversation_id: &str) -> Option<std::path::PathBuf> {
    for ext in ["opus", "wav", "m4a", "caf", "flac", "mp3"] {
        let p = dir.join(format!("{conversation_id}.{ext}"));
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn is_audio_ext(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("opus" | "wav" | "m4a" | "caf" | "flac" | "mp3" | "ogg" | "aac")
    )
}

/// 보관 정책에 따라 만료된 오디오 파일을 일괄 삭제하고 삭제한 파일 수를 돌려준다.
/// `pinned_ids`에 포함된 대화의 오디오 파일은 항상 삭제에서 제외한다(DQ-3).
pub fn sweep_expired_recordings(
    dir: &Path,
    policy: AudioRetention,
    now_ms: i64,
    pinned_ids: &[String],
) -> usize {
    if matches!(policy, AudioRetention::KeepUntilDeleted) {
        return 0;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || !is_audio_ext(&path) {
            continue;
        }
        // `.recovery_session.pcm`, `.pending-*.wav` 등 처리 중 임시 파일은 만료 삭제에서 제외한다.
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with('.'))
        {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && pinned_ids.iter().any(|p| p == stem)
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(now_ms);
        if is_expired(policy, modified_ms, now_ms) && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_retention_expiry_rules_and_immediate_delete() {
        let base = 1_000_000;
        assert!(is_expired(
            AudioRetention::DeleteAfterTranscribe,
            base,
            base
        ));
        assert!(!is_expired(
            AudioRetention::Keep1Day,
            base,
            base + DAY_MS - 1
        ));
        assert!(is_expired(AudioRetention::Keep1Day, base, base + DAY_MS));
        assert!(!is_expired(
            AudioRetention::Keep7Days,
            base,
            base + 6 * DAY_MS
        ));
        assert!(is_expired(
            AudioRetention::Keep7Days,
            base,
            base + 7 * DAY_MS
        ));
        assert!(!is_expired(
            AudioRetention::Keep30Days,
            base,
            base + 29 * DAY_MS
        ));
        assert!(is_expired(
            AudioRetention::Keep30Days,
            base,
            base + 30 * DAY_MS
        ));
        assert!(!is_expired(
            AudioRetention::KeepUntilDeleted,
            base,
            base + 365 * DAY_MS
        ));

        let dir = std::env::temp_dir().join(format!("weft-ret-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let file = dir.join("conv-1.opus");
        fs::write(&file, b"audio").unwrap();
        assert_eq!(find_retained_audio(&dir, "conv-1"), Some(file.clone()));
        assert_eq!(find_retained_audio(&dir, "conv-2"), None);
        assert!(delete_audio_immediately(&file).unwrap());
        assert!(!file.exists());
        assert!(!delete_audio_immediately(&file).unwrap());

        // 만료 일괄 정리 테스트(Pin 보호 제외 확인)
        let old_audio = dir.join("old.wav");
        let pinned_audio = dir.join("pinned-1.wav");
        let note = dir.join("keep.txt");
        fs::write(&old_audio, b"wav").unwrap();
        fs::write(&pinned_audio, b"wav").unwrap();
        fs::write(&note, b"txt").unwrap();
        let pinned = vec!["pinned-1".to_owned()];
        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert_eq!(
            sweep_expired_recordings(
                &dir,
                AudioRetention::KeepUntilDeleted,
                now + 100 * DAY_MS,
                &pinned
            ),
            0
        );
        assert!(old_audio.exists());
        assert!(pinned_audio.exists());
        assert_eq!(
            sweep_expired_recordings(&dir, AudioRetention::Keep7Days, now + 8 * DAY_MS, &pinned),
            1
        );
        assert!(!old_audio.exists());
        assert!(pinned_audio.exists());
        assert!(note.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovery_session_links_existing_conversation_or_falls_back_to_unlinked() {
        let dir = std::env::temp_dir().join(format!("weft-ret-recover-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // 1. 메타데이터의 conversation_id가 복구된 대화와 일치하면 <id>.wav로 자동 연결된다.
        let raw = dir.join(RECOVERY_PCM_FILE);
        fs::write(&raw, vec![1u8; 6_400]).unwrap();
        let meta = RecoveryMeta {
            conversation_id: Some("conv-crash-1".into()),
            started_at_ms: 1_700_000_000_000,
        };
        write_recovery_meta(&dir, &meta).unwrap();
        assert_eq!(read_recovery_meta(&dir), Some(meta));
        let outcome = recover_interrupted_session(&dir, 1_700_000_010_000, |cid, started| {
            assert_eq!(cid, Some("conv-crash-1"));
            assert_eq!(started, 1_700_000_000_000);
            Some("conv-crash-1".into())
        });
        let expected_wav = dir.join("conv-crash-1.wav");
        assert_eq!(
            outcome,
            RecoveryOutcome::Linked {
                conversation_id: "conv-crash-1".into(),
                wav_path: expected_wav.clone()
            }
        );
        assert!(expected_wav.is_file());
        assert!(!dir.join(RECOVERY_PCM_FILE).exists());
        assert!(!dir.join(RECOVERY_META_FILE).exists());

        // 2. 이미 원음이 있는 대화면 덮어쓰지 않고 unlinked 파일로 보존한다.
        fs::write(&raw, vec![2u8; 6_400]).unwrap();
        write_recovery_meta(
            &dir,
            &RecoveryMeta {
                conversation_id: Some("conv-crash-1".into()),
                started_at_ms: 1_700_000_020_000,
            },
        )
        .unwrap();
        let outcome2 =
            recover_interrupted_session(&dir, 1_700_000_030_000, |cid, _| cid.map(str::to_owned));
        assert_eq!(
            outcome2,
            RecoveryOutcome::Unlinked {
                wav_path: dir.join("recovered-1700000030000.wav")
            }
        );
        assert!(dir.join("recovered-1700000030000.wav").is_file());

        // 3. 일치하는 대화가 없고 PCM이 너무 짧으면 조용히 정리한다.
        fs::write(&raw, vec![0u8; 100]).unwrap();
        write_recovery_meta(
            &dir,
            &RecoveryMeta {
                conversation_id: None,
                started_at_ms: 1_700_000_040_000,
            },
        )
        .unwrap();
        assert_eq!(
            recover_interrupted_session(&dir, 1_700_000_050_000, |_, _| None),
            RecoveryOutcome::None
        );
        assert!(!dir.join(RECOVERY_PCM_FILE).exists());
        assert!(!dir.join(RECOVERY_META_FILE).exists());

        // 4. 일치하는 대화가 없는 유효 PCM은 unlinked 배너용 WAV로 저장된다.
        fs::write(&raw, vec![3u8; 6_400]).unwrap();
        assert_eq!(
            recover_interrupted_session(&dir, 1_700_000_060_000, |_, _| None),
            RecoveryOutcome::Unlinked {
                wav_path: dir.join("recovered-1700000060000.wav")
            }
        );
        assert!(dir.join("recovered-1700000060000.wav").is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn timeline_sync_handles_leading_silence_and_pause_gaps() {
        let mut sync = AudioTimelineSync::default();
        // t=1000ms 녹음 시작, 1초 분량(16,000 샘플)씩 2초 녹음 -> WAV 0..2s
        sync.record_chunk(16_000, 2_000);
        sync.record_chunk(16_000, 3_000);
        // 5초 일시중지 후 t=8000ms 재개, 1초 녹음 -> WAV 2..3s
        sync.record_chunk(16_000, 9_000);

        // 첫 발화가 1.5초 뒤(2500ms)에 시작해도 정확히 1.5초 지점으로 시크된다.
        let s1 = sync.stream_seconds_for_wall_ms(2_500).unwrap();
        assert!((s1 - 1.5).abs() < 0.01, "expected 1.5s, got {s1}");
        // 일시중지 구간(5000ms)은 재개 시점(2.0s)으로 고정된다.
        let s_gap = sync.stream_seconds_for_wall_ms(5_000).unwrap();
        assert!((s_gap - 2.0).abs() < 0.01, "expected 2.0s, got {s_gap}");
        // 재개 후 0.5초(8500ms)는 WAV 2.5s 지점이다.
        let s_after = sync.stream_seconds_for_wall_ms(8_500).unwrap();
        assert!((s_after - 2.5).abs() < 0.01, "expected 2.5s, got {s_after}");
    }

    #[test]
    fn pending_dotfiles_are_skipped_by_retention_sweep_and_wav_roundtrips() {
        let dir = std::env::temp_dir().join(format!("weft-ret-pending-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let raw = dir.join(".recovery_session.pcm");
        let wav = dir.join("conv-sync.wav");
        let pending = dir.join(".pending-123.wav");
        // 16 kHz mono 16-bit 1초 (32,000 바이트) + 비정상 종료 홀수 바이트 1개
        let mut raw_bytes = vec![0u8; 32_001];
        raw_bytes[0] = 0x12;
        fs::write(&raw, &raw_bytes).unwrap();
        fs::write(&pending, b"wav").unwrap();

        let samples = write_pcm_file_as_wav(&raw, &wav).unwrap();
        assert_eq!(samples, 16_000);
        let dur = wav_duration_seconds(&wav).unwrap();
        assert!((dur - 1.0).abs() < 0.01, "expected ~1.0s, got {dur}");

        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert_eq!(
            sweep_expired_recordings(
                &dir,
                AudioRetention::DeleteAfterTranscribe,
                now + 10 * DAY_MS,
                &[]
            ),
            1
        );
        assert!(!wav.exists());
        assert!(pending.exists(), "pending dotfile must never be swept");
        let _ = fs::remove_dir_all(&dir);
    }
}
