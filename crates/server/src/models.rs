//! 내려받는 파일 목록과 내려받기. 주소와 해시의 출처는 docs/13-model-selection.md §7.1·§7.2·§13이다.

use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use weft_core::{backend::Cancel, settings::DIARIZATION_EMBEDDING_TITANET};

use crate::{acp, config::hex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Stt,
    Llm,
}

/// 모델 화면의 3대 유형 그룹(+ 런타임 보조 그룹).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelGroup {
    Stt,
    Llm,
    Diarization,
    #[default]
    Runtime,
}

/// 모델이 사용하는 로컬 실행 런타임 종류.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    #[default]
    LlamaServer,
    WhisperCli,
    SherpaOnnx,
    TinyAsr,
    Acp,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Extract {
    #[default]
    None,
    /// `.gz` 단일 파일을 같은 폴더에 압축 해제하고 원본 `.gz`를 지운다.
    Gzip,
    /// `.tar.bz2` 모델 아카이브를 `models/<subdir>/`에 푼다.
    TarBz2Model,
    /// `.tar.gz` llama.cpp 런타임을 `runtime/<id>/`에 푼다.
    TarGzRuntime,
    /// `.tar.bz2` sherpa-onnx 런타임을 `runtime/<id>/`에 푼다.
    TarBz2Runtime,
}

pub struct RemoteFile<'a> {
    pub name: &'a str,
    pub url: &'a str,
    pub size: u64,
    pub sha256: &'a str,
}

pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    /// 모델 군 이름(`TinyASR`, `SenseVoice`, `Gemma`, `Qwen`, `Hy-MT`, `화자 분할` 등).
    pub family: &'static str,
    /// 고를 때 볼 짧은 설명.
    pub note: &'static str,
    /// 전사/요약 슬롯 역할. 런타임과 공용 화자 구분은 `None`.
    pub role: Option<Role>,
    /// UI 그룹핑(`Stt` / `Llm` / `Diarization` / `Runtime`).
    pub group: ModelGroup,
    pub runtime_kind: RuntimeKind,
    /// 종속 설정 편집 패널 키(`tinyasr`, `sense_voice`, `cohere`, `qwen_asr`, `whisper`, `nemotron`, `llm`, `diarization`).
    pub option_key: Option<&'static str>,
    /// `models/` 하위 디렉터리. 빈 문자열이면 기존 평면 경로(`models/<name>`)를 유지한다.
    pub subdir: &'static str,
    pub extract: Extract,
    /// `TarBz2Model` 압축 해제 후 설치 완료를 확인할 파일명 목록.
    pub installed_markers: &'static [&'static str],
    /// 비어 있으면 내려받지 않고 에이전트([`acp`])에 맡긴다.
    pub files: &'static [RemoteFile<'static>],
}

#[cfg(target_os = "macos")]
pub const RUNTIME: &str = "llama.cpp-b13678";
#[cfg(not(target_os = "macos"))]
pub const RUNTIME: &str = "llama.cpp-b13678-cuda-13.5";

#[cfg(target_os = "macos")]
pub const SHERPA_RUNTIME: &str = "sherpa-onnx-v2.0.4-macos-arm64";
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
pub const SHERPA_RUNTIME: &str = "sherpa-onnx-v2.0.4-linux-arm64";
#[cfg(not(any(target_os = "macos", all(target_os = "linux", target_arch = "aarch64"))))]
pub const SHERPA_RUNTIME: &str = "sherpa-onnx-v2.0.4-linux-x64";

pub const TINYASR_MODEL_ID: &str = weft_core::backend::tinyasr::MODEL_ID;
pub const SENSEVOICE_SMALL_ID: &str = "sensevoice-small-int8";
pub const COHERE_2B_ID: &str = "cohere-transcribe-2.0-q8";
pub const QWEN3_ASR_1_7B_ID: &str = "qwen3-asr-1.7b-q8";
pub const QWEN3_ASR_0_6B_ID: &str = "qwen3-asr-0.6b-q8";
pub const WHISPER_TURBO_ID: &str = "whisper-large-v3-turbo-q8";
pub const WHISPER_SMALL_ID: &str = "whisper-small-q8";
pub const NEMOTRON_560MS_ID: &str = "nemotron-3.5-streaming-560ms";

pub const PYANNOTE_ID: &str = "pyannote-segmentation-3.0";
pub const CAMPPLUS_ID: &str = "speaker-embedding-campplus";
pub const TITANET_LARGE_ID: &str = "speaker-embedding-titanet-large";

pub const WHISPER_CLI_ENV: &str = "WEFT_WHISPER_CLI";

const NEMOTRON_MARKERS: &[&str] = &[
    "encoder.int8.onnx",
    "decoder.int8.onnx",
    "joiner.int8.onnx",
    "tokens.txt",
];

pub static CATALOG: &[Model] = &[
    // --- 전사 모델 (STT: 6대 군) ------------------------------------------------
    Model {
        id: TINYASR_MODEL_ID,
        name: "Telegram TinyASR (ko/en/ja/zh)",
        family: "TinyASR",
        note: "코어 내장 순수 Rust 초경량·실시간 전사 (한·영·일·중 4팩 + TinyLID + Silero VAD, Apache-2.0)",
        role: Some(Role::Stt),
        group: ModelGroup::Stt,
        runtime_kind: RuntimeKind::TinyAsr,
        option_key: Some("tinyasr"),
        subdir: "tinyasr",
        extract: Extract::Gzip,
        installed_markers: &[],
        files: &[
            RemoteFile {
                name: "ko.tzf.gz",
                url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/ko.tzf.gz",
                size: 37_771_646,
                sha256: "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0",
            },
            RemoteFile {
                name: "en-ru-uk.tzf.gz",
                url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/en-ru-uk.tzf.gz",
                size: 33_400_935,
                sha256: "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
            },
            RemoteFile {
                name: "ja.tzf.gz",
                url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/ja.tzf.gz",
                size: 38_764_152,
                sha256: "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7",
            },
            RemoteFile {
                name: "zh.tzf.gz",
                url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/zh.tzf.gz",
                size: 37_248_428,
                sha256: "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59",
            },
            RemoteFile {
                name: "tinylid.bin.gz",
                url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/tinylid.bin.gz",
                size: 3_877_996,
                sha256: "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876",
            },
            RemoteFile {
                name: "silero_vad.onnx.gz",
                url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/silero_vad.onnx.gz",
                size: 1_936_861,
                sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
            },
        ],
    },
    Model {
        id: SENSEVOICE_SMALL_ID,
        name: "SenseVoice Small (int8)",
        family: "SenseVoice",
        note: "다국어 고속 발화 전사 (sherpa-onnx v2.0.4, FunASR 모델 라이선스)",
        role: Some(Role::Stt),
        group: ModelGroup::Stt,
        runtime_kind: RuntimeKind::SherpaOnnx,
        option_key: Some("sense_voice"),
        subdir: "sensevoice-small",
        extract: Extract::None,
        installed_markers: &[],
        files: &[
            RemoteFile {
                name: "model.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07/model.int8.onnx",
                size: 239_233_841,
                sha256: "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51",
            },
            RemoteFile {
                name: "tokens.txt",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07/tokens.txt",
                size: 315_894,
                sha256: "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc",
            },
        ],
    },
    Model {
        id: COHERE_2B_ID,
        name: "Cohere Transcribe 2",
        family: "Cohere Transcribe",
        note: "기본 (2B Q8 GGUF, llama-server, Apache-2.0)",
        role: Some(Role::Stt),
        group: ModelGroup::Stt,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: Some("cohere"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[
            RemoteFile {
                name: "cohere-transcribe-2.0-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/cohere-transcribe-2.0-GGUF/resolve/b26fe47af11efd31155c56ae45299a56840fcfb8/cohere-transcribe-2.0-Q8_0.gguf",
                size: 160_930_880,
                sha256: "5f116bff673ecc27741874ee67d1a21e81afac19ea6bdf0444a49d91dbf1077b",
            },
            RemoteFile {
                name: "mmproj-cohere-transcribe-2.0-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/cohere-transcribe-2.0-GGUF/resolve/b26fe47af11efd31155c56ae45299a56840fcfb8/mmproj-cohere-transcribe-2.0-Q8_0.gguf",
                size: 2_105_130_240,
                sha256: "0e454afa0be67a1bd0b9bd9ee04ddd3edaec613a0ba709d0ef9b067000b94a7a",
            },
        ],
    },
    Model {
        id: QWEN3_ASR_1_7B_ID,
        name: "Qwen3-ASR 1.7B (Q8)",
        family: "Qwen3-ASR",
        note: "다국어 오프라인 전사 (llama-server, 추정 RAM ~3.2 GB, Apache-2.0)",
        role: Some(Role::Stt),
        group: ModelGroup::Stt,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: Some("qwen_asr"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[
            RemoteFile {
                name: "Qwen3-ASR-1.7B-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/3b2c29585c2180452ccb14d3b6b58127f352400d/Qwen3-ASR-1.7B-Q8_0.gguf",
                size: 2_165_035_232,
                sha256: "cd5f5ce9d7c9c03ff47d54d7f2726e63a39e61e3001640c5d08b6e4d3aed1e6d",
            },
            RemoteFile {
                name: "mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/3b2c29585c2180452ccb14d3b6b58127f352400d/mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
                size: 355_709_376,
                sha256: "24eaf9a96fa94fe36ed0c1de68d44cccdb3f2229ee614e5b1b5bab951bc37883",
            },
        ],
    },
    Model {
        id: QWEN3_ASR_0_6B_ID,
        name: "Qwen3-ASR 0.6B (Q8)",
        family: "Qwen3-ASR",
        note: "경량 Qwen3-ASR 오프라인 전사 (llama-server, 추정 RAM ~1.4 GB, Apache-2.0)",
        role: Some(Role::Stt),
        group: ModelGroup::Stt,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: Some("qwen_asr"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[
            RemoteFile {
                name: "Qwen3-ASR-0.6B-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/b98bf4381df3b400b929dcaff0dc83b6dafe221b/Qwen3-ASR-0.6B-Q8_0.gguf",
                size: 804_749_536,
                sha256: "05c9e10cecb37f6fc0cac0e786195dba82f12c15021f0b8a09473dbf3b6f090d",
            },
            RemoteFile {
                name: "mmproj-Qwen3-ASR-0.6B-Q8_0.gguf",
                url: "https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/b98bf4381df3b400b929dcaff0dc83b6dafe221b/mmproj-Qwen3-ASR-0.6B-Q8_0.gguf",
                size: 214_392_544,
                sha256: "3b5e371a03e7d14bc1b5a66f38ff3c5eec3a99b3f96deb72b3814da9adafb16d",
            },
        ],
    },
    Model {
        id: WHISPER_TURBO_ID,
        name: "Whisper large-v3-turbo (Q8)",
        family: "Whisper",
        note: "whisper-cli 외부 실행 대안 (MIT)",
        role: Some(Role::Stt),
        group: ModelGroup::Stt,
        runtime_kind: RuntimeKind::WhisperCli,
        option_key: Some("whisper"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "ggml-large-v3-turbo-q8_0.bin",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q8_0.bin",
            size: 874_188_075,
            sha256: "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1",
        }],
    },
    Model {
        id: WHISPER_SMALL_ID,
        name: "Whisper small (Q8)",
        family: "Whisper",
        note: "경량 whisper-cli 대안 (추정 RAM ~550 MB, MIT)",
        role: Some(Role::Stt),
        group: ModelGroup::Stt,
        runtime_kind: RuntimeKind::WhisperCli,
        option_key: Some("whisper"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "ggml-small-q8_0.bin",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q8_0.bin",
            size: 264_464_607,
            sha256: "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f",
        }],
    },
    Model {
        id: NEMOTRON_560MS_ID,
        name: "Nemotron 3.5 Streaming (560ms)",
        family: "Nemotron",
        note: "캐시 인식 스트리밍 전사 (sherpa-onnx v2.0.4, OpenMDW-1.1)",
        role: Some(Role::Stt),
        group: ModelGroup::Stt,
        runtime_kind: RuntimeKind::SherpaOnnx,
        option_key: Some("nemotron"),
        subdir: "nemotron-3.5-560ms",
        extract: Extract::TarBz2Model,
        installed_markers: NEMOTRON_MARKERS,
        files: &[RemoteFile {
            name: "sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11.tar.bz2",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11.tar.bz2",
            size: 475_271_763,
            sha256: "c6bf5e0df765f9d5b43bc9e0536d4b4b3e7d40bdf5ecf13e45f134c51c05ae3a",
        }],
    },
    // --- 추론 · 번역 모델 (LLM: 3대 군 + ACP) -----------------------------------
    Model {
        id: "gemma-4-26b-a4b-qat-q4",
        name: "Gemma 4 26B-A4B",
        family: "Gemma",
        note: "글이 이 컴퓨터 밖으로 나가지 않습니다 (MoE QAT Q4, Apache-2.0)",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: Some("llm"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "gemma-4-26B_q4_0-it.gguf",
            url: "https://huggingface.co/google/gemma-4-26B-A4B-it-qat-q4_0-gguf/resolve/d1c082be9cf3c8a514acf63b8761f4b41935842e/gemma-4-26B_q4_0-it.gguf",
            size: 14_439_363_584,
            sha256: "3eca3b8f6d7baf218a7dd6bba5fb59a56ee25fe2d567b6f5f589b4f697eca51d",
        }],
    },
    Model {
        id: "gemma-4-12b-qat-q4",
        name: "Gemma 4 12B",
        family: "Gemma",
        note: "글이 이 컴퓨터 밖으로 나가지 않습니다. 메모리가 모자랄 때 씁니다 (Apache-2.0)",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: Some("llm"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "gemma-4-12b-it-qat-q4_0.gguf",
            url: "https://huggingface.co/google/gemma-4-12B-it-qat-q4_0-gguf/resolve/29d097773436b69ff9feafd636ab4cf873786537/gemma-4-12b-it-qat-q4_0.gguf",
            size: 6_975_879_296,
            sha256: "93567e57a8fe10b23569b9d9ec38cd005deedf71e29477c421a4b83f418a538b",
        }],
    },
    Model {
        id: "qwen3-4b-q4_k_m",
        name: "Qwen3 4B (Q4_K_M)",
        family: "Qwen",
        note: "로컬 요약·추론 (추정 RAM ~3.4 GB, 사고 모드 끄기 지원, Apache-2.0)",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: Some("llm"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "Qwen3-4B-Q4_K_M.gguf",
            url: "https://huggingface.co/Qwen/Qwen3-4B-GGUF/resolve/bc640142c66e1fdd12af0bd68f40445458f3869b/Qwen3-4B-Q4_K_M.gguf",
            size: 2_497_280_256,
            sha256: "7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5",
        }],
    },
    Model {
        id: "qwen3-8b-q4_k_m",
        name: "Qwen3 8B (Q4_K_M)",
        family: "Qwen",
        note: "로컬 요약·추론 (추정 RAM ~6.2 GB, 사고 모드 끄기 지원, Apache-2.0)",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: Some("llm"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "Qwen3-8B-Q4_K_M.gguf",
            url: "https://huggingface.co/Qwen/Qwen3-8B-GGUF/resolve/7c41481f57cb95916b40956ab2f0b139b296d974/Qwen3-8B-Q4_K_M.gguf",
            size: 5_027_783_488,
            sha256: "d98cdcbd03e17ce47681435b5150e34c1417f50b5c0019dd560e4882c5745785",
        }],
    },
    Model {
        id: "qwen3-14b-q4_k_m",
        name: "Qwen3 14B (Q4_K_M)",
        family: "Qwen",
        note: "고정밀 로컬 요약·추론 (추정 RAM ~10.8 GB, 사고 모드 끄기 지원, Apache-2.0)",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: Some("llm"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "Qwen3-14B-Q4_K_M.gguf",
            url: "https://huggingface.co/unsloth/Qwen3-14B-GGUF/resolve/a04a82c4739b3ef5fa6da7d10261db2c67dd1985/Qwen3-14B-Q4_K_M.gguf",
            size: 9_001_753_984,
            sha256: "5eaa0870bd81ed3b58a630a271234cfa604e43ffb3a19cd68e54a80dd9d52a66",
        }],
    },
    Model {
        id: "qwen3.5-4b-q4_k_m",
        name: "Qwen3.5 4B (Q4_K_M)",
        family: "Qwen",
        note: "최신 경량 로컬 요약·추론 (추정 RAM ~3.6 GB, Apache-2.0)",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: Some("llm"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "Qwen3.5-4B-Q4_K_M.gguf",
            url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/Qwen3.5-4B-Q4_K_M.gguf",
            size: 2_740_937_888,
            sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
        }],
    },
    Model {
        id: "qwen3.5-9b-q4_k_m",
        name: "Qwen3.5 9B (Q4_K_M)",
        family: "Qwen",
        note: "최신 중형 로컬 요약·추론 (추정 RAM ~7.0 GB, Apache-2.0)",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: Some("llm"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "Qwen3.5-9B-Q4_K_M.gguf",
            url: "https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/Qwen3.5-9B-Q4_K_M.gguf",
            size: 5_680_522_464,
            sha256: "03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8",
        }],
    },
    Model {
        id: "hy-mt3-1.8b-q4_k_m",
        name: "Hy-MT3 1.8B (Q4_K_M)",
        family: "Hy-MT",
        note: "초경량 번역·다국어 보조 (추정 RAM ~1.9 GB, Apache-2.0)",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: Some("llm"),
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "Hy-MT3-1.8B-Q4_K_M.gguf",
            url: "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/02969629feae5b30a9c084179517a5de188f8862/Hy-MT3-1.8B-Q4_K_M.gguf",
            size: 1_348_432_160,
            sha256: "bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942",
        }],
    },
    Model {
        id: "claude-haiku",
        name: "Claude Haiku",
        family: "ACP",
        note: "이 컴퓨터의 Claude Code에 맡깁니다. 글을 Anthropic으로 보냅니다",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::Acp,
        option_key: None,
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[],
    },
    Model {
        id: "claude-sonnet",
        name: "Claude Sonnet",
        family: "ACP",
        note: "이 컴퓨터의 Claude Code에 맡깁니다. 글을 Anthropic으로 보냅니다",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::Acp,
        option_key: None,
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[],
    },
    Model {
        id: "codex",
        name: "OpenAI GPT-6 Luna",
        family: "ACP",
        note: "이 컴퓨터의 Codex에 맡깁니다. 글을 OpenAI로 보냅니다",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::Acp,
        option_key: None,
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[],
    },
    Model {
        id: "antigravity",
        name: "Gemini Helium",
        family: "ACP",
        note: "이 컴퓨터의 Antigravity에 맡깁니다. 글을 Google로 보냅니다",
        role: Some(Role::Llm),
        group: ModelGroup::Llm,
        runtime_kind: RuntimeKind::Acp,
        option_key: None,
        subdir: "",
        extract: Extract::None,
        installed_markers: &[],
        files: &[],
    },
    // --- 공용 화자 구분 모델 (Diarization) --------------------------------------
    Model {
        id: PYANNOTE_ID,
        name: "pyannote-segmentation-3.0",
        family: "화자 분할",
        note: "모든 온디바이스 STT 공용 화자 분할 모델 (sherpa-onnx v2.0.4 필요, MIT)",
        role: None,
        group: ModelGroup::Diarization,
        runtime_kind: RuntimeKind::SherpaOnnx,
        option_key: Some("diarization"),
        subdir: "pyannote-segmentation-3.0",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "model.int8.onnx",
            url: "https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0/resolve/9403a6902bb58e3d5ae8c7e77c3422de279db2e0/model.int8.onnx",
            size: 1_540_506,
            sha256: "d582f4b4c6b48205de7e0643c57df0df5615a3c176189be3fc461e9d18827b5d",
        }],
    },
    Model {
        id: CAMPPLUS_ID,
        name: "3D-Speaker CAM++ (기본)",
        family: "화자 임베딩",
        note: "경량 기본 화자 임베딩 (추정 RAM ~180 MB, Apache-2.0)",
        role: None,
        group: ModelGroup::Diarization,
        runtime_kind: RuntimeKind::SherpaOnnx,
        option_key: None,
        subdir: "diarization",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
            size: 28_281_165,
            sha256: "53cab20ba8f2eb2f6e2d89ecc18e88ef3222169b61b4419cbc13666744a4574b",
        }],
    },
    Model {
        id: TITANET_LARGE_ID,
        name: "NeMo TitaNet Large (고정밀)",
        family: "화자 임베딩",
        note: "고정밀 화자 임베딩 대안 (추정 RAM ~350 MB, CC-BY-4.0)",
        role: None,
        group: ModelGroup::Diarization,
        runtime_kind: RuntimeKind::SherpaOnnx,
        option_key: None,
        subdir: "diarization",
        extract: Extract::None,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "nemo_en_titanet_large.onnx",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/nemo_en_titanet_large.onnx",
            size: 101_405_493,
            sha256: "d51abcf31717ef28162f26acb9d44dd4127c3d44c9b8624f699f3425daca8e77",
        }],
    },
    // --- 실행 프로그램 (런타임) -------------------------------------------------
    #[cfg(target_os = "macos")]
    Model {
        id: RUNTIME,
        name: "llama.cpp b13678",
        family: "런타임",
        note: "이 컴퓨터에서 GGUF 모델을 돌리는 프로그램. 내려받는 모델에 필요합니다",
        role: None,
        group: ModelGroup::Runtime,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: None,
        subdir: "",
        extract: Extract::TarGzRuntime,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "llama-b13678-bin-macos-arm64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-macos-arm64.tar.gz",
            size: 17_906_539,
            sha256: "5c14ab308d839fd1ae14aa9a81704d376faac7eb34a2a1b7e2a4e79b928332c0",
        }],
    },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    Model {
        id: "llama.cpp-b13678-cuda-13.5",
        name: "llama.cpp b13678 (CUDA 13.5)",
        family: "런타임",
        note: "NVIDIA GPU용 (드라이버 CUDA 13.5 이상). 내려받는 모델에 필요합니다",
        role: None,
        group: ModelGroup::Runtime,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: None,
        subdir: "",
        extract: Extract::TarGzRuntime,
        installed_markers: &[],
        files: &[
            RemoteFile {
                name: "llama-b13678-bin-ubuntu-cuda-13.5-x64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-cuda-13.5-x64.tar.gz",
                size: 239_080_738,
                sha256: "275a0d459a6e61d3241ce6fa173b57aecd1e51ed94c7f949192011d9be1562e1",
            },
            RemoteFile {
                name: "cudart-llama-b13678-bin-ubuntu-cuda-13.5-x64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/cudart-llama-b13678-bin-ubuntu-cuda-13.5-x64.tar.gz",
                size: 444_080_170,
                sha256: "14c06bd8be8966d059a74d9f9a841de2d20d89b8d8a4f15c37a356818190214d",
            },
        ],
    },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    Model {
        id: "llama.cpp-b13678-cuda-12.8",
        name: "llama.cpp b13678 (CUDA 12.8)",
        family: "런타임",
        note: "NVIDIA GPU용 (드라이버 CUDA 12.8 이상). 내려받는 모델에 필요합니다",
        role: None,
        group: ModelGroup::Runtime,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: None,
        subdir: "",
        extract: Extract::TarGzRuntime,
        installed_markers: &[],
        files: &[
            RemoteFile {
                name: "llama-b13678-bin-ubuntu-cuda-12.8-x64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-cuda-12.8-x64.tar.gz",
                size: 255_020_723,
                sha256: "acfbe9ca73460c745743c13c8198fde579be4a53fcda75280e1f81b747de52a9",
            },
            RemoteFile {
                name: "cudart-llama-b13678-bin-ubuntu-cuda-12.8-x64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/cudart-llama-b13678-bin-ubuntu-cuda-12.8-x64.tar.gz",
                size: 594_379_589,
                sha256: "9d0f275d7e84fb08d458937f2c365a01836c5335de4173eff15d2312a510f41e",
            },
        ],
    },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    Model {
        id: "llama.cpp-b13678-vulkan",
        name: "llama.cpp b13678 (Vulkan)",
        family: "런타임",
        note: "AMD·Intel·NVIDIA GPU용. 내려받는 모델에 필요합니다",
        role: None,
        group: ModelGroup::Runtime,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: None,
        subdir: "",
        extract: Extract::TarGzRuntime,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "llama-b13678-bin-ubuntu-vulkan-x64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-vulkan-x64.tar.gz",
            size: 29_505_234,
            sha256: "d1caeddb217eef49d30442334af04de4fafbb40440ec94963c6e2779c47d8125",
        }],
    },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    Model {
        id: "llama.cpp-b13678-cpu",
        name: "llama.cpp b13678 (CPU)",
        family: "런타임",
        note: "GPU 없이 CPU로 돌립니다. 내려받는 모델에 필요합니다",
        role: None,
        group: ModelGroup::Runtime,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: None,
        subdir: "",
        extract: Extract::TarGzRuntime,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "llama-b13678-bin-ubuntu-x64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-x64.tar.gz",
            size: 24_821_060,
            sha256: "8b2d4ac1c4d03bf7b31e847bc091919c155cc63f5ec5f1d0d744651b6c680316",
        }],
    },
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    Model {
        id: "llama.cpp-b13678-cuda-13.5",
        name: "llama.cpp b13678 (CUDA 13.5)",
        family: "런타임",
        note: "NVIDIA GPU용 (드라이버 CUDA 13.5 이상). 내려받는 모델에 필요합니다",
        role: None,
        group: ModelGroup::Runtime,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: None,
        subdir: "",
        extract: Extract::TarGzRuntime,
        installed_markers: &[],
        files: &[
            RemoteFile {
                name: "llama-b13678-bin-ubuntu-cuda-13.5-arm64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-cuda-13.5-arm64.tar.gz",
                size: 234_121_104,
                sha256: "caf7d8116ebb8d40a534cacb3dd0e2184901239a57bc1c3dd94a16593eb23197",
            },
            RemoteFile {
                name: "cudart-llama-b13678-bin-ubuntu-cuda-13.5-arm64.tar.gz",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/cudart-llama-b13678-bin-ubuntu-cuda-13.5-arm64.tar.gz",
                size: 559_873_894,
                sha256: "2ed2cab18b0ce79dd93223b9e881e3225b3044bf53f8774f63d60f3a34698f15",
            },
        ],
    },
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    Model {
        id: "llama.cpp-b13678-vulkan",
        name: "llama.cpp b13678 (Vulkan)",
        family: "런타임",
        note: "GPU용 (Vulkan). 내려받는 모델에 필요합니다",
        role: None,
        group: ModelGroup::Runtime,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: None,
        subdir: "",
        extract: Extract::TarGzRuntime,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "llama-b13678-bin-ubuntu-vulkan-arm64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-vulkan-arm64.tar.gz",
            size: 24_939_198,
            sha256: "5a99a380ac1d01a4f54c650a0667c6e6dfe9d2911f83a029d2a9ce7b0220fbd6",
        }],
    },
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    Model {
        id: "llama.cpp-b13678-cpu",
        name: "llama.cpp b13678 (CPU)",
        family: "런타임",
        note: "GPU 없이 CPU로 돌립니다. 내려받는 모델에 필요합니다",
        role: None,
        group: ModelGroup::Runtime,
        runtime_kind: RuntimeKind::LlamaServer,
        option_key: None,
        subdir: "",
        extract: Extract::TarGzRuntime,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "llama-b13678-bin-ubuntu-arm64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-arm64.tar.gz",
            size: 20_252_495,
            sha256: "f04a32b42b7b561d39693649dc4280f7bf71db24e29fae363d5093ad43d1fedd",
        }],
    },
    #[cfg(target_os = "macos")]
    Model {
        id: "sherpa-onnx-v2.0.4-macos-arm64",
        name: "sherpa-onnx v2.0.4 (macOS arm64)",
        family: "런타임",
        note: "SenseVoice·Nemotron·공용 화자 구분(pyannote)용 CLI 런타임 (Apache-2.0)",
        role: None,
        group: ModelGroup::Runtime,
        runtime_kind: RuntimeKind::SherpaOnnx,
        option_key: None,
        subdir: "",
        extract: Extract::TarBz2Runtime,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "sherpa-onnx-v2.0.4-osx-arm64-shared-no-tts.tar.bz2",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-osx-arm64-shared-no-tts.tar.bz2",
            size: 30_081_908,
            sha256: "3cc8adbcccd438e6246c830ad27dff1bae7606fe83353a0af513b4c920dda824",
        }],
    },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    Model {
        id: "sherpa-onnx-v2.0.4-linux-x64",
        name: "sherpa-onnx v2.0.4 (Linux x64)",
        family: "런타임",
        note: "SenseVoice·Nemotron·공용 화자 구분(pyannote)용 CLI 런타임 (Apache-2.0)",
        role: None,
        group: ModelGroup::Runtime,
        runtime_kind: RuntimeKind::SherpaOnnx,
        option_key: None,
        subdir: "",
        extract: Extract::TarBz2Runtime,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "sherpa-onnx-v2.0.4-linux-x64-shared-no-tts.tar.bz2",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-linux-x64-shared-no-tts.tar.bz2",
            size: 41_877_951,
            sha256: "cfcec5d93bf52bd3d4653fe766a6cf6018ca2986563a4245617b9353c1eb1327",
        }],
    },
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    Model {
        id: "sherpa-onnx-v2.0.4-linux-arm64",
        name: "sherpa-onnx v2.0.4 (Linux arm64)",
        family: "런타임",
        note: "SenseVoice·Nemotron·공용 화자 구분(pyannote)용 CLI 런타임 (Apache-2.0)",
        role: None,
        group: ModelGroup::Runtime,
        runtime_kind: RuntimeKind::SherpaOnnx,
        option_key: None,
        subdir: "",
        extract: Extract::TarBz2Runtime,
        installed_markers: &[],
        files: &[RemoteFile {
            name: "sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu.tar.bz2",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu.tar.bz2",
            size: 43_867_763,
            sha256: "e17a7c8a8871863f7d6ea5521d33b1ac9700dbf5ee131772834fbe17a1eced4e",
        }],
    },
];

pub fn find(id: &str) -> Option<&'static Model> {
    CATALOG.iter().find(|m| m.id == id)
}

/// 특정 런타임 ID의 `llama-server` 실행 파일 자리.
pub fn runtime_program_for(dir: &Path, id: &str) -> PathBuf {
    dir.join("runtime").join(id).join("llama-server")
}

/// 기본 `llama-server` 실행 파일 자리.
pub fn runtime_program(dir: &Path) -> PathBuf {
    runtime_program_for(dir, RUNTIME)
}

/// 고른 `llama.cpp` 런타임이 설치돼 있으면 먼저 쓰고, 없으면 카탈로그 순서로 설치된 런타임을 고른다.
pub fn active_runtime_id(dir: &Path, preferred: Option<&str>) -> Option<&'static str> {
    let is_llama =
        |m: &&Model| m.group == ModelGroup::Runtime && m.runtime_kind == RuntimeKind::LlamaServer;
    if let Some(id) = preferred
        && let Some(model) = CATALOG.iter().find(|m| is_llama(m) && m.id == id)
        && runtime_program_for(dir, model.id).is_file()
    {
        return Some(model.id);
    }
    CATALOG
        .iter()
        .filter(is_llama)
        .find(|m| runtime_program_for(dir, m.id).is_file())
        .map(|m| m.id)
}

/// 받아 둔 `sherpa-onnx` 런타임 ID를 돌려준다.
pub fn active_sherpa_runtime_id(dir: &Path) -> Option<&'static str> {
    CATALOG
        .iter()
        .filter(|m| m.group == ModelGroup::Runtime && m.runtime_kind == RuntimeKind::SherpaOnnx)
        .find(|m| sherpa_runtime_bin(dir, m.id, "sherpa-onnx-offline").is_some())
        .map(|m| m.id)
}

pub fn sherpa_runtime_bin(dir: &Path, id: &str, name: &str) -> Option<PathBuf> {
    let root = dir.join("runtime").join(id);
    [root.join("bin").join(name), root.join(name)]
        .into_iter()
        .find(|p| p.is_file())
}

/// 받아 둔 `sherpa-onnx` CLI(`sherpa-onnx-offline`, `sherpa-onnx`, `sherpa-onnx-offline-speaker-diarization`) 또는 `PATH`를 찾는다.
pub fn sherpa_bin(dir: &Path, name: &str) -> Option<PathBuf> {
    if let Some(id) = active_sherpa_runtime_id(dir)
        && let Some(bin) = sherpa_runtime_bin(dir, id, name)
    {
        return Some(bin);
    }
    find_in_system_paths(name)
}

/// 받아 둔 런타임이 먼저다. launchd/systemd의 `PATH`는 짧으므로 흔한 설치 자리를 함께 본다.
pub fn llama_server(dir: &Path, preferred: Option<&str>) -> Option<PathBuf> {
    if let Some(id) = active_runtime_id(dir, preferred) {
        return Some(runtime_program_for(dir, id));
    }
    find_in_system_paths("llama-server")
}

/// `WEFT_WHISPER_CLI` → `<dir>/runtime/whisper-cli` → `PATH`·Homebrew 순으로 `whisper-cli`를 찾는다.
pub fn whisper_cli(dir: &Path) -> Option<PathBuf> {
    if let Some(override_bin) = env::var_os(WHISPER_CLI_ENV).filter(|v| !v.is_empty()) {
        let p = PathBuf::from(override_bin);
        if p.is_file() {
            return Some(p);
        }
    }
    let local = dir.join("runtime").join("whisper-cli");
    if local.is_file() {
        return Some(local);
    }
    find_in_system_paths("whisper-cli")
}

fn find_in_system_paths(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = env::home_dir() {
        dirs.push(home.join(".local/bin"));
    }
    dirs.extend([
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        "/usr/bin".into(),
    ]);
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// 머신 전체 공용 모델 저장 디렉터리: `WEFT_MODELS_DIR` → `$XDG_DATA_HOME/weft/models` → `~/.local/share/weft/models`.
pub fn shared_models_dir() -> Option<PathBuf> {
    shared_models_dir_with(
        env::var_os("WEFT_MODELS_DIR").as_deref(),
        env::var_os("XDG_DATA_HOME").as_deref(),
        env::home_dir(),
    )
}

pub(crate) fn shared_models_dir_with(
    override_dir: Option<&std::ffi::OsStr>,
    xdg_data_home: Option<&std::ffi::OsStr>,
    home_dir: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(dir) = override_dir.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    if let Some(xdg) = xdg_data_home.filter(|v| !v.is_empty()) {
        let p = PathBuf::from(xdg);
        if p.is_absolute() {
            return Some(p.join("weft").join("models"));
        }
    }
    home_dir.map(|h| h.join(".local/share/weft/models"))
}

impl RemoteFile<'_> {
    pub fn path(&self, dir: &Path) -> PathBuf {
        dir.join("models").join(self.name)
    }

    pub fn target_name(&self, extract: Extract) -> &str {
        if extract == Extract::Gzip {
            self.name.strip_suffix(".gz").unwrap_or(self.name)
        } else {
            self.name
        }
    }

    /// 서버 전용 `models/`를 먼저 확인하고, 없으면 머신 공용 모델 디렉터리를 참조한다.
    pub fn resolve_path(&self, dir: &Path) -> PathBuf {
        self.resolve_path_with_shared(dir, shared_models_dir().as_deref())
    }

    pub(crate) fn resolve_path_with_shared(&self, dir: &Path, shared: Option<&Path>) -> PathBuf {
        let local = self.path(dir);
        if local.is_file() {
            return local;
        }
        if let Some(shared_dir) = shared {
            let shared_file = shared_dir.join(self.name);
            if shared_file.is_file() {
                return shared_file;
            }
        }
        local
    }
}

pub fn model_dir_for(dir: &Path, model: &Model) -> PathBuf {
    let base = dir.join("models");
    if model.subdir.is_empty() {
        base
    } else {
        base.join(model.subdir)
    }
}

/// 모델별 하위 디렉터리 충돌을 피하면서 서버 전용 `models/` → 공용 모델 디렉터리 순으로 탐색한다.
pub fn resolve_model_file(dir: &Path, model: &Model, file: &RemoteFile) -> PathBuf {
    resolve_model_file_with_shared(dir, model, file, shared_models_dir().as_deref())
}

pub(crate) fn resolve_model_file_with_shared(
    dir: &Path,
    model: &Model,
    file: &RemoteFile,
    shared: Option<&Path>,
) -> PathBuf {
    let target = file.target_name(model.extract);
    let local = model_dir_for(dir, model).join(target);
    if local.is_file() {
        return local;
    }
    if let Some(shared_dir) = shared {
        if !model.subdir.is_empty() {
            let by_subdir = shared_dir.join(model.subdir).join(target);
            if by_subdir.is_file() {
                return by_subdir;
            }
        }
        let by_id = shared_dir.join(model.id).join(target);
        if by_id.is_file() {
            return by_id;
        }
        if model.subdir.is_empty() {
            let flat = shared_dir.join(target);
            if flat.is_file() {
                return flat;
            }
        }
    }
    local
}

/// 설치된 TinyASR 루트(`silero_vad.onnx` + 최소 1개 `.tzf`)를 찾는다.
pub fn tinyasr_root(dir: &Path) -> Option<PathBuf> {
    tinyasr_root_with_shared(dir, shared_models_dir().as_deref())
}

pub(crate) fn tinyasr_root_with_shared(dir: &Path, shared: Option<&Path>) -> Option<PathBuf> {
    let mut candidates = vec![dir.join("models").join("tinyasr"), dir.join("models")];
    if let Some(shared_dir) = shared {
        candidates.push(shared_dir.join("tinyasr"));
        candidates.push(shared_dir.to_path_buf());
    }
    candidates.into_iter().find(|root| has_tinyasr_files(root))
}

fn has_tinyasr_files(root: &Path) -> bool {
    let has_vad = root.join("silero_vad.onnx").is_file()
        || root.join("tinyasr-vad").join("silero_vad.onnx").is_file();
    let has_pack = ["ko.tzf", "en-ru-uk.tzf", "ja.tzf", "zh.tzf"]
        .into_iter()
        .any(|f| root.join(f).is_file())
        || ["tinyasr-ko/ko.tzf", "tinyasr-en/en-ru-uk.tzf"]
            .into_iter()
            .any(|p| root.join(p).is_file());
    has_vad && has_pack
}

/// Nemotron 3.5 Streaming 560ms 압축 해제본의 `(encoder, decoder, joiner, tokens)` 경로를 찾는다.
pub fn resolve_nemotron_files(dir: &Path) -> Option<(PathBuf, PathBuf, PathBuf, PathBuf)> {
    resolve_nemotron_files_with_shared(dir, shared_models_dir().as_deref())
}

pub(crate) fn resolve_nemotron_files_with_shared(
    dir: &Path,
    shared: Option<&Path>,
) -> Option<(PathBuf, PathBuf, PathBuf, PathBuf)> {
    let model = find(NEMOTRON_560MS_ID)?;
    let mut roots = vec![model_dir_for(dir, model)];
    if let Some(shared_dir) = shared {
        roots.push(shared_dir.join(model.subdir));
        roots.push(shared_dir.join(model.id));
    }
    roots.into_iter().find_map(|root| {
        let enc = root.join("encoder.int8.onnx");
        let dec = root.join("decoder.int8.onnx");
        let joi = root.join("joiner.int8.onnx");
        let tok = root.join("tokens.txt");
        (enc.is_file() && dec.is_file() && joi.is_file() && tok.is_file())
            .then_some((enc, dec, joi, tok))
    })
}

/// 공용 화자 구분(`pyannote-segmentation-3.0` + `CAM++` 또는 `NeMo TitaNet Large`) 파일 쌍 경로를 찾는다.
pub fn diarization_paths(dir: &Path, embedding_id: &str) -> Option<(PathBuf, PathBuf)> {
    let pyannote = find(PYANNOTE_ID)?;
    let emb_id = if embedding_id
        .trim()
        .eq_ignore_ascii_case(DIARIZATION_EMBEDDING_TITANET)
    {
        TITANET_LARGE_ID
    } else {
        CAMPPLUS_ID
    };
    let emb = find(emb_id)?;
    let seg_path = resolve_model_file(dir, pyannote, pyannote.files.first()?);
    let emb_path = resolve_model_file(dir, emb, emb.files.first()?);
    (seg_path.is_file() && emb_path.is_file()).then_some((seg_path, emb_path))
}

impl Model {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// 검증이 끝난 파일만 제 이름을 얻으므로 있는지만 본다.
    pub fn installed(&self, dir: &Path) -> bool {
        if let Some(agent) = acp::find(self.id) {
            return agent.is_installed();
        }
        match (self.group, self.runtime_kind) {
            (ModelGroup::Runtime, RuntimeKind::LlamaServer) => {
                runtime_program_for(dir, self.id).is_file()
            }
            (ModelGroup::Runtime, RuntimeKind::SherpaOnnx) => {
                sherpa_runtime_bin(dir, self.id, "sherpa-onnx-offline").is_some()
            }
            _ if self.extract == Extract::TarBz2Model => {
                let roots = model_search_roots(dir, self);
                roots.into_iter().any(|root| {
                    self.installed_markers
                        .iter()
                        .all(|marker| root.join(marker).is_file())
                })
            }
            _ if self.id == TINYASR_MODEL_ID => tinyasr_root(dir).is_some(),
            _ => self
                .files
                .iter()
                .all(|f| resolve_model_file(dir, self, f).is_file()),
        }
    }
}

fn model_search_roots(dir: &Path, model: &Model) -> Vec<PathBuf> {
    let mut roots = vec![model_dir_for(dir, model)];
    if let Some(shared_dir) = shared_models_dir() {
        if !model.subdir.is_empty() {
            roots.push(shared_dir.join(model.subdir));
        }
        roots.push(shared_dir.join(model.id));
    }
    roots
}

// --- 내려받기 -----------------------------------------------------------------

/// 요청 하나의 상한. 멈춘 연결은 이 시간이 지나면 끊고 받은 데서 이어 간다.
const REQUEST_LIMIT: Duration = Duration::from_secs(60);
/// 한 바이트도 못 받은 실패가 이만큼 이어지면 그만둔다.
const MAX_FAILURES: u32 = 5;
/// 받고 나서도 남겨 둘 디스크 공간.
const RESERVE: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub id: String,
    pub done: u64,
    pub total: u64,
    pub active: bool,
    pub detail: String,
}

/// 한 번에 하나만 받는다.
#[derive(Default)]
pub struct Downloads {
    state: Mutex<Option<(Progress, Cancel)>>,
}

impl Downloads {
    pub fn progress(&self) -> Option<Progress> {
        self.state.lock().unwrap().as_ref().map(|s| s.0.clone())
    }

    pub fn cancel(&self) {
        if let Some((_, cancel)) = &*self.state.lock().unwrap() {
            cancel.cancel();
        }
    }

    fn set(&self, change: impl FnOnce(&mut Progress)) {
        if let Some((progress, _)) = &mut *self.state.lock().unwrap() {
            change(progress);
        }
    }

    /// 이미 받는 중이면 `None`.
    pub fn begin(&self, model: &Model) -> Option<Cancel> {
        let mut state = self.state.lock().unwrap();
        if state.as_ref().is_some_and(|s| s.0.active) {
            return None;
        }
        let cancel = Cancel::default();
        let progress = Progress {
            id: model.id.into(),
            done: 0,
            total: model.size(),
            active: true,
            detail: "받는 중".into(),
        };
        *state = Some((progress, cancel.clone()));
        Some(cancel)
    }

    /// 블로킹이다. 다 받고 검증했으면 참.
    pub fn run(&self, model: &Model, dir: &Path, cancel: &Cancel) -> bool {
        log::info!("event=download_started item={}", model.id);
        let result = self.install(model, dir, cancel);
        let detail = match &result {
            Ok(()) => "완료".to_owned(),
            Err(_) if cancel.is_cancelled() => "취소함. 다시 받으면 이어집니다".to_owned(),
            Err(e) => format!("실패: {e}"),
        };
        log::info!(
            "event=download_finished item={} ok={} cancelled={}",
            model.id,
            result.is_ok(),
            cancel.is_cancelled()
        );
        self.set(|p| {
            p.active = false;
            p.detail = detail;
        });
        result.is_ok()
    }

    fn install(&self, model: &Model, dir: &Path, cancel: &Cancel) -> io::Result<()> {
        let dest_dir = model_dir_for(dir, model);
        fs::create_dir_all(&dest_dir)?;
        let mut before = 0;
        let mut downloaded_archives = Vec::new();
        for file in model.files {
            let final_path = resolve_model_file(dir, model, file);
            let archive_path = dest_dir.join(file.name);
            let already = match model.extract {
                Extract::TarGzRuntime | Extract::TarBz2Runtime | Extract::TarBz2Model => {
                    archive_path.is_file()
                }
                Extract::None | Extract::Gzip => final_path.is_file(),
            };
            if !already {
                fetch_to(file, &dest_dir, &archive_path, RESERVE, cancel, |done| {
                    self.set(|p| {
                        p.done = before + done;
                        p.detail = if done < file.size {
                            "받는 중"
                        } else {
                            "검사 중"
                        }
                        .into();
                    });
                })?;
                if model.extract == Extract::Gzip {
                    let target = dest_dir.join(file.target_name(Extract::Gzip));
                    decompress_gzip(&archive_path, &target)?;
                }
            }
            downloaded_archives.push(archive_path);
            before += file.size;
            self.set(|p| p.done = before);
        }
        match model.extract {
            Extract::TarGzRuntime => unpack_runtime(model.id, &downloaded_archives, dir)?,
            Extract::TarBz2Runtime => unpack_sherpa_runtime(model.id, &downloaded_archives, dir)?,
            Extract::TarBz2Model => {
                unpack_tar_bz2_model(&downloaded_archives, &dest_dir, model.installed_markers)?
            }
            Extract::None | Extract::Gzip => {}
        }
        Ok(())
    }
}

/// `.part`에 이어 받고, 크기와 해시가 맞을 때만 `dest` 이름으로 바꾼다.
#[cfg(test)]
fn fetch(
    file: &RemoteFile,
    dir: &Path,
    reserve: u64,
    cancel: &Cancel,
    progress: impl FnMut(u64),
) -> io::Result<()> {
    let models_dir = dir.join("models");
    let dest = file.path(dir);
    fetch_to(file, &models_dir, &dest, reserve, cancel, progress)
}

fn fetch_to(
    file: &RemoteFile,
    models_dir: &Path,
    dest: &Path,
    reserve: u64,
    cancel: &Cancel,
    progress: impl FnMut(u64),
) -> io::Result<()> {
    let agent = download_agent()?;
    fetch_with_agent(&agent, file, models_dir, dest, reserve, cancel, progress)
}

fn download_agent() -> io::Result<ureq::Agent> {
    weft_core::backend::http::try_agent(REQUEST_LIMIT).map_err(|err| {
        let reason = sanitize_tls_reason(&err.to_string());
        log::warn!("event=download_tls_error reason={reason}");
        io::Error::other(format_tls_error(&reason))
    })
}

fn format_tls_error(reason: &str) -> String {
    format!(
        "TLS 인증서 검증 실패: OS 시스템 인증서, 보안 프록시 CA, 또는 WEFT_CA_BUNDLE/SSL_CERT_FILE 환경변수를 확인하세요 ({reason})"
    )
}

/// 로그와 사용자 메시지에 넣기 전 URL·인증 정보·비밀 파라미터·헤더 값·경로를 가리고 길이를 자른다.
fn sanitize_tls_reason(text: &str) -> String {
    weft_core::backend::tls::sanitize_error_reason(text)
}

fn fetch_with_agent(
    agent: &ureq::Agent,
    file: &RemoteFile,
    models_dir: &Path,
    dest: &Path,
    reserve: u64,
    cancel: &Cancel,
    mut progress: impl FnMut(u64),
) -> io::Result<()> {
    fs::create_dir_all(models_dir)?;
    let part = models_dir.join(format!("{}.part", file.name));
    let mut out = OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(&part)?;
    let mut have = out.metadata()?.len();
    if have > file.size {
        out.set_len(0)?;
        have = 0;
    }
    let space = rustix::fs::statvfs(models_dir)?;
    let free = space.f_bavail * space.f_frsize;
    let need = file.size - have + reserve;
    if free < need {
        return Err(io::Error::other(format!(
            "디스크 공간 부족 (필요 {}, 여유 {})",
            gb(need),
            gb(free)
        )));
    }
    let mut failures = 0;
    while have < file.size {
        progress(have);
        match receive_with_agent(agent, file, &mut out, &mut have, cancel, &mut progress) {
            Ok(true) => failures = 0,
            Ok(false) => failures += 1,
            Err(e) => return Err(e),
        }
        cancelled(cancel)?;
        if failures == MAX_FAILURES {
            return Err(io::Error::other(
                "서버에서 받지 못했습니다. 네트워크를 확인하세요",
            ));
        }
        for _ in 0..failures * 10 {
            cancelled(cancel)?;
            thread::sleep(Duration::from_millis(100));
        }
    }
    out.sync_all()?;
    progress(have);
    // 이어 받은 앞부분까지 확인해야 하므로 처음부터 다시 읽는다.
    if sha256(&mut out, cancel)? != file.sha256 {
        fs::remove_file(&part)?;
        return Err(io::Error::other(
            "받은 파일이 원본과 달라 지웠습니다. 다시 받으세요",
        ));
    }
    fs::rename(&part, dest)
}

/// 요청 한 번. 받은 것이 있으면 참. 디스크 오류, TLS 인증서 오류, 다시 해도 소용없는 응답만 오류다.
fn receive_with_agent(
    agent: &ureq::Agent,
    file: &RemoteFile,
    out: &mut File,
    have: &mut u64,
    cancel: &Cancel,
    progress: &mut impl FnMut(u64),
) -> io::Result<bool> {
    let request = agent
        .get(file.url)
        .header("Accept-Encoding", "identity")
        .header("Range", format!("bytes={have}-"));
    let mut response = match request.call() {
        Ok(response) => response,
        Err(err) => {
            let message = err.to_string();
            if weft_core::backend::tls::is_tls_certificate_error(&message) {
                let reason = sanitize_tls_reason(&message);
                log::warn!("event=download_tls_error reason={reason}");
                return Err(io::Error::other(format_tls_error(&reason)));
            }
            return Ok(false);
        }
    };
    match response.status().as_u16() {
        206 => {
            let content_range = response
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok());
            if !weft_core::backend::http::is_valid_content_range_206(
                content_range,
                *have,
                file.size,
            ) {
                let _ = out.set_len(0);
                *have = 0;
                return Err(io::Error::other(
                    "서버가 잘못된 Content-Range를 반환했습니다. 다시 받으세요",
                ));
            }
        }
        // 범위를 무시한 서버는 처음부터 보낸다.
        200 => {
            out.set_len(0)?;
            *have = 0;
        }
        408 | 429 | 500..=599 => return Ok(false),
        status => return Err(io::Error::other(format!("서버가 거부했습니다 ({status})"))),
    }
    let from = *have;
    let mut body = response
        .body_mut()
        .with_config()
        .limit(file.size - from)
        .reader();
    let mut chunk = vec![0; 256 * 1024];
    while *have < file.size && !cancel.is_cancelled() {
        match body.read(&mut chunk) {
            Ok(0) => break,
            Err(err) => {
                let message = err.to_string();
                if weft_core::backend::tls::is_tls_certificate_error(&message) {
                    let reason = sanitize_tls_reason(&message);
                    log::warn!("event=download_tls_error reason={reason}");
                    return Err(io::Error::other(format_tls_error(&reason)));
                }
                break;
            }
            Ok(n) => {
                out.write_all(&chunk[..n])?;
                *have += n as u64;
                progress(*have);
            }
        }
    }
    Ok(*have > from)
}

fn sha256(file: &mut File, cancel: &Cancel) -> io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut hasher = Sha256::new();
    let mut chunk = vec![0; 1024 * 1024];
    loop {
        cancelled(cancel)?;
        match file.read(&mut chunk)? {
            0 => return Ok(hex(&hasher.finalize())),
            n => hasher.update(&chunk[..n]),
        }
    }
}

fn cancelled(cancel: &Cancel) -> io::Result<()> {
    cancel.check().map_err(io::Error::other)
}

fn tar_program() -> &'static str {
    if Path::new("/usr/bin/tar").is_file() {
        "/usr/bin/tar"
    } else {
        "tar"
    }
}

fn gzip_program() -> &'static str {
    if Path::new("/usr/bin/gzip").is_file() {
        "/usr/bin/gzip"
    } else {
        "gzip"
    }
}

fn decompress_gzip(archive: &Path, target: &Path) -> io::Result<()> {
    let parent = target.parent().unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    let output = Command::new(gzip_program())
        .args(["-dc"])
        .arg(archive)
        .stdout(std::process::Stdio::from(temp.as_file().try_clone()?))
        .status()?;
    if !output.success() {
        return Err(io::Error::other("압축(.gz)을 풀지 못했습니다"));
    }
    temp.as_file_mut().sync_all()?;
    temp.persist(target).map_err(|e| e.error)?;
    let _ = fs::remove_file(archive);
    Ok(())
}

fn unpack_runtime(id: &str, archives: &[PathBuf], dir: &Path) -> io::Result<()> {
    let target = dir.join("runtime").join(id);
    fs::create_dir_all(dir.join("runtime"))?;
    let temp = tempfile::tempdir_in(dir.join("runtime"))?;
    for archive in archives {
        let status = Command::new(tar_program())
            .arg("-xzf")
            .arg(archive)
            .args(["--strip-components", "1", "-C"])
            .arg(temp.path())
            .status()?;
        if !status.success() {
            return Err(io::Error::other("압축을 풀지 못했습니다"));
        }
    }
    if !temp.path().join("llama-server").is_file() {
        return Err(io::Error::other("압축을 풀지 못했습니다"));
    }
    if target.exists() {
        fs::remove_dir_all(&target)?;
    }
    fs::rename(temp.keep(), &target)?;
    for archive in archives {
        fs::remove_file(archive)?;
    }
    Ok(())
}

fn unpack_sherpa_runtime(id: &str, archives: &[PathBuf], dir: &Path) -> io::Result<()> {
    let target = dir.join("runtime").join(id);
    fs::create_dir_all(dir.join("runtime"))?;
    let temp = tempfile::tempdir_in(dir.join("runtime"))?;
    for archive in archives {
        let status = Command::new(tar_program())
            .arg("-xjf")
            .arg(archive)
            .args(["--strip-components", "1", "-C"])
            .arg(temp.path())
            .status()?;
        if !status.success() {
            return Err(io::Error::other("sherpa-onnx 압축을 풀지 못했습니다"));
        }
    }
    let has_bin = temp
        .path()
        .join("bin")
        .join("sherpa-onnx-offline")
        .is_file()
        || temp.path().join("sherpa-onnx-offline").is_file();
    if !has_bin {
        return Err(io::Error::other("sherpa-onnx 실행 파일을 찾지 못했습니다"));
    }
    if target.exists() {
        fs::remove_dir_all(&target)?;
    }
    fs::rename(temp.keep(), &target)?;
    for archive in archives {
        fs::remove_file(archive)?;
    }
    Ok(())
}

fn unpack_tar_bz2_model(archives: &[PathBuf], dest_dir: &Path, markers: &[&str]) -> io::Result<()> {
    let parent = dest_dir.parent().unwrap_or(dest_dir);
    fs::create_dir_all(parent)?;
    let temp = tempfile::tempdir_in(parent)?;
    for archive in archives {
        let status = Command::new(tar_program())
            .arg("-xjf")
            .arg(archive)
            .args(["--strip-components", "1", "-C"])
            .arg(temp.path())
            .status()?;
        if !status.success() {
            return Err(io::Error::other("모델 압축을 풀지 못했습니다"));
        }
    }
    if !markers.iter().all(|m| temp.path().join(m).is_file()) {
        return Err(io::Error::other("압축 해제된 모델 파일이 불완전합니다"));
    }
    if dest_dir.exists() {
        fs::remove_dir_all(dest_dir)?;
    }
    fs::rename(temp.keep(), dest_dir)?;
    for archive in archives {
        let _ = fs::remove_file(archive);
    }
    Ok(())
}

pub fn gb(bytes: u64) -> String {
    format!("{:.2} GB", bytes as f64 / 1e9)
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    use super::*;

    /// 받은 `Range`를 기록하고, 한 번에 `limit`바이트까지만 보내고 끊는 서버.
    fn serve(data: Vec<u8>, limit: usize, ranges: bool) -> (String, Arc<Mutex<Vec<usize>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let from = BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|l| !l.is_empty())
                    .find_map(|l| {
                        let l = l.to_lowercase();
                        l.strip_prefix("range: bytes=")?
                            .trim_end_matches('-')
                            .parse::<usize>()
                            .ok()
                    })
                    .unwrap();
                log.lock().unwrap().push(from);
                let (status, extra_hdr, body) = if ranges {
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
                let _ = stream.write_all(&body[..body.len().min(limit)]);
            }
        });
        (url, seen)
    }

    fn setup() -> (tempfile::TempDir, Vec<u8>, String) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("models")).unwrap();
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let hash = hex(&Sha256::digest(&data));
        (dir, data, hash)
    }

    #[test]
    fn resumes_after_a_drop_and_verifies() {
        let (dir, data, sha256) = setup();
        fs::write(dir.path().join("models/m.part"), &data[..300_000]).unwrap();
        let (url, seen) = serve(data.clone(), 400_000, true);
        let file = RemoteFile {
            name: "m",
            url: &url,
            size: data.len() as u64,
            sha256: &sha256,
        };
        fetch(&file, dir.path(), 0, &Cancel::default(), |_| {}).unwrap();
        assert_eq!(fs::read(file.path(dir.path())).unwrap(), data);
        assert_eq!(*seen.lock().unwrap(), [300_000, 700_000]);
        assert!(!dir.path().join("models/m.part").exists());
    }

    #[test]
    fn restarts_when_the_server_ignores_ranges() {
        let (dir, data, sha256) = setup();
        fs::write(dir.path().join("models/m.part"), [9; 10]).unwrap();
        let (url, _) = serve(data.clone(), usize::MAX, false);
        let file = RemoteFile {
            name: "m",
            url: &url,
            size: data.len() as u64,
            sha256: &sha256,
        };
        fetch(&file, dir.path(), 0, &Cancel::default(), |_| {}).unwrap();
        assert_eq!(fs::read(file.path(dir.path())).unwrap(), data);
    }

    #[test]
    fn wrong_hash_never_gets_the_final_name() {
        let (dir, data, _) = setup();
        let (url, _) = serve(data.clone(), usize::MAX, true);
        let file = RemoteFile {
            name: "m",
            url: &url,
            size: data.len() as u64,
            sha256: "00",
        };
        assert!(fetch(&file, dir.path(), 0, &Cancel::default(), |_| {}).is_err());
        assert_eq!(fs::read_dir(dir.path().join("models")).unwrap().count(), 0);
    }

    #[test]
    fn cancel_keeps_the_part_and_full_disk_sends_nothing() {
        let (dir, data, sha256) = setup();
        let (url, seen) = serve(data.clone(), usize::MAX, true);
        let file = RemoteFile {
            name: "m",
            url: &url,
            size: data.len() as u64,
            sha256: &sha256,
        };
        assert!(fetch(&file, dir.path(), u64::MAX / 2, &Cancel::default(), |_| {}).is_err());
        assert!(seen.lock().unwrap().is_empty());

        let cancel = Cancel::default();
        let stop = cancel.clone();
        let result = fetch(&file, dir.path(), 0, &cancel, move |done| {
            if done > 0 {
                stop.cancel();
            }
        });
        assert!(result.is_err());
        assert!(!file.path(dir.path()).exists());
        assert!(
            fs::metadata(dir.path().join("models/m.part"))
                .unwrap()
                .len()
                > 0
        );
    }

    #[test]
    fn catalog_is_well_formed_and_covers_all_families() {
        for model in CATALOG {
            assert!(std::ptr::eq(find(model.id).unwrap(), model));
            for file in model.files {
                assert!(
                    file.url.starts_with("https://") && file.url.ends_with(file.name),
                    "bad url for {}: {}",
                    model.id,
                    file.url
                );
                assert!(file.size > 0, "zero size for {}", file.name);
                assert_eq!(file.sha256.len(), 64, "bad sha len for {}", file.name);
                assert!(
                    file.sha256
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                    "non-lowercase hex sha for {}",
                    file.name
                );
            }
        }
        // 6대 STT 군
        for family in [
            "TinyASR",
            "SenseVoice",
            "Cohere Transcribe",
            "Qwen3-ASR",
            "Whisper",
            "Nemotron",
        ] {
            assert!(
                CATALOG
                    .iter()
                    .any(|m| m.group == ModelGroup::Stt && m.family == family),
                "missing STT family {family}"
            );
        }
        // 3대 LLM 군
        for family in ["Gemma", "Qwen", "Hy-MT"] {
            assert!(
                CATALOG
                    .iter()
                    .any(|m| m.group == ModelGroup::Llm && m.family == family),
                "missing LLM family {family}"
            );
        }
        // 공용 화자 구분 3종 및 sherpa-onnx 런타임
        for id in [PYANNOTE_ID, CAMPPLUS_ID, TITANET_LARGE_ID, SHERPA_RUNTIME] {
            assert!(find(id).is_some(), "missing {id}");
        }
    }

    #[test]
    fn sensevoice_and_pyannote_do_not_collide_in_models_dir() {
        let dir = tempfile::tempdir().unwrap();
        let sv = find(SENSEVOICE_SMALL_ID).unwrap();
        let py = find(PYANNOTE_ID).unwrap();
        let sv_model = resolve_model_file_with_shared(dir.path(), sv, &sv.files[0], None);
        let py_model = resolve_model_file_with_shared(dir.path(), py, &py.files[0], None);
        assert_ne!(sv_model, py_model);
    }

    #[test]
    fn unpack_runtime_merges_multiple_archives_and_prefers_catalog_order() {
        let dir = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let models_dir = dir.path().join("models");
        fs::create_dir_all(&models_dir).unwrap();

        // 두 아카이브(본체 + CUDA 런타임 라이브러리)가 한 폴더로 합쳐지는지 확인한다.
        fs::create_dir_all(src.path().join("llama-b13678")).unwrap();
        fs::write(src.path().join("llama-b13678/llama-server"), "bin").unwrap();
        fs::create_dir_all(src.path().join("cudart-b13678")).unwrap();
        fs::write(src.path().join("cudart-b13678/libcudart.so.13"), "so").unwrap();

        let tar = tar_program();
        let a1 = models_dir.join("llama.tar.gz");
        let a2 = models_dir.join("cudart.tar.gz");
        assert!(
            Command::new(tar)
                .args(["-czf"])
                .arg(&a1)
                .args(["-C"])
                .arg(src.path())
                .arg("llama-b13678")
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new(tar)
                .args(["-czf"])
                .arg(&a2)
                .args(["-C"])
                .arg(src.path())
                .arg("cudart-b13678")
                .status()
                .unwrap()
                .success()
        );

        let runtimes: Vec<_> = CATALOG
            .iter()
            .filter(|m| {
                m.group == ModelGroup::Runtime && m.runtime_kind == RuntimeKind::LlamaServer
            })
            .collect();
        let first = runtimes[0];
        unpack_runtime(first.id, &[a1.clone(), a2.clone()], dir.path()).unwrap();
        assert!(!a1.exists() && !a2.exists());
        assert!(first.installed(dir.path()));
        assert!(
            dir.path()
                .join("runtime")
                .join(first.id)
                .join("libcudart.so.13")
                .is_file()
        );
        assert_eq!(
            llama_server(dir.path(), None),
            Some(runtime_program_for(dir.path(), first.id))
        );
        assert_eq!(active_runtime_id(dir.path(), None), Some(first.id));

        // 다른 런타임이 함께 있어도 기본은 카탈로그 앞쪽이 우선하고, 직접 고르면 그쪽을 쓴다.
        if let Some(second) = runtimes.get(1) {
            let other = runtime_program_for(dir.path(), second.id);
            fs::create_dir_all(other.parent().unwrap()).unwrap();
            fs::write(&other, "bin").unwrap();
            assert!(second.installed(dir.path()));
            assert_eq!(
                llama_server(dir.path(), None),
                Some(runtime_program_for(dir.path(), first.id))
            );
            assert_eq!(
                llama_server(dir.path(), Some(second.id)),
                Some(other.clone())
            );
            assert_eq!(
                active_runtime_id(dir.path(), Some(second.id)),
                Some(second.id)
            );
            fs::remove_dir_all(dir.path().join("runtime").join(first.id)).unwrap();
            assert!(!first.installed(dir.path()));
            assert_eq!(llama_server(dir.path(), None), Some(other));
        }
    }

    #[test]
    fn shared_models_dir_follows_precedence_and_validates_xdg() {
        use std::ffi::OsStr;
        let home = Some(PathBuf::from("/home/alice"));
        assert_eq!(
            shared_models_dir_with(
                Some(OsStr::new("/custom/models")),
                Some(OsStr::new("/xdg")),
                home.clone()
            ),
            Some(PathBuf::from("/custom/models"))
        );
        // 빈 WEFT_MODELS_DIR은 무시하고 절대 경로 XDG_DATA_HOME으로 내려간다.
        assert_eq!(
            shared_models_dir_with(Some(OsStr::new("")), Some(OsStr::new("/xdg")), home.clone()),
            Some(PathBuf::from("/xdg/weft/models"))
        );
        // 상대 경로 XDG_DATA_HOME은 사양상 무시하고 HOME 기본 경로를 쓴다.
        assert_eq!(
            shared_models_dir_with(None, Some(OsStr::new("relative/xdg")), home.clone()),
            Some(PathBuf::from("/home/alice/.local/share/weft/models"))
        );
        assert_eq!(
            shared_models_dir_with(None, Some(OsStr::new("")), home),
            Some(PathBuf::from("/home/alice/.local/share/weft/models"))
        );
        assert_eq!(shared_models_dir_with(None, None, None), None);
    }

    #[test]
    fn resolve_path_uses_shared_models_dir_when_local_missing() {
        let local_dir = tempfile::tempdir().unwrap();
        let shared_dir = tempfile::tempdir().unwrap();
        let file = RemoteFile {
            name: "shared-demo.gguf",
            url: "",
            size: 1,
            sha256: "",
        };
        let target = shared_dir.path().join(file.name);
        fs::write(&target, b"g").unwrap();
        assert_eq!(
            file.resolve_path_with_shared(local_dir.path(), Some(shared_dir.path())),
            target
        );
        let local_file = file.path(local_dir.path());
        fs::create_dir_all(local_file.parent().unwrap()).unwrap();
        fs::write(&local_file, b"l").unwrap();
        assert_eq!(
            file.resolve_path_with_shared(local_dir.path(), Some(shared_dir.path())),
            local_file
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_path_follows_symlink_in_shared_models_dir() {
        let local_dir = tempfile::tempdir().unwrap();
        let shared_dir = tempfile::tempdir().unwrap();
        let legacy_dir = tempfile::tempdir().unwrap();
        let file = RemoteFile {
            name: "cohere-demo.gguf",
            url: "",
            size: 1,
            sha256: "",
        };
        let legacy_file = legacy_dir.path().join(file.name);
        fs::write(&legacy_file, b"legacy").unwrap();
        let link = shared_dir.path().join(file.name);
        std::os::unix::fs::symlink(&legacy_file, &link).unwrap();
        assert_eq!(
            file.resolve_path_with_shared(local_dir.path(), Some(shared_dir.path())),
            link
        );
        assert_eq!(fs::read(&link).unwrap(), b"legacy");
    }

    #[test]
    fn gzip_and_tar_bz2_model_unpack_and_shared_tinyasr_detection() {
        let dir = tempfile::tempdir().unwrap();
        let shared = tempfile::tempdir().unwrap();
        let gz_src = dir.path().join("ko.tzf.gz");
        let status = Command::new("sh")
            .args([
                "-c",
                "printf 'tiny' | gzip -c > \"$1\"",
                "_",
                gz_src.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(status.success());
        let target = dir.path().join("models/tinyasr/ko.tzf");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        decompress_gzip(&gz_src, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"tiny");
        assert!(!gz_src.exists());

        // shared 디렉터리에 TinyASR 파일이 있으면 감지된다.
        let shared_tiny = shared.path().join("tinyasr");
        fs::create_dir_all(&shared_tiny).unwrap();
        fs::write(shared_tiny.join("silero_vad.onnx"), b"v").unwrap();
        fs::write(shared_tiny.join("ko.tzf"), b"k").unwrap();
        let other = tempfile::tempdir().unwrap();
        assert_eq!(
            tinyasr_root_with_shared(other.path(), Some(shared.path())),
            Some(shared_tiny)
        );
    }

    struct ChildGuard(std::process::Child);

    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    struct LocalHttpsServer {
        _dir: tempfile::TempDir,
        _child: ChildGuard,
        ca_cert_pem: PathBuf,
        url: String,
    }

    fn spawn_https_model_server(payload: &[u8]) -> LocalHttpsServer {
        let dir = tempfile::tempdir().unwrap();
        let srv_dir = dir.path().join("srv");
        fs::create_dir_all(&srv_dir).unwrap();
        let ca_key = dir.path().join("ca.key");
        let ca_cert = dir.path().join("ca.pem");
        let srv_key = dir.path().join("srv.key");
        let srv_csr = dir.path().join("srv.csr");
        let srv_cert = dir.path().join("srv.pem");
        let ext = dir.path().join("srv.ext");

        let run = |args: &[&str]| {
            let status = Command::new("openssl")
                .args(args)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .expect("openssl must be installed for TLS tests");
            assert!(status.success(), "openssl failed: {args:?}");
        };

        run(&[
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-keyout",
            ca_key.to_str().unwrap(),
            "-out",
            ca_cert.to_str().unwrap(),
            "-days",
            "2",
            "-subj",
            "/CN=Weft Server Test CA",
        ]);
        run(&[
            "req",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-keyout",
            srv_key.to_str().unwrap(),
            "-out",
            srv_csr.to_str().unwrap(),
            "-subj",
            "/CN=127.0.0.1",
        ]);
        fs::write(
            &ext,
            "basicConstraints=CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1,DNS:localhost\n",
        )
        .unwrap();
        run(&[
            "x509",
            "-req",
            "-in",
            srv_csr.to_str().unwrap(),
            "-CA",
            ca_cert.to_str().unwrap(),
            "-CAkey",
            ca_key.to_str().unwrap(),
            "-CAcreateserial",
            "-out",
            srv_cert.to_str().unwrap(),
            "-days",
            "2",
            "-extfile",
            ext.to_str().unwrap(),
        ]);

        let mut response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        )
        .into_bytes();
        response.extend_from_slice(payload);
        fs::write(srv_dir.join("m"), response).unwrap();

        let port = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let child = Command::new("openssl")
            .current_dir(&srv_dir)
            .args([
                "s_server",
                "-accept",
                &format!("127.0.0.1:{port}"),
                "-cert",
                srv_cert.to_str().unwrap(),
                "-key",
                srv_key.to_str().unwrap(),
                "-HTTP",
                "-quiet",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("openssl s_server must start");
        let child = ChildGuard(child);

        let addr = format!("127.0.0.1:{port}");
        let mut ready = false;
        for _ in 0..50 {
            if std::net::TcpStream::connect(&addr).is_ok() {
                ready = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(ready, "openssl s_server did not start listening on {addr}");

        LocalHttpsServer {
            _dir: dir,
            _child: child,
            ca_cert_pem: ca_cert,
            url: format!("https://{addr}/m"),
        }
    }

    #[test]
    fn untrusted_ca_fails_immediately_without_retries_and_bundle_downloads_successfully() {
        let (dir, data, sha256) = setup();
        let server = spawn_https_model_server(&data);
        let file = RemoteFile {
            name: "m",
            url: &server.url,
            size: data.len() as u64,
            sha256: &sha256,
        };
        let models_dir = dir.path().join("models");
        let dest = file.path(dir.path());

        // 1) 미신뢰 자체 서명 CA -> 4회 재시도 백오프(10초) 없이 즉시 TLS 인증서 오류로 실패한다.
        let base_cfg = ureq::config::Config::builder()
            .http_status_as_error(false)
            .build();
        let untrusted_agent = weft_core::backend::tls::build_ureq_agent(
            base_cfg.clone(),
            weft_core::backend::tls::rustls_client_config_with_bundles(&[]).unwrap(),
        );
        let started = std::time::Instant::now();
        let err = fetch_with_agent(
            &untrusted_agent,
            &file,
            &models_dir,
            &dest,
            0,
            &Cancel::default(),
            |_| {},
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "expected immediate failure without retries, took {:?}",
            started.elapsed()
        );
        assert!(
            msg.contains("TLS 인증서 검증 실패") && msg.contains("WEFT_CA_BUNDLE"),
            "unexpected TLS error message: {msg}"
        );
        assert!(
            !msg.contains("서버에서 받지 못했습니다"),
            "unexpected: {msg}"
        );
        assert!(!dest.exists());

        // 2) WEFT_CA_BUNDLE로 사설 CA PEM을 주입 -> 정상 다운로드 및 SHA-256 검증 성공.
        let trusted_cfg = weft_core::backend::tls::rustls_client_config_with_bundles(&[(
            weft_core::backend::tls::ENV_WEFT_CA_BUNDLE,
            server.ca_cert_pem.clone(),
        )])
        .unwrap();
        let trusted_agent = weft_core::backend::tls::build_ureq_agent(base_cfg, trusted_cfg);
        fetch_with_agent(
            &trusted_agent,
            &file,
            &models_dir,
            &dest,
            0,
            &Cancel::default(),
            |_| {},
        )
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), data);
        assert!(!models_dir.join("m.part").exists());
    }

    #[test]
    fn non_tls_network_error_still_returns_retryable_false() {
        let (dir, data, sha256) = setup();
        let port = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let url = format!("http://127.0.0.1:{port}/m");
        let file = RemoteFile {
            name: "m",
            url: &url,
            size: data.len() as u64,
            sha256: &sha256,
        };
        let part = dir.path().join("models/m.part");
        let mut out = OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(&part)
            .unwrap();
        let mut have = 0;
        let agent = download_agent().unwrap();
        assert!(
            !receive_with_agent(
                &agent,
                &file,
                &mut out,
                &mut have,
                &Cancel::default(),
                &mut |_| {}
            )
            .unwrap()
        );
    }

    #[test]
    fn sanitize_tls_reason_redacts_secrets_and_paths_while_keeping_tls_details() {
        assert_eq!(
            sanitize_tls_reason("tls: invalid peer certificate: UnknownIssuer"),
            "tls: invalid peer certificate: UnknownIssuer"
        );
        assert_eq!(
            sanitize_tls_reason(
                "invalid CA bundle WEFT_CA_BUNDLE: cannot open (No such file or directory (os error 2))"
            ),
            "invalid CA bundle WEFT_CA_BUNDLE: cannot open (No such file or directory (os error 2))"
        );
        let cases: &[(&str, &[&str])] = &[
            (
                "failed https://user:pass@proxy.local/m?token=abc open /tmp/ca.pem",
                &["proxy.local", "abc", "/tmp/ca.pem"],
            ),
            (
                "Authorization: Bearer secret123 token=xyz access_token=at1 password=pw1 client_secret=cs1",
                &["secret123", "xyz", "at1", "pw1", "cs1"],
            ),
            (
                "Authorization:BasicAAA Authorization:Bearer btok2 X-Api-Key: k9 X-Goog-Api-Key: gkey9 Cookie: sid=99 Proxy-Authorization: p9",
                &["BasicAAA", "btok2", "k9", "gkey9", "sid=99", "p9"],
            ),
            (
                "bob:sec@corp:8080 open(/etc/ca.pem) path=/var/ca.pem C:\\certs\\ca.pem file:/tmp/f.pem",
                &[
                    "bob:sec",
                    "/etc/ca.pem",
                    "/var/ca.pem",
                    "C:\\certs\\ca.pem",
                    "/tmp/f.pem",
                ],
            ),
        ];
        for (input, leaks) in cases {
            let redacted = sanitize_tls_reason(input);
            assert!(
                redacted.chars().count() < 200,
                "hit truncation limit: {redacted}"
            );
            for leak in *leaks {
                assert!(!redacted.contains(leak), "leaked {leak} in: {redacted}");
            }
        }
    }
}
