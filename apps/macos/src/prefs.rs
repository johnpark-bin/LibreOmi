//! macOS 앱 UI·장치 선택 영속화 키와 순수 복원/회귀 헬퍼(UX-02, UXD-11).

use std::collections::BTreeSet;

use weft_core::{
    audio::{MAX_GAIN_DB, MIN_GAIN_DB},
    backend::tinyasr,
    model::Backend,
    settings::{
        ButtonAction, CloudLlm, CustomHeader, EgressPolicy, OPENCODE_GO_BASE_URL,
        OPENCODE_GO_SESSION_HEADER, OPENCODE_GO_SESSION_VALUE, SESSION_ID_PLACEHOLDER,
        ServerProfile, Settings, clean_fallbacks, normalize_server_url, opencode_go_header,
        validate_custom_header,
    },
};

use crate::{
    i18n::{self, Lang},
    platform::{
        audio_input::AudioInputDevice,
        offline_models::{
            COHERE_NANO_MODEL_ID, COHERE_STT_MODEL_ID, GEMMA_12B_MODEL_ID, GEMMA_26B_MODEL_ID,
            HY_MT3_1_8B_MODEL_ID, NEMOTRON_160MS_MODEL_ID, NEMOTRON_320MS_MODEL_ID,
            NEMOTRON_560MS_MODEL_ID, NEMOTRON_1120MS_MODEL_ID, QWEN3_4B_MODEL_ID,
            QWEN3_5_4B_MODEL_ID, QWEN3_5_9B_MODEL_ID, QWEN3_8B_MODEL_ID, QWEN3_14B_MODEL_ID,
            QWEN3_ASR_0_6B_MODEL_ID, QWEN3_ASR_1_7B_MODEL_ID, SENSEVOICE_MODEL_ID,
            WHISPER_SMALL_MODEL_ID, WHISPER_TURBO_MODEL_ID,
        },
        system_audio::CaptureMode,
    },
};

/// `온디바이스 모델` 화면의 유형별 필터(`UM-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModelFilter {
    #[default]
    All,
    Stt,
    Llm,
    Diarization,
}

impl ModelFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Stt, Self::Llm, Self::Diarization];

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::All => i18n::tr(lang, "전체", "All"),
            Self::Stt => i18n::tr(lang, "전사", "STT"),
            Self::Llm => i18n::tr(lang, "추론", "LLM"),
            Self::Diarization => i18n::tr(lang, "화자 구분", "Diarization"),
        }
    }

    pub fn shows_stt(self) -> bool {
        matches!(self, Self::All | Self::Stt)
    }

    pub fn shows_llm(self) -> bool {
        matches!(self, Self::All | Self::Llm)
    }

    pub fn shows_diarization(self) -> bool {
        matches!(self, Self::All | Self::Diarization)
    }
}

pub const ON_DEVICE_STT_MODELS: [&str; 9] = [
    tinyasr::MODEL_ID,
    SENSEVOICE_MODEL_ID,
    COHERE_STT_MODEL_ID,
    COHERE_NANO_MODEL_ID,
    QWEN3_ASR_0_6B_MODEL_ID,
    QWEN3_ASR_1_7B_MODEL_ID,
    WHISPER_SMALL_MODEL_ID,
    WHISPER_TURBO_MODEL_ID,
    NEMOTRON_560MS_MODEL_ID,
];

#[cfg(test)]
pub const ON_DEVICE_LLM_MODELS: [&str; 8] = [
    GEMMA_12B_MODEL_ID,
    GEMMA_26B_MODEL_ID,
    QWEN3_4B_MODEL_ID,
    QWEN3_8B_MODEL_ID,
    QWEN3_14B_MODEL_ID,
    QWEN3_5_4B_MODEL_ID,
    QWEN3_5_9B_MODEL_ID,
    HY_MT3_1_8B_MODEL_ID,
];
pub const ON_DEVICE_LLM_OPTIONS: [&str; 9] = [
    "",
    GEMMA_12B_MODEL_ID,
    GEMMA_26B_MODEL_ID,
    QWEN3_4B_MODEL_ID,
    QWEN3_8B_MODEL_ID,
    QWEN3_14B_MODEL_ID,
    QWEN3_5_4B_MODEL_ID,
    QWEN3_5_9B_MODEL_ID,
    HY_MT3_1_8B_MODEL_ID,
];

pub const QWEN_CHUNK_SECONDS_OPTIONS: [u8; 5] = [10, 15, 20, 25, 30];
pub const NEMOTRON_LATENCY_OPTIONS: [u16; 4] = [160, 320, 560, 1120];
pub const LLM_CONTEXT_OPTIONS: [u32; 4] = [4_096, 8_192, 16_384, 32_768];
pub const DIARIZATION_THRESHOLD_OPTIONS: [f32; 6] = [0.3, 0.4, 0.5, 0.6, 0.7, 0.85];
pub const DIARIZATION_MAX_SPEAKER_OPTIONS: [u8; 6] = [0, 2, 3, 4, 6, 8];
pub const MODEL_LANGUAGE_OPTIONS: [&str; 5] = ["", "ko", "en", "ja", "zh"];
pub const SENSEVOICE_LANGUAGE_OPTIONS: [&str; 6] = ["", "ko", "en", "ja", "zh", "yue"];

pub fn is_nemotron_model_id(id: &str) -> bool {
    matches!(
        id.trim(),
        NEMOTRON_160MS_MODEL_ID
            | NEMOTRON_320MS_MODEL_ID
            | NEMOTRON_560MS_MODEL_ID
            | NEMOTRON_1120MS_MODEL_ID
    )
}

/// 현재 설정된 `on_device_stt_model`이 후보 모델 ID와 일치하는지 판정한다.
pub fn is_on_device_stt_selected(selected: &str, candidate: &str) -> bool {
    if candidate == tinyasr::MODEL_ID {
        tinyasr::is_tinyasr_model(selected)
    } else if is_nemotron_model_id(candidate) && candidate == NEMOTRON_560MS_MODEL_ID {
        is_nemotron_model_id(selected)
    } else {
        selected.trim() == candidate
    }
}

/// 현재 설정된 `on_device_llm_model`이 후보 모델 ID와 일치하는지 판정한다.
pub fn is_on_device_llm_selected(selected: &str, candidate: &str) -> bool {
    selected.trim() == candidate
}

/// 온디바이스 STT 모델 표시 이름(카드·Live 배너용 전체 이름).
pub fn on_device_stt_model_label(model_id: &str, lang: Lang) -> &'static str {
    let trimmed = model_id.trim();
    if tinyasr::is_tinyasr_model(trimmed) {
        "TinyASR"
    } else if trimmed == SENSEVOICE_MODEL_ID {
        "SenseVoice Small (int8)"
    } else if trimmed == COHERE_STT_MODEL_ID {
        "Cohere Transcribe 2 2B Q8"
    } else if trimmed == COHERE_NANO_MODEL_ID {
        "Cohere Transcribe 2.0 Nano (int8)"
    } else if trimmed == QWEN3_ASR_0_6B_MODEL_ID {
        "Qwen3-ASR 0.6B (int8)"
    } else if trimmed == QWEN3_ASR_1_7B_MODEL_ID {
        "Qwen3-ASR 1.7B Q8"
    } else if trimmed == WHISPER_SMALL_MODEL_ID {
        "Whisper small Q8"
    } else if trimmed == WHISPER_TURBO_MODEL_ID {
        "Whisper large-v3-turbo Q8"
    } else if is_nemotron_model_id(trimmed) {
        "Nemotron 3.5 Streaming"
    } else if trimmed.is_empty() {
        i18n::tr(lang, "미선택", "Not Selected")
    } else {
        i18n::tr(lang, "미지원 모델", "Unsupported Model")
    }
}

/// 온디바이스 STT 모델 짧은 이름(`처리 구성` 세그먼트용).
pub fn on_device_stt_model_short_label(model_id: &str) -> &'static str {
    let trimmed = model_id.trim();
    if tinyasr::is_tinyasr_model(trimmed) {
        "TinyASR"
    } else if trimmed == SENSEVOICE_MODEL_ID {
        "SenseVoice"
    } else if trimmed == COHERE_STT_MODEL_ID {
        "Cohere 2B"
    } else if trimmed == COHERE_NANO_MODEL_ID {
        "Cohere Nano"
    } else if trimmed == QWEN3_ASR_0_6B_MODEL_ID {
        "Qwen3 0.6B"
    } else if trimmed == QWEN3_ASR_1_7B_MODEL_ID {
        "Qwen3 1.7B"
    } else if trimmed == WHISPER_SMALL_MODEL_ID {
        "Whisper small"
    } else if trimmed == WHISPER_TURBO_MODEL_ID {
        "Whisper turbo"
    } else if is_nemotron_model_id(trimmed) {
        "Nemotron"
    } else {
        "Unknown"
    }
}

/// 온디바이스 LLM 모델 표시 이름(카드·상태 요약용 전체 이름).
pub fn on_device_llm_model_label(model_id: &str, lang: Lang) -> &'static str {
    match model_id.trim() {
        GEMMA_12B_MODEL_ID => "Gemma 4 12B QAT Q4",
        GEMMA_26B_MODEL_ID => "Gemma 4 26B-A4B QAT Q4",
        QWEN3_4B_MODEL_ID => "Qwen3 4B Q4_K_M",
        QWEN3_8B_MODEL_ID => "Qwen3 8B Q4_K_M",
        QWEN3_14B_MODEL_ID => "Qwen3 14B Q4_K_M",
        QWEN3_5_4B_MODEL_ID => "Qwen3.5 4B Q4_K_M",
        QWEN3_5_9B_MODEL_ID => "Qwen3.5 9B Q4_K_M",
        HY_MT3_1_8B_MODEL_ID => "Hy-MT3 1.8B Q4_K_M",
        "" => i18n::tr(lang, "미선택", "None"),
        _ => i18n::tr(lang, "미지원 모델", "Unsupported Model"),
    }
}

/// 온디바이스 LLM 모델 짧은 이름(`처리 구성` 세그먼트용).
pub fn on_device_llm_model_short_label(model_id: &str) -> &'static str {
    match model_id.trim() {
        GEMMA_12B_MODEL_ID => "Gemma 4 12B",
        GEMMA_26B_MODEL_ID => "Gemma 4 26B-A4B",
        QWEN3_4B_MODEL_ID => "Qwen3 4B",
        QWEN3_8B_MODEL_ID => "Qwen3 8B",
        QWEN3_14B_MODEL_ID => "Qwen3 14B",
        QWEN3_5_4B_MODEL_ID => "Qwen3.5 4B",
        QWEN3_5_9B_MODEL_ID => "Qwen3.5 9B",
        HY_MT3_1_8B_MODEL_ID => "Hy-MT3 1.8B",
        _ => "Unknown",
    }
}

pub const OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const OLLAMA_BASE_URL: &str = "http://localhost:11434/v1";

pub const KEY_SELECTED_MIC_UID: &str = "selected_mic_uid";
pub const KEY_SELECTED_MIC_NAME: &str = "selected_mic_name";
pub const KEY_CAPTURE_MODE: &str = "macos_capture_mode";
pub const KEY_GAIN_DB: &str = "macos_gain_db";
pub const KEY_SIDEBAR_OPEN: &str = "macos_sidebar_open";
pub const KEY_ZOOM_LEVEL: &str = "macos_zoom_level";
pub const KEY_SHOW_OMI_DIAGNOSTICS: &str = "macos_show_omi_diagnostics";

pub const MIN_ZOOM_LEVEL: f32 = 0.8;
pub const MAX_ZOOM_LEVEL: f32 = 1.6;

/// 입력 장치 복원·회귀 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceResolution {
    pub selected_uid: Option<String>,
    pub selected_name: Option<String>,
    /// 저장된 장치가 현재 목록에 없어 기본/첫 번째 장치로 회귀했을 때의 이전 식별자/이름.
    pub fell_back_from: Option<String>,
}

/// 저장된 UID/이름(구버전 `selected_mic_name`에 저장된 UID 포함)을 기준으로 입력 장치를 결정한다.
/// 우선순위: UID 일치 → 이름(또는 구버전 UID) 일치 → 시스템 기본 장치 → 첫 번째 장치.
pub fn resolve_input_device(
    devices: &[AudioInputDevice],
    saved_uid: Option<&str>,
    saved_name: Option<&str>,
) -> DeviceResolution {
    let saved_uid = saved_uid.map(str::trim).filter(|s| !s.is_empty());
    let saved_name = saved_name.map(str::trim).filter(|s| !s.is_empty());

    if let Some(uid) = saved_uid
        && let Some(dev) = devices.iter().find(|d| d.uid == uid)
    {
        return DeviceResolution {
            selected_uid: Some(dev.uid.clone()),
            selected_name: Some(dev.name.clone()),
            fell_back_from: None,
        };
    }

    if let Some(name) = saved_name
        && let Some(dev) = devices.iter().find(|d| d.name == name || d.uid == name)
    {
        return DeviceResolution {
            selected_uid: Some(dev.uid.clone()),
            selected_name: Some(dev.name.clone()),
            fell_back_from: None,
        };
    }

    let fallback = devices
        .iter()
        .find(|d| d.is_default)
        .or_else(|| devices.first());
    let missing = saved_name
        .or(saved_uid)
        .filter(|_| !devices.is_empty())
        .map(str::to_owned);

    DeviceResolution {
        selected_uid: fallback.map(|d| d.uid.clone()),
        selected_name: fallback.map(|d| d.name.clone()),
        fell_back_from: missing,
    }
}

#[cfg(test)]
pub const VALID_WIDGET_INPUT_SOURCES: [&str; 4] = ["mic", "system", "mic_and_system", "omi_ble"];

pub fn capture_mode_to_key(mode: CaptureMode) -> &'static str {
    match mode {
        CaptureMode::MicOnly => "mic",
        CaptureMode::SystemOnly => "system",
        CaptureMode::MicAndSystem => "mic_and_system",
        CaptureMode::OmiBle => "omi_ble",
    }
}

pub fn capture_mode_from_key(raw: &str) -> CaptureMode {
    match raw.trim() {
        "system" => CaptureMode::SystemOnly,
        "mic_and_system" => CaptureMode::MicAndSystem,
        "omi_ble" => CaptureMode::OmiBle,
        _ => CaptureMode::MicOnly,
    }
}

/// 위젯/딥링크에서 허용하는 macOS 입력 소스 키(`mic`|`system`|`mic_and_system`|`omi_ble`)만 엄격히 파싱한다.
pub fn parse_widget_input_source(raw: &str) -> Option<CaptureMode> {
    if raw.chars().any(|c| c.is_control()) {
        return None;
    }
    match raw.trim().to_ascii_lowercase().as_str() {
        "mic" => Some(CaptureMode::MicOnly),
        "system" => Some(CaptureMode::SystemOnly),
        "mic_and_system" => Some(CaptureMode::MicAndSystem),
        "omi_ble" => Some(CaptureMode::OmiBle),
        _ => None,
    }
}

/// `Settings.widget_input_source`가 비어 있거나 알 수 없는 값이면 `fallback`으로 안전 회귀한다.
pub fn normalize_widget_input_source(raw: &str, fallback: CaptureMode) -> CaptureMode {
    parse_widget_input_source(raw).unwrap_or(fallback)
}

/// 위젯 스냅샷(`widget_state.json`)과 메뉴 막대가 표시할 유효 입력 소스 키를 결정한다.
/// 녹음 중에는 실제 활성 `capture_mode`를, 대기 중에는 `widget_input_source`(미설정 시 `capture_mode`)를 사용한다.
pub fn resolve_widget_snapshot_source(
    recording: bool,
    capture_mode: CaptureMode,
    widget_input_source: &str,
) -> &'static str {
    let mode = if recording {
        capture_mode
    } else {
        normalize_widget_input_source(widget_input_source, capture_mode)
    };
    capture_mode_to_key(mode)
}

pub fn clamp_gain_db(raw: Option<f32>) -> f32 {
    match raw {
        Some(v) if v.is_finite() => v.clamp(MIN_GAIN_DB, MAX_GAIN_DB),
        _ => 0.0,
    }
}

pub fn clamp_zoom_level(raw: Option<f32>) -> f32 {
    match raw {
        Some(v) if v.is_finite() => v.clamp(MIN_ZOOM_LEVEL, MAX_ZOOM_LEVEL),
        _ => 1.0,
    }
}

/// Custom OpenAI 호환 LLM 원클릭 프리셋.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomLlmPreset {
    OpenCodeGo,
    OpenRouter,
    Ollama,
}

/// Custom 엔드포인트 URL·프리셋·추가 헤더 UI는 `CloudLlm::Custom` 선택 시에만 노출한다.
pub fn should_show_custom_llm_fields(provider: CloudLlm) -> bool {
    provider == CloudLlm::Custom
}

/// 프리셋 URL을 적용한다. `OpenCodeGo`는 코어의 `OPENCODE_GO_BASE_URL`과
/// `opencode_go_header()`(`x-opencode-session: weft-{{session_id}}`)를 함께 설정한다.
pub fn apply_custom_llm_preset(settings: &mut Settings, preset: CustomLlmPreset) {
    match preset {
        CustomLlmPreset::OpenCodeGo => {
            settings.custom_llm_url = OPENCODE_GO_BASE_URL.into();
            let preset_header = opencode_go_header();
            if let Some(existing) = settings
                .custom_llm_headers
                .iter_mut()
                .find(|h| h.name.eq_ignore_ascii_case(OPENCODE_GO_SESSION_HEADER))
            {
                existing.name = preset_header.name;
                existing.value = preset_header.value;
            } else {
                settings.custom_llm_headers.push(preset_header);
            }
        }
        CustomLlmPreset::OpenRouter => {
            settings.custom_llm_url = OPENROUTER_BASE_URL.into();
        }
        CustomLlmPreset::Ollama => {
            settings.custom_llm_url = OLLAMA_BASE_URL.into();
        }
    }
}

/// 커스텀 헤더 목록에 검증된 항목을 추가하거나(대소문자 무시 이름 일치 시) 교체한다.
pub fn upsert_custom_header(
    headers: &[CustomHeader],
    name: &str,
    value: &str,
) -> Result<Vec<CustomHeader>, &'static str> {
    let clean_name = name.trim();
    let clean_value = value.trim();
    validate_custom_header(clean_name, clean_value)?;
    let mut out = headers.to_vec();
    if let Some(existing) = out
        .iter_mut()
        .find(|h| h.name.eq_ignore_ascii_case(clean_name))
    {
        existing.name = clean_name.into();
        existing.value = clean_value.into();
    } else {
        out.push(CustomHeader {
            name: clean_name.into(),
            value: clean_value.into(),
        });
    }
    Ok(out)
}

/// 커스텀 헤더 목록에서 지정 인덱스를 제거한다.
pub fn remove_custom_header(headers: &[CustomHeader], index: usize) -> Vec<CustomHeader> {
    let mut out = headers.to_vec();
    if index < out.len() {
        out.remove(index);
    }
    out
}

/// 저장된 커스텀 헤더 값을 UI에 안전하게 표시한다. 임의 값 원문은 마스킹한다.
pub fn display_custom_header_value(value: &str) -> &'static str {
    if value.is_empty() {
        ""
    } else if value == OPENCODE_GO_SESSION_VALUE {
        OPENCODE_GO_SESSION_VALUE
    } else if value.contains(SESSION_ID_PLACEHOLDER) {
        "•••• ({{session_id}})"
    } else {
        "••••"
    }
}

/// 비밀 값이 비어 있지 않은지 판정한다(상태 배지용 불리언만 보관).
pub fn secret_is_configured(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| !v.trim().is_empty())
}

/// 오류 메시지에서 비밀 키/헤더 값 원문을 가리고 UI 표시용으로 짧게 자른다.
pub fn sanitize_secret_error(err: &str, secrets: &[&str]) -> String {
    let mut sanitized = err.replace(['\r', '\n'], " ");
    for secret in secrets {
        let trimmed = secret.trim();
        if !trimmed.is_empty() {
            sanitized = sanitized.replace(trimmed, "[redacted]");
        }
    }
    let trimmed = sanitized.trim();
    const MAX_CHARS: usize = 160;
    if trimmed.chars().count() > MAX_CHARS {
        let mut out: String = trimmed.chars().take(MAX_CHARS).collect();
        out.push('…');
        out
    } else {
        trimmed.to_owned()
    }
}

/// 인자 이름이 비밀 값(`--token`, `--key`, `--api-key`, `--secret` 등)을 가리키는지 판정한다.
fn is_secret_arg_name(raw: &str) -> bool {
    let normalized = raw
        .trim_start_matches('-')
        .to_ascii_lowercase()
        .replace('_', "-");
    if normalized.is_empty() {
        return false;
    }
    matches!(
        normalized.as_str(),
        "token"
            | "key"
            | "api-key"
            | "apikey"
            | "secret"
            | "password"
            | "auth"
            | "authorization"
            | "bearer"
            | "cookie"
            | "credential"
    ) || normalized.ends_with("-token")
        || normalized.ends_with("-key")
        || normalized.ends_with("-apikey")
        || normalized.ends_with("-secret")
        || normalized.ends_with("-password")
        || normalized.ends_with("-authorization")
        || normalized.ends_with("-bearer")
        || normalized.ends_with("-cookie")
        || normalized.ends_with("-credential")
}

/// 사용자 지정 ACP 인자 목록에서 마스킹할 비밀성 높은 값만 추린다.
/// `"acp"`, `"1"`, `"opencode"`, `"standard"`, `"antigravity"` 같은 일반 인자와 플래그 이름은 제외해 오류 문구 훼손을 막는다.
pub fn acp_arg_redactions(args: &[String]) -> Vec<&str> {
    const MIN_GENERAL_SECRET_LEN: usize = 12;
    let mut redacts = Vec::new();
    let mut expect_secret = false;
    for arg in args {
        let trimmed = arg.trim();
        if trimmed.is_empty() {
            expect_secret = false;
            continue;
        }
        if expect_secret {
            expect_secret = false;
            if !trimmed.starts_with("--") {
                redacts.push(trimmed);
                continue;
            }
        }
        if let Some((name, val)) = trimmed.split_once('=') {
            let val_trimmed = val.trim();
            if is_secret_arg_name(name) {
                if !val_trimmed.is_empty() {
                    redacts.push(val_trimmed);
                }
                continue;
            }
            if trimmed.starts_with('-') {
                if val_trimmed.chars().count() >= MIN_GENERAL_SECRET_LEN {
                    redacts.push(val_trimmed);
                }
                continue;
            }
        }
        if trimmed.starts_with('-') {
            if is_secret_arg_name(trimmed) {
                expect_secret = true;
            }
            continue;
        }
        if trimmed.chars().count() >= MIN_GENERAL_SECRET_LEN {
            redacts.push(trimmed);
        }
    }
    redacts
}

/// 자체 서버 프로파일 편집 결과 검증 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerEditError {
    EmptyUrl,
    InvalidScheme,
    NotFound,
}

/// 자체 서버 URL을 정규화하고 기본 스킴(`http://` 또는 `https://`)을 검증한다.
pub fn validate_server_url(raw: &str) -> Result<String, ServerEditError> {
    let normalized = normalize_server_url(raw);
    if normalized.is_empty() {
        return Err(ServerEditError::EmptyUrl);
    }
    if !(normalized.starts_with("http://") || normalized.starts_with("https://")) {
        return Err(ServerEditError::InvalidScheme);
    }
    Ok(normalized)
}

/// 기록 목록 카드의 발췌 보조 텍스트를 결정한다.
/// 요약이 비어 있고 `preview`가 있을 때만 최대 2줄·약 110자로 정리해 반환한다.
pub fn history_list_preview(summary: &str, preview: &str) -> Option<String> {
    if !summary.trim().is_empty() {
        return None;
    }
    let lines: Vec<&str> = preview
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(2)
        .collect();
    if lines.is_empty() {
        return None;
    }
    let had_more_lines = preview
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .count()
        > 2;
    let joined = lines.join("\n");
    const MAX_CHARS: usize = 110;
    if joined.chars().count() > MAX_CHARS {
        let mut truncated: String = joined.chars().take(MAX_CHARS).collect();
        truncated.push('…');
        Some(truncated)
    } else if had_more_lines {
        Some(format!("{joined}…"))
    } else {
        Some(joined)
    }
}

/// 제목·요약 수동 편집 값을 저장 전에 정리한다(공란 허용).
pub fn normalize_conversation_edit(title: &str, summary: &str) -> (String, String) {
    (title.trim().to_owned(), summary.trim().to_owned())
}

pub const FALLBACK_POOL: [Backend; 3] = [Backend::OnDevice, Backend::Server, Backend::Cloud];
pub const LLM_FALLBACK_POOL: [Backend; 4] = [
    Backend::OnDevice,
    Backend::Server,
    Backend::Cloud,
    Backend::Acp,
];
/// macOS 로컬 ACP 에이전트 프리셋 ID 목록(`weft_core::backend::acp`와 1:1 매칭).
pub const ACP_PRESET_IDS: [&str; 6] = [
    "claude-haiku",
    "claude-sonnet",
    "codex",
    "antigravity",
    "opencode",
    weft_core::backend::acp::CUSTOM_AGENT_ID,
];
pub const TINYASR_THREAD_OPTIONS: [u8; 6] = [0, 1, 2, 4, 6, 8];
pub const ALL_BUTTON_ACTIONS: [ButtonAction; 4] = [
    ButtonAction::None,
    ButtonAction::ToggleRecording,
    ButtonAction::SaveConversation,
    ButtonAction::Ask,
];
pub const DEFAULT_SINGLE_TAP_ACTION: ButtonAction = ButtonAction::Ask;
pub const DEFAULT_DOUBLE_TAP_ACTION: ButtonAction = ButtonAction::SaveConversation;

/// Fallback 목록에 추가할 수 있는 남은 백엔드 후보(1순위·Disabled·기등록 제외).
pub fn fallback_candidates(primary: Backend, current: &[Backend]) -> Vec<Backend> {
    if primary == Backend::Disabled {
        return Vec::new();
    }
    let normalized = clean_fallbacks(primary, current);
    FALLBACK_POOL
        .into_iter()
        .filter(|b| *b != primary && !normalized.contains(b))
        .collect()
}

/// LLM 전용 Fallback 후보(macOS 로컬 ACP 포함).
pub fn llm_fallback_candidates(primary: Backend, current: &[Backend]) -> Vec<Backend> {
    if primary == Backend::Disabled {
        return Vec::new();
    }
    let normalized = clean_fallbacks(primary, current);
    LLM_FALLBACK_POOL
        .into_iter()
        .filter(|b| *b != primary && !normalized.contains(b))
        .collect()
}

/// LLM Fallback 목록에 로컬 ACP가 포함됐는지 판정한다.
pub fn fallbacks_include_acp(llm_fallbacks: &[Backend]) -> bool {
    llm_fallbacks.contains(&Backend::Acp)
}

/// 로컬 ACP는 외부 AI 제공자로 텍스트를 전송하므로 `Standard` 정책에서만 허용한다.
pub fn can_select_acp_llm(policy: EgressPolicy) -> bool {
    policy == EgressPolicy::Standard
}

/// 로컬 ACP 연결 테스트 실행 가능 여부 가드.
pub fn can_test_acp_llm(policy: EgressPolicy, running: bool, ready: bool) -> bool {
    policy == EgressPolicy::Standard && !running && ready
}

/// 사용자 지정 ACP 인자 문자열 파싱 오류. 오류에 원문 인자 값을 포함하지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpArgsError {
    UnclosedQuote,
    TrailingEscape,
    ControlCharacter,
}

/// 셸을 사용하지 않고 공백/따옴표 기준으로 인자 배열을 파싱한다.
/// 셸 메타문자(`;`, `|`, `$()`, 백틱 등)는 해석하지 않고 리터럴 문자로 유지한다.
pub fn parse_acp_args(raw: &str) -> Result<Vec<String>, AcpArgsError> {
    if raw.chars().any(char::is_control) {
        return Err(AcpArgsError::ControlCharacter);
    }
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            Some('"') => {
                if ch == '"' {
                    quote = None;
                } else if ch == '\\' {
                    match chars.peek().copied() {
                        Some(next @ ('"' | '\\')) => {
                            cur.push(next);
                            chars.next();
                        }
                        Some(_) => cur.push('\\'),
                        None => return Err(AcpArgsError::TrailingEscape),
                    }
                } else {
                    cur.push(ch);
                }
            }
            Some(_) => unreachable!(),
            None => {
                if ch.is_whitespace() {
                    if in_token {
                        args.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                } else if ch == '\'' || ch == '"' {
                    in_token = true;
                    quote = Some(ch);
                } else if ch == '\\' {
                    in_token = true;
                    match chars.next() {
                        Some(next) => cur.push(next),
                        None => return Err(AcpArgsError::TrailingEscape),
                    }
                } else {
                    in_token = true;
                    cur.push(ch);
                }
            }
        }
    }
    if quote.is_some() {
        return Err(AcpArgsError::UnclosedQuote);
    }
    if in_token {
        args.push(cur);
    }
    Ok(args)
}

/// 인자 배열을 입력란 표시용 문자열로 안전하게 직렬화한다.
pub fn format_acp_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            let needs_quote = arg.is_empty()
                || arg
                    .chars()
                    .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\'));
            if !needs_quote {
                arg.clone()
            } else {
                let mut out = String::with_capacity(arg.len() + 2);
                out.push('"');
                for ch in arg.chars() {
                    if matches!(ch, '"' | '\\') {
                        out.push('\\');
                    }
                    out.push(ch);
                }
                out.push('"');
                out
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Fallback 목록에 백엔드를 추가한다(중복·1순위·Disabled 자동 제거).
pub fn add_fallback(primary: Backend, current: &[Backend], backend: Backend) -> Vec<Backend> {
    let mut next = current.to_vec();
    next.push(backend);
    clean_fallbacks(primary, &next)
}

/// Fallback 목록에서 지정 인덱스를 제거한다.
pub fn remove_fallback(current: &[Backend], index: usize) -> Vec<Backend> {
    let mut next = current.to_vec();
    if index < next.len() {
        next.remove(index);
    }
    next
}

/// Fallback 순서를 이동한다(`delta = -1` 위로, `+1` 아래로).
pub fn move_fallback(current: &[Backend], index: usize, delta: isize) -> Option<Vec<Backend>> {
    let target = index.checked_add_signed(delta)?;
    if index >= current.len() || target >= current.len() || index == target {
        return None;
    }
    let mut next = current.to_vec();
    next.swap(index, target);
    Some(next)
}

/// STT/LLM Fallback 목록에 외부 클라우드가 포함됐는지 판정한다.
pub fn fallbacks_include_cloud(stt_fallbacks: &[Backend], llm_fallbacks: &[Backend]) -> bool {
    stt_fallbacks.contains(&Backend::Cloud) || llm_fallbacks.contains(&Backend::Cloud)
}

/// TinyASR 스레드 수를 코어 정규화 범위(`0..=8`, 0=자동)로 제한한다.
pub fn clamp_tinyasr_threads(threads: u8) -> u8 {
    threads.min(8)
}

pub fn has_default_button_actions(single: ButtonAction, double: ButtonAction) -> bool {
    single == DEFAULT_SINGLE_TAP_ACTION && double == DEFAULT_DOUBLE_TAP_ACTION
}

/// 기록 목록 다중 선택 토글.
pub fn toggle_history_selection(selected: &mut BTreeSet<String>, id: &str) {
    if !selected.remove(id) {
        selected.insert(id.to_owned());
    }
}

/// 현재 보이는 목록 ID 전체 선택/해제 전환 결과.
pub fn toggle_select_all_history(
    selected: &BTreeSet<String>,
    visible_ids: &[String],
) -> BTreeSet<String> {
    let all_selected =
        !visible_ids.is_empty() && visible_ids.iter().all(|id| selected.contains(id));
    if all_selected {
        BTreeSet::new()
    } else {
        visible_ids.iter().cloned().collect()
    }
}

/// 자체 서버 프로파일 우선순위를 이동한다(`delta = -1` 위로, `+1` 아래로).
pub fn move_server_profile(
    servers: &[ServerProfile],
    index: usize,
    delta: isize,
) -> Option<Vec<ServerProfile>> {
    let target = index.checked_add_signed(delta)?;
    if index >= servers.len() || target >= servers.len() || index == target {
        return None;
    }
    let mut out = servers.to_vec();
    out.swap(index, target);
    Some(out)
}

/// 기존 자체 서버 프로파일의 이름·URL·활성 여부를 수정한다.
pub fn update_server_profile(
    servers: &[ServerProfile],
    id: &str,
    name: &str,
    url: &str,
    enabled: bool,
) -> Result<Vec<ServerProfile>, ServerEditError> {
    let normalized_url = validate_server_url(url)?;
    let mut out = servers.to_vec();
    let Some(profile) = out.iter_mut().find(|s| s.id == id) else {
        return Err(ServerEditError::NotFound);
    };
    profile.name = name.trim().into();
    profile.url = normalized_url;
    profile.enabled = enabled;
    Ok(out)
}

/// 자체 서버 활성/비활성 상태를 토글한다.
pub fn toggle_server_enabled(servers: &[ServerProfile], id: &str) -> Option<Vec<ServerProfile>> {
    let mut out = servers.to_vec();
    let profile = out.iter_mut().find(|s| s.id == id)?;
    profile.enabled = !profile.enabled;
    Some(out)
}

/// 자체 서버 목록에서 ID가 일치하는 프로파일을 제거한다.
pub fn remove_server_profile(servers: &[ServerProfile], id: &str) -> Vec<ServerProfile> {
    servers.iter().filter(|s| s.id != id).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(uid: &str, name: &str, is_default: bool) -> AudioInputDevice {
        AudioInputDevice {
            uid: uid.into(),
            name: name.into(),
            sample_rate: 48_000,
            input_channels: 1,
            is_default,
        }
    }

    #[test]
    fn resolves_by_uid_then_legacy_name_then_default_with_fallback_flag() {
        let devices = vec![
            dev("uid-builtin", "MacBook Mic", true),
            dev("uid-usb", "USB Podcast Mic", false),
        ];

        // UID 우선 매칭
        let r = resolve_input_device(&devices, Some("uid-usb"), Some("Old Name"));
        assert_eq!(r.selected_uid.as_deref(), Some("uid-usb"));
        assert_eq!(r.fell_back_from, None);

        // 구버전: selected_mic_name에 UID가 저장돼 있던 경로 호환
        let r = resolve_input_device(&devices, None, Some("uid-usb"));
        assert_eq!(r.selected_uid.as_deref(), Some("uid-usb"));
        assert_eq!(r.fell_back_from, None);

        // 이름으로 폴백 매칭(UID가 변경된 경우)
        let r = resolve_input_device(&devices, Some("uid-changed"), Some("USB Podcast Mic"));
        assert_eq!(r.selected_uid.as_deref(), Some("uid-usb"));
        assert_eq!(r.fell_back_from, None);

        // 사라진 장치 → 기본 입력 장치 회귀 및 안내 사유 반환
        let r = resolve_input_device(&devices, Some("uid-gone"), Some("Detached Headset"));
        assert_eq!(r.selected_uid.as_deref(), Some("uid-builtin"));
        assert_eq!(r.selected_name.as_deref(), Some("MacBook Mic"));
        assert_eq!(r.fell_back_from.as_deref(), Some("Detached Headset"));

        // 기본 표시 없는 목록 → 첫 번째 장치 회귀
        let no_default = vec![dev("u1", "First Mic", false)];
        let r = resolve_input_device(&no_default, Some("uid-gone"), None);
        assert_eq!(r.selected_uid.as_deref(), Some("u1"));
        assert_eq!(r.fell_back_from.as_deref(), Some("uid-gone"));

        // 빈 목록
        let r = resolve_input_device(&[], Some("uid-gone"), None);
        assert_eq!(r.selected_uid, None);
        assert_eq!(r.fell_back_from, None);
    }

    #[test]
    fn round_trips_capture_mode_and_clamps_gain_and_zoom() {
        for mode in [
            CaptureMode::MicOnly,
            CaptureMode::SystemOnly,
            CaptureMode::MicAndSystem,
            CaptureMode::OmiBle,
        ] {
            assert_eq!(capture_mode_from_key(capture_mode_to_key(mode)), mode);
        }
        assert_eq!(capture_mode_from_key("unknown"), CaptureMode::MicOnly);

        assert!((clamp_gain_db(Some(99.0)) - MAX_GAIN_DB).abs() < f32::EPSILON);
        assert!((clamp_gain_db(Some(-99.0)) - MIN_GAIN_DB).abs() < f32::EPSILON);
        assert!((clamp_gain_db(Some(f32::NAN)) - 0.0).abs() < f32::EPSILON);
        assert!((clamp_gain_db(None) - 0.0).abs() < f32::EPSILON);

        assert!((clamp_zoom_level(Some(2.5)) - MAX_ZOOM_LEVEL).abs() < f32::EPSILON);
        assert!((clamp_zoom_level(Some(0.3)) - MIN_ZOOM_LEVEL).abs() < f32::EPSILON);
        assert!((clamp_zoom_level(Some(f32::INFINITY)) - 1.0).abs() < f32::EPSILON);
        assert!((clamp_zoom_level(None) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn custom_llm_visibility_presets_and_header_validation() {
        assert!(!should_show_custom_llm_fields(CloudLlm::Gemini));
        assert!(!should_show_custom_llm_fields(CloudLlm::OpenAi));
        assert!(!should_show_custom_llm_fields(CloudLlm::Anthropic));
        assert!(should_show_custom_llm_fields(CloudLlm::Custom));

        let mut s = Settings::default();
        apply_custom_llm_preset(&mut s, CustomLlmPreset::OpenCodeGo);
        assert_eq!(s.custom_llm_url, OPENCODE_GO_BASE_URL);
        assert_eq!(s.custom_llm_headers, vec![opencode_go_header()]);
        // 재적용해도 중복 헤더를 만들지 않는다.
        apply_custom_llm_preset(&mut s, CustomLlmPreset::OpenCodeGo);
        assert_eq!(s.custom_llm_headers.len(), 1);

        apply_custom_llm_preset(&mut s, CustomLlmPreset::OpenRouter);
        assert_eq!(s.custom_llm_url, OPENROUTER_BASE_URL);
        apply_custom_llm_preset(&mut s, CustomLlmPreset::Ollama);
        assert_eq!(s.custom_llm_url, OLLAMA_BASE_URL);

        // 헤더 추가·교체·삭제 및 예약/CR-LF/빈 이름 거부.
        assert!(upsert_custom_header(&[], "", "v").is_err());
        assert!(upsert_custom_header(&[], "Authorization", "Bearer x").is_err());
        assert!(upsert_custom_header(&[], "Host", "example.com").is_err());
        assert!(upsert_custom_header(&[], "X-Test", "bad\r\nvalue").is_err());

        let h1 = upsert_custom_header(&[], "x-custom", "secret-val").unwrap();
        assert_eq!(h1.len(), 1);
        let h2 = upsert_custom_header(&h1, "X-Custom", "weft-{{session_id}}").unwrap();
        assert_eq!(h2.len(), 1);
        assert_eq!(h2[0].value, OPENCODE_GO_SESSION_VALUE);
        assert_eq!(
            display_custom_header_value(OPENCODE_GO_SESSION_VALUE),
            OPENCODE_GO_SESSION_VALUE
        );
        assert_eq!(
            display_custom_header_value("prefix-{{session_id}}"),
            "•••• ({{session_id}})"
        );
        assert_eq!(display_custom_header_value("top-secret-token"), "••••");
        assert!(remove_custom_header(&h2, 0).is_empty());
    }

    #[test]
    fn preserves_selected_models_per_provider_on_switch() {
        use weft_core::settings::CloudStt;

        let mut s = Settings {
            cloud_llm: CloudLlm::OpenAi,
            ..Default::default()
        };
        s.set_cloud_llm_model(CloudLlm::OpenAi, "gpt-4.1-mini");
        s.cloud_llm = CloudLlm::Anthropic;
        s.set_cloud_llm_model(CloudLlm::Anthropic, "claude-sonnet-4-5");
        s.cloud_llm = CloudLlm::Custom;
        s.set_cloud_llm_model(CloudLlm::Custom, "opencode/qwen3");

        assert_eq!(s.cloud_llm_model_for(CloudLlm::OpenAi), "gpt-4.1-mini");
        assert_eq!(
            s.cloud_llm_model_for(CloudLlm::Anthropic),
            "claude-sonnet-4-5"
        );
        assert_eq!(s.cloud_llm_model_for(CloudLlm::Custom), "opencode/qwen3");

        s.cloud_stt = CloudStt::Gemini;
        s.set_cloud_stt_model(CloudStt::Gemini, "gemini-2.5-flash");
        s.cloud_stt = CloudStt::Deepgram;
        s.set_cloud_stt_model(CloudStt::Deepgram, "nova-3");
        assert_eq!(s.cloud_stt_model_for(CloudStt::Gemini), "gemini-2.5-flash");
        assert_eq!(s.cloud_stt_model_for(CloudStt::Deepgram), "nova-3");
    }

    #[test]
    fn server_profile_edit_move_toggle_delete_and_secret_sanitization() {
        let initial = vec![
            ServerProfile {
                id: "srv-a".into(),
                name: "Home".into(),
                url: "http://localhost:8080".into(),
                enabled: true,
            },
            ServerProfile {
                id: "srv-b".into(),
                name: "Office".into(),
                url: "https://office.local".into(),
                enabled: true,
            },
        ];

        assert_eq!(move_server_profile(&initial, 0, -1), None);
        assert_eq!(move_server_profile(&initial, 1, 1), None);
        let moved = move_server_profile(&initial, 1, -1).unwrap();
        assert_eq!(moved[0].id, "srv-b");
        assert_eq!(moved[1].id, "srv-a");

        assert_eq!(
            update_server_profile(&moved, "srv-a", "Lab", "   ", true),
            Err(ServerEditError::EmptyUrl)
        );
        assert_eq!(
            update_server_profile(&moved, "srv-a", "Lab", "ftp://bad", true),
            Err(ServerEditError::InvalidScheme)
        );
        let edited =
            update_server_profile(&moved, "srv-a", " Lab ", "https://lab.local/", false).unwrap();
        assert_eq!(edited[1].name, "Lab");
        assert_eq!(edited[1].url, "https://lab.local");
        assert!(!edited[1].enabled);

        let toggled = toggle_server_enabled(&edited, "srv-a").unwrap();
        assert!(toggled[1].enabled);
        let removed = remove_server_profile(&toggled, "srv-b");
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].id, "srv-a");

        assert!(!secret_is_configured(None));
        assert!(!secret_is_configured(Some("   ")));
        assert!(secret_is_configured(Some("sk-abc")));

        let scrubbed = sanitize_secret_error(
            "HTTP 401 failed with sk-secret-123\nand hdr-tok-999",
            &["sk-secret-123", "hdr-tok-999"],
        );
        assert!(!scrubbed.contains("sk-secret-123"));
        assert!(!scrubbed.contains("hdr-tok-999"));
        assert!(scrubbed.contains("[redacted]"));
        assert!(!scrubbed.contains('\n'));
    }

    #[test]
    fn history_list_preview_uses_excerpt_only_when_summary_blank() {
        assert_eq!(history_list_preview("요약 있음", "첫 문장"), None);
        assert_eq!(history_list_preview("   ", "   \n  "), None);
        assert_eq!(
            history_list_preview("", "  첫 줄  \n\n  둘째 줄  "),
            Some("첫 줄\n둘째 줄".into())
        );
        assert_eq!(
            history_list_preview("", "1줄\n2줄\n3줄"),
            Some("1줄\n2줄…".into())
        );
        let long = "가".repeat(130);
        let clamped = history_list_preview("", &long).unwrap();
        assert!(clamped.ends_with('…'));
        assert_eq!(clamped.chars().count(), 111);

        assert_eq!(
            normalize_conversation_edit("  제목  ", "  요약  "),
            ("제목".into(), "요약".into())
        );
    }

    #[test]
    fn fallback_order_tinyasr_threads_buttons_and_bulk_selection() {
        let initial = vec![Backend::Server];
        assert_eq!(
            fallback_candidates(Backend::OnDevice, &initial),
            vec![Backend::Cloud]
        );
        assert!(fallback_candidates(Backend::Disabled, &[]).is_empty());

        let added = add_fallback(Backend::OnDevice, &initial, Backend::Cloud);
        assert_eq!(added, vec![Backend::Server, Backend::Cloud]);
        assert_eq!(
            add_fallback(Backend::OnDevice, &added, Backend::OnDevice),
            vec![Backend::Server, Backend::Cloud]
        );
        assert!(fallbacks_include_cloud(&[], &added));
        assert!(!fallbacks_include_cloud(&initial, &initial));

        let moved = move_fallback(&added, 1, -1).unwrap();
        assert_eq!(moved, vec![Backend::Cloud, Backend::Server]);
        assert_eq!(move_fallback(&moved, 0, -1), None);
        assert_eq!(remove_fallback(&moved, 0), vec![Backend::Server]);

        assert_eq!(clamp_tinyasr_threads(0), 0);
        assert_eq!(clamp_tinyasr_threads(4), 4);
        assert_eq!(clamp_tinyasr_threads(32), 8);

        assert!(has_default_button_actions(
            DEFAULT_SINGLE_TAP_ACTION,
            DEFAULT_DOUBLE_TAP_ACTION
        ));
        assert!(!has_default_button_actions(
            ButtonAction::ToggleRecording,
            DEFAULT_DOUBLE_TAP_ACTION
        ));

        let mut sel = BTreeSet::new();
        toggle_history_selection(&mut sel, "c1");
        assert!(sel.contains("c1"));
        toggle_history_selection(&mut sel, "c1");
        assert!(sel.is_empty());

        let visible = vec!["c1".into(), "c2".into()];
        let all = toggle_select_all_history(&sel, &visible);
        assert_eq!(all.len(), 2);
        let cleared = toggle_select_all_history(&all, &visible);
        assert!(cleared.is_empty());
    }

    #[test]
    fn widget_input_source_validates_resolves_and_round_trips_settings() {
        for (raw, expected) in [
            ("mic", CaptureMode::MicOnly),
            ("MIC", CaptureMode::MicOnly),
            ("system", CaptureMode::SystemOnly),
            ("mic_and_system", CaptureMode::MicAndSystem),
            ("Omi_Ble", CaptureMode::OmiBle),
            (" system ", CaptureMode::SystemOnly),
        ] {
            assert_eq!(parse_widget_input_source(raw), Some(expected));
        }

        for invalid in [
            "",
            "phone_mic",
            "omi",
            "unknown",
            "mic;drop",
            "mic\n",
            "../mic",
        ] {
            assert_eq!(parse_widget_input_source(invalid), None);
        }

        assert_eq!(
            normalize_widget_input_source("", CaptureMode::SystemOnly),
            CaptureMode::SystemOnly
        );
        assert_eq!(
            normalize_widget_input_source("phone_mic", CaptureMode::MicAndSystem),
            CaptureMode::MicAndSystem
        );
        assert_eq!(
            normalize_widget_input_source("omi_ble", CaptureMode::MicOnly),
            CaptureMode::OmiBle
        );

        // 녹음 중에는 실제 활성 캡처 모드를 우선 표시한다.
        assert_eq!(
            resolve_widget_snapshot_source(true, CaptureMode::SystemOnly, "omi_ble"),
            "system"
        );
        // 대기 중에는 유효한 widget_input_source를 우선 표시하고, 빈/무효 값은 capture_mode로 회귀한다.
        assert_eq!(
            resolve_widget_snapshot_source(false, CaptureMode::MicOnly, "omi_ble"),
            "omi_ble"
        );
        assert_eq!(
            resolve_widget_snapshot_source(false, CaptureMode::MicAndSystem, ""),
            "mic_and_system"
        );
        assert_eq!(
            resolve_widget_snapshot_source(false, CaptureMode::SystemOnly, "invalid"),
            "system"
        );

        let s = Settings {
            widget_input_source: capture_mode_to_key(CaptureMode::MicAndSystem).into(),
            ..Default::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.widget_input_source, "mic_and_system");
        assert!(VALID_WIDGET_INPUT_SOURCES.contains(&restored.widget_input_source.as_str()));

        assert_eq!(
            parse_widget_input_source(" omi_ble "),
            Some(CaptureMode::OmiBle)
        );
    }

    #[test]
    fn acp_presets_policy_guards_and_arg_parsing() {
        assert_eq!(
            ACP_PRESET_IDS,
            [
                "claude-haiku",
                "claude-sonnet",
                "codex",
                "antigravity",
                "opencode",
                weft_core::backend::acp::CUSTOM_AGENT_ID,
            ]
        );
        for id in &ACP_PRESET_IDS[..5] {
            assert!(
                weft_core::backend::acp::find(id).is_some(),
                "missing core ACP preset {id}"
            );
        }

        assert!(can_select_acp_llm(EgressPolicy::Standard));
        assert!(!can_select_acp_llm(EgressPolicy::PrivateOnly));
        assert!(!can_select_acp_llm(EgressPolicy::DeviceOnly));

        assert!(can_test_acp_llm(EgressPolicy::Standard, false, true));
        assert!(!can_test_acp_llm(EgressPolicy::Standard, true, true));
        assert!(!can_test_acp_llm(EgressPolicy::Standard, false, false));
        assert!(!can_test_acp_llm(EgressPolicy::PrivateOnly, false, true));
        assert!(!can_test_acp_llm(EgressPolicy::DeviceOnly, false, true));

        let stt_cands = fallback_candidates(Backend::OnDevice, &[]);
        assert!(!stt_cands.contains(&Backend::Acp));
        let llm_cands = llm_fallback_candidates(Backend::OnDevice, &[Backend::Cloud]);
        assert_eq!(llm_cands, vec![Backend::Server, Backend::Acp]);
        assert!(fallbacks_include_acp(&[Backend::Acp]));
        assert!(!fallbacks_include_acp(&[Backend::Cloud]));

        assert_eq!(parse_acp_args("").unwrap(), Vec::<String>::new());
        assert_eq!(parse_acp_args("   ").unwrap(), Vec::<String>::new());
        assert_eq!(
            parse_acp_args("--mode acp \"hello world\" 'a; touch /tmp/x' $(echo nope)").unwrap(),
            vec![
                "--mode",
                "acp",
                "hello world",
                "a; touch /tmp/x",
                "$(echo",
                "nope)"
            ]
        );
        assert_eq!(
            parse_acp_args(r#"--label "a \"quoted\" \\path""#).unwrap(),
            vec!["--label", r#"a "quoted" \path"#]
        );
        assert_eq!(
            parse_acp_args("--unclosed \"abc"),
            Err(AcpArgsError::UnclosedQuote)
        );
        assert_eq!(parse_acp_args("abc\\"), Err(AcpArgsError::TrailingEscape));
        assert_eq!(
            parse_acp_args("--bad\narg"),
            Err(AcpArgsError::ControlCharacter)
        );

        let roundtrip = vec![
            "--flag".into(),
            "value with space".into(),
            r#"quote "x""#.into(),
            "".into(),
        ];
        assert_eq!(
            parse_acp_args(&format_acp_args(&roundtrip)).unwrap(),
            roundtrip
        );
    }

    #[test]
    fn acp_arg_redactions_keeps_short_normal_args_and_masks_secret_values() {
        let args: Vec<String> = [
            "--mode",
            "acp",
            "-m",
            "1",
            "--mode=acp",
            "opencode",
            "standard",
            "antigravity",
            "--mode=opencode",
            "--profile=antigravity",
            "--verbose-logging",
            "--token",
            "ab12",
            "--key",
            "k1",
            "--api-key",
            "s9",
            "--secret",
            "pw",
            "--authorization",
            "Bearer abc",
            "--bearer",
            "b1",
            "--cookie=c1",
            "--session-cookie=c2",
            "--credential",
            "cred1",
            "APP_CREDENTIAL=cred2",
            "--proxy-authorization=pa1",
            "--api-key=xy3",
            "--access-token=tk7",
            "API_KEY=env1",
            "--config=very-long-config-val",
            "--token",
            "YWJjZA==",
            "sk-1234567890",
            "YWJjZGVm==",
            "--secret",
            "--after-empty",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let redacts = acp_arg_redactions(&args);
        assert_eq!(
            redacts,
            vec![
                "ab12",
                "k1",
                "s9",
                "pw",
                "Bearer abc",
                "b1",
                "c1",
                "c2",
                "cred1",
                "cred2",
                "pa1",
                "xy3",
                "tk7",
                "env1",
                "very-long-config-val",
                "YWJjZA==",
                "sk-1234567890",
            ]
        );

        let err = "exit 1 (opencode, standard, antigravity, -m 1, --mode=acp, --after-empty): ab12 xy3 Bearer abc c2 cred2 sk-1234567890";
        let scrubbed = sanitize_secret_error(err, &redacts);
        assert_eq!(
            scrubbed,
            "exit 1 (opencode, standard, antigravity, -m 1, --mode=acp, --after-empty): [redacted] [redacted] [redacted] [redacted] [redacted] [redacted]"
        );
    }

    #[test]
    fn on_device_model_selectors_and_labels_cover_all_supported_models() {
        assert_eq!(
            ON_DEVICE_STT_MODELS,
            [
                tinyasr::MODEL_ID,
                SENSEVOICE_MODEL_ID,
                COHERE_STT_MODEL_ID,
                COHERE_NANO_MODEL_ID,
                QWEN3_ASR_0_6B_MODEL_ID,
                QWEN3_ASR_1_7B_MODEL_ID,
                WHISPER_SMALL_MODEL_ID,
                WHISPER_TURBO_MODEL_ID,
                NEMOTRON_560MS_MODEL_ID,
            ]
        );
        assert_eq!(
            ON_DEVICE_LLM_MODELS,
            [
                GEMMA_12B_MODEL_ID,
                GEMMA_26B_MODEL_ID,
                QWEN3_4B_MODEL_ID,
                QWEN3_8B_MODEL_ID,
                QWEN3_14B_MODEL_ID,
                QWEN3_5_4B_MODEL_ID,
                QWEN3_5_9B_MODEL_ID,
                HY_MT3_1_8B_MODEL_ID,
            ]
        );
        assert_eq!(ON_DEVICE_LLM_OPTIONS.len(), 9);
        assert_eq!(ON_DEVICE_LLM_OPTIONS[0], "");
        assert!(is_on_device_stt_selected(
            NEMOTRON_160MS_MODEL_ID,
            NEMOTRON_560MS_MODEL_ID
        ));
        assert!(ModelFilter::All.shows_stt());
        assert!(ModelFilter::Stt.shows_stt() && !ModelFilter::Stt.shows_llm());
        assert!(ModelFilter::Llm.shows_llm() && !ModelFilter::Llm.shows_diarization());
        assert!(
            ModelFilter::Diarization.shows_diarization() && !ModelFilter::Diarization.shows_stt()
        );
        assert!(is_on_device_llm_selected("", ""));
        assert!(!is_on_device_llm_selected(GEMMA_12B_MODEL_ID, ""));
        assert_eq!(on_device_llm_model_label("", Lang::Ko), "미선택");
        assert_eq!(on_device_llm_model_label("", Lang::En), "None");

        assert!(is_on_device_stt_selected(
            tinyasr::MODEL_ID,
            tinyasr::MODEL_ID
        ));
        assert!(is_on_device_stt_selected("tinyasr-ko", tinyasr::MODEL_ID));
        assert!(!is_on_device_stt_selected(
            COHERE_STT_MODEL_ID,
            tinyasr::MODEL_ID
        ));
        assert!(is_on_device_stt_selected(
            COHERE_STT_MODEL_ID,
            COHERE_STT_MODEL_ID
        ));
        assert!(is_on_device_stt_selected(
            WHISPER_TURBO_MODEL_ID,
            WHISPER_TURBO_MODEL_ID
        ));
        assert!(!is_on_device_stt_selected("", tinyasr::MODEL_ID));

        assert!(is_on_device_llm_selected(
            GEMMA_12B_MODEL_ID,
            GEMMA_12B_MODEL_ID
        ));
        assert!(!is_on_device_llm_selected(
            GEMMA_26B_MODEL_ID,
            GEMMA_12B_MODEL_ID
        ));
        assert!(is_on_device_llm_selected(
            GEMMA_26B_MODEL_ID,
            GEMMA_26B_MODEL_ID
        ));

        for lang in [Lang::Ko, Lang::En] {
            for id in ON_DEVICE_STT_MODELS {
                assert!(!on_device_stt_model_label(id, lang).is_empty());
            }
            for id in ON_DEVICE_LLM_MODELS {
                assert!(!on_device_llm_model_label(id, lang).is_empty());
            }
        }
        assert_eq!(
            on_device_stt_model_short_label(tinyasr::MODEL_ID),
            "TinyASR"
        );
        assert_eq!(
            on_device_stt_model_short_label(COHERE_STT_MODEL_ID),
            "Cohere 2B"
        );
        assert_eq!(
            on_device_stt_model_short_label(WHISPER_TURBO_MODEL_ID),
            "Whisper turbo"
        );
        assert_eq!(
            on_device_llm_model_short_label(GEMMA_12B_MODEL_ID),
            "Gemma 4 12B"
        );
        assert_eq!(
            on_device_llm_model_short_label(GEMMA_26B_MODEL_ID),
            "Gemma 4 26B-A4B"
        );
        assert_eq!(
            on_device_llm_model_short_label(HY_MT3_1_8B_MODEL_ID),
            "Hy-MT3 1.8B"
        );
    }

    #[test]
    fn model_options_and_diarization_settings_persist_in_store() {
        let dir = std::env::temp_dir().join(format!("weft-um07-persist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = weft_core::store::Store::open(&dir.join("prefs.db")).unwrap();

        let mut s = Settings::default();
        s.model_options.tinyasr.language = "ko".into();
        s.model_options.tinyasr.threads = 6;
        s.model_options.cohere.language = "en".into();
        s.model_options.cohere.use_punct = false;
        s.model_options.cohere.use_itn = true;
        s.model_options.sense_voice.use_itn = false;
        s.model_options.qwen_asr.chunk_seconds = 15;
        s.model_options.qwen_asr.hotwords = "Weft, Omi".into();
        s.model_options.nemotron.latency_ms = 320;
        s.model_options.llm.disable_thinking = false;
        s.model_options.llm.use_gpu = false;
        s.model_options.llm.context_size = 16_384;
        s.diarization_enabled = false;
        s.diarization_embedding_model = "titanet".into();
        s.diarization_threshold = 0.65;
        s.diarization_max_speakers = 4;
        s.diarization_threads = 2;
        s.save(&store).unwrap();

        let loaded = Settings::load(&store).unwrap();
        assert_eq!(loaded.model_options.tinyasr.language, "ko");
        assert_eq!(loaded.model_options.tinyasr.threads, 6);
        assert_eq!(loaded.tinyasr_threads, 6);
        assert_eq!(loaded.model_options.cohere.language, "en");
        assert!(!loaded.model_options.cohere.use_punct);
        assert!(loaded.model_options.cohere.use_itn);
        assert!(!loaded.model_options.sense_voice.use_itn);
        assert_eq!(loaded.model_options.qwen_asr.chunk_seconds, 15);
        assert_eq!(loaded.model_options.qwen_asr.hotwords, "Weft, Omi");
        assert_eq!(loaded.model_options.nemotron.latency_ms, 320);
        assert!(!loaded.model_options.llm.disable_thinking);
        assert!(!loaded.model_options.llm.use_gpu);
        assert_eq!(loaded.model_options.llm.context_size, 16_384);
        assert!(!loaded.diarization_enabled);
        assert_eq!(loaded.diarization_embedding_model, "titanet");
        assert!((loaded.diarization_threshold - 0.65).abs() < 1e-4);
        assert_eq!(loaded.diarization_max_speakers, 4);
        assert_eq!(loaded.diarization_threads, 2);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
