//! 실제 TinyASR 모델 파일 통합 테스트.
//! 실행 예:
//!   TINYASR_MODELS_DIR=/path/to/models cargo test -p libreomi-core --test tinyasr_models -- --ignored --nocapture
//! 평가 음성과 모델 파일은 저장소에 커밋하지 않는다.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    time::Duration,
};

use libreomi_core::{
    audio::{SAMPLE_RATE, parse_wav},
    backend::{AudioFormat, Cancel, SttBackend, SttEvent, SttOptions, tinyasr::TinyAsr},
    recording::{RecordingFile, RecordingWriter},
};

fn models_dir() -> PathBuf {
    std::env::var_os("TINYASR_MODELS_DIR")
        .map(PathBuf::from)
        .expect("TINYASR_MODELS_DIR must point to a directory containing TinyASR models")
}

fn synth_recording(dir: &Path, name: &str, voice: &str, text: &str) -> RecordingFile {
    let aiff = dir.join(format!("{name}.aiff"));
    let wav = dir.join(format!("{name}.wav"));
    let status = Command::new("say")
        .args(["-v", voice, "-o"])
        .arg(&aiff)
        .arg(text)
        .status()
        .expect("macOS `say` failed");
    assert!(status.success(), "say failed for {name}");
    let status = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-i"])
        .arg(&aiff)
        .args(["-ar", &SAMPLE_RATE.to_string(), "-ac", "1", "-f", "wav"])
        .arg(&wav)
        .status()
        .expect("ffmpeg failed");
    assert!(status.success(), "ffmpeg failed for {name}");

    let wav_bytes = std::fs::read(&wav).unwrap();
    let parsed = parse_wav(&wav_bytes).unwrap();
    let rec_path = dir.join(format!("{name}.pcm"));
    let mut writer = RecordingWriter::create(&rec_path).unwrap();
    for chunk in parsed.pcm.chunks(3_200) {
        writer.write(chunk).unwrap();
    }
    writer.finish().unwrap();
    RecordingFile {
        path: rec_path,
        format: AudioFormat::Pcm16,
        started_at: 1_700_000_000_000,
    }
}

fn collect_live(backend: &TinyAsr, rec: &RecordingFile, options: &SttOptions) -> String {
    let (tx, rx) = mpsc::channel();
    let mut live = backend
        .open_live(
            options,
            Box::new(move |ev| {
                let _ = tx.send(ev);
            }),
        )
        .unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(30)).unwrap(),
        SttEvent::Ready
    );
    let mut at = rec.started_at;
    for frame in rec.frames().unwrap() {
        let bytes = frame.unwrap();
        let ms = bytes.len() as i64 / 2 * 1_000 / i64::from(SAMPLE_RATE);
        live.feed(&bytes, at);
        at += ms;
    }
    live.finish();
    let mut texts = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(60)).unwrap() {
            SttEvent::Segment(seg) => texts.push(seg.text),
            SttEvent::Finished => break,
            SttEvent::Failed(e) => panic!("live failed: {e}"),
            _ => {}
        }
    }
    texts.join(" ")
}

#[test]
#[ignore = "requires local TinyASR models (TINYASR_MODELS_DIR), macOS `say`, and `ffmpeg`"]
fn real_models_transcribe_live_lid_and_terms() {
    let dir = models_dir();
    let tmp = tempfile::tempdir().unwrap();
    let backend = TinyAsr::new(Some(dir));

    let samples = [
        (
            "ko",
            "Yuna",
            "안녕하세요, 오늘 회의에서 코틀린 개발 일정을 공유하겠습니다.",
        ),
        (
            "en",
            "Samantha",
            "Hello, we will review the architecture and release schedule today.",
        ),
        (
            "ja",
            "Kyoko",
            "おはようございます。今日の会議を始めましょう。",
        ),
        ("zh", "Tingting", "你好，今天我们讨论项目的开发进度。"),
    ];

    for (lang, voice, phrase) in samples {
        let rec = synth_recording(tmp.path(), lang, voice, phrase);

        // 1) 명시 언어 파일 전사
        let explicit_opts = SttOptions {
            input: AudioFormat::Pcm16,
            language: lang.into(),
            terms: Vec::new(),
        };
        let file_segs = backend
            .transcribe(&rec, &explicit_opts, &Cancel::default())
            .unwrap();
        let file_text: String = file_segs
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        println!("[file:{lang}] {file_text}");
        assert!(!file_text.is_empty(), "empty file result for {lang}");

        // 2) 자동 감지(tinylid) 파일 전사
        let auto_opts = SttOptions {
            input: AudioFormat::Pcm16,
            language: String::new(),
            terms: Vec::new(),
        };
        let auto_segs = backend
            .transcribe(&rec, &auto_opts, &Cancel::default())
            .unwrap();
        let auto_text: String = auto_segs
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        println!("[auto:{lang}] {auto_text}");
        assert!(!auto_text.is_empty(), "empty auto result for {lang}");

        // 3) 실시간 스트리밍 + 2-pass
        let live_text = collect_live(&backend, &rec, &auto_opts);
        println!("[live:{lang}] {live_text}");
        assert!(!live_text.is_empty(), "empty live result for {lang}");
    }

    // 4) terms context biasing (한글 용어)
    let ko_rec = synth_recording(
        tmp.path(),
        "ko_terms",
        "Yuna",
        "이번 주에 코틀린과 러스트 코어를 연결합니다.",
    );
    let plain_opts = SttOptions {
        input: AudioFormat::Pcm16,
        language: "ko".into(),
        terms: Vec::new(),
    };
    let biased_opts = SttOptions {
        input: AudioFormat::Pcm16,
        language: "ko".into(),
        terms: vec!["코틀린".into(), "러스트".into()],
    };
    let plain_text = backend
        .transcribe(&ko_rec, &plain_opts, &Cancel::default())
        .unwrap()
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let biased_text = backend
        .transcribe(&ko_rec, &biased_opts, &Cancel::default())
        .unwrap()
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    println!("[terms:plain]  {plain_text}");
    println!("[terms:biased] {biased_text}");
    assert!(!biased_text.is_empty());
    backend.shutdown();
}
