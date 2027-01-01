#![allow(dead_code)]
//! 공용 온디바이스 화자 구분(`pyannote-segmentation-3.0` + `CAM++` / `NeMo TitaNet`) 어댑터(UM-06).
//!
//! `sherpa-onnx-offline-speaker-diarization` 외부 서브프로세스를 셸 미경유로 호출하고,
//! 출력 줄을 `Vec<weft_core::diarization::SpeakerTurn>`으로 파싱해
//! `assign_speakers_by_relative_overlap` / `assign_speakers_by_overlap`로 전사 조각에 배정한다.
//! 모델이나 런타임이 미설치된 경우에는 오류 없이 안전하게 건너뛴다.

use std::{
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use weft_core::{
    backend::{BackendError, BackendResult, Cancel},
    diarization::{
        SpeakerTurn, assign_speakers_by_overlap, assign_speakers_by_relative_overlap,
        compact_segment_speakers, compact_speaker_turns, should_run_on_device_diarization,
    },
    model::Segment,
    settings::{
        DIARIZATION_EMBEDDING_TITANET, Settings, clamp_diarization_max_speakers,
        clamp_diarization_threshold, normalize_diarization_embedding,
    },
};

use crate::platform::{
    offline_models::{
        DIAR_CAMPPLUS_MODEL_ID, DIAR_PYANNOTE_SEG_MODEL_ID, DIAR_TITANET_LARGE_MODEL_ID,
        find_sherpa_runtime_dir, offline_model_paths,
    },
    sherpa_runtime::{ChildGuard, TempWavFile, apply_scoped_dyld_env, resolve_sherpa_paths},
};

const POLL_INTERVAL: Duration = Duration::from_millis(20);
const DIARIZE_TIMEOUT: Duration = Duration::from_secs(180);
const DEFAULT_THREADS: u8 = 4;

/// 설정 임베딩 ID(`"campplus"` / `"titanet"`)에 해당하는 카탈로그 모델 ID를 돌려준다.
pub fn embedding_catalog_id(raw: &str) -> &'static str {
    if normalize_diarization_embedding(raw) == DIARIZATION_EMBEDDING_TITANET {
        DIAR_TITANET_LARGE_MODEL_ID
    } else {
        DIAR_CAMPPLUS_MODEL_ID
    }
}

/// 공용 화자 구분용 `pyannote-segmentation-3.0`과 선택 임베딩 모델이 모두 설치돼 있는지 확인한다.
pub fn diarization_models_paths(
    models_root: &Path,
    embedding_id: &str,
) -> Option<(PathBuf, PathBuf)> {
    let seg = offline_model_paths(models_root, DIAR_PYANNOTE_SEG_MODEL_ID)?
        .into_iter()
        .next()?;
    let emb = offline_model_paths(models_root, embedding_catalog_id(embedding_id))?
        .into_iter()
        .next()?;
    Some((seg, emb))
}

pub fn diarization_ready(
    models_root: &Path,
    embedding_id: &str,
    sherpa_runtime_present: bool,
) -> bool {
    sherpa_runtime_present && diarization_models_paths(models_root, embedding_id).is_some()
}

fn effective_threads(raw: u8) -> u8 {
    if raw == 0 {
        thread::available_parallelism()
            .map(|n| (n.get() / 2).clamp(1, usize::from(DEFAULT_THREADS)) as u8)
            .unwrap_or(DEFAULT_THREADS)
    } else {
        raw.clamp(1, 8)
    }
}

/// `sherpa-onnx-offline-speaker-diarization` CLI 인자 구성.
pub fn build_diarizer_args(
    seg_model: &Path,
    emb_model: &Path,
    wav_path: &Path,
    threshold: f32,
    max_speakers: u8,
    threads: u8,
) -> Vec<OsString> {
    let t = effective_threads(threads);
    let mut args: Vec<OsString> = vec![
        format!("--segmentation.pyannote-model={}", seg_model.display()).into(),
        format!("--embedding.model={}", emb_model.display()).into(),
        format!("--segmentation.num-threads={t}").into(),
        format!("--embedding.num-threads={t}").into(),
    ];
    let max_spk = clamp_diarization_max_speakers(max_speakers);
    if max_spk > 0 {
        args.push(format!("--clustering.num-clusters={max_spk}").into());
    } else {
        let th = clamp_diarization_threshold(threshold);
        args.push(format!("--clustering.cluster-threshold={th:.2}").into());
    }
    args.push(wav_path.as_os_str().to_owned());
    args
}

/// `sherpa-onnx-offline-speaker-diarization` stdout 줄(`0.50 -- 2.10 speaker_00` 또는 `-->`)을 파싱한다.
pub fn parse_diarization_output(stdout: &str) -> Vec<SpeakerTurn> {
    let mut turns = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some((left, right)) = trimmed
            .split_once("-->")
            .or_else(|| trimmed.split_once("--"))
        else {
            continue;
        };
        let Ok(start_sec) = left.trim().parse::<f64>() else {
            continue;
        };
        let mut parts = right.split_whitespace();
        let Some(end_str) = parts.next() else {
            continue;
        };
        let Some(speaker_label) = parts.next() else {
            continue;
        };
        let Ok(end_sec) = end_str.parse::<f64>() else {
            continue;
        };
        let Some(id_digits) = speaker_label
            .strip_prefix("speaker_")
            .or_else(|| speaker_label.strip_prefix("SPEAKER_"))
        else {
            continue;
        };
        let Ok(speaker_id) = id_digits.parse::<i64>() else {
            continue;
        };
        if !start_sec.is_finite() || !end_sec.is_finite() || start_sec < 0.0 {
            continue;
        }
        let start_ms = (start_sec * 1_000.0).round() as i64;
        let end_ms = (end_sec * 1_000.0).round() as i64;
        if end_ms <= start_ms {
            continue;
        }
        turns.push(SpeakerTurn {
            start_ms,
            end_ms,
            speaker_id,
        });
    }
    compact_speaker_turns(&mut turns);
    turns
}

/// 녹음 오디오 타임라인 앵커(`AudioTimelineSync`)로 `stream_ms`를 실제 `wall_ms`로 변환한다.
/// 앵커가 없으면 `origin_ms + stream_ms`로 폴백한다.
pub fn stream_ms_to_wall_ms(
    sync: Option<&crate::platform::retention::AudioTimelineSync>,
    origin_ms: i64,
    stream_ms: i64,
) -> i64 {
    let clamped = stream_ms.max(0);
    if let Some(sync) = sync
        && !sync.anchors.is_empty()
    {
        let idx = sync.anchors.partition_point(|&(s, _)| s <= clamped);
        let (anchor_s, anchor_w) = if idx == 0 {
            sync.anchors[0]
        } else {
            sync.anchors[idx - 1]
        };
        return anchor_w.saturating_add(clamped.saturating_sub(anchor_s));
    }
    origin_ms.saturating_add(clamped)
}

/// 실시간·수동 화자 구분 실행 결과(오류·미설치·미지원 오디오를 정직하게 구분한다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveDiarizeOutcome {
    Turns(Vec<SpeakerTurn>),
    Disabled,
    NotInstalled,
    UnsupportedAudio(&'static str),
    EmptyAudio,
    ProcessFailed(String),
}

/// 앵커 목록을 기준으로 단일 구간 `(start_ms, end_ms)`을 일시중지 공백에서 분할해 `wall_ms`로 변환한다.
pub fn map_turns_to_wall_ms(
    turns: &[SpeakerTurn],
    sync: Option<&crate::platform::retention::AudioTimelineSync>,
    origin_ms: i64,
) -> Vec<SpeakerTurn> {
    let mut out = Vec::new();
    for t in turns {
        let raw_s = t.start_ms.max(0);
        let raw_e = t.end_ms.max(0);
        if raw_e <= raw_s {
            continue;
        }
        let Some(sync) = sync.filter(|s| !s.anchors.is_empty()) else {
            out.push(SpeakerTurn {
                start_ms: origin_ms.saturating_add(raw_s),
                end_ms: origin_ms.saturating_add(raw_e),
                speaker_id: t.speaker_id,
            });
            continue;
        };
        let mut cursor = raw_s;
        while cursor < raw_e {
            let idx = sync.anchors.partition_point(|&(s, _)| s <= cursor);
            let (anchor_s, anchor_w) = if idx == 0 {
                sync.anchors[0]
            } else {
                sync.anchors[idx - 1]
            };
            let next_boundary = sync
                .anchors
                .get(idx)
                .map(|&(s, _)| s)
                .unwrap_or(raw_e)
                .min(raw_e);
            if next_boundary <= cursor {
                break;
            }
            let ws = anchor_w.saturating_add(cursor.saturating_sub(anchor_s));
            let we = anchor_w.saturating_add(next_boundary.saturating_sub(anchor_s));
            if we > ws {
                out.push(SpeakerTurn {
                    start_ms: ws,
                    end_ms: we,
                    speaker_id: t.speaker_id,
                });
            }
            cursor = next_boundary;
        }
    }
    compact_speaker_turns(&mut out);
    out
}

/// 파일로 저장된 실시간 녹음(`.pcm` 원본 16kHz mono i16 LE 또는 16kHz mono PCM16 `.wav`)에
/// 공용 화자 구분을 실행하고 원인을 구분해 돌려준다.
#[allow(clippy::too_many_arguments)]
pub fn diarize_live_session_checked(
    models_root: &Path,
    runtime_override: Option<PathBuf>,
    settings: &Settings,
    model_id: &str,
    audio_path: &Path,
    is_wav: bool,
    sync: Option<&crate::platform::retention::AudioTimelineSync>,
    origin_ms: i64,
    cancel: &Cancel,
) -> LiveDiarizeOutcome {
    if !should_run_on_device_diarization(settings, model_id) {
        return LiveDiarizeOutcome::Disabled;
    }
    if !audio_path.is_file() {
        return LiveDiarizeOutcome::UnsupportedAudio("missing audio file");
    }
    let rt_root = match runtime_override.clone().or_else(find_sherpa_runtime_dir) {
        Some(r) => r,
        None => return LiveDiarizeOutcome::NotInstalled,
    };
    let Some(paths) = resolve_sherpa_paths(&rt_root) else {
        return LiveDiarizeOutcome::NotInstalled;
    };
    if paths.diarization_bin.is_none()
        || diarization_models_paths(models_root, &settings.diarization_embedding_model).is_none()
    {
        return LiveDiarizeOutcome::NotInstalled;
    }
    if is_wav
        && !audio_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
    {
        return LiveDiarizeOutcome::UnsupportedAudio("only 16kHz mono PCM16 WAV is supported");
    }
    let diarizer = SherpaDiarizer::new(models_root.to_path_buf(), Some(rt_root));
    // 검증된 16kHz 모노 PCM16 WAV는 전체 재복사/임시 WAV 생성 없이 원본 경로를 CLI에 직접 넘긴다.
    let result = if is_wav {
        let bytes = match std::fs::read(audio_path) {
            Ok(b) => b,
            Err(_) => return LiveDiarizeOutcome::ProcessFailed("audio read failed".into()),
        };
        let wav = match weft_core::audio::parse_wav(&bytes) {
            Ok(w) => w,
            Err(_) => return LiveDiarizeOutcome::UnsupportedAudio("invalid WAV format"),
        };
        if wav.sample_rate != 16_000 || wav.channels != 1 || wav.bits_per_sample != 16 {
            return LiveDiarizeOutcome::UnsupportedAudio("expected 16kHz mono PCM16 WAV");
        }
        if wav.pcm.len() < 2 {
            return LiveDiarizeOutcome::EmptyAudio;
        }
        drop(bytes);
        diarizer.diarize_wav_path(
            audio_path,
            &settings.diarization_embedding_model,
            settings.diarization_threshold,
            settings.diarization_max_speakers,
            settings.diarization_threads,
            cancel,
        )
    } else {
        let bytes = match std::fs::read(audio_path) {
            Ok(b) => b,
            Err(_) => return LiveDiarizeOutcome::ProcessFailed("audio read failed".into()),
        };
        let pcm: Vec<i16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c))
            .collect();
        if pcm.is_empty() {
            return LiveDiarizeOutcome::EmptyAudio;
        }
        diarizer.diarize_pcm(
            &pcm,
            &settings.diarization_embedding_model,
            settings.diarization_threshold,
            settings.diarization_max_speakers,
            settings.diarization_threads,
            cancel,
        )
    };
    match result {
        Ok(raw_turns) => {
            let mapped = map_turns_to_wall_ms(&raw_turns, sync, origin_ms);
            if mapped.is_empty() {
                LiveDiarizeOutcome::EmptyAudio
            } else {
                LiveDiarizeOutcome::Turns(mapped)
            }
        }
        Err(e) => LiveDiarizeOutcome::ProcessFailed(e.to_string()),
    }
}

/// 파일로 저장된 실시간 녹음(`.pcm` 원본 i16 LE 또는 `.wav`)에 공용 화자 구분을 실행하고
/// `wall_ms` 기준으로 정렬·압축(`0, 1, 2, …`)된 화자 구간을 돌려준다.
#[allow(clippy::too_many_arguments)]
pub fn diarize_live_session_file(
    models_root: &Path,
    runtime_override: Option<PathBuf>,
    settings: &Settings,
    model_id: &str,
    audio_path: &Path,
    is_wav: bool,
    sync: Option<&crate::platform::retention::AudioTimelineSync>,
    origin_ms: i64,
    cancel: &Cancel,
) -> BackendResult<Vec<SpeakerTurn>> {
    match diarize_live_session_checked(
        models_root,
        runtime_override,
        settings,
        model_id,
        audio_path,
        is_wav,
        sync,
        origin_ms,
        cancel,
    ) {
        LiveDiarizeOutcome::Turns(turns) => Ok(turns),
        LiveDiarizeOutcome::ProcessFailed(msg) => Err(BackendError::Retryable(msg)),
        LiveDiarizeOutcome::Disabled
        | LiveDiarizeOutcome::NotInstalled
        | LiveDiarizeOutcome::UnsupportedAudio(_)
        | LiveDiarizeOutcome::EmptyAudio => Ok(Vec::new()),
    }
}

/// 화자 구간(`turns`, 상대 ms 기준)을 전사 조각에 시간 겹침으로 배정한다.
/// 모든 조각에 절대 시각(`start_at`/`end_at`)이 있으면 `recording_started_at`으로 오프셋해
/// `assign_speakers_by_overlap`을 호출하고, 없으면 `assign_speakers_by_relative_overlap`을 호출한다.
pub fn apply_turns_to_segments(
    segments: &mut [Segment],
    turns: &[SpeakerTurn],
    recording_started_at: i64,
) {
    if segments.is_empty() || turns.is_empty() {
        return;
    }
    let all_absolute = segments
        .iter()
        .all(|s| s.start_at.is_some() && s.end_at.is_some());
    if all_absolute {
        let shifted: Vec<SpeakerTurn> = turns
            .iter()
            .map(|t| SpeakerTurn {
                start_ms: recording_started_at.saturating_add(t.start_ms),
                end_ms: recording_started_at.saturating_add(t.end_ms),
                speaker_id: t.speaker_id,
            })
            .collect();
        assign_speakers_by_overlap(segments, &shifted);
    } else {
        assign_speakers_by_relative_overlap(segments, turns);
    }
}

/// 공용 화자 구분 CLI 실행기(추론 중 외부 네트워크 요청 0회).
#[derive(Debug, Clone)]
pub struct SherpaDiarizer {
    models_root: PathBuf,
    runtime_override: Option<PathBuf>,
    timeout: Duration,
}

impl SherpaDiarizer {
    pub fn new(models_root: PathBuf, runtime_override: Option<PathBuf>) -> Self {
        Self {
            models_root,
            runtime_override,
            timeout: DIARIZE_TIMEOUT,
        }
    }

    pub fn diarize_pcm(
        &self,
        pcm: &[i16],
        embedding_id: &str,
        threshold: f32,
        max_speakers: u8,
        threads: u8,
        cancel: &Cancel,
    ) -> BackendResult<Vec<SpeakerTurn>> {
        cancel.check()?;
        if pcm.is_empty() {
            return Ok(Vec::new());
        }
        let temp = TempWavFile::create("diar", pcm)?;
        self.diarize_wav_path(
            &temp.path,
            embedding_id,
            threshold,
            max_speakers,
            threads,
            cancel,
        )
    }

    /// 이미 저장된 16kHz 모노 PCM16 `.wav` 파일 경로로 화자 구분 CLI를 직접 실행한다.
    /// `stdout`은 별도 리더 스레드에서 병렬 드레인(최대 4 MiB)해 파이프 데드락을 방지한다.
    pub fn diarize_wav_path(
        &self,
        wav_path: &Path,
        embedding_id: &str,
        threshold: f32,
        max_speakers: u8,
        threads: u8,
        cancel: &Cancel,
    ) -> BackendResult<Vec<SpeakerTurn>> {
        cancel.check()?;
        let Some(rt_root) = self
            .runtime_override
            .clone()
            .or_else(find_sherpa_runtime_dir)
        else {
            return Ok(Vec::new());
        };
        let Some(paths) = resolve_sherpa_paths(&rt_root) else {
            return Ok(Vec::new());
        };
        let Some(bin) = paths.diarization_bin else {
            return Ok(Vec::new());
        };
        let Some((seg_model, emb_model)) =
            diarization_models_paths(&self.models_root, embedding_id)
        else {
            return Ok(Vec::new());
        };

        let args = build_diarizer_args(
            &seg_model,
            &emb_model,
            wav_path,
            threshold,
            max_speakers,
            threads,
        );
        let mut cmd = Command::new(&bin);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        apply_scoped_dyld_env(&mut cmd, paths.lib_dir.as_deref());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(BackendError::Retryable("diarizer binary not found".into()));
            }
            Err(_) => return Err(BackendError::Retryable("diarizer launch failed".into())),
        };
        // macOS 파이프 버퍼(~64 KB) 포화로 인한 데드락을 막기 위해 stdout을 병렬 드레인한다.
        const MAX_STDOUT_BYTES: usize = 4 * 1024 * 1024;
        let stdout_handle = child.stdout.take().map(|pipe| {
            thread::spawn(move || {
                let mut buf = Vec::new();
                let mut limited = pipe.take(MAX_STDOUT_BYTES as u64);
                let _ = limited.read_to_end(&mut buf);
                buf
            })
        });
        let mut guard = ChildGuard(Some(child));
        let started = Instant::now();
        let status = loop {
            if cancel.is_cancelled() {
                guard.kill_and_wait();
                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                return Err(BackendError::Cancelled);
            }
            if started.elapsed() >= self.timeout {
                guard.kill_and_wait();
                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                return Err(BackendError::Retryable("diarizer timed out".into()));
            }
            let Some(child_ref) = guard.0.as_mut() else {
                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                return Err(BackendError::Retryable("diarizer disappeared".into()));
            };
            match child_ref.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => thread::sleep(POLL_INTERVAL),
                Err(_) => {
                    guard.kill_and_wait();
                    if let Some(h) = stdout_handle {
                        let _ = h.join();
                    }
                    return Err(BackendError::Retryable("diarizer wait failed".into()));
                }
            }
        };
        let stdout_bytes = stdout_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        if !status.success() {
            let code = status.code().unwrap_or(-1);
            log::warn!("event=macos_diarizer_failed code={code}");
            return Err(BackendError::Retryable(format!(
                "diarizer exited with code {code}"
            )));
        }
        Ok(parse_diarization_output(&String::from_utf8_lossy(
            &stdout_bytes,
        )))
    }
}

/// 정책(`should_run_on_device_diarization`)이 켜져 있고 런타임/모델이 설치돼 있을 때만
/// 전사 조각에 공용 화자 구분 결과를 자동 병합한다(미설치 시 오류 없이 스킵).
#[allow(clippy::too_many_arguments)]
pub fn maybe_diarize_segments(
    models_root: &Path,
    runtime_override: Option<PathBuf>,
    settings: &Settings,
    model_id: &str,
    pcm: &[i16],
    recording_started_at: i64,
    segments: &mut [Segment],
    cancel: &Cancel,
) -> BackendResult<Vec<SpeakerTurn>> {
    if !should_run_on_device_diarization(settings, model_id)
        || pcm.is_empty()
        || segments.is_empty()
    {
        return Ok(Vec::new());
    }
    let diarizer = SherpaDiarizer::new(models_root.to_path_buf(), runtime_override);
    let turns = diarizer.diarize_pcm(
        pcm,
        &settings.diarization_embedding_model,
        settings.diarization_threshold,
        settings.diarization_max_speakers,
        settings.diarization_threads,
        cancel,
    )?;
    apply_turns_to_segments(segments, &turns, recording_started_at);
    compact_segment_speakers(segments);
    Ok(turns)
}

#[cfg(test)]
mod tests {
    use std::{env, fs, os::unix::fs::PermissionsExt};

    use super::*;

    #[test]
    fn builds_diarizer_args_and_parses_turns_and_overlap() {
        let seg = Path::new("/models/seg.onnx");
        let emb = Path::new("/models/emb.onnx");
        let wav = Path::new("/tmp/in.wav");
        let auto_args: Vec<String> = build_diarizer_args(seg, emb, wav, 0.65, 0, 2)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            auto_args
                .iter()
                .any(|s| s == "--clustering.cluster-threshold=0.65")
        );
        assert!(
            !auto_args
                .iter()
                .any(|s| s.starts_with("--clustering.num-clusters="))
        );
        // 역순/비연속 ID(speaker_02 -> speaker_01)는 첫 등장 순으로 0, 1로 압축된다.
        let turns = parse_diarization_output(
            "0.031 -- 3.777 speaker_02\n3.946 -- 7.220 speaker_01\n7.400 --> 9.100 speaker_02\n",
        );
        assert_eq!(turns.len(), 3);
        assert_eq!(
            turns.iter().map(|t| t.speaker_id).collect::<Vec<_>>(),
            vec![0, 1, 0]
        );

        let sync = crate::platform::retention::AudioTimelineSync {
            anchors: vec![(0, 10_000), (5_000, 20_000)],
            total_samples: 0,
        };
        assert_eq!(stream_ms_to_wall_ms(Some(&sync), 0, 2_000), 12_000);
        assert_eq!(stream_ms_to_wall_ms(Some(&sync), 0, 6_000), 21_000);
        assert_eq!(stream_ms_to_wall_ms(None, 50_000, 1_200), 51_200);
        // 일시중지 앵커 경계(5_000ms)를 걸친 발화는 두 구간으로 분할돼 공백(15_000..20_000)으로 팽창하지 않는다.
        let split_turns = map_turns_to_wall_ms(
            &[SpeakerTurn {
                start_ms: 4_000,
                end_ms: 6_000,
                speaker_id: 2,
            }],
            Some(&sync),
            0,
        );
        assert_eq!(split_turns.len(), 2);
        assert_eq!(
            (split_turns[0].start_ms, split_turns[0].end_ms),
            (14_000, 15_000)
        );
        assert_eq!(
            (split_turns[1].start_ms, split_turns[1].end_ms),
            (20_000, 21_000)
        );
        assert_eq!(split_turns[0].speaker_id, 0);
        assert_eq!(split_turns[1].speaker_id, 0);
        assert!(
            auto_args
                .iter()
                .any(|s| s == "--segmentation.num-threads=2")
        );
        assert!(auto_args.iter().any(|s| s == "--embedding.num-threads=2"));

        let fixed_args: Vec<String> = build_diarizer_args(seg, emb, wav, 0.65, 3, 4)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            fixed_args
                .iter()
                .any(|s| s == "--clustering.num-clusters=3")
        );

        let stdout = "\
Processing...
0.00 -- 1.40 speaker_00
1.500 -- 3.200 speaker_01
2.00 -- 2.00 speaker_02
bad line
3.50 -- 4.90 speaker_00
";
        let turns = parse_diarization_output(stdout);
        assert_eq!(
            turns,
            vec![
                SpeakerTurn {
                    start_ms: 0,
                    end_ms: 1_400,
                    speaker_id: 0
                },
                SpeakerTurn {
                    start_ms: 1_500,
                    end_ms: 3_200,
                    speaker_id: 1
                },
                SpeakerTurn {
                    start_ms: 3_500,
                    end_ms: 4_900,
                    speaker_id: 0
                },
            ]
        );

        // 상대 시간 매핑 확인
        let mut rel_segs = vec![
            Segment {
                text: "a".into(),
                speaker_id: 9,
                start: 0.1,
                end: 1.2,
                is_user: false,
                start_at: None,
                end_at: None,
                raw_text: None,
                user_edited: false,
            },
            Segment {
                text: "b".into(),
                speaker_id: 9,
                start: 1.6,
                end: 3.1,
                is_user: false,
                start_at: None,
                end_at: None,
                raw_text: None,
                user_edited: false,
            },
        ];
        apply_turns_to_segments(&mut rel_segs, &turns, 0);
        assert_eq!(rel_segs[0].speaker_id, 0);
        assert_eq!(rel_segs[1].speaker_id, 1);

        // 절대 시각 매핑 확인
        let mut abs_segs = vec![
            Segment {
                text: "a".into(),
                speaker_id: 9,
                start: 0.0,
                end: 0.0,
                is_user: false,
                start_at: Some(10_100),
                end_at: Some(11_200),
                raw_text: None,
                user_edited: false,
            },
            Segment {
                text: "b".into(),
                speaker_id: 9,
                start: 0.0,
                end: 0.0,
                is_user: false,
                start_at: Some(11_600),
                end_at: Some(13_100),
                raw_text: None,
                user_edited: false,
            },
        ];
        apply_turns_to_segments(&mut abs_segs, &turns, 10_000);
        assert_eq!(abs_segs[0].speaker_id, 0);
        assert_eq!(abs_segs[1].speaker_id, 1);
    }

    #[test]
    fn skips_gracefully_when_missing_and_runs_fake_diarizer_end_to_end() {
        let dir = env::temp_dir().join(format!("weft-diar-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let models = dir.join("models");
        let rt = dir.join("rt");
        fs::create_dir_all(&models).unwrap();
        fs::create_dir_all(rt.join("bin")).unwrap();
        fs::create_dir_all(rt.join("lib")).unwrap();

        let mut segs = vec![Segment {
            text: "hi".into(),
            speaker_id: 0,
            start: 0.0,
            end: 2.0,
            is_user: false,
            start_at: Some(1_000),
            end_at: Some(3_000),
            raw_text: None,
            user_edited: false,
        }];
        let settings = Settings::default();
        // 미설치 상태 -> 오류 없이 빈 결과 반환 & speaker_id 유지
        let skipped = maybe_diarize_segments(
            &models,
            Some(rt.clone()),
            &settings,
            "sense-voice-small-int8",
            &vec![1000i16; 16_000],
            1_000,
            &mut segs,
            &Cancel::default(),
        )
        .unwrap();
        assert!(skipped.is_empty());
        assert_eq!(segs[0].speaker_id, 0);

        // 모델 및 가짜 바이너리 설치
        let seg_dir = models.join(DIAR_PYANNOTE_SEG_MODEL_ID);
        let emb_dir = models.join(DIAR_TITANET_LARGE_MODEL_ID);
        fs::create_dir_all(&seg_dir).unwrap();
        fs::create_dir_all(&emb_dir).unwrap();
        fs::write(seg_dir.join("model.int8.onnx"), b"seg").unwrap();
        fs::write(emb_dir.join("nemo_en_titanet_large.onnx"), b"emb").unwrap();
        let bin = rt.join("bin/sherpa-onnx-offline-speaker-diarization");
        fs::write(
            &bin,
            "#!/bin/sh\necho '0.00 -- 1.80 speaker_02'\necho '1.80 -- 2.50 speaker_01'\n",
        )
        .unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        // `resolve_sherpa_paths`는 `sherpa-onnx-offline` 존재 여부를 함께 확인한다.
        fs::write(rt.join("bin/sherpa-onnx-offline"), b"#!/bin/sh\nexit 0\n").unwrap();

        let titanet_settings = Settings {
            diarization_embedding_model: DIARIZATION_EMBEDDING_TITANET.into(),
            ..Settings::default()
        };
        let turns = maybe_diarize_segments(
            &models,
            Some(rt.clone()),
            &titanet_settings,
            "cohere-transcribe-2.0-q8",
            &vec![1000i16; 32_000],
            1_000,
            &mut segs,
            &Cancel::default(),
        )
        .unwrap();
        assert_eq!(turns.len(), 2);
        // 비연속 ID(speaker_02 -> speaker_01 등)는 첫 등장 순으로 0, 1로 압축된다.
        assert_eq!(turns[0].speaker_id, 0);
        assert_eq!(turns[1].speaker_id, 1);
        assert_eq!(segs[0].speaker_id, 0);

        // `diarize_live_session_checked` 비-WAV / 미설치 / 비활성 / 비정상 종료 검증.
        let txt_path = dir.join("not_wav.opus");
        fs::write(&txt_path, b"dummy").unwrap();
        assert!(matches!(
            diarize_live_session_checked(
                &models,
                Some(rt.clone()),
                &titanet_settings,
                "tinyasr",
                &txt_path,
                true,
                None,
                0,
                &Cancel::default()
            ),
            LiveDiarizeOutcome::UnsupportedAudio(_)
        ));
        let disabled = Settings {
            diarization_enabled: false,
            ..titanet_settings.clone()
        };
        assert_eq!(
            diarize_live_session_checked(
                &models,
                Some(rt.clone()),
                &disabled,
                "tinyasr",
                &txt_path,
                true,
                None,
                0,
                &Cancel::default()
            ),
            LiveDiarizeOutcome::Disabled
        );
        let fail_cli = rt.join("bin/sherpa-onnx-offline-speaker-diarization");
        fs::write(&fail_cli, b"#!/bin/sh\nexit 2\n").unwrap();
        let mut perms = fs::metadata(&fail_cli).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&fail_cli, perms.clone()).unwrap();
        assert!(
            SherpaDiarizer::new(models.clone(), Some(rt.clone()))
                .diarize_pcm(
                    &vec![1000i16; 16_000],
                    "titanet",
                    0.5,
                    0,
                    1,
                    &Cancel::default()
                )
                .is_err()
        );

        // >80KB stdout 출력에도 파이프 버퍼 데드락 없이 완료돼야 한다.
        fs::write(
            &fail_cli,
            b"#!/bin/sh\ni=0; while [ $i -lt 3500 ]; do echo '0.00 -- 0.50 speaker_01'; i=$((i+1)); done\necho '0.50 -- 1.50 speaker_02'\n",
        )
        .unwrap();
        fs::set_permissions(&fail_cli, perms).unwrap();
        let many_turns = SherpaDiarizer::new(models.clone(), Some(rt))
            .diarize_pcm(
                &vec![1000i16; 16_000],
                "titanet",
                0.5,
                0,
                1,
                &Cancel::default(),
            )
            .unwrap();
        assert!(!many_turns.is_empty());
        assert_eq!(many_turns[0].speaker_id, 0);

        let _ = fs::remove_dir_all(&dir);
    }
}
