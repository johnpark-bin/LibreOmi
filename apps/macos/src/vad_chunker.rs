#![allow(dead_code)]
//! 고정확도 오프라인 STT용 VAD 발화 경계 청커(DT-24, §5.4).
//! 침묵 0.5–0.8s, 상한 25s, 경계 겹침 0.5s 규칙으로 단어가 잘리지 않게 발화를 분할한다.

use weft_core::{audio::SAMPLE_RATE, model::Segment};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadChunkConfig {
    pub silence_ms: u64,
    pub max_chunk_ms: u64,
    pub overlap_ms: u64,
    /// 발화 판정 RMS 임계치(정규화 0..1).
    pub energy_threshold: f32,
}

impl Default for VadChunkConfig {
    fn default() -> Self {
        Self {
            silence_ms: 650,
            max_chunk_ms: 25_000,
            overlap_ms: 500,
            energy_threshold: 0.015,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioChunk {
    pub start_ms: i64,
    pub end_ms: i64,
    pub pcm: Vec<i16>,
}

/// 16 kHz 모노 PCM을 발화 경계(침묵 또는 상한) 기준으로 자른다.
pub fn chunk_by_vad(samples: &[i16], started_at_ms: i64, cfg: VadChunkConfig) -> Vec<AudioChunk> {
    if samples.is_empty() {
        return Vec::new();
    }
    let frame_samples = (SAMPLE_RATE / 50) as usize; // 20 ms = 320 samples
    let silence_frames = (cfg.silence_ms / 20).max(1) as usize;
    let max_samples = ((u64::from(SAMPLE_RATE) * cfg.max_chunk_ms) / 1_000) as usize;
    let overlap_samples = ((u64::from(SAMPLE_RATE) * cfg.overlap_ms) / 1_000) as usize;

    let mut chunks = Vec::new();
    let mut chunk_start = 0usize;
    let mut last_silence_end = 0usize;
    let mut in_speech = false;
    let mut silent_run = 0usize;
    let mut pos = 0usize;

    while pos < samples.len() {
        let end = (pos + frame_samples).min(samples.len());
        let frame = &samples[pos..end];
        let rms = frame_rms(frame);
        let active = rms >= cfg.energy_threshold;

        if active {
            if !in_speech {
                chunk_start = pos
                    .saturating_sub(overlap_samples.min(pos))
                    .max(last_silence_end);
                in_speech = true;
            }
            silent_run = 0;
        } else if in_speech {
            silent_run += 1;
            if silent_run >= silence_frames {
                chunks.push(make_chunk(samples, chunk_start, end, started_at_ms));
                last_silence_end = end;
                in_speech = false;
                silent_run = 0;
                pos = end;
                continue;
            }
        }

        if in_speech && end.saturating_sub(chunk_start) >= max_samples {
            chunks.push(make_chunk(samples, chunk_start, end, started_at_ms));
            chunk_start = end.saturating_sub(overlap_samples);
            silent_run = 0;
        }
        pos = end;
    }

    if in_speech && chunk_start < samples.len() {
        chunks.push(make_chunk(
            samples,
            chunk_start,
            samples.len(),
            started_at_ms,
        ));
    }
    chunks
}

fn make_chunk(samples: &[i16], start: usize, end: usize, started_at_ms: i64) -> AudioChunk {
    let start_ms = started_at_ms + ((start as u64 * 1_000) / u64::from(SAMPLE_RATE)) as i64;
    let end_ms = started_at_ms + ((end as u64 * 1_000) / u64::from(SAMPLE_RATE)) as i64;
    AudioChunk {
        start_ms,
        end_ms,
        pcm: samples[start..end].to_vec(),
    }
}

/// 이전 출력 세그먼트와 텍스트가 같고 시작 시각이 이전 종료 시각보다 앞이면
/// 청크 겹침(`overlap_ms`) 구간에서 재인식된 중복 발화로 간주해 건너뛴다.
pub fn map_deduped_segment(
    text: String,
    start_at: i64,
    end_at: i64,
    base_at_ms: i64,
    last_emitted: &mut Option<Segment>,
) -> Option<Segment> {
    let end_at = end_at.max(start_at);
    if let Some(prev) = last_emitted.as_ref()
        && prev.text == text
        && start_at < prev.end_at.unwrap_or(i64::MIN)
    {
        return None;
    }
    let start_off = start_at.saturating_sub(base_at_ms).max(0);
    let end_off = end_at.saturating_sub(base_at_ms).max(start_off);
    let seg = Segment {
        text,
        speaker_id: 0,
        start: start_off as f64 / 1_000.0,
        end: end_off as f64 / 1_000.0,
        is_user: false,
        start_at: Some(start_at),
        end_at: Some(end_at),
        raw_text: None,
        user_edited: false,
    };
    *last_emitted = Some(seg.clone());
    Some(seg)
}

fn frame_rms(frame: &[i16]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = frame
        .iter()
        .map(|&s| {
            let n = f64::from(s) / 32_768.0;
            n * n
        })
        .sum();
    (sum_sq / frame.len() as f64).sqrt() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_two_utterances_on_silence_and_caps_long_speech_with_overlap() {
        let sr = SAMPLE_RATE as usize;
        let mut pcm = vec![0i16; sr / 2]; // 0.5s silence
        pcm.extend(vec![4_000i16; sr]); // 1.0s speech #1
        pcm.extend(vec![0i16; sr]); // 1.0s silence (>650ms)
        pcm.extend(vec![4_000i16; sr]); // 1.0s speech #2
        let chunks = chunk_by_vad(&pcm, 10_000, VadChunkConfig::default());
        assert_eq!(chunks.len(), 2);
        assert!(chunks[0].end_ms <= chunks[1].start_ms);

        // 28s continuous speech splits at 25s with 0.5s overlap.
        let long = vec![4_000i16; 28 * sr];
        let long_chunks = chunk_by_vad(&long, 0, VadChunkConfig::default());
        assert_eq!(long_chunks.len(), 2);
        assert!(long_chunks[1].start_ms < long_chunks[0].end_ms);
        assert_eq!(long_chunks[0].end_ms - long_chunks[1].start_ms, 500);
    }

    #[test]
    fn map_deduped_segment_skips_only_overlapping_identical_text() {
        let mut last = None;
        let first =
            map_deduped_segment("안녕하세요".into(), 10_000, 15_000, 10_000, &mut last).unwrap();
        assert_eq!(first.start, 0.0);
        assert_eq!(first.end, 5.0);

        // 500ms 겹침 구간에서 같은 텍스트 재인식 -> 제거
        assert!(
            map_deduped_segment("안녕하세요".into(), 14_500, 19_000, 10_000, &mut last).is_none()
        );

        // 겹치지 않는 동일 텍스트 -> 유지
        let non_overlap =
            map_deduped_segment("안녕하세요".into(), 15_000, 17_000, 10_000, &mut last).unwrap();
        assert_eq!(non_overlap.start, 5.0);
        assert_eq!(non_overlap.end, 7.0);

        // 겹치더라도 다른 텍스트 -> 유지
        let diff_text =
            map_deduped_segment("반갑습니다".into(), 16_500, 18_000, 10_000, &mut last).unwrap();
        assert_eq!(diff_text.text, "반갑습니다");
        assert_eq!(diff_text.start, 6.5);
        assert_eq!(diff_text.end, 8.0);
    }
}
