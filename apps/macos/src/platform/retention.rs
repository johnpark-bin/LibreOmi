#![allow(dead_code)]
//! 원본 오디오 선택 보관·만료 자동 파기 정책(DT-34, DQ-3).

use std::{fs, path::Path, time::UNIX_EPOCH};

use weft_core::settings::AudioRetention;

const DAY_MS: i64 = 86_400_000;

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
}
