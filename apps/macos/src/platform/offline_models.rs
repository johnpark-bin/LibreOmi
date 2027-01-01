#![allow(dead_code)]
//! macOS 통합 온디바이스 STT/LLM/화자 구분 모델 카탈로그, 공용 저장소 설치·검증·삭제 및
//! 로컬 추론 런타임(`llama-server`·`sherpa-onnx`·`weft-server`) 감지(UX-03, UM-06).
//!
//! URL·크기·SHA-256 정본은 `docs/13-model-selection.md` §7.1·§7.2·§13이다.

use std::{
    env,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};
use weft_core::{
    backend::{http, tls},
    settings::EgressPolicy,
};

use crate::{i18n::Lang, transcribe::can_download_tinyasr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineRole {
    Stt,
    Llm,
    Diarization,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineRuntimeKind {
    LlamaServer,
    WhisperCli,
    SherpaOnnx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineFamily {
    SenseVoice,
    Cohere,
    QwenAsr,
    Whisper,
    Nemotron,
    Gemma,
    Qwen,
    HyMt,
    Diarization,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineFileSpec {
    /// 저장소 기준 상대 경로(하위 폴더는 `tokenizer/vocab.json` 형식 허용, `..`·절대경로 금지).
    pub name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineModelSpec {
    pub id: &'static str,
    pub role: OfflineRole,
    pub family: OfflineFamily,
    pub runtime: OfflineRuntimeKind,
    pub label: &'static str,
    pub label_en: &'static str,
    pub badge: &'static str,
    pub badge_en: &'static str,
    pub description: &'static str,
    pub description_en: &'static str,
    pub recommended: bool,
    /// `true`이면 `models_root/<id>/` 하위에 저장해 `tokens.txt`·`model.int8.onnx` 충돌을 막는다.
    pub use_subdir: bool,
    /// `true`이면 `files[0]`은 `.tar.bz2`/`.tar.gz` 아카이브이며 압축 해제 후 `archive_marker`로 설치 여부를 판정한다.
    pub is_archive: bool,
    pub archive_marker: &'static str,
    /// 고메모리 모델 안내 배너 표시 여부.
    pub high_ram: bool,
    pub ram_hint: &'static str,
    pub files: &'static [OfflineFileSpec],
}

impl OfflineModelSpec {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    pub fn localized_label(&self, lang: Lang) -> &'static str {
        match lang {
            Lang::Ko => self.label,
            Lang::En => self.label_en,
        }
    }

    pub fn localized_badge(&self, lang: Lang) -> &'static str {
        match lang {
            Lang::Ko => self.badge,
            Lang::En => self.badge_en,
        }
    }

    pub fn localized_description(&self, lang: Lang) -> &'static str {
        match lang {
            Lang::Ko => self.description,
            Lang::En => self.description_en,
        }
    }
}

// --- STT 모델 ID 정본 ---------------------------------------------------------
pub const SENSEVOICE_MODEL_ID: &str = "sense-voice-small-int8";
pub const COHERE_STT_MODEL_ID: &str = "cohere-transcribe-2.0-q8";
pub const COHERE_NANO_MODEL_ID: &str = "cohere-transcribe-2.0-nano-int8";
pub const QWEN3_ASR_0_6B_MODEL_ID: &str = "qwen3-asr-0.6b-int8";
pub const QWEN3_ASR_1_7B_MODEL_ID: &str = "qwen3-asr-1.7b-q8";
pub const WHISPER_SMALL_MODEL_ID: &str = "whisper-small-q8";
pub const WHISPER_TURBO_MODEL_ID: &str = "whisper-large-v3-turbo-q8";
pub const NEMOTRON_160MS_MODEL_ID: &str = "nemotron-3.5-streaming-160ms";
pub const NEMOTRON_320MS_MODEL_ID: &str = "nemotron-3.5-streaming-320ms";
pub const NEMOTRON_560MS_MODEL_ID: &str = "nemotron-3.5-streaming-560ms";
pub const NEMOTRON_1120MS_MODEL_ID: &str = "nemotron-3.5-streaming-1120ms";

// --- LLM 모델 ID 정본 ---------------------------------------------------------
pub const GEMMA_12B_MODEL_ID: &str = "gemma-4-12b-qat-q4";
pub const GEMMA_26B_MODEL_ID: &str = "gemma-4-26b-a4b-qat-q4";
pub const QWEN3_4B_MODEL_ID: &str = "qwen3-4b-q4";
pub const QWEN3_8B_MODEL_ID: &str = "qwen3-8b-q4";
pub const QWEN3_14B_MODEL_ID: &str = "qwen3-14b-q4";
pub const QWEN3_5_4B_MODEL_ID: &str = "qwen3.5-4b-q4";
pub const QWEN3_5_9B_MODEL_ID: &str = "qwen3.5-9b-q4";
pub const HY_MT3_1_8B_MODEL_ID: &str = "hy-mt3-1.8b-q4";

// --- 공용 화자 구분 모델 ID 정본 ----------------------------------------------
pub const DIAR_PYANNOTE_SEG_MODEL_ID: &str = "diar-pyannote-segmentation-3.0";
pub const DIAR_CAMPPLUS_MODEL_ID: &str = "diar-3dspeaker-campplus";
pub const DIAR_TITANET_LARGE_MODEL_ID: &str = "diar-nemo-titanet-large";

/// macOS arm64 `llama.cpp b13678` 런타임 정본(`docs/13-model-selection.md` §7.2).
pub const LLAMA_RUNTIME_ID: &str = "llama.cpp-b13678";
pub const LLAMA_RUNTIME_MACOS_ARM64: OfflineFileSpec = OfflineFileSpec {
    name: "llama-b13678-bin-macos-arm64.tar.gz",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-macos-arm64.tar.gz",
    size: 17_906_539,
    sha256: "5c14ab308d839fd1ae14aa9a81704d376faac7eb34a2a1b7e2a4e79b928332c0",
};

/// macOS arm64 `sherpa-onnx v2.0.4` CLI/dylib 런타임 정본(`docs/13-model-selection.md` §13.4).
pub const SHERPA_RUNTIME_ID: &str = "sherpa-onnx-v2.0.4";
pub const SHERPA_RUNTIME_MACOS_ARM64: OfflineFileSpec = OfflineFileSpec {
    name: "sherpa-onnx-v2.0.4-osx-arm64-shared-no-tts.tar.bz2",
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-osx-arm64-shared-no-tts.tar.bz2",
    size: 30_081_908,
    sha256: "3cc8adbcccd438e6246c830ad27dff1bae7606fe83353a0af513b4c920dda824",
};

/// Nemotron 스트리밍 지연(ms)별 공식 아카이브 스펙(`docs/13-model-selection.md` §7.1 · §13.2).
pub fn nemotron_model_id_for_latency(latency_ms: u16) -> &'static str {
    match latency_ms {
        160 => NEMOTRON_160MS_MODEL_ID,
        320 => NEMOTRON_320MS_MODEL_ID,
        1120 => NEMOTRON_1120MS_MODEL_ID,
        _ => NEMOTRON_560MS_MODEL_ID,
    }
}

/// docs/13-model-selection.md §7.1·§7.2·§13 정본(모든 신규 URL·크기·SHA-256 검증 가능 공개 가중치).
pub const HIGH_ACCURACY_OFFLINE_MODELS: &[OfflineModelSpec] = &[
    // --- STT: SenseVoice Small (int8) ---
    OfflineModelSpec {
        id: SENSEVOICE_MODEL_ID,
        role: OfflineRole::Stt,
        family: OfflineFamily::SenseVoice,
        runtime: OfflineRuntimeKind::SherpaOnnx,
        label: "SenseVoice Small (int8)",
        label_en: "SenseVoice Small (int8)",
        badge: "STT · 다국어 고속",
        badge_en: "STT · Fast Multilingual",
        description: "한·영·일·중·광둥어 자동 감지 고속 발화 단위 전사(FunASR 모델 라이선스).",
        description_en: "Fast utterance-level STT with auto-detection for ko/en/ja/zh/yue (FunASR license).",
        recommended: true,
        use_subdir: true,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~450 MB",
        files: &[
            OfflineFileSpec {
                name: "model.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07/model.int8.onnx",
                size: 239_233_841,
                sha256: "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51",
            },
            OfflineFileSpec {
                name: "tokens.txt",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07/tokens.txt",
                size: 315_894,
                sha256: "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc",
            },
        ],
    },
    // --- STT: Cohere Transcribe 2 (2B Q8 GGUF) + Nano (int8) ---
    OfflineModelSpec {
        id: COHERE_STT_MODEL_ID,
        role: OfflineRole::Stt,
        family: OfflineFamily::Cohere,
        runtime: OfflineRuntimeKind::LlamaServer,
        label: "Cohere Transcribe 2 (2B, Q8 GGUF)",
        label_en: "Cohere Transcribe 2 (2B, Q8 GGUF)",
        badge: "STT · 권장",
        badge_en: "STT · Recommended",
        description: "한국어·한영 혼용 정확도 최상위(weft-server · llama-server 공용).",
        description_en: "Highest Korean & code-switching accuracy (shared with weft-server / llama-server).",
        recommended: true,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~2.4 GB",
        files: &[
            OfflineFileSpec {
                name: "cohere-transcribe-2.0-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/cohere-transcribe-2.0-GGUF/resolve/b26fe47af11efd31155c56ae45299a56840fcfb8/cohere-transcribe-2.0-Q8_0.gguf",
                size: 160_930_880,
                sha256: "5f116bff673ecc27741874ee67d1a21e81afac19ea6bdf0444a49d91dbf1077b",
            },
            OfflineFileSpec {
                name: "mmproj-cohere-transcribe-2.0-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/cohere-transcribe-2.0-GGUF/resolve/b26fe47af11efd31155c56ae45299a56840fcfb8/mmproj-cohere-transcribe-2.0-Q8_0.gguf",
                size: 2_105_130_240,
                sha256: "0e454afa0be67a1bd0b9bd9ee04ddd3edaec613a0ba709d0ef9b067000b94a7a",
            },
        ],
    },
    OfflineModelSpec {
        id: COHERE_NANO_MODEL_ID,
        role: OfflineRole::Stt,
        family: OfflineFamily::Cohere,
        runtime: OfflineRuntimeKind::SherpaOnnx,
        label: "Cohere Transcribe 2.0 Nano (int8)",
        label_en: "Cohere Transcribe 2.0 Nano (int8)",
        badge: "STT · 경량",
        badge_en: "STT · Compact",
        description: "명시 언어 지정 기반 경량 고정확도 ONNX 모델(sherpa-onnx 실행).",
        description_en: "Compact high-accuracy ONNX model with explicit language selection (sherpa-onnx).",
        recommended: false,
        use_subdir: true,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~850 MB",
        files: &[
            OfflineFileSpec {
                name: "encoder.onnx",
                url: "https://huggingface.co/MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android/resolve/8c220d855c79aeeab664f04d56c0ad803c4d4521/encoder.onnx",
                size: 2_434_985,
                sha256: "c4ef6ee9a3f15c99b3ee709de848e1336fc1cc4d64480ab2edae7abecf9bf76c",
            },
            OfflineFileSpec {
                name: "encoder.onnx.data",
                url: "https://huggingface.co/MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android/resolve/8c220d855c79aeeab664f04d56c0ad803c4d4521/encoder.onnx.data",
                size: 371_791_872,
                sha256: "3598ea22525ec29c7a4f59b13833fd98c68efb9df9cb84702de1c848307ddece",
            },
            OfflineFileSpec {
                name: "decoder.onnx",
                url: "https://huggingface.co/MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android/resolve/8c220d855c79aeeab664f04d56c0ad803c4d4521/decoder.onnx",
                size: 451_734,
                sha256: "8a06b5a608fefb47ad60c8d7e9371dbae1b4d4fa76b747b5b900e24aac676db6",
            },
            OfflineFileSpec {
                name: "decoder.onnx.data",
                url: "https://huggingface.co/MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android/resolve/8c220d855c79aeeab664f04d56c0ad803c4d4521/decoder.onnx.data",
                size: 180_408_320,
                sha256: "c5dbd23efecabbb828ccdedecb9da6d466f8057f4533dbde5c9635010f7deab4",
            },
            OfflineFileSpec {
                name: "tokens.txt",
                url: "https://huggingface.co/MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android/resolve/8c220d855c79aeeab664f04d56c0ad803c4d4521/tokens.txt",
                size: 207_432,
                sha256: "21ab6cd6f8e45f78021764f2e904e66434ff3a82508463a7f0a218eada320899",
            },
        ],
    },
    // --- STT: Qwen3-ASR 0.6B (int8 ONNX) + 1.7B (Q8 GGUF) ---
    OfflineModelSpec {
        id: QWEN3_ASR_0_6B_MODEL_ID,
        role: OfflineRole::Stt,
        family: OfflineFamily::QwenAsr,
        runtime: OfflineRuntimeKind::SherpaOnnx,
        label: "Qwen3-ASR 0.6B (int8)",
        label_en: "Qwen3-ASR 0.6B (int8)",
        badge: "STT · VAD 청킹",
        badge_en: "STT · VAD Chunked",
        description: "용어 힌트(hotwords)와 VAD 청킹을 지원하는 경량 Qwen3-ASR 모델(Apache-2.0).",
        description_en: "Compact Qwen3-ASR with hotwords and VAD chunking (Apache-2.0).",
        recommended: false,
        use_subdir: true,
        is_archive: false,
        archive_marker: "",
        high_ram: true,
        ram_hint: "~1.9 GB",
        files: &[
            OfflineFileSpec {
                name: "conv_frontend.onnx",
                url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/conv_frontend.onnx",
                size: 44_148_281,
                sha256: "d22dc4423e0940e49884e903d2ea2f7e5567c14fc1aed97e4e26d6b8f208ef9e",
            },
            OfflineFileSpec {
                name: "encoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/encoder.int8.onnx",
                size: 182_491_662,
                sha256: "60748d3e6744a57c9c91e1b17424a6c2990567e8adceb0783940c03ed98fa9d9",
            },
            OfflineFileSpec {
                name: "decoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/decoder.int8.onnx",
                size: 755_914_231,
                sha256: "4f6885be5959ae26af3089d38ee7972c5fafbeeb1cf8d5e76eab6d8b61ca5771",
            },
            OfflineFileSpec {
                name: "tokenizer/vocab.json",
                url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/tokenizer/vocab.json",
                size: 2_776_833,
                sha256: "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
            },
            OfflineFileSpec {
                name: "tokenizer/merges.txt",
                url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/tokenizer/merges.txt",
                size: 1_671_853,
                sha256: "8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5",
            },
            OfflineFileSpec {
                name: "tokenizer/tokenizer_config.json",
                url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/tokenizer/tokenizer_config.json",
                size: 12_487,
                sha256: "4942d005604266809309cabc9f4e9cb89ce855d59b14681fdc0e1cc62ea26c4c",
            },
        ],
    },
    OfflineModelSpec {
        id: QWEN3_ASR_1_7B_MODEL_ID,
        role: OfflineRole::Stt,
        family: OfflineFamily::QwenAsr,
        runtime: OfflineRuntimeKind::LlamaServer,
        label: "Qwen3-ASR 1.7B (Q8 GGUF)",
        label_en: "Qwen3-ASR 1.7B (Q8 GGUF)",
        badge: "STT · 고메모리",
        badge_en: "STT · High RAM",
        description: "llama-server 기반 Qwen3-ASR 1.7B 모델(무음 구간 환각 및 메모리 사용량 주의).",
        description_en: "Qwen3-ASR 1.7B via llama-server (watch memory usage and silent-segment hallucinations).",
        recommended: false,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: true,
        ram_hint: "~3.2 GB",
        files: &[
            OfflineFileSpec {
                name: "Qwen3-ASR-1.7B-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/3b2c29585c2180452ccb14d3b6b58127f352400d/Qwen3-ASR-1.7B-Q8_0.gguf",
                size: 2_165_035_232,
                sha256: "cd5f5ce9d7c9c03ff47d54d7f2726e63a39e61e3001640c5d08b6e4d3aed1e6d",
            },
            OfflineFileSpec {
                name: "mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/3b2c29585c2180452ccb14d3b6b58127f352400d/mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
                size: 355_709_376,
                sha256: "24eaf9a96fa94fe36ed0c1de68d44cccdb3f2229ee614e5b1b5bab951bc37883",
            },
        ],
    },
    // --- STT: Whisper small (Q8) + large-v3-turbo (Q8) ---
    OfflineModelSpec {
        id: WHISPER_SMALL_MODEL_ID,
        role: OfflineRole::Stt,
        family: OfflineFamily::Whisper,
        runtime: OfflineRuntimeKind::WhisperCli,
        label: "Whisper small (Q8)",
        label_en: "Whisper small (Q8)",
        badge: "STT · 경량",
        badge_en: "STT · Compact",
        description: "whisper-cli로 실행하는 경량 다국어 대안 모델(MIT).",
        description_en: "Compact multilingual alternative executed via whisper-cli (MIT).",
        recommended: false,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~550 MB",
        files: &[OfflineFileSpec {
            name: "ggml-small-q8_0.bin",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q8_0.bin",
            size: 264_464_607,
            sha256: "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f",
        }],
    },
    OfflineModelSpec {
        id: WHISPER_TURBO_MODEL_ID,
        role: OfflineRole::Stt,
        family: OfflineFamily::Whisper,
        runtime: OfflineRuntimeKind::WhisperCli,
        label: "Whisper large-v3-turbo (Q8)",
        label_en: "Whisper large-v3-turbo (Q8)",
        badge: "STT · 대안",
        badge_en: "STT · Alternative",
        description: "whisper.cpp 호환 경량 고정확도 대안 모델(MIT).",
        description_en: "Compact high-accuracy alternative compatible with whisper.cpp (MIT).",
        recommended: false,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~1.4 GB",
        files: &[OfflineFileSpec {
            name: "ggml-large-v3-turbo-q8_0.bin",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q8_0.bin",
            size: 874_188_075,
            sha256: "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1",
        }],
    },
    // --- STT: Nemotron 3.5 Streaming (160/320/560/1120ms) ---
    OfflineModelSpec {
        id: NEMOTRON_560MS_MODEL_ID,
        role: OfflineRole::Stt,
        family: OfflineFamily::Nemotron,
        runtime: OfflineRuntimeKind::SherpaOnnx,
        label: "Nemotron 3.5 Streaming (560ms, int8)",
        label_en: "Nemotron 3.5 Streaming (560ms, int8)",
        badge: "STT · 스트리밍",
        badge_en: "STT · Streaming",
        description: "저지연 스트리밍 전사 모델(OpenMDW-1.1 · sherpa-onnx 실행).",
        description_en: "Low-latency streaming STT model (OpenMDW-1.1 · sherpa-onnx).",
        recommended: false,
        use_subdir: true,
        is_archive: true,
        archive_marker: "tokens.txt",
        high_ram: false,
        ram_hint: "~900 MB",
        files: &[OfflineFileSpec {
            name: "sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11.tar.bz2",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11.tar.bz2",
            size: 475_271_763,
            sha256: "c6bf5e0df765f9d5b43bc9e0536d4b4b3e7d40bdf5ecf13e45f134c51c05ae3a",
        }],
    },
    OfflineModelSpec {
        id: NEMOTRON_160MS_MODEL_ID,
        role: OfflineRole::Stt,
        family: OfflineFamily::Nemotron,
        runtime: OfflineRuntimeKind::SherpaOnnx,
        label: "Nemotron 3.5 Streaming (160ms, int8)",
        label_en: "Nemotron 3.5 Streaming (160ms, int8)",
        badge: "STT · 초저지연",
        badge_en: "STT · Ultra-low Latency",
        description: "160ms 초저지연 스트리밍 청크 모델(OpenMDW-1.1).",
        description_en: "160ms ultra-low-latency streaming chunk model (OpenMDW-1.1).",
        recommended: false,
        use_subdir: true,
        is_archive: true,
        archive_marker: "tokens.txt",
        high_ram: false,
        ram_hint: "~900 MB",
        files: &[OfflineFileSpec {
            name: "sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-160ms-int8-2026-06-11.tar.bz2",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-160ms-int8-2026-06-11.tar.bz2",
            size: 475_273_363,
            sha256: "a81909a1780d84cff16d73c15e13e67d9d81d8839faf14870d507d8499f7a61a",
        }],
    },
    OfflineModelSpec {
        id: NEMOTRON_320MS_MODEL_ID,
        role: OfflineRole::Stt,
        family: OfflineFamily::Nemotron,
        runtime: OfflineRuntimeKind::SherpaOnnx,
        label: "Nemotron 3.5 Streaming (320ms, int8)",
        label_en: "Nemotron 3.5 Streaming (320ms, int8)",
        badge: "STT · 저지연",
        badge_en: "STT · Low Latency",
        description: "320ms 저지연 스트리밍 청크 모델(OpenMDW-1.1).",
        description_en: "320ms low-latency streaming chunk model (OpenMDW-1.1).",
        recommended: false,
        use_subdir: true,
        is_archive: true,
        archive_marker: "tokens.txt",
        high_ram: false,
        ram_hint: "~900 MB",
        files: &[OfflineFileSpec {
            name: "sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-320ms-int8-2026-06-11.tar.bz2",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-320ms-int8-2026-06-11.tar.bz2",
            size: 475_272_949,
            sha256: "5f311142337a5c161e92d49f7a3009d8607d3836f39d610bff5307c74d1d2c53",
        }],
    },
    OfflineModelSpec {
        id: NEMOTRON_1120MS_MODEL_ID,
        role: OfflineRole::Stt,
        family: OfflineFamily::Nemotron,
        runtime: OfflineRuntimeKind::SherpaOnnx,
        label: "Nemotron 3.5 Streaming (1120ms, int8)",
        label_en: "Nemotron 3.5 Streaming (1120ms, int8)",
        badge: "STT · 고처리량",
        badge_en: "STT · High Throughput",
        description: "1120ms 고처리량 스트리밍 청크 모델(OpenMDW-1.1).",
        description_en: "1120ms high-throughput streaming chunk model (OpenMDW-1.1).",
        recommended: false,
        use_subdir: true,
        is_archive: true,
        archive_marker: "tokens.txt",
        high_ram: false,
        ram_hint: "~900 MB",
        files: &[OfflineFileSpec {
            name: "sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-1120ms-int8-2026-06-11.tar.bz2",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-1120ms-int8-2026-06-11.tar.bz2",
            size: 475_276_334,
            sha256: "adbdd5e9fef87300c37cebfcfc4f1ebe56845c860c8a760af0a1dd65ce9beed3",
        }],
    },
    // --- LLM: Gemma 4 ---
    OfflineModelSpec {
        id: GEMMA_12B_MODEL_ID,
        role: OfflineRole::Llm,
        family: OfflineFamily::Gemma,
        runtime: OfflineRuntimeKind::LlamaServer,
        label: "Gemma 4 12B (QAT Q4 GGUF)",
        label_en: "Gemma 4 12B (QAT Q4 GGUF)",
        badge: "LLM · 24GB 권장",
        badge_en: "LLM · 24GB Mac",
        description: "다른 작업과 병행하기 좋은 로컬 요약·질문 모델(llama-server 공용).",
        description_en: "Balanced local summary & chat model for 24GB Macs (shared with llama-server).",
        recommended: true,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~8.0 GB",
        files: &[OfflineFileSpec {
            name: "gemma-4-12b-it-qat-q4_0.gguf",
            url: "https://huggingface.co/google/gemma-4-12B-it-qat-q4_0-gguf/resolve/29d097773436b69ff9feafd636ab4cf873786537/gemma-4-12b-it-qat-q4_0.gguf",
            size: 6_975_879_296,
            sha256: "93567e57a8fe10b23569b9d9ec38cd005deedf71e29477c421a4b83f418a538b",
        }],
    },
    OfflineModelSpec {
        id: GEMMA_26B_MODEL_ID,
        role: OfflineRole::Llm,
        family: OfflineFamily::Gemma,
        runtime: OfflineRuntimeKind::LlamaServer,
        label: "Gemma 4 26B-A4B (QAT Q4 GGUF)",
        label_en: "Gemma 4 26B-A4B (QAT Q4 GGUF)",
        badge: "LLM · 고정확도",
        badge_en: "LLM · Best Quality",
        description: "메모리가 넉넉할 때 쓰는 고품질 MoE 요약·질문 모델(llama-server 공용).",
        description_en: "High-quality MoE summary & chat model when memory allows (shared with llama-server).",
        recommended: true,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: true,
        ram_hint: "~16.0 GB",
        files: &[OfflineFileSpec {
            name: "gemma-4-26B_q4_0-it.gguf",
            url: "https://huggingface.co/google/gemma-4-26B-A4B-it-qat-q4_0-gguf/resolve/d1c082be9cf3c8a514acf63b8761f4b41935842e/gemma-4-26B_q4_0-it.gguf",
            size: 14_439_363_584,
            sha256: "3eca3b8f6d7baf218a7dd6bba5fb59a56ee25fe2d567b6f5f589b4f697eca51d",
        }],
    },
    // --- LLM: Qwen3 / Qwen3.5 ---
    OfflineModelSpec {
        id: QWEN3_4B_MODEL_ID,
        role: OfflineRole::Llm,
        family: OfflineFamily::Qwen,
        runtime: OfflineRuntimeKind::LlamaServer,
        label: "Qwen3 4B (Q4_K_M GGUF)",
        label_en: "Qwen3 4B (Q4_K_M GGUF)",
        badge: "LLM · 경량",
        badge_en: "LLM · Compact",
        description: "빠른 다국어 요약·질문용 Qwen3 4B 모델(Apache-2.0).",
        description_en: "Fast multilingual summary & chat Qwen3 4B model (Apache-2.0).",
        recommended: false,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~3.4 GB",
        files: &[OfflineFileSpec {
            name: "Qwen3-4B-Q4_K_M.gguf",
            url: "https://huggingface.co/Qwen/Qwen3-4B-GGUF/resolve/bc640142c66e1fdd12af0bd68f40445458f3869b/Qwen3-4B-Q4_K_M.gguf",
            size: 2_497_280_256,
            sha256: "7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5",
        }],
    },
    OfflineModelSpec {
        id: QWEN3_8B_MODEL_ID,
        role: OfflineRole::Llm,
        family: OfflineFamily::Qwen,
        runtime: OfflineRuntimeKind::LlamaServer,
        label: "Qwen3 8B (Q4_K_M GGUF)",
        label_en: "Qwen3 8B (Q4_K_M GGUF)",
        badge: "LLM · 균형",
        badge_en: "LLM · Balanced",
        description: "요약 정확도와 메모리 균형이 좋은 Qwen3 8B 모델(Apache-2.0).",
        description_en: "Balanced quality and memory Qwen3 8B model (Apache-2.0).",
        recommended: false,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~6.2 GB",
        files: &[OfflineFileSpec {
            name: "Qwen3-8B-Q4_K_M.gguf",
            url: "https://huggingface.co/Qwen/Qwen3-8B-GGUF/resolve/7c41481f57cb95916b40956ab2f0b139b296d974/Qwen3-8B-Q4_K_M.gguf",
            size: 5_027_783_488,
            sha256: "d98cdcbd03e17ce47681435b5150e34c1417f50b5c0019dd560e4882c5745785",
        }],
    },
    OfflineModelSpec {
        id: QWEN3_14B_MODEL_ID,
        role: OfflineRole::Llm,
        family: OfflineFamily::Qwen,
        runtime: OfflineRuntimeKind::LlamaServer,
        label: "Qwen3 14B (Q4_K_M GGUF)",
        label_en: "Qwen3 14B (Q4_K_M GGUF)",
        badge: "LLM · 고정확도",
        badge_en: "LLM · High Quality",
        description: "복잡한 회의록 요약용 고품질 Qwen3 14B 모델(Apache-2.0).",
        description_en: "High-quality Qwen3 14B model for complex meeting summaries (Apache-2.0).",
        recommended: false,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: true,
        ram_hint: "~10.8 GB",
        files: &[OfflineFileSpec {
            name: "Qwen3-14B-Q4_K_M.gguf",
            url: "https://huggingface.co/unsloth/Qwen3-14B-GGUF/resolve/a04a82c4739b3ef5fa6da7d10261db2c67dd1985/Qwen3-14B-Q4_K_M.gguf",
            size: 9_001_753_984,
            sha256: "5eaa0870bd81ed3b58a630a271234cfa604e43ffb3a19cd68e54a80dd9d52a66",
        }],
    },
    OfflineModelSpec {
        id: QWEN3_5_4B_MODEL_ID,
        role: OfflineRole::Llm,
        family: OfflineFamily::Qwen,
        runtime: OfflineRuntimeKind::LlamaServer,
        label: "Qwen3.5 4B (Q4_K_M GGUF)",
        label_en: "Qwen3.5 4B (Q4_K_M GGUF)",
        badge: "LLM · 최신 경량",
        badge_en: "LLM · Latest Compact",
        description: "최신 세대 경량 Qwen3.5 4B 추론·요약 모델(Apache-2.0).",
        description_en: "Latest-generation compact Qwen3.5 4B reasoning & summary model (Apache-2.0).",
        recommended: false,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~3.6 GB",
        files: &[OfflineFileSpec {
            name: "Qwen3.5-4B-Q4_K_M.gguf",
            url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/Qwen3.5-4B-Q4_K_M.gguf",
            size: 2_740_937_888,
            sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
        }],
    },
    OfflineModelSpec {
        id: QWEN3_5_9B_MODEL_ID,
        role: OfflineRole::Llm,
        family: OfflineFamily::Qwen,
        runtime: OfflineRuntimeKind::LlamaServer,
        label: "Qwen3.5 9B (Q4_K_M GGUF)",
        label_en: "Qwen3.5 9B (Q4_K_M GGUF)",
        badge: "LLM · 최신 균형",
        badge_en: "LLM · Latest Balanced",
        description: "최신 세대 Qwen3.5 9B 추론·요약 모델(Apache-2.0).",
        description_en: "Latest-generation Qwen3.5 9B reasoning & summary model (Apache-2.0).",
        recommended: false,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~7.0 GB",
        files: &[OfflineFileSpec {
            name: "Qwen3.5-9B-Q4_K_M.gguf",
            url: "https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/Qwen3.5-9B-Q4_K_M.gguf",
            size: 5_680_522_464,
            sha256: "03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8",
        }],
    },
    // --- LLM: Hy-MT3 ---
    OfflineModelSpec {
        id: HY_MT3_1_8B_MODEL_ID,
        role: OfflineRole::Llm,
        family: OfflineFamily::HyMt,
        runtime: OfflineRuntimeKind::LlamaServer,
        label: "Hy-MT3 1.8B (Q4_K_M GGUF)",
        label_en: "Hy-MT3 1.8B (Q4_K_M GGUF)",
        badge: "LLM · 번역 특화",
        badge_en: "LLM · Translation",
        description: "초경량 다국어 번역·요약 보조 모델(Apache-2.0).",
        description_en: "Ultra-compact multilingual translation & summary helper model (Apache-2.0).",
        recommended: false,
        use_subdir: false,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~1.9 GB",
        files: &[OfflineFileSpec {
            name: "Hy-MT3-1.8B-Q4_K_M.gguf",
            url: "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/02969629feae5b30a9c084179517a5de188f8862/Hy-MT3-1.8B-Q4_K_M.gguf",
            size: 1_348_432_160,
            sha256: "bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942",
        }],
    },
    // --- 공용 화자 구분 (Diarization) ---
    OfflineModelSpec {
        id: DIAR_PYANNOTE_SEG_MODEL_ID,
        role: OfflineRole::Diarization,
        family: OfflineFamily::Diarization,
        runtime: OfflineRuntimeKind::SherpaOnnx,
        label: "pyannote-segmentation-3.0 (int8)",
        label_en: "pyannote-segmentation-3.0 (int8)",
        badge: "화자 분할 · 필수",
        badge_en: "Segmentation · Required",
        description: "모든 온디바이스 STT 결과의 발화 구간을 나누는 공용 분할 모델(MIT).",
        description_en: "Shared speech segmentation model for all on-device STT engines (MIT).",
        recommended: true,
        use_subdir: true,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~120 MB",
        files: &[OfflineFileSpec {
            name: "model.int8.onnx",
            url: "https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0/resolve/9403a6902bb58e3d5ae8c7e77c3422de279db2e0/model.int8.onnx",
            size: 1_540_506,
            sha256: "d582f4b4c6b48205de7e0643c57df0df5615a3c176189be3fc461e9d18827b5d",
        }],
    },
    OfflineModelSpec {
        id: DIAR_CAMPPLUS_MODEL_ID,
        role: OfflineRole::Diarization,
        family: OfflineFamily::Diarization,
        runtime: OfflineRuntimeKind::SherpaOnnx,
        label: "3D-Speaker CAM++",
        label_en: "3D-Speaker CAM++",
        badge: "임베딩 · 기본",
        badge_en: "Embedding · Default",
        description: "가볍고 빠른 다국어 화자 임베딩 모델(Apache-2.0).",
        description_en: "Fast, lightweight multilingual speaker embedding model (Apache-2.0).",
        recommended: true,
        use_subdir: true,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~180 MB",
        files: &[OfflineFileSpec {
            name: "3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
            size: 28_281_165,
            sha256: "53cab20ba8f2eb2f6e2d89ecc18e88ef3222169b61b4419cbc13666744a4574b",
        }],
    },
    OfflineModelSpec {
        id: DIAR_TITANET_LARGE_MODEL_ID,
        role: OfflineRole::Diarization,
        family: OfflineFamily::Diarization,
        runtime: OfflineRuntimeKind::SherpaOnnx,
        label: "NeMo TitaNet Large",
        label_en: "NeMo TitaNet Large",
        badge: "임베딩 · 고정밀 대안",
        badge_en: "Embedding · High Precision",
        description: "정확도 우선 화자 임베딩 모델(CC-BY-4.0).",
        description_en: "High-precision speaker embedding alternative (CC-BY-4.0).",
        recommended: false,
        use_subdir: true,
        is_archive: false,
        archive_marker: "",
        high_ram: false,
        ram_hint: "~350 MB",
        files: &[OfflineFileSpec {
            name: "nemo_en_titanet_large.onnx",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/nemo_en_titanet_large.onnx",
            size: 101_405_493,
            sha256: "d51abcf31717ef28162f26acb9d44dd4127c3d44c9b8624f699f3425daca8e77",
        }],
    },
];

pub fn format_gb(bytes: u64) -> String {
    if bytes < 100_000_000 {
        format!("{:.1} MB", bytes as f64 / 1e6)
    } else {
        format!("{:.2} GB", bytes as f64 / 1e9)
    }
}

fn is_safe_relative_name(raw: &str) -> bool {
    if raw.is_empty() || raw.starts_with('/') || raw.contains('\\') || raw.contains('\0') {
        return false;
    }
    Path::new(raw)
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
}

fn model_target_dir(models_root: &Path, spec: &OfflineModelSpec) -> PathBuf {
    if spec.use_subdir {
        models_root.join(spec.id)
    } else {
        models_root.to_path_buf()
    }
}

fn candidate_file_paths(
    models_root: &Path,
    model_id: &str,
    file_name: &str,
    use_subdir: bool,
) -> Vec<PathBuf> {
    if use_subdir {
        vec![models_root.join(model_id).join(file_name)]
    } else {
        vec![
            models_root.join(file_name),
            models_root.join(model_id).join(file_name),
        ]
    }
}

/// 모델의 모든 파일(또는 아카이브 추출 마커)이 공용 모델 저장소에 설치돼 있는지 확인한다.
pub fn offline_model_installed(models_root: &Path, spec: &OfflineModelSpec) -> bool {
    if spec.is_archive {
        let marker = if spec.archive_marker.is_empty() {
            "tokens.txt"
        } else {
            spec.archive_marker
        };
        return models_root.join(spec.id).join(marker).is_file();
    }
    !spec.files.is_empty()
        && spec.files.iter().all(|f| {
            candidate_file_paths(models_root, spec.id, f.name, spec.use_subdir)
                .iter()
                .any(|p| p.is_file())
        })
}

/// 일부 파일만 남아 있는 부분 설치 상태 여부를 반환한다.
pub fn offline_model_partial(models_root: &Path, spec: &OfflineModelSpec) -> bool {
    if spec.is_archive {
        if offline_model_installed(models_root, spec) {
            return false;
        }
        return spec
            .files
            .first()
            .is_some_and(|f| models_root.join(format!("{}.part", f.name)).is_file());
    }
    if spec.files.len() <= 1 || offline_model_installed(models_root, spec) {
        return false;
    }
    spec.files.iter().any(|f| {
        candidate_file_paths(models_root, spec.id, f.name, spec.use_subdir)
            .iter()
            .any(|p| p.is_file())
    })
}

/// 공용 모델 저장소에서 해당 모델 파일(및 `.part` 임시 파일, 하위 디렉터리)을 삭제한다.
pub fn delete_offline_model(models_root: &Path, spec: &OfflineModelSpec) -> Result<usize, String> {
    let mut removed = 0usize;
    if spec.is_archive || spec.use_subdir {
        let subdir = models_root.join(spec.id);
        if subdir.is_dir() {
            fs::remove_dir_all(&subdir).map_err(|e| format!("remove {}: {e}", subdir.display()))?;
            removed += 1;
        }
    }
    for f in spec.files {
        if !spec.use_subdir {
            for path in candidate_file_paths(models_root, spec.id, f.name, false) {
                if path.is_file() || path.is_symlink() {
                    fs::remove_file(&path)
                        .map_err(|e| format!("remove {}: {e}", path.display()))?;
                    removed += 1;
                }
            }
        }
        for part in [
            models_root.join(format!("{}.part", f.name)),
            models_root.join(spec.id).join(format!("{}.part", f.name)),
        ] {
            if part.is_file() {
                fs::remove_file(&part)
                    .map_err(|e| format!("remove part {}: {e}", part.display()))?;
                removed += 1;
            }
        }
    }
    Ok(removed)
}

/// 로컬 추론 런타임(`llama-server` · `sherpa-onnx` · `weft-server`) 감지 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalRuntimeStatus {
    pub llama_server: Option<PathBuf>,
    pub sherpa_runtime: Option<PathBuf>,
    pub weft_server: Option<PathBuf>,
}

pub fn find_offline_model(id: &str) -> Option<&'static OfflineModelSpec> {
    HIGH_ACCURACY_OFFLINE_MODELS.iter().find(|m| m.id == id)
}

/// 카탈로그 순서(`-m`, `--mmproj` 등)에 맞춰 설치된 모델 파일 절대 경로를 반환한다.
/// 아카이브 모델은 추출 폴더 경로를 단일 원소로 돌려준다.
pub fn offline_model_paths(models_root: &Path, id: &str) -> Option<Vec<PathBuf>> {
    let spec = find_offline_model(id)?;
    if spec.is_archive {
        return offline_model_installed(models_root, spec).then(|| vec![models_root.join(spec.id)]);
    }
    if spec.files.is_empty() {
        return None;
    }
    let mut paths = Vec::with_capacity(spec.files.len());
    for file in spec.files {
        let found = candidate_file_paths(models_root, spec.id, file.name, spec.use_subdir)
            .into_iter()
            .find(|p| p.is_file())?;
        paths.push(found);
    }
    Some(paths)
}

/// macOS 앱 전용 `llama.cpp b13678` 기본 설치 폴더(`~/Library/Application Support/Weft/runtime/llama.cpp-b13678`).
pub fn llama_runtime_install_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("runtime").join(LLAMA_RUNTIME_ID)
}

/// macOS 앱 전용 `sherpa-onnx v2.0.4` 기본 설치 폴더(`~/Library/Application Support/Weft/runtime/sherpa-onnx-v2.0.4`).
pub fn sherpa_runtime_install_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("runtime").join(SHERPA_RUNTIME_ID)
}

/// 탐색 순서: `WEFT_LLAMA_SERVER` → `Weft/runtime/llama.cpp-b13678` → `weft-server/runtime/llama.cpp-b13678` → `PATH`(Homebrew 포함).
pub fn find_llama_server() -> Option<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from);
    find_llama_server_with(
        env::var_os("WEFT_LLAMA_SERVER").as_deref(),
        home.as_deref(),
        env::var_os("PATH").as_deref(),
    )
}

pub(crate) fn find_llama_server_with(
    env_override: Option<&OsStr>,
    home: Option<&Path>,
    path_var: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(raw) = env_override.filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(raw);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(home) = home {
        for candidate in [
            home.join("Library/Application Support/Weft/runtime")
                .join(LLAMA_RUNTIME_ID)
                .join("llama-server"),
            home.join("Library/Application Support/weft-server/runtime")
                .join(LLAMA_RUNTIME_ID)
                .join("llama-server"),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let mut dirs: Vec<PathBuf> = path_var
        .map(|p| env::split_paths(p).collect())
        .unwrap_or_default();
    if let Some(home) = home {
        dirs.push(home.join(".local/bin"));
    }
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ]);
    dirs.into_iter()
        .map(|d| d.join("llama-server"))
        .find(|p| p.is_file())
}

fn dir_has_sherpa_cli(dir: &Path) -> bool {
    dir.join("bin/sherpa-onnx-offline").is_file() || dir.join("sherpa-onnx-offline").is_file()
}

/// 탐색 순서: `WEFT_SHERPA_DIR` → `Weft/runtime/sherpa-onnx-v2.0.4` → `weft-server/runtime/sherpa-onnx-v2.0.4` → `PATH` 내 바이너리 부모 디렉터리.
pub fn find_sherpa_runtime_dir() -> Option<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from);
    find_sherpa_runtime_dir_with(
        env::var_os("WEFT_SHERPA_DIR").as_deref(),
        home.as_deref(),
        env::var_os("PATH").as_deref(),
    )
}

pub(crate) fn find_sherpa_runtime_dir_with(
    env_override: Option<&OsStr>,
    home: Option<&Path>,
    path_var: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(raw) = env_override.filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(raw);
        if dir_has_sherpa_cli(&candidate) {
            return Some(candidate);
        }
    }
    if let Some(home) = home {
        for candidate in [
            home.join("Library/Application Support/Weft/runtime")
                .join(SHERPA_RUNTIME_ID),
            home.join("Library/Application Support/weft-server/runtime")
                .join(SHERPA_RUNTIME_ID),
        ] {
            if dir_has_sherpa_cli(&candidate) {
                return Some(candidate);
            }
        }
    }
    let mut dirs: Vec<PathBuf> = path_var
        .map(|p| env::split_paths(p).collect())
        .unwrap_or_default();
    if let Some(home) = home {
        dirs.push(home.join(".local/bin"));
    }
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    for d in dirs {
        if d.join("sherpa-onnx-offline").is_file() {
            // `.../bin/sherpa-onnx-offline` 형태면 상위 디렉터리를 런타임 루트로 반환한다.
            if d.file_name().is_some_and(|n| n == "bin")
                && let Some(parent) = d.parent()
            {
                return Some(parent.to_path_buf());
            }
            return Some(d);
        }
    }
    None
}

pub fn detect_local_runtimes() -> LocalRuntimeStatus {
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join(".local/bin"));
    }
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ]);
    let mut status = detect_runtimes_in_dirs(&dirs);
    status.llama_server = find_llama_server();
    status.sherpa_runtime = find_sherpa_runtime_dir();
    status
}

pub(crate) fn detect_runtimes_in_dirs(dirs: &[PathBuf]) -> LocalRuntimeStatus {
    let find_bin = |name: &str| dirs.iter().map(|d| d.join(name)).find(|p| p.is_file());
    LocalRuntimeStatus {
        llama_server: find_bin("llama-server"),
        sherpa_runtime: dirs.iter().find(|d| dir_has_sherpa_cli(d)).cloned(),
        weft_server: find_bin("weft-server"),
    }
}

/// 다운로드 진행률 `(완료 바이트, 전체 바이트)`.
pub type DownloadProgress = Arc<Mutex<(u64, u64)>>;

/// 사용자 명시 요청으로 공용 모델 저장소에 파일을 스트리밍 다운로드·이어받기·SHA-256 검증 후 원자 교체한다.
/// 아카이브 모델(`is_archive`)은 검증 뒤 안전 압축 해제로 `models_root/<id>/`에 배치한다.
pub fn download_offline_model_verified(
    spec: &OfflineModelSpec,
    models_root: &Path,
    policy: EgressPolicy,
    allow_in_device_only: bool,
    cancel: &AtomicBool,
    progress: Option<&DownloadProgress>,
) -> Result<(), String> {
    if !can_download_tinyasr(policy, allow_in_device_only) {
        return Err("blocked by device-only egress policy".into());
    }
    fs::create_dir_all(models_root).map_err(|e| format!("mkdir: {e}"))?;
    let total = spec.total_bytes();
    if let Some(slot) = progress
        && let Ok(mut g) = slot.lock()
    {
        *g = (0, total);
    }

    if spec.is_archive {
        let file = spec
            .files
            .first()
            .ok_or_else(|| "archive model missing file spec".to_owned())?;
        if offline_model_installed(models_root, spec) {
            if let Some(slot) = progress
                && let Ok(mut g) = slot.lock()
            {
                *g = (total, total);
            }
            return Ok(());
        }
        let archive_path = models_root.join(file.name);
        if !archive_path.is_file()
            || fs::metadata(&archive_path).is_ok_and(|m| m.len() != file.size)
        {
            fetch_file_resumable(file, models_root, cancel, 0, total, progress)?;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let marker = if spec.archive_marker.is_empty() {
            "tokens.txt"
        } else {
            spec.archive_marker
        };
        extract_archive_safe(&archive_path, models_root, spec.id, Some(marker), false)?;
        let _ = fs::remove_file(&archive_path);
        return Ok(());
    }

    let dest_root = model_target_dir(models_root, spec);
    fs::create_dir_all(&dest_root).map_err(|e| format!("mkdir model dir: {e}"))?;
    let mut before = 0u64;
    for file in spec.files {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let already = candidate_file_paths(models_root, spec.id, file.name, spec.use_subdir)
            .iter()
            .any(|p| p.is_file() && fs::metadata(p).is_ok_and(|m| m.len() == file.size));
        if !already {
            fetch_file_resumable(file, &dest_root, cancel, before, total, progress)?;
        }
        before = before.saturating_add(file.size);
        if let Some(slot) = progress
            && let Ok(mut g) = slot.lock()
        {
            *g = (before, total);
        }
    }
    Ok(())
}

fn fetch_file_resumable(
    file: &OfflineFileSpec,
    dest_root: &Path,
    cancel: &AtomicBool,
    before: u64,
    total: u64,
    progress: Option<&DownloadProgress>,
) -> Result<(), String> {
    fetch_file_resumable_with_agent(file, dest_root, cancel, before, total, progress, None)
}

fn fetch_file_resumable_with_agent(
    file: &OfflineFileSpec,
    dest_root: &Path,
    cancel: &AtomicBool,
    before: u64,
    total: u64,
    progress: Option<&DownloadProgress>,
    agent_override: Option<&ureq::Agent>,
) -> Result<(), String> {
    if !is_safe_relative_name(file.name) {
        return Err("invalid file name".into());
    }
    let final_path = dest_root.join(file.name);
    if let Some(parent) = final_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir parent: {e}"))?;
    }
    let part = PathBuf::from(format!("{}.part", final_path.display()));
    let mut out = OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(&part)
        .map_err(|e| format!("open part: {e}"))?;
    let mut have = out
        .metadata()
        .map_err(|e| format!("part metadata: {e}"))?
        .len();
    if have > file.size {
        out.set_len(0).map_err(|e| format!("truncate part: {e}"))?;
        have = 0;
    }
    if let Some(slot) = progress
        && let Ok(mut g) = slot.lock()
    {
        *g = (before.saturating_add(have), total);
    }

    if have < file.size {
        let owned_agent;
        let agent = match agent_override {
            Some(a) => a,
            None => {
                owned_agent =
                    http::try_agent_recv_timeout(Duration::from_secs(60)).map_err(|e| {
                        let raw = e.to_string();
                        tls::annotate_transport_error_raw(&raw, &tls::sanitize_error_reason(&raw))
                    })?;
                &owned_agent
            }
        };
        let mut req = agent.get(file.url).header("Accept-Encoding", "identity");
        if have > 0 {
            req = req.header("Range", format!("bytes={have}-"));
        }
        let response = req.call().map_err(|e| {
            let raw = e.to_string();
            format!(
                "download failed: {}",
                tls::annotate_transport_error_raw(&raw, &tls::sanitize_error_reason(&raw))
            )
        })?;
        let status = response.status().as_u16();
        match status {
            206 => {
                let expected_prefix = format!("bytes {have}-");
                let range_ok = response
                    .headers()
                    .get("content-range")
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| {
                        let lower = v.trim().to_ascii_lowercase();
                        lower.starts_with(&expected_prefix)
                            && lower.ends_with(&format!("/{}", file.size))
                    });
                if !range_ok {
                    return Err("server returned invalid Content-Range".into());
                }
            }
            200 => {
                if have > 0 {
                    out.set_len(0).map_err(|e| format!("reset part: {e}"))?;
                    have = 0;
                }
            }
            other => return Err(format!("server rejected download ({other})")),
        }
        let mut reader = response.into_body().into_reader();
        let mut buf = vec![0u8; 256 * 1024];
        while have < file.size {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let n = reader.read(&mut buf).map_err(|e| {
                let raw = e.to_string();
                format!(
                    "stream: {}",
                    tls::annotate_transport_error_raw(&raw, &tls::sanitize_error_reason(&raw))
                )
            })?;
            if n == 0 {
                break;
            }
            let take = (n as u64).min(file.size - have) as usize;
            out.write_all(&buf[..take])
                .map_err(|e| format!("write: {e}"))?;
            have += take as u64;
            if let Some(slot) = progress
                && let Ok(mut g) = slot.lock()
            {
                *g = (before.saturating_add(have), total);
            }
        }
        out.sync_all().map_err(|e| format!("sync: {e}"))?;
    }

    if have != file.size {
        return Err(format!("incomplete download ({have}/{} bytes)", file.size));
    }
    if !verify_file_sha256(&mut out, file.sha256, cancel)? {
        drop(out);
        let _ = fs::remove_file(&part);
        return Err("sha256 mismatch".into());
    }
    drop(out);
    fs::rename(&part, &final_path).map_err(|e| format!("rename: {e}"))
}

/// 사용자 명시 요청으로 `llama.cpp b13678` macOS arm64 런타임을 내려받아 SHA-256 검증·안전 압축 해제 후 원자 배치한다.
pub fn download_llama_runtime_verified(
    app_data_dir: &Path,
    policy: EgressPolicy,
    allow_in_device_only: bool,
    cancel: &AtomicBool,
    progress: Option<&DownloadProgress>,
) -> Result<PathBuf, String> {
    let runtime_root = app_data_dir.join("runtime");
    download_llama_runtime_from_spec(
        &LLAMA_RUNTIME_MACOS_ARM64,
        &runtime_root,
        LLAMA_RUNTIME_ID,
        policy,
        allow_in_device_only,
        cancel,
        progress,
    )
}

/// 사용자 명시 요청으로 `sherpa-onnx v2.0.4` macOS arm64 런타임을 내려받아 SHA-256 검증·안전 압축 해제 후 원자 배치한다.
pub fn download_sherpa_runtime_verified(
    app_data_dir: &Path,
    policy: EgressPolicy,
    allow_in_device_only: bool,
    cancel: &AtomicBool,
    progress: Option<&DownloadProgress>,
) -> Result<PathBuf, String> {
    let runtime_root = app_data_dir.join("runtime");
    download_runtime_archive_from_spec(
        &SHERPA_RUNTIME_MACOS_ARM64,
        &runtime_root,
        SHERPA_RUNTIME_ID,
        "sherpa-onnx-offline",
        policy,
        allow_in_device_only,
        cancel,
        progress,
    )
}

pub(crate) fn download_llama_runtime_from_spec(
    file: &OfflineFileSpec,
    runtime_root: &Path,
    runtime_id: &str,
    policy: EgressPolicy,
    allow_in_device_only: bool,
    cancel: &AtomicBool,
    progress: Option<&DownloadProgress>,
) -> Result<PathBuf, String> {
    download_runtime_archive_from_spec(
        file,
        runtime_root,
        runtime_id,
        "llama-server",
        policy,
        allow_in_device_only,
        cancel,
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn download_runtime_archive_from_spec(
    file: &OfflineFileSpec,
    runtime_root: &Path,
    runtime_id: &str,
    required_binary: &str,
    policy: EgressPolicy,
    allow_in_device_only: bool,
    cancel: &AtomicBool,
    progress: Option<&DownloadProgress>,
) -> Result<PathBuf, String> {
    if !can_download_tinyasr(policy, allow_in_device_only) {
        return Err("blocked by device-only egress policy".into());
    }
    if runtime_id.is_empty()
        || runtime_id.contains('/')
        || runtime_id.contains('\\')
        || runtime_id.contains("..")
    {
        return Err("invalid runtime id".into());
    }
    fs::create_dir_all(runtime_root).map_err(|e| format!("mkdir runtime: {e}"))?;
    let archive_path = runtime_root.join(file.name);
    if archive_path.is_file() {
        let mut existing = File::open(&archive_path).map_err(|e| format!("open archive: {e}"))?;
        let valid = verify_file_sha256(&mut existing, file.sha256, cancel)?;
        drop(existing);
        if !valid {
            let _ = fs::remove_file(&archive_path);
        }
    }
    if !archive_path.is_file() {
        fetch_file_resumable(file, runtime_root, cancel, 0, file.size, progress)?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let result = extract_archive_safe(
        &archive_path,
        runtime_root,
        runtime_id,
        Some(required_binary),
        true,
    );
    if result.is_ok() {
        let _ = fs::remove_file(&archive_path);
    }
    result
}

fn tar_program() -> &'static str {
    if Path::new("/usr/bin/tar").is_file() {
        "/usr/bin/tar"
    } else {
        "tar"
    }
}

fn is_bzip2_archive(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    name.ends_with(".tar.bz2") || name.ends_with(".tbz2")
}

fn is_safe_archive_path(raw: &str) -> bool {
    if raw.is_empty() || raw.starts_with('/') || raw.contains('\\') || raw.contains('\0') {
        return false;
    }
    Path::new(raw).components().all(|c| match c {
        Component::Normal(_) | Component::CurDir => true,
        Component::ParentDir | Component::RootDir | Component::Prefix(_) => false,
    })
}

fn is_safe_dylib_symlink_target(target: &str) -> bool {
    !target.is_empty()
        && target != "."
        && !target.starts_with('/')
        && !target.contains('/')
        && !target.contains('\\')
        && !target.contains('\0')
        && !target.contains("..")
        && target.ends_with(".dylib")
}

/// `tar -tzvf`/`-tjvf` 출력에서 경로 순회·절대경로·하드링크·특수 파일·탈출 심볼릭 링크를 사전 차단한다.
pub(crate) fn validate_tar_listing(listing: &str) -> Result<Option<String>, String> {
    let mut entry_count = 0usize;
    let mut top_dir: Option<String> = None;
    let mut all_under_single_top_dir = true;

    for raw_line in listing.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        entry_count += 1;
        let kind = line
            .chars()
            .next()
            .ok_or_else(|| "invalid tar listing entry".to_owned())?;
        if !matches!(kind, '-' | 'd' | 'l') {
            return Err(format!("unsafe archive entry type: {kind}"));
        }
        // BSD/GNU `tar -tvf` 형식: 앞 8개 메타데이터 필드 뒤가 경로(심볼릭 링크는 ` -> 대상` 포함).
        let mut rest = line;
        for _ in 0..8 {
            rest = rest.trim_start();
            let Some(pos) = rest.find(char::is_whitespace) else {
                return Err("malformed tar listing line".into());
            };
            rest = &rest[pos..];
        }
        let path_part = rest.trim_start();
        if path_part.is_empty() {
            return Err("empty archive entry path".into());
        }
        let (entry_path, link_target) = if kind == 'l' {
            let Some((lhs, rhs)) = path_part.split_once(" -> ") else {
                return Err("malformed symlink entry".into());
            };
            (lhs, Some(rhs))
        } else {
            (path_part, None)
        };
        if !is_safe_archive_path(entry_path) {
            return Err(format!("unsafe archive path: {entry_path}"));
        }
        if let Some(target) = link_target
            && !is_safe_dylib_symlink_target(target)
        {
            return Err(format!("unsafe symlink target: {entry_path}"));
        }
        let normalized = entry_path.strip_prefix("./").unwrap_or(entry_path);
        let first_comp = normalized.split('/').next().unwrap_or_default();
        if first_comp.is_empty() || first_comp == "." {
            all_under_single_top_dir = false;
        } else {
            match &top_dir {
                None => top_dir = Some(first_comp.to_owned()),
                Some(prev) if prev != first_comp => all_under_single_top_dir = false,
                Some(_) => {}
            }
        }
    }

    if entry_count == 0 {
        return Err("empty runtime archive".into());
    }
    Ok(if all_under_single_top_dir {
        top_dir
    } else {
        None
    })
}

fn verify_extracted_dir_safe(root: &Path) -> Result<(), String> {
    let canonical_root = fs::canonicalize(root).map_err(|e| format!("canonicalize root: {e}"))?;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| format!("read extracted dir: {e}"))? {
            let entry = entry.map_err(|e| format!("dir entry: {e}"))?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|e| format!("metadata: {e}"))?;
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                let target = fs::read_link(&path).map_err(|e| format!("read_link: {e}"))?;
                let target_str = target.to_string_lossy();
                if !is_safe_dylib_symlink_target(&target_str) {
                    return Err("unsafe symlink in extracted runtime".into());
                }
                let resolved = fs::canonicalize(&path)
                    .map_err(|_| "broken symlink in extracted runtime".to_owned())?;
                if !resolved.starts_with(&canonical_root) {
                    return Err("symlink escapes runtime directory".into());
                }
            } else if file_type.is_dir() {
                stack.push(path);
            } else if !file_type.is_file() {
                return Err("unsafe non-regular file in extracted runtime".into());
            } else {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if meta.nlink() > 1 {
                        return Err("unsafe hardlink in extracted runtime".into());
                    }
                }
            }
        }
    }
    Ok(())
}

fn make_staging_dir(runtime_root: &Path, prefix: &str) -> Result<PathBuf, String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = runtime_root.join(format!(".{prefix}-{}-{nonce}", std::process::id()));
    fs::create_dir(&path).map_err(|e| format!("create staging dir: {e}"))?;
    Ok(path)
}

#[cfg(test)]
pub(crate) fn extract_runtime_archive_safe(
    archive: &Path,
    runtime_root: &Path,
    runtime_id: &str,
) -> Result<PathBuf, String> {
    extract_archive_safe(
        archive,
        runtime_root,
        runtime_id,
        Some("llama-server"),
        true,
    )
}

fn find_extracted_file(root: &Path, file_name: &str) -> Option<PathBuf> {
    let direct = root.join(file_name);
    if direct.is_file() {
        return Some(direct);
    }
    let in_bin = root.join("bin").join(file_name);
    if in_bin.is_file() {
        return Some(in_bin);
    }
    None
}

pub(crate) fn extract_archive_safe(
    archive: &Path,
    dest_root: &Path,
    target_id: &str,
    required_file: Option<&str>,
    chmod_exec: bool,
) -> Result<PathBuf, String> {
    let tar = tar_program();
    let list_flag = if is_bzip2_archive(archive) {
        "-tjvf"
    } else {
        "-tzvf"
    };
    let extract_flag = if is_bzip2_archive(archive) {
        "-xjf"
    } else {
        "-xzf"
    };

    let list_output = Command::new(tar)
        .arg(list_flag)
        .arg(archive)
        .output()
        .map_err(|e| format!("tar list failed: {e}"))?;
    if !list_output.status.success() {
        return Err("failed to inspect archive".into());
    }
    let listing = String::from_utf8_lossy(&list_output.stdout);
    let single_top_dir = validate_tar_listing(&listing)?;

    fs::create_dir_all(dest_root).map_err(|e| format!("mkdir dest: {e}"))?;
    let staging = make_staging_dir(dest_root, "staging")?;
    let extract_result = (|| -> Result<PathBuf, String> {
        let mut cmd = Command::new(tar);
        cmd.arg(extract_flag).arg(archive);
        if single_top_dir.is_some() {
            cmd.args(["--strip-components", "1"]);
        }
        cmd.arg("-C").arg(&staging);
        let status = cmd
            .status()
            .map_err(|e| format!("tar extract failed: {e}"))?;
        if !status.success() {
            return Err("failed to extract archive".into());
        }
        verify_extracted_dir_safe(&staging)?;

        let rel_required = if let Some(req_name) = required_file {
            let found = find_extracted_file(&staging, req_name)
                .ok_or_else(|| format!("archive missing required file: {req_name}"))?;
            let meta = fs::symlink_metadata(&found)
                .map_err(|_| format!("archive entry unreadable: {req_name}"))?;
            if !meta.file_type().is_file() {
                return Err(format!("{req_name} must be a regular file"));
            }
            if chmod_exec {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mut perms = meta.permissions();
                    let mode = perms.mode();
                    if mode & 0o111 == 0 {
                        perms.set_mode(mode | 0o755);
                        fs::set_permissions(&found, perms)
                            .map_err(|e| format!("chmod {req_name}: {e}"))?;
                    }
                    // `sherpa-onnx`의 `bin/*` CLI 전체에 실행 권한을 보장한다.
                    let bin_dir = staging.join("bin");
                    if bin_dir.is_dir() {
                        for entry in fs::read_dir(&bin_dir).into_iter().flatten().flatten() {
                            let p = entry.path();
                            if p.is_file()
                                && let Ok(m) = fs::metadata(&p)
                            {
                                let mut mp = m.permissions();
                                if mp.mode() & 0o111 == 0 {
                                    mp.set_mode(mp.mode() | 0o755);
                                    let _ = fs::set_permissions(&p, mp);
                                }
                            }
                        }
                    }
                }
            }
            found.strip_prefix(&staging).ok().map(Path::to_path_buf)
        } else {
            None
        };

        let target = dest_root.join(target_id);
        let backup = if target.exists() {
            let bak = make_staging_dir(dest_root, "backup")?;
            let _ = fs::remove_dir(&bak);
            fs::rename(&target, &bak).map_err(|e| format!("backup old dir: {e}"))?;
            Some(bak)
        } else {
            None
        };
        if let Err(err) = fs::rename(&staging, &target) {
            if let Some(bak) = backup {
                let _ = fs::rename(&bak, &target);
            }
            return Err(format!("activate extracted dir: {err}"));
        }
        if let Some(bak) = backup {
            let _ = fs::remove_dir_all(&bak);
        }
        Ok(match rel_required {
            Some(rel) => target.join(rel),
            None => target,
        })
    })();
    if extract_result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    extract_result
}

fn verify_file_sha256(
    file: &mut File,
    expected_hex: &str,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("seek: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let n = file.read(&mut buf).map_err(|e| format!("read: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let got: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(got.eq_ignore_ascii_case(expected_hex.trim()))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        thread,
    };

    use super::*;

    fn hex_sha256(data: &[u8]) -> String {
        Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn serve_once(data: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.gguf", listener.local_addr().unwrap());
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let from = BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|l| !l.is_empty())
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("range: bytes=")?
                            .trim_end_matches('-')
                            .parse::<usize>()
                            .ok()
                    })
                    .unwrap_or(0);
                let (status, extra_hdr, body) = if from > 0 {
                    (
                        "206 Partial Content",
                        format!(
                            "Content-Range: bytes {from}-{}/{}\r\n",
                            data.len().saturating_sub(1),
                            data.len()
                        ),
                        &data[from..],
                    )
                } else {
                    ("200 OK", String::new(), &data[..])
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{extra_hdr}Connection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(body);
            }
        });
        url
    }

    #[test]
    fn catalog_specs_have_valid_sha256_urls_and_english_labels_without_hangul() {
        let has_hangul = |s: &str| {
            s.chars().any(|c| {
                ('\u{ac00}'..='\u{d7a3}').contains(&c) || ('\u{3130}'..='\u{318f}').contains(&c)
            })
        };
        assert_eq!(HIGH_ACCURACY_OFFLINE_MODELS.len(), 22);

        // 6대 STT 군(TinyASR 코어 + 5대 다운로드 군), 3대 LLM 군, 공용 화자 구분 확인
        for id in [
            SENSEVOICE_MODEL_ID,
            COHERE_STT_MODEL_ID,
            COHERE_NANO_MODEL_ID,
            QWEN3_ASR_0_6B_MODEL_ID,
            QWEN3_ASR_1_7B_MODEL_ID,
            WHISPER_SMALL_MODEL_ID,
            WHISPER_TURBO_MODEL_ID,
            NEMOTRON_560MS_MODEL_ID,
            GEMMA_12B_MODEL_ID,
            GEMMA_26B_MODEL_ID,
            QWEN3_4B_MODEL_ID,
            QWEN3_8B_MODEL_ID,
            QWEN3_14B_MODEL_ID,
            QWEN3_5_4B_MODEL_ID,
            QWEN3_5_9B_MODEL_ID,
            HY_MT3_1_8B_MODEL_ID,
            DIAR_PYANNOTE_SEG_MODEL_ID,
            DIAR_CAMPPLUS_MODEL_ID,
            DIAR_TITANET_LARGE_MODEL_ID,
        ] {
            assert!(find_offline_model(id).is_some(), "missing model id: {id}");
        }

        for rt in [&LLAMA_RUNTIME_MACOS_ARM64, &SHERPA_RUNTIME_MACOS_ARM64] {
            assert_eq!(rt.sha256.len(), 64);
            assert!(
                rt.sha256
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
            );
            assert!(rt.url.starts_with("https://github.com/"));
            assert!(rt.size > 0);
        }

        for spec in HIGH_ACCURACY_OFFLINE_MODELS {
            assert!(!has_hangul(spec.label_en), "hangul in {}", spec.id);
            assert!(!has_hangul(spec.badge_en), "hangul in {}", spec.id);
            assert!(!has_hangul(spec.description_en), "hangul in {}", spec.id);
            assert!(spec.total_bytes() > 0);
            for f in spec.files {
                assert!(
                    f.url.starts_with("https://huggingface.co/")
                        || f.url.starts_with("https://github.com/"),
                    "unexpected URL for {}: {}",
                    spec.id,
                    f.url
                );
                assert!(
                    f.url.ends_with(f.name),
                    "url {} does not end with {}",
                    f.url,
                    f.name
                );
                assert_eq!(f.sha256.len(), 64, "bad sha256 len for {}", f.name);
                assert!(
                    f.sha256
                        .chars()
                        .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
                    "non-lowercase-hex sha256 for {}",
                    f.name
                );
                assert!(f.size > 0);
                assert!(is_safe_relative_name(f.name), "unsafe name: {}", f.name);
            }
        }
    }

    #[test]
    fn detects_installed_partial_delete_subdir_and_local_runtimes() {
        let dir = std::env::temp_dir().join(format!("weft-offline-detect-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let cohere = find_offline_model(COHERE_STT_MODEL_ID).unwrap();
        assert!(!offline_model_installed(&dir, cohere));
        assert!(!offline_model_partial(&dir, cohere));

        fs::write(dir.join(cohere.files[0].name), b"part1").unwrap();
        assert!(!offline_model_installed(&dir, cohere));
        assert!(offline_model_partial(&dir, cohere));

        fs::write(dir.join(cohere.files[1].name), b"part2").unwrap();
        assert!(offline_model_installed(&dir, cohere));
        assert!(!offline_model_partial(&dir, cohere));

        assert_eq!(delete_offline_model(&dir, cohere).unwrap(), 2);
        assert!(!offline_model_installed(&dir, cohere));

        // 하위 폴더 모델(Qwen3-ASR 0.6B)의 tokenizer/* 파일은 충돌 없이 모델 폴더 안에 설치 판정된다.
        let qwen = find_offline_model(QWEN3_ASR_0_6B_MODEL_ID).unwrap();
        let qwen_dir = dir.join(qwen.id);
        for f in qwen.files {
            let p = qwen_dir.join(f.name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, b"ok").unwrap();
        }
        assert!(offline_model_installed(&dir, qwen));
        assert_eq!(delete_offline_model(&dir, qwen).unwrap(), 1);
        assert!(!offline_model_installed(&dir, qwen));

        // 런타임 감지(llama-server + sherpa-onnx bin/)
        let bin_dir = dir.join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::write(bin_dir.join("llama-server"), b"").unwrap();
        let sherpa_dir = dir.join(SHERPA_RUNTIME_ID);
        fs::create_dir_all(sherpa_dir.join("bin")).unwrap();
        fs::write(sherpa_dir.join("bin/sherpa-onnx-offline"), b"").unwrap();
        let status = detect_runtimes_in_dirs(&[bin_dir.clone(), sherpa_dir.clone()]);
        assert_eq!(status.llama_server, Some(bin_dir.join("llama-server")));
        assert_eq!(status.sherpa_runtime, Some(sherpa_dir));
        assert_eq!(status.weft_server, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resumes_download_verifies_sha256_and_enforces_device_only_policy() {
        let dir = std::env::temp_dir().join(format!("weft-offline-dl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let payload: Vec<u8> = (0..10_000u32).map(|i| (i * 13 % 251) as u8).collect();
        let sha = hex_sha256(&payload);
        let url = serve_once(payload.clone());
        let file = OfflineFileSpec {
            name: "model.gguf",
            url: Box::leak(url.into_boxed_str()),
            size: payload.len() as u64,
            sha256: Box::leak(sha.into_boxed_str()),
        };
        let cancel = AtomicBool::new(false);
        let spec = OfflineModelSpec {
            id: "test-offline",
            role: OfflineRole::Stt,
            family: OfflineFamily::Cohere,
            runtime: OfflineRuntimeKind::LlamaServer,
            label: "test",
            label_en: "test",
            badge: "STT",
            badge_en: "STT",
            description: "test",
            description_en: "test",
            recommended: false,
            use_subdir: false,
            is_archive: false,
            archive_marker: "",
            high_ram: false,
            ram_hint: "",
            files: Box::leak(vec![file].into_boxed_slice()),
        };

        let blocked = download_offline_model_verified(
            &spec,
            &dir,
            EgressPolicy::DeviceOnly,
            false,
            &cancel,
            None,
        );
        assert!(blocked.unwrap_err().contains("blocked"));

        let progress = Arc::new(Mutex::new((0u64, 0u64)));
        fs::write(dir.join("model.gguf.part"), &payload[..4_000]).unwrap();
        download_offline_model_verified(
            &spec,
            &dir,
            EgressPolicy::DeviceOnly,
            true,
            &cancel,
            Some(&progress),
        )
        .unwrap();
        assert_eq!(
            *progress.lock().unwrap(),
            (payload.len() as u64, payload.len() as u64)
        );
        assert_eq!(fs::read(dir.join("model.gguf")).unwrap(), payload);
        assert!(!dir.join("model.gguf.part").exists());

        let bad_url = serve_once(payload.clone());
        let bad_file = OfflineFileSpec {
            name: "bad.gguf",
            url: Box::leak(bad_url.into_boxed_str()),
            size: payload.len() as u64,
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        };
        let err =
            fetch_file_resumable(&bad_file, &dir, &cancel, 0, bad_file.size, None).unwrap_err();
        assert!(err.contains("sha256"));
        assert!(!dir.join("bad.gguf").exists());
        assert!(!dir.join("bad.gguf.part").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolves_model_paths_and_runtime_search_order() {
        let dir = std::env::temp_dir().join(format!("weft-runtime-order-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let models = dir.join("models");
        let home = dir.join("home");
        let env_bin = dir.join("env/llama-server");
        let weft_bin = home
            .join("Library/Application Support/Weft/runtime")
            .join(LLAMA_RUNTIME_ID)
            .join("llama-server");
        let server_bin = home
            .join("Library/Application Support/weft-server/runtime")
            .join(LLAMA_RUNTIME_ID)
            .join("llama-server");
        let path_dir = dir.join("path-bin");
        let path_bin = path_dir.join("llama-server");
        for p in [&env_bin, &weft_bin, &server_bin, &path_bin] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"bin").unwrap();
        }

        assert_eq!(
            find_llama_server_with(
                Some(env_bin.as_os_str()),
                Some(&home),
                Some(path_dir.as_os_str())
            ),
            Some(env_bin.clone())
        );
        assert_eq!(
            find_llama_server_with(None, Some(&home), Some(path_dir.as_os_str())),
            Some(weft_bin.clone())
        );
        fs::remove_file(&weft_bin).unwrap();
        assert_eq!(
            find_llama_server_with(None, Some(&home), Some(path_dir.as_os_str())),
            Some(server_bin.clone())
        );
        fs::remove_file(&server_bin).unwrap();
        assert_eq!(
            find_llama_server_with(None, Some(&home), Some(path_dir.as_os_str())),
            Some(path_bin.clone())
        );

        // sherpa-onnx 탐색 순서: WEFT_SHERPA_DIR → Weft/runtime → weft-server/runtime → PATH
        let env_sherpa = dir.join("env-sherpa");
        let weft_sherpa = home
            .join("Library/Application Support/Weft/runtime")
            .join(SHERPA_RUNTIME_ID);
        let server_sherpa = home
            .join("Library/Application Support/weft-server/runtime")
            .join(SHERPA_RUNTIME_ID);
        for d in [&env_sherpa, &weft_sherpa, &server_sherpa] {
            fs::create_dir_all(d.join("bin")).unwrap();
            fs::write(d.join("bin/sherpa-onnx-offline"), b"bin").unwrap();
        }
        assert_eq!(
            find_sherpa_runtime_dir_with(Some(env_sherpa.as_os_str()), Some(&home), None),
            Some(env_sherpa)
        );
        assert_eq!(
            find_sherpa_runtime_dir_with(None, Some(&home), None),
            Some(weft_sherpa.clone())
        );
        fs::remove_dir_all(&weft_sherpa).unwrap();
        assert_eq!(
            find_sherpa_runtime_dir_with(None, Some(&home), None),
            Some(server_sherpa)
        );

        fs::create_dir_all(&models).unwrap();
        let cohere = find_offline_model(COHERE_STT_MODEL_ID).unwrap();
        assert_eq!(offline_model_paths(&models, COHERE_STT_MODEL_ID), None);
        fs::write(models.join(cohere.files[0].name), b"m").unwrap();
        assert_eq!(offline_model_paths(&models, COHERE_STT_MODEL_ID), None);
        fs::write(models.join(cohere.files[1].name), b"mm").unwrap();
        assert_eq!(
            offline_model_paths(&models, COHERE_STT_MODEL_ID),
            Some(vec![
                models.join(cohere.files[0].name),
                models.join(cohere.files[1].name),
            ])
        );
        assert_eq!(offline_model_paths(&models, "unknown-model"), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_tar_listing_and_blocks_traversal_and_unsafe_symlinks() {
        let valid = "\
drwxr-xr-x  0 root wheel     0 Dec 24 08:35 llama-b13678/\n\
-rwxr-xr-x  0 root wheel 49984 Dec 24 08:35 llama-b13678/llama-server\n\
-rw-r--r--  0 root wheel   100 Dec 24 08:35 llama-b13678/libggml-base.1.3.0.dylib\n\
lrwxr-xr-x  0 root wheel     0 Dec 24 08:35 llama-b13678/libggml-base.1.dylib -> libggml-base.1.3.0.dylib\n";
        assert_eq!(
            validate_tar_listing(valid).unwrap(),
            Some("llama-b13678".to_owned())
        );

        let traversal = "-rw-r--r--  0 root wheel 10 Dec 24 08:35 llama-b13678/../../escape.txt\n";
        assert!(
            validate_tar_listing(traversal)
                .unwrap_err()
                .contains("path")
        );

        let absolute = "-rw-r--r--  0 root wheel 10 Dec 24 08:35 /etc/evil\n";
        assert!(validate_tar_listing(absolute).unwrap_err().contains("path"));

        let abs_symlink =
            "lrwxr-xr-x  0 root wheel 0 Dec 24 08:35 llama-b13678/libfoo.dylib -> /etc/passwd\n";
        assert!(
            validate_tar_listing(abs_symlink)
                .unwrap_err()
                .contains("symlink")
        );

        let rel_escape_symlink = "lrwxr-xr-x  0 root wheel 0 Dec 24 08:35 llama-b13678/libfoo.dylib -> ../secret.dylib\n";
        assert!(
            validate_tar_listing(rel_escape_symlink)
                .unwrap_err()
                .contains("symlink")
        );

        let non_dylib_symlink =
            "lrwxr-xr-x  0 root wheel 0 Dec 24 08:35 llama-b13678/llama-server -> other\n";
        assert!(
            validate_tar_listing(non_dylib_symlink)
                .unwrap_err()
                .contains("symlink")
        );

        let hardlink =
            "hrw-r--r--  0 root wheel 0 Dec 24 08:35 llama-b13678/a link to llama-b13678/b\n";
        assert!(
            validate_tar_listing(hardlink)
                .unwrap_err()
                .contains("entry type")
        );
    }

    #[test]
    fn downloads_verifies_sha256_and_extracts_runtime_archives_atomically() {
        let dir = std::env::temp_dir().join(format!("weft-runtime-dl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let src = dir.join("src/llama-b13678");
        let runtime_root = dir.join("runtime");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("llama-server"), b"#!/bin/sh\necho ok\n").unwrap();
        fs::write(src.join("libdemo.1.0.dylib"), b"dylib").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("libdemo.1.0.dylib", src.join("libdemo.1.dylib")).unwrap();
        let archive = dir.join("llama-test.tar.gz");
        assert!(
            Command::new(tar_program())
                .args(["-czf"])
                .arg(&archive)
                .args(["-C"])
                .arg(dir.join("src"))
                .arg("llama-b13678")
                .status()
                .unwrap()
                .success()
        );
        let payload = fs::read(&archive).unwrap();
        let sha = hex_sha256(&payload);
        let url = serve_once(payload.clone());
        let file = OfflineFileSpec {
            name: "llama-test.tar.gz",
            url: Box::leak(url.into_boxed_str()),
            size: payload.len() as u64,
            sha256: Box::leak(sha.into_boxed_str()),
        };
        let cancel = AtomicBool::new(false);

        assert!(
            download_llama_runtime_from_spec(
                &file,
                &runtime_root,
                LLAMA_RUNTIME_ID,
                EgressPolicy::DeviceOnly,
                false,
                &cancel,
                None,
            )
            .unwrap_err()
            .contains("blocked")
        );

        let progress = Arc::new(Mutex::new((0u64, 0u64)));
        fs::create_dir_all(&runtime_root).unwrap();
        let split_at = payload.len() / 2;
        fs::write(
            runtime_root.join("llama-test.tar.gz.part"),
            &payload[..split_at],
        )
        .unwrap();
        let installed_bin = download_llama_runtime_from_spec(
            &file,
            &runtime_root,
            LLAMA_RUNTIME_ID,
            EgressPolicy::DeviceOnly,
            true,
            &cancel,
            Some(&progress),
        )
        .unwrap();
        assert_eq!(
            installed_bin,
            runtime_root.join(LLAMA_RUNTIME_ID).join("llama-server")
        );
        assert!(installed_bin.is_file());
        assert!(!runtime_root.join("llama-test.tar.gz").exists());
        assert!(!runtime_root.join("llama-test.tar.gz.part").exists());

        // bzip2 아카이브(`sherpa-onnx` 형식) 안전 압축 해제 검증
        let ssrc = dir.join("ssrc/sherpa-test");
        fs::create_dir_all(ssrc.join("bin")).unwrap();
        fs::create_dir_all(ssrc.join("lib")).unwrap();
        fs::write(
            ssrc.join("bin/sherpa-onnx-offline"),
            b"#!/bin/sh\necho ok\n",
        )
        .unwrap();
        fs::write(ssrc.join("lib/libsherpa-onnx.dylib"), b"dylib").unwrap();
        let bz2_archive = dir.join("sherpa-test.tar.bz2");
        assert!(
            Command::new(tar_program())
                .args(["-cjf"])
                .arg(&bz2_archive)
                .args(["-C"])
                .arg(dir.join("ssrc"))
                .arg("sherpa-test")
                .status()
                .unwrap()
                .success()
        );
        let installed_sherpa = extract_archive_safe(
            &bz2_archive,
            &runtime_root,
            SHERPA_RUNTIME_ID,
            Some("sherpa-onnx-offline"),
            true,
        )
        .unwrap();
        assert_eq!(
            installed_sherpa,
            runtime_root
                .join(SHERPA_RUNTIME_ID)
                .join("bin/sherpa-onnx-offline")
        );
        assert!(installed_sherpa.is_file());

        let evil_src = dir.join("evil-src/llama-b13678");
        fs::create_dir_all(&evil_src).unwrap();
        fs::write(evil_src.join("llama-server"), b"bin").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("../escape.dylib", evil_src.join("libevil.dylib")).unwrap();
        let evil_archive = dir.join("evil.tar.gz");
        assert!(
            Command::new(tar_program())
                .args(["-czf"])
                .arg(&evil_archive)
                .args(["-C"])
                .arg(dir.join("evil-src"))
                .arg("llama-b13678")
                .status()
                .unwrap()
                .success()
        );
        assert!(
            extract_runtime_archive_safe(&evil_archive, &runtime_root, "evil-runtime")
                .unwrap_err()
                .contains("symlink")
        );
        assert!(!runtime_root.join("evil-runtime").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn redownloads_size_mismatched_model_and_skips_matching_size() {
        let dir = std::env::temp_dir().join(format!("weft-offline-size-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let payload: Vec<u8> = (0..4_096u32).map(|i| (i * 7 % 251) as u8).collect();
        let sha = hex_sha256(&payload);
        let url = serve_once(payload.clone());
        let file = OfflineFileSpec {
            name: "sizecheck.gguf",
            url: Box::leak(url.into_boxed_str()),
            size: payload.len() as u64,
            sha256: Box::leak(sha.clone().into_boxed_str()),
        };
        let spec = OfflineModelSpec {
            id: "test-sizecheck",
            role: OfflineRole::Stt,
            family: OfflineFamily::Whisper,
            runtime: OfflineRuntimeKind::WhisperCli,
            label: "test",
            label_en: "test",
            badge: "STT",
            badge_en: "STT",
            description: "test",
            description_en: "test",
            recommended: false,
            use_subdir: false,
            is_archive: false,
            archive_marker: "",
            high_ram: false,
            ram_hint: "",
            files: Box::leak(vec![file].into_boxed_slice()),
        };
        let cancel = AtomicBool::new(false);

        fs::write(dir.join("sizecheck.gguf"), b"corrupt").unwrap();
        download_offline_model_verified(&spec, &dir, EgressPolicy::DeviceOnly, true, &cancel, None)
            .unwrap();
        assert_eq!(fs::read(dir.join("sizecheck.gguf")).unwrap(), payload);

        let skip_file = OfflineFileSpec {
            name: "sizecheck.gguf",
            url: "http://127.0.0.1:1/unreachable.gguf",
            size: payload.len() as u64,
            sha256: Box::leak(sha.into_boxed_str()),
        };
        let skip_spec = OfflineModelSpec {
            id: "test-sizecheck",
            role: OfflineRole::Stt,
            family: OfflineFamily::Whisper,
            runtime: OfflineRuntimeKind::WhisperCli,
            label: "test",
            label_en: "test",
            badge: "STT",
            badge_en: "STT",
            description: "test",
            description_en: "test",
            recommended: false,
            use_subdir: false,
            is_archive: false,
            archive_marker: "",
            high_ram: false,
            ram_hint: "",
            files: Box::leak(vec![skip_file].into_boxed_slice()),
        };
        download_offline_model_verified(
            &skip_spec,
            &dir,
            EgressPolicy::DeviceOnly,
            true,
            &cancel,
            None,
        )
        .unwrap();

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn verify_extracted_dir_safe_rejects_hardlinks() {
        let dir = std::env::temp_dir().join(format!("weft-offline-hlink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("llama-server"), b"bin").unwrap();
        fs::hard_link(dir.join("llama-server"), dir.join("alias")).unwrap();

        let err = verify_extracted_dir_safe(&dir).unwrap_err();
        assert!(err.contains("hardlink"), "unexpected error: {err}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resumable_https_download_rejects_untrusted_ca_and_accepts_bundle() {
        use crate::platform::model_download::tls_test_support::{
            agent_with_client_config, make_test_ca, spawn_https_once, unique_temp_dir,
        };

        let dir = unique_temp_dir("weft-offline-tls");
        let ca = make_test_ca();
        let payload: Vec<u8> = (0..8_192u32).map(|i| (i * 17 % 251) as u8).collect();
        let sha = hex_sha256(&payload);
        let cancel = AtomicBool::new(false);

        // 1) 미신뢰 자체 서명 CA는 거부되고 TLS 안내 문구를 포함한다.
        let url_untrusted = spawn_https_once(&ca, None, payload.clone());
        let file_untrusted = OfflineFileSpec {
            name: "untrusted.gguf",
            url: Box::leak(url_untrusted.into_boxed_str()),
            size: payload.len() as u64,
            sha256: Box::leak(sha.clone().into_boxed_str()),
        };
        let untrusted =
            agent_with_client_config(tls::rustls_client_config_with_bundles(&[]).unwrap());
        let err = fetch_file_resumable_with_agent(
            &file_untrusted,
            &dir,
            &cancel,
            0,
            file_untrusted.size,
            None,
            Some(&untrusted),
        )
        .unwrap_err();
        assert!(
            tls::is_tls_certificate_error(&err) && err.contains("WEFT_CA_BUNDLE"),
            "expected annotated TLS certificate error, got: {err}"
        );
        assert!(!dir.join("untrusted.gguf").exists());

        // 2) 사설 CA 번들 주입 시 Range 이어받기(206)와 SHA-256 검증까지 성공한다.
        let url_trusted = spawn_https_once(&ca, None, payload.clone());
        let file_trusted = OfflineFileSpec {
            name: "trusted.gguf",
            url: Box::leak(url_trusted.into_boxed_str()),
            size: payload.len() as u64,
            sha256: Box::leak(sha.into_boxed_str()),
        };
        fs::write(dir.join("trusted.gguf.part"), &payload[..3_000]).unwrap();
        let trusted = agent_with_client_config(
            tls::rustls_client_config_with_bundles(&[(
                tls::ENV_WEFT_CA_BUNDLE,
                ca.ca_cert_pem.clone(),
            )])
            .unwrap(),
        );
        fetch_file_resumable_with_agent(
            &file_trusted,
            &dir,
            &cancel,
            0,
            file_trusted.size,
            None,
            Some(&trusted),
        )
        .unwrap();
        assert_eq!(fs::read(dir.join("trusted.gguf")).unwrap(), payload);
        assert!(!dir.join("trusted.gguf.part").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
