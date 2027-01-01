//! 설정과 사용량. 비밀이 아닌 값만 SQLite에 JSON 하나로 둔다. 키는 [`SecretKey`]로 플랫폼에 맡긴다.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{
    model::{Backend, clean_terms},
    replacements::{ReplacementRule, clean_rules},
    store::{Result, Store},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudStt {
    Gemini,
    Deepgram,
}

impl CloudStt {
    /// `serde(rename_all = "snake_case")` 및 `cloud_stt_models` 맵 키와 동일한 이름.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gemini => "gemini",
            Self::Deepgram => "deepgram",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudLlm {
    Gemini,
    OpenAi,
    Anthropic,
    /// 주소를 직접 넣는 OpenAI 호환 서비스. 키가 없어도 된다.
    Custom,
}

impl CloudLlm {
    /// `serde(rename_all = "snake_case")` 및 `cloud_llm_models` 맵 키와 동일한 이름.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gemini => "gemini",
            Self::OpenAi => "open_ai",
            Self::Anthropic => "anthropic",
            Self::Custom => "custom",
        }
    }
}

/// OpenCode Go OpenAI 호환 베이스 URL 프리셋.
pub const OPENCODE_GO_BASE_URL: &str = "https://opencode.ai/inference/go/openai/v1";
/// OpenCode Go 대화별 안정 세션 ID 헤더 이름.
pub const OPENCODE_GO_SESSION_HEADER: &str = "x-opencode-session";
/// OpenCode Go 대화별 안정 세션 ID 헤더 값 템플릿.
pub const OPENCODE_GO_SESSION_VALUE: &str = "weft-{{session_id}}";
/// 커스텀 헤더 값에서 요청별 안정 세션 ID로 치환되는 플레이스홀더.
pub const SESSION_ID_PLACEHOLDER: &str = "{{session_id}}";
/// 커스텀 헤더로 덮어쓸 수 없는 예약 헤더(소문자).
pub const RESERVED_CUSTOM_HEADERS: &[&str] = &[
    "authorization",
    "host",
    "content-length",
    "transfer-encoding",
];

/// Custom LLM 요청에 붙이는 추가 HTTP 헤더.
/// `Debug` 출력에서는 공개 `OpenCode Go` 템플릿 외의 임의 값을 마스킹해 비밀 토큰 유출을 막는다.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomHeader {
    pub name: String,
    pub value: String,
}

impl std::fmt::Debug for CustomHeader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shown = if self.value.is_empty() {
            ""
        } else if self.value == OPENCODE_GO_SESSION_VALUE {
            OPENCODE_GO_SESSION_VALUE
        } else {
            "[redacted]"
        };
        f.debug_struct("CustomHeader")
            .field("name", &self.name)
            .field("value", &shown)
            .finish()
    }
}

/// OpenCode Go 기본 세션 헤더 항목.
pub fn opencode_go_header() -> CustomHeader {
    CustomHeader {
        name: OPENCODE_GO_SESSION_HEADER.into(),
        value: OPENCODE_GO_SESSION_VALUE.into(),
    }
}

fn is_http_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

/// HTTP 헤더 값으로 안전한지(CR/LF/NUL/제어 문자 및 비-ASCII 없음) 확인한다.
pub fn is_valid_header_value(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b >= 0x20 && b != 0x7f && b.is_ascii())
}

/// 커스텀 HTTP 헤더 이름·값을 검증한다. 오류 메시지에 헤더 값 원문을 절대 넣지 않는다.
pub fn validate_custom_header(name: &str, value: &str) -> std::result::Result<(), &'static str> {
    if name.is_empty() {
        return Err("header name is empty");
    }
    if !name.bytes().all(is_http_token_byte) {
        return Err("header name contains invalid characters");
    }
    if RESERVED_CUSTOM_HEADERS
        .iter()
        .any(|reserved| name.eq_ignore_ascii_case(reserved))
    {
        return Err("header name is reserved");
    }
    if !is_valid_header_value(value) {
        return Err("header value contains invalid characters");
    }
    Ok(())
}

/// 커스텀 HTTP 헤더 목록 전체를 검증한다.
pub fn validate_custom_headers(headers: &[CustomHeader]) -> std::result::Result<(), &'static str> {
    for header in headers {
        validate_custom_header(&header.name, &header.value)?;
    }
    Ok(())
}

/// 외부 통신 차단 정책(회사 보안 모드). 스펙: docs/specs/processing-backends.md.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EgressPolicy {
    /// 기본값: 온디바이스, 자체 서버, 클라우드 모두 허용.
    #[default]
    Standard,
    /// 사설망·로컬 전용: 클라우드 차단, 자체 서버는 `X-Weft-Local-Only: 1` 확인 시에만 허용.
    PrivateOnly,
    /// 기기 내 완결: 자체 서버를 포함한 모든 원격 전송 차단.
    DeviceOnly,
}

/// 원본 오디오 보관 정책(DQ-3). 기본값은 재전사·구간 재생 여유를 위해 7일 보관.
/// 마이크·시스템 소리·Omi BLE·파일 가져오기 등 모든 수집원에 공통 적용된다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioRetention {
    DeleteAfterTranscribe,
    Keep1Day,
    #[default]
    Keep7Days,
    Keep30Days,
    KeepUntilDeleted,
}

/// 기본 장시간 무음 알림 시간(15분).
pub const DEFAULT_IDLE_REMINDER_MS: i64 = 15 * 60_000;

/// Omi 물리 버튼(1회·2회 누르기)에 연결할 동작.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonAction {
    None,
    ToggleRecording,
    SaveConversation,
    Ask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKey {
    Gemini,
    Deepgram,
    Anthropic,
    OpenAi,
    CustomLlm,
    ServerToken,
}

impl SecretKey {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gemini => "gemini",
            Self::Deepgram => "deepgram",
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::CustomLlm => "custom_llm",
            Self::ServerToken => "server_token",
        }
    }
}

/// 100만 토큰당 달러.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LlmPrice {
    pub input: f64,
    pub output: f64,
}

/// 구 단일 서버 설정을 자동 이행할 때 쓰는 고정 프로파일 ID.
pub const DEFAULT_SERVER_ID: &str = "default";

/// 자체 서버 프로파일. `Settings.servers`에서 인덱스 0이 1순위다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerProfile {
    pub id: String,
    /// 비어 있으면 UI가 `url`의 호스트를 대신 보인다.
    pub name: String,
    pub url: String,
    pub enabled: bool,
}

impl Default for ServerProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            url: String::new(),
            enabled: true,
        }
    }
}

impl ServerProfile {
    pub fn is_active(&self) -> bool {
        self.enabled && !self.url.trim().is_empty()
    }
}

/// 서버 프로파일 ID 규칙: 비어 있지 않은 ASCII 영숫자 또는 하이픈.
pub fn is_valid_server_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// 프로파일별 `SecretStore` 토큰 키(`server_token:<id>`).
pub fn server_token_key(id: &str) -> String {
    format!("{}:{id}", SecretKey::ServerToken.as_str())
}

/// 주소 앞뒤 공백과 끝 슬래시를 뗀다.
pub fn normalize_server_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_owned()
}

/// Omi 버튼 `ToggleRecording` 입력 소스: 기본 Omi.
pub const BUTTON_TOGGLE_SOURCE_OMI: &str = "omi";
/// Omi 버튼 `ToggleRecording` 입력 소스: 휴대폰 마이크(Android 백그라운드 FGS 제약 적용).
pub const BUTTON_TOGGLE_SOURCE_PHONE_MIC: &str = "phone_mic";

/// `"phone_mic"`만 허용하고 빈 값·미지원 값은 모두 `"omi"`로 안전 정규화한다.
pub fn normalize_button_toggle_source(raw: &str) -> &'static str {
    if raw.trim() == BUTTON_TOGGLE_SOURCE_PHONE_MIC {
        BUTTON_TOGGLE_SOURCE_PHONE_MIC
    } else {
        BUTTON_TOGGLE_SOURCE_OMI
    }
}

/// 1순위와 중복을 제거하고 사용자가 정한 순서를 유지한다. `Disabled`는 Fallback으로 쓸 수 없다.
pub fn clean_fallbacks(primary: Backend, fallbacks: &[Backend]) -> Vec<Backend> {
    let mut out = Vec::new();
    for &backend in fallbacks {
        if backend != primary && backend != Backend::Disabled && !out.contains(&backend) {
            out.push(backend);
        }
    }
    out
}

/// 전사(STT) Fallback 목록을 정리한다. `Disabled`와 LLM 전용 `Acp`를 제외한다.
pub fn clean_stt_fallbacks(primary: Backend, fallbacks: &[Backend]) -> Vec<Backend> {
    let mut out = Vec::new();
    for &backend in fallbacks {
        if backend != primary
            && !matches!(backend, Backend::Disabled | Backend::Acp)
            && !out.contains(&backend)
        {
            out.push(backend);
        }
    }
    out
}

fn clean_servers(servers: &[ServerProfile]) -> Vec<ServerProfile> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(servers.len());
    for profile in servers {
        let id = profile.id.trim().to_owned();
        if !is_valid_server_id(&id) || !seen.insert(id.clone()) {
            continue;
        }
        out.push(ServerProfile {
            id,
            name: profile.name.trim().to_owned(),
            url: normalize_server_url(&profile.url),
            enabled: profile.enabled,
        });
    }
    out
}

fn mirror_server_url(servers: &[ServerProfile]) -> String {
    servers
        .iter()
        .find(|s| s.is_active())
        .or_else(|| servers.first())
        .map(|s| s.url.clone())
        .unwrap_or_default()
}

/// 필드를 더할 때는 기본값만 정하면 옛 저장값이 그대로 읽힌다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub stt: Backend,
    pub llm: Backend,
    /// 외부 통신 차단 정책. 기본값 `Standard`.
    pub egress_policy: EgressPolicy,
    /// `DeviceOnly` 모드에서 모델 내려받기를 일시적으로 허용한다(기본 꺼짐).
    pub allow_model_download_in_device_only: bool,
    /// `DeviceOnly` 모드에서 loopback MCP 수신을 허용한다(기본 꺼짐).
    pub allow_loopback_mcp_in_device_only: bool,
    /// 캘린더 뷰에서 함께 표시할 로컬 캘린더 ID 목록(기본 빈 목록).
    pub visible_calendar_ids: Vec<String>,
    /// 요약 시 겹치는 선택된 로컬 캘린더 일정 제목을 참고 맥락으로 전달한다(기본 꺼짐, DeviceOnly 외부 미전송).
    #[serde(default)]
    pub use_calendar_context_for_summary: bool,
    /// 수동 회의 세션에서 무음 알림까지의 시간(ms). 0이면 끔.
    pub session_idle_reminder_ms: i64,
    /// 원본 오디오 보관 정책(기본 7일 보관).
    pub audio_retention: AudioRetention,
    /// 전사 예비 처리 경로. 기본값은 빈 목록(자동 전환 없음).
    pub stt_fallbacks: Vec<Backend>,
    /// LLM 예비 처리 경로. 기본값은 빈 목록(자동 전환 없음).
    pub llm_fallbacks: Vec<Backend>,
    /// 말하는 언어(`ko`, `en`). 비어 있으면 자동 감지.
    pub speech_language: String,
    /// 이름과 용어. 요약과 질문에, 그리고 지원하는 업체의 전사에 넘긴다. 저장할 때 [`clean_terms`]를 거친다.
    pub terms: Vec<String>,
    /// 전사 교정 규칙. 저장할 때 [`clean_rules`]를 거친다.
    #[serde(default)]
    pub replacements: Vec<ReplacementRule>,
    pub cloud_stt: CloudStt,
    pub cloud_llm: CloudLlm,
    /// 비어 있으면 업체별 기본 모델. 하위 호환 미러 필드다.
    pub cloud_stt_model: String,
    pub cloud_llm_model: String,
    /// 제공자별 선택 STT 모델(`CloudStt::as_str()` -> 모델명).
    #[serde(default)]
    pub cloud_stt_models: BTreeMap<String, String>,
    /// 제공자별 선택 LLM 모델(`CloudLlm::as_str()` -> 모델명).
    #[serde(default)]
    pub cloud_llm_models: BTreeMap<String, String>,
    pub custom_llm_url: String,
    pub custom_llm_model: String,
    /// Custom LLM 요청에 붙일 추가 HTTP 헤더.
    #[serde(default)]
    pub custom_llm_headers: Vec<CustomHeader>,
    /// 위젯 기본 입력 소스. 빈 값이면 플랫폼 기본값을 쓴다.
    #[serde(default)]
    pub widget_input_source: String,
    /// Omi 버튼 `ToggleRecording` 입력 소스(`"omi"` 기본 | `"phone_mic"` 선택). `widget_input_source`와 독립이다.
    #[serde(default)]
    pub button_toggle_source: String,
    /// macOS 로컬 ACP 에이전트 ID(`claude-haiku`, `claude-sonnet`, `codex`, `antigravity`, `opencode`, `custom`).
    #[serde(default)]
    pub acp_agent_id: String,
    /// 사용자 지정 ACP 실행 파일 경로/이름(셸 미사용).
    #[serde(default)]
    pub acp_custom_command: String,
    /// 사용자 지정 ACP 실행 인자 배열(셸 미사용).
    #[serde(default)]
    pub acp_custom_args: Vec<String>,
    /// 하위 호환 미러 필드. 저장 시 첫 번째 활성 프로파일(없으면 첫 프로파일)의 주소로 맞춘다.
    pub server_url: String,
    /// 자체 서버 프로파일. 인덱스 0이 1순위다.
    pub servers: Vec<ServerProfile>,
    pub on_device_stt_model: String,
    /// 코어 내장 TinyASR 스레드 수. 0이면 자동(코어 수 기준 최대 4스레드).
    pub tinyasr_threads: u8,
    pub on_device_llm_model: String,
    /// 고른 폴더를 플랫폼이 알아보는 값. 비어 있으면 Markdown을 쓰지 않는다.
    pub vault_folder: String,
    /// 노트의 경로 틀. 비어 있으면 [`crate::path_rule::PathRuleKind::default_rule`]이다.
    pub note_path_rule: String,
    pub daily_path_rule: String,
    /// 하루의 대화를 묶는 날짜 노트를 쓴다.
    pub daily_notes: bool,
    pub saved_device_id: String,
    pub saved_device_name: String,
    /// 사용자가 녹음을 껐다. 다시 켤 때까지 기기가 붙어도 녹음하지 않는다.
    pub recording_paused: bool,
    /// Omi 버튼 1회 누르기 동작.
    pub button_single_tap: ButtonAction,
    /// Omi 버튼 2회 누르기 동작.
    pub button_double_tap: ButtonAction,
    /// 폰의 MCP 서버를 켠다. 여는 일은 앱이 한다.
    pub mcp_enabled: bool,
    /// 앱 표시 언어. 비어 있으면 시스템을 따른다.
    pub app_language: String,
    pub notify_battery: bool,
    pub notify_task_reminders: bool,
    pub notify_processing: bool,
    pub exact_task_reminders: bool,
    pub capture_ble_session: bool,
    pub rationale_shown: bool,
    pub battery_prompt_shown: bool,
    /// 모델 이름마다의 단가. 기본 단가를 덮어쓴다.
    pub llm_prices: HashMap<String, LlmPrice>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // 녹음과 전사는 키와 네트워크 없이 시작한다. 요약은 폰에서 돌리기 무거워 업체에 맡기고, 키를
            // 넣을 때까지 기다린다.
            stt: Backend::OnDevice,
            llm: Backend::Cloud,
            egress_policy: EgressPolicy::Standard,
            allow_model_download_in_device_only: false,
            allow_loopback_mcp_in_device_only: false,
            visible_calendar_ids: Vec::new(),
            use_calendar_context_for_summary: false,
            session_idle_reminder_ms: DEFAULT_IDLE_REMINDER_MS,
            audio_retention: AudioRetention::Keep7Days,
            stt_fallbacks: Vec::new(),
            llm_fallbacks: Vec::new(),
            speech_language: String::new(),
            terms: Vec::new(),
            replacements: Vec::new(),
            cloud_stt: CloudStt::Gemini,
            cloud_llm: CloudLlm::Gemini,
            cloud_stt_model: String::new(),
            cloud_llm_model: String::new(),
            cloud_stt_models: BTreeMap::new(),
            cloud_llm_models: BTreeMap::new(),
            custom_llm_url: String::new(),
            custom_llm_model: String::new(),
            custom_llm_headers: Vec::new(),
            widget_input_source: String::new(),
            button_toggle_source: BUTTON_TOGGLE_SOURCE_OMI.into(),
            acp_agent_id: String::new(),
            acp_custom_command: String::new(),
            acp_custom_args: Vec::new(),
            server_url: String::new(),
            servers: Vec::new(),
            on_device_stt_model: String::new(),
            tinyasr_threads: 0,
            on_device_llm_model: String::new(),
            vault_folder: String::new(),
            note_path_rule: String::new(),
            daily_path_rule: String::new(),
            daily_notes: true,
            saved_device_id: String::new(),
            saved_device_name: String::new(),
            recording_paused: false,
            button_single_tap: ButtonAction::Ask,
            button_double_tap: ButtonAction::SaveConversation,
            mcp_enabled: false,
            app_language: String::new(),
            notify_battery: true,
            notify_task_reminders: true,
            notify_processing: true,
            exact_task_reminders: false,
            capture_ble_session: false,
            rationale_shown: false,
            battery_prompt_shown: false,
            llm_prices: HashMap::new(),
        }
    }
}

impl Settings {
    pub fn load(store: &Store) -> Result<Self> {
        let mut settings: Self = store.get("settings")?.unwrap_or_default();
        settings.migrate_legacy_server();
        settings.migrate_legacy_models();
        settings.button_toggle_source =
            normalize_button_toggle_source(&settings.button_toggle_source).into();
        Ok(settings)
    }

    pub fn save(&self, store: &Store) -> Result<()> {
        let prev: Option<Self> = store.get("settings")?;
        let normalized = self.normalized(prev.as_ref());
        store.put("settings", &normalized)
    }

    /// 지정한 클라우드 STT 제공자의 선택 모델명. 맵에 없으면 현재 활성 제공자 단일 필드로 폴백한다.
    pub fn cloud_stt_model_for(&self, provider: CloudStt) -> &str {
        if let Some(model) = self
            .cloud_stt_models
            .get(provider.as_str())
            .map(String::as_str)
            .filter(|m| !m.trim().is_empty())
        {
            return model;
        }
        if self.cloud_stt == provider {
            return self.cloud_stt_model.trim();
        }
        ""
    }

    /// 지정한 클라우드 STT 제공자의 선택 모델명을 저장하고 활성 제공자면 단일 필드를 미러링한다.
    pub fn set_cloud_stt_model(&mut self, provider: CloudStt, model: &str) {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            self.cloud_stt_models.remove(provider.as_str());
        } else {
            self.cloud_stt_models
                .insert(provider.as_str().into(), trimmed.into());
        }
        if self.cloud_stt == provider {
            self.cloud_stt_model = trimmed.into();
        }
    }

    /// 지정한 클라우드 LLM 제공자의 선택 모델명. 맵에 없으면 하위 호환 단일 필드로 폴백한다.
    pub fn cloud_llm_model_for(&self, provider: CloudLlm) -> &str {
        if let Some(model) = self
            .cloud_llm_models
            .get(provider.as_str())
            .map(String::as_str)
            .filter(|m| !m.trim().is_empty())
        {
            return model;
        }
        if provider == CloudLlm::Custom {
            let custom = self.custom_llm_model.trim();
            if !custom.is_empty() {
                return custom;
            }
        }
        if self.cloud_llm == provider {
            return self.cloud_llm_model.trim();
        }
        ""
    }

    /// 지정한 클라우드 LLM 제공자의 선택 모델명을 저장하고 하위 호환 단일 필드를 미러링한다.
    pub fn set_cloud_llm_model(&mut self, provider: CloudLlm, model: &str) {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            self.cloud_llm_models.remove(provider.as_str());
        } else {
            self.cloud_llm_models
                .insert(provider.as_str().into(), trimmed.into());
        }
        if provider == CloudLlm::Custom {
            self.custom_llm_model = trimmed.into();
        }
        if self.cloud_llm == provider {
            self.cloud_llm_model = trimmed.into();
        }
    }

    /// 저장 전 정규화 규칙을 적용한 사본.
    pub(crate) fn normalized(&self, prev: Option<&Self>) -> Self {
        let terms = clean_terms(&self.terms);
        let replacements = clean_rules(&self.replacements);
        let mut servers = clean_servers(&self.servers);
        let raw_url = normalize_server_url(&self.server_url);
        let server_url = if !servers.is_empty() {
            mirror_server_url(&servers)
        } else if raw_url.is_empty() {
            String::new()
        } else if let Some(prev) = prev
            && !prev.servers.is_empty()
            && (normalize_server_url(&prev.server_url) == raw_url
                || prev
                    .servers
                    .iter()
                    .any(|s| normalize_server_url(&s.url) == raw_url))
        {
            // 사용자가 서버 목록을 모두 지웠지만 구 `server_url` 미러 필드가 그대로 남아 있는 경우.
            String::new()
        } else {
            // 구 설정 경로나 테스트가 `server_url`만 직접 지정한 경우.
            servers.push(ServerProfile {
                id: DEFAULT_SERVER_ID.into(),
                name: String::new(),
                url: raw_url.clone(),
                enabled: true,
            });
            raw_url
        };
        let (cloud_stt_models, cloud_stt_model) = normalize_single_provider_models(
            &self.cloud_stt_models,
            self.cloud_stt.as_str(),
            &self.cloud_stt_model,
            prev.map(|p| {
                (
                    &p.cloud_stt_models,
                    p.cloud_stt.as_str(),
                    p.cloud_stt_model.as_str(),
                )
            }),
        );
        let (cloud_llm_models, cloud_llm_model, custom_llm_model) = normalize_llm_provider_models(
            &self.cloud_llm_models,
            self.cloud_llm,
            &self.cloud_llm_model,
            &self.custom_llm_model,
            prev,
        );
        let stt = if matches!(self.stt, Backend::Disabled | Backend::Acp) {
            Backend::OnDevice
        } else {
            self.stt
        };
        let stt_fallbacks = clean_stt_fallbacks(stt, &self.stt_fallbacks);
        let llm_fallbacks = clean_fallbacks(self.llm, &self.llm_fallbacks);
        let tinyasr_threads = self.tinyasr_threads.min(8);
        let mut seen_cals = HashSet::new();
        let visible_calendar_ids: Vec<String> = self
            .visible_calendar_ids
            .iter()
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty() && seen_cals.insert(id.clone()))
            .collect();
        let session_idle_reminder_ms = self.session_idle_reminder_ms.max(0);
        let widget_input_source = self.widget_input_source.trim().to_owned();
        let button_toggle_source =
            normalize_button_toggle_source(&self.button_toggle_source).into();
        let acp_agent_id = self.acp_agent_id.trim().to_owned();
        let acp_custom_command = self.acp_custom_command.trim().to_owned();
        Self {
            stt,
            terms,
            replacements,
            cloud_stt_model,
            cloud_llm_model,
            cloud_stt_models,
            cloud_llm_models,
            custom_llm_model,
            widget_input_source,
            button_toggle_source,
            acp_agent_id,
            acp_custom_command,
            servers,
            server_url,
            stt_fallbacks,
            llm_fallbacks,
            tinyasr_threads,
            visible_calendar_ids,
            session_idle_reminder_ms,
            ..self.clone()
        }
    }

    /// 활성 상태이고 주소가 비어 있지 않은 서버 프로파일을 우선순위 순으로 돌려준다.
    pub fn active_servers(&self) -> Vec<&ServerProfile> {
        self.servers.iter().filter(|s| s.is_active()).collect()
    }

    fn migrate_legacy_server(&mut self) {
        if self.servers.is_empty() {
            let url = normalize_server_url(&self.server_url);
            if !url.is_empty() {
                self.server_url = url.clone();
                self.servers.push(ServerProfile {
                    id: DEFAULT_SERVER_ID.into(),
                    name: String::new(),
                    url,
                    enabled: true,
                });
            }
        }
    }

    fn migrate_legacy_models(&mut self) {
        self.cloud_stt_models = clean_model_map(&self.cloud_stt_models);
        let stt_key = self.cloud_stt.as_str();
        let stt_single = self.cloud_stt_model.trim();
        if !self.cloud_stt_models.contains_key(stt_key) && !stt_single.is_empty() {
            self.cloud_stt_models
                .insert(stt_key.into(), stt_single.into());
        }
        self.cloud_stt_model = self
            .cloud_stt_models
            .get(stt_key)
            .cloned()
            .unwrap_or_default();

        self.cloud_llm_models = clean_model_map(&self.cloud_llm_models);
        let custom_key = CloudLlm::Custom.as_str();
        let custom_single = self.custom_llm_model.trim();
        if !self.cloud_llm_models.contains_key(custom_key) && !custom_single.is_empty() {
            self.cloud_llm_models
                .insert(custom_key.into(), custom_single.into());
        }
        let llm_key = self.cloud_llm.as_str();
        let llm_single = self.cloud_llm_model.trim();
        if !self.cloud_llm_models.contains_key(llm_key) && !llm_single.is_empty() {
            self.cloud_llm_models
                .insert(llm_key.into(), llm_single.into());
        }
        self.custom_llm_model = self
            .cloud_llm_models
            .get(custom_key)
            .cloned()
            .unwrap_or_default();
        self.cloud_llm_model = self
            .cloud_llm_models
            .get(llm_key)
            .cloned()
            .unwrap_or_default();
    }
}

fn clean_model_map(models: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    models
        .iter()
        .filter_map(|(k, v)| {
            let key = k.trim();
            let val = v.trim();
            (!key.is_empty() && !val.is_empty()).then(|| (key.to_owned(), val.to_owned()))
        })
        .collect()
}

fn apply_map_value(map: &mut BTreeMap<String, String>, key: &str, value: &str) {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        map.remove(key);
    } else {
        map.insert(key.into(), trimmed.into());
    }
}

fn normalize_single_provider_models(
    raw_map: &BTreeMap<String, String>,
    key: &str,
    raw_single: &str,
    prev: Option<(&BTreeMap<String, String>, &str, &str)>,
) -> (BTreeMap<String, String>, String) {
    let mut map = clean_model_map(raw_map);
    let single = raw_single.trim();
    let prev_map = prev.map(|(m, _, _)| clean_model_map(m));
    let map_key_changed = prev_map
        .as_ref()
        .is_some_and(|pm| pm.get(key) != map.get(key));
    let single_changed = prev.is_some_and(|(_, _, ps)| ps.trim() != single);
    let provider_changed = prev.is_some_and(|(_, pk, _)| pk != key);

    if !map.contains_key(key)
        && !single.is_empty()
        && (!provider_changed || single_changed)
        && (!map_key_changed || map.is_empty())
    {
        map.insert(key.into(), single.into());
    } else if single_changed && !map_key_changed && (!provider_changed || !single.is_empty()) {
        apply_map_value(&mut map, key, single);
    }
    let mirrored = map.get(key).cloned().unwrap_or_default();
    (map, mirrored)
}

fn normalize_llm_provider_models(
    raw_map: &BTreeMap<String, String>,
    provider: CloudLlm,
    raw_single: &str,
    raw_custom: &str,
    prev: Option<&Settings>,
) -> (BTreeMap<String, String>, String, String) {
    let mut map = clean_model_map(raw_map);
    let custom_key = CloudLlm::Custom.as_str();
    let llm_key = provider.as_str();
    let single = raw_single.trim();
    let custom = raw_custom.trim();
    let prev_map = prev.map(|p| clean_model_map(&p.cloud_llm_models));

    let custom_map_changed = prev_map
        .as_ref()
        .is_some_and(|pm| pm.get(custom_key) != map.get(custom_key));
    let custom_changed = prev.is_some_and(|p| p.custom_llm_model.trim() != custom);
    if !map.contains_key(custom_key)
        && !custom.is_empty()
        && (!custom_map_changed || map.is_empty())
    {
        map.insert(custom_key.into(), custom.into());
    } else if custom_changed && !custom_map_changed {
        apply_map_value(&mut map, custom_key, custom);
    }

    let llm_map_changed = prev_map
        .as_ref()
        .is_some_and(|pm| pm.get(llm_key) != map.get(llm_key));
    let single_changed = prev.is_some_and(|p| p.cloud_llm_model.trim() != single);
    let provider_changed = prev.is_some_and(|p| p.cloud_llm != provider);
    if provider == CloudLlm::Custom {
        // Custom에서는 `custom_llm_model` 변경이 우선이며, `cloud_llm_model`만 바뀐 구 호출도 수용한다.
        if !custom_changed && !custom_map_changed && single_changed && !provider_changed {
            apply_map_value(&mut map, custom_key, single);
        } else if !map.contains_key(custom_key)
            && !single.is_empty()
            && (!provider_changed || single_changed)
            && (!llm_map_changed || map.is_empty())
        {
            map.insert(custom_key.into(), single.into());
        }
    } else if !map.contains_key(llm_key)
        && !single.is_empty()
        && (!provider_changed || single_changed)
        && (!llm_map_changed || map.is_empty())
    {
        map.insert(llm_key.into(), single.into());
    } else if single_changed && !llm_map_changed && (!provider_changed || !single.is_empty()) {
        apply_map_value(&mut map, llm_key, single);
    }

    let custom_mirrored = map.get(custom_key).cloned().unwrap_or_default();
    let llm_mirrored = map.get(llm_key).cloned().unwrap_or_default();
    (map, llm_mirrored, custom_mirrored)
}

/// 클라우드 사용량. 온디바이스와 자체 서버는 세지 않는다.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    /// 모델 이름마다 전사한 초.
    pub stt_seconds: BTreeMap<String, f64>,
    /// 모델 이름마다 (입력, 출력) 토큰.
    pub llm_tokens: BTreeMap<String, (u64, u64)>,
}

impl Usage {
    pub fn load(store: &Store) -> Result<Self> {
        Ok(store.get("usage")?.unwrap_or_default())
    }

    pub fn reset(store: &Store) -> Result<()> {
        store.put("usage", &Self::default())
    }

    pub fn add_stt(store: &Store, model: &str, seconds: f64) -> Result<()> {
        let mut usage = Self::load(store)?;
        *usage.stt_seconds.entry(model.into()).or_default() += seconds;
        store.put("usage", &usage)
    }

    pub fn add_llm(store: &Store, model: &str, input: u64, output: u64) -> Result<()> {
        let mut usage = Self::load(store)?;
        let entry = usage.llm_tokens.entry(model.into()).or_default();
        entry.0 += input;
        entry.1 += output;
        store.put("usage", &usage)
    }

    /// 예상 비용(달러). 단가를 모르는 모델이 하나라도 있으면 `None`이다. 0으로 보이면 안 된다.
    pub fn cost(&self, settings: &Settings) -> Option<f64> {
        let mut total = 0.0;
        for (model, seconds) in &self.stt_seconds {
            total += seconds / 3_600.0 * stt_price(model)?;
        }
        for (model, (input, output)) in &self.llm_tokens {
            let price = settings
                .llm_prices
                .get(model)
                .copied()
                .or_else(|| llm_price(model))?;
            total += (*input as f64 * price.input + *output as f64 * price.output) / 1e6;
        }
        Some(total)
    }
}

/// 실시간 한 시간당 달러. 출처와 확인 날짜는 docs/13-model-selection.md §6.
fn stt_price(model: &str) -> Option<f64> {
    match model {
        "gemini-transcribe-live-1" => Some(0.384),
        "gemini-transcribe-1" => Some(0.192),
        "nova-3" => Some(0.288),
        _ => None,
    }
}

fn llm_price(model: &str) -> Option<LlmPrice> {
    let (input, output) = match model {
        "gemini-3.5-flash-lite" => (0.30, 2.50),
        "gpt-6-luna" => (0.10, 0.50),
        "claude-haiku-5-5" => (0.10, 0.50),
        _ => return None,
    };
    Some(LlmPrice { input, output })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_need_no_key_and_old_values_still_load() {
        let store = Store::open_in_memory().unwrap();
        let mut settings = Settings::load(&store).unwrap();
        assert_eq!(
            (settings.stt, settings.llm),
            (Backend::OnDevice, Backend::Cloud)
        );
        settings.server_url = "https://mac.local".into();
        settings.save(&store).unwrap();
        let loaded = Settings::load(&store).unwrap();
        assert_eq!(loaded.server_url, "https://mac.local");
        assert_eq!(
            loaded.servers,
            [ServerProfile {
                id: DEFAULT_SERVER_ID.into(),
                name: String::new(),
                url: "https://mac.local".into(),
                enabled: true,
            }]
        );
        assert!(loaded.stt_fallbacks.is_empty() && loaded.llm_fallbacks.is_empty());

        // 필드가 적은 옛 값과 모르는 필드가 든 새 값.
        store
            .put(
                "settings",
                &serde_json::json!({"stt": "cloud", "future": 1}),
            )
            .unwrap();
        let old = Settings::load(&store).unwrap();
        assert_eq!((old.stt, old.notify_battery), (Backend::Cloud, true));
        assert!(!old.recording_paused && !old.mcp_enabled);
        assert!(old.daily_notes && old.note_path_rule.is_empty());
        assert_eq!(old.button_single_tap, ButtonAction::Ask);
        assert_eq!(old.button_double_tap, ButtonAction::SaveConversation);
        assert!(old.servers.is_empty() && old.stt_fallbacks.is_empty());
        assert!(old.replacements.is_empty());
    }

    #[test]
    fn legacy_server_url_migrates_idempotently_and_mirrors_on_save() {
        let store = Store::open_in_memory().unwrap();
        store
            .put(
                "settings",
                &serde_json::json!({"stt": "server", "server_url": " https://mac.local:7443/ "}),
            )
            .unwrap();

        let first = Settings::load(&store).unwrap();
        let second = Settings::load(&store).unwrap();
        assert_eq!(first, second);
        assert_eq!(
            first.servers,
            [ServerProfile {
                id: DEFAULT_SERVER_ID.into(),
                name: String::new(),
                url: "https://mac.local:7443".into(),
                enabled: true,
            }]
        );
        assert_eq!(first.server_url, "https://mac.local:7443");

        // 1순위가 비활성이면 첫 활성 프로파일 주소를 미러링한다.
        let multi = Settings {
            servers: vec![
                ServerProfile {
                    id: "mac".into(),
                    name: " Mac mini ".into(),
                    url: " https://mac.local/ ".into(),
                    enabled: false,
                },
                ServerProfile {
                    id: "linux".into(),
                    name: "Linux".into(),
                    url: "https://linux.local///".into(),
                    enabled: true,
                },
                ServerProfile {
                    id: "bad id!".into(),
                    name: "ignored".into(),
                    url: "https://bad.local".into(),
                    enabled: true,
                },
                ServerProfile {
                    id: "linux".into(),
                    name: "dup".into(),
                    url: "https://dup.local".into(),
                    enabled: true,
                },
            ],
            ..first
        };
        multi.save(&store).unwrap();
        let loaded = Settings::load(&store).unwrap();
        assert_eq!(loaded.servers.len(), 2);
        assert_eq!(loaded.servers[0].name, "Mac mini");
        assert_eq!(loaded.servers[0].url, "https://mac.local");
        assert_eq!(loaded.servers[1].url, "https://linux.local");
        assert_eq!(loaded.server_url, "https://linux.local");

        // 모두 비활성이면 첫 프로파일 주소를 미러링한다.
        let mut all_disabled = loaded.clone();
        for server in &mut all_disabled.servers {
            server.enabled = false;
        }
        all_disabled.save(&store).unwrap();
        assert_eq!(
            Settings::load(&store).unwrap().server_url,
            "https://mac.local"
        );

        // 모든 서버를 지워 저장하면 구 server_url 미러가 남아 있어도 되살아나지 않는다.
        let cleared = Settings {
            servers: Vec::new(),
            ..all_disabled
        };
        cleared.save(&store).unwrap();
        let after = Settings::load(&store).unwrap();
        assert!(after.servers.is_empty());
        assert!(after.server_url.is_empty());
    }

    #[test]
    fn fallbacks_remove_primary_and_duplicates_preserving_order() {
        let store = Store::open_in_memory().unwrap();
        let settings = Settings {
            stt: Backend::Server,
            stt_fallbacks: vec![
                Backend::Server,
                Backend::Cloud,
                Backend::OnDevice,
                Backend::Cloud,
            ],
            llm: Backend::OnDevice,
            llm_fallbacks: vec![
                Backend::OnDevice,
                Backend::Server,
                Backend::Cloud,
                Backend::Server,
            ],
            ..Settings::default()
        };
        settings.save(&store).unwrap();
        let loaded = Settings::load(&store).unwrap();
        assert_eq!(loaded.stt_fallbacks, [Backend::Cloud, Backend::OnDevice]);
        assert_eq!(loaded.llm_fallbacks, [Backend::Server, Backend::Cloud]);
    }

    #[test]
    fn button_actions_serialize_as_snake_case_and_round_trip() {
        let cases = [
            (ButtonAction::None, "\"none\""),
            (ButtonAction::ToggleRecording, "\"toggle_recording\""),
            (ButtonAction::SaveConversation, "\"save_conversation\""),
            (ButtonAction::Ask, "\"ask\""),
        ];
        for (action, json) in cases {
            assert_eq!(serde_json::to_string(&action).unwrap(), json);
            assert_eq!(serde_json::from_str::<ButtonAction>(json).unwrap(), action);
        }

        let store = Store::open_in_memory().unwrap();
        let settings = Settings {
            button_single_tap: ButtonAction::ToggleRecording,
            button_double_tap: ButtonAction::None,
            ..Settings::default()
        };
        settings.save(&store).unwrap();
        let loaded = Settings::load(&store).unwrap();
        assert_eq!(loaded.button_single_tap, ButtonAction::ToggleRecording);
        assert_eq!(loaded.button_double_tap, ButtonAction::None);
    }

    #[test]
    fn saved_terms_are_bounded_and_have_no_control_characters() {
        let store = Store::open_in_memory().unwrap();
        let long = "가".repeat(51);
        let mut terms: Vec<String> = [" 민서\n\u{0}김 ", "C", "C++", "c", "", "\t", &long]
            .map(str::to_owned)
            .into();
        let settings = |terms: &[String]| Settings {
            terms: terms.to_vec(),
            ..Settings::default()
        };
        settings(&terms).save(&store).unwrap();
        let saved = Settings::load(&store).unwrap().terms;
        assert_eq!(saved, ["민서 김", "C", "C++"]);

        terms.extend((0..200).map(|n| format!("용어{n}")));
        settings(&terms).save(&store).unwrap();
        let saved = Settings::load(&store).unwrap().terms;
        assert_eq!((saved.len(), saved[99].as_str()), (100, "용어96"));
    }

    #[test]
    fn saved_replacements_are_normalized() {
        let store = Store::open_in_memory().unwrap();
        let settings = Settings {
            replacements: vec![
                ReplacementRule {
                    from: " 리버오미 ".into(),
                    to: " LibreOmi ".into(),
                    ignore_case: true,
                },
                ReplacementRule {
                    from: "".into(),
                    to: "무시".into(),
                    ignore_case: true,
                },
                ReplacementRule {
                    from: "리버오미".into(),
                    to: "중복".into(),
                    ignore_case: false,
                },
            ],
            ..Settings::default()
        };
        settings.save(&store).unwrap();
        let saved = Settings::load(&store).unwrap().replacements;
        assert_eq!(
            saved,
            [ReplacementRule {
                from: "리버오미".into(),
                to: "LibreOmi".into(),
                ignore_case: true,
            }]
        );
    }

    #[test]
    fn usage_adds_up_and_unknown_prices_are_not_zero() {
        let store = Store::open_in_memory().unwrap();
        let mut settings = Settings::default();
        assert_eq!(Usage::load(&store).unwrap().cost(&settings), Some(0.0));
        Usage::add_stt(&store, "nova-3", 1_800.0).unwrap();
        Usage::add_stt(&store, "nova-3", 1_800.0).unwrap();
        Usage::add_llm(&store, "claude-haiku-5-5", 1_000_000, 2_000_000).unwrap();
        let cost = Usage::load(&store).unwrap().cost(&settings).unwrap();
        assert!((cost - 1.388).abs() < 1e-9, "{cost}");

        Usage::add_llm(&store, "my-model", 1_000_000, 0).unwrap();
        let usage = Usage::load(&store).unwrap();
        assert_eq!(usage.cost(&settings), None);
        let price = LlmPrice {
            input: 1.0,
            output: 1.0,
        };
        settings.llm_prices.insert("my-model".into(), price);
        assert!((usage.cost(&settings).unwrap() - 2.388).abs() < 1e-9);
        Usage::reset(&store).unwrap();
        assert_eq!(Usage::load(&store).unwrap(), Usage::default());
    }

    #[test]
    fn audio_retention_defaults_to_keep_7_days_and_roundtrips() {
        assert_eq!(AudioRetention::default(), AudioRetention::Keep7Days);
        assert_eq!(
            Settings::default().audio_retention,
            AudioRetention::Keep7Days
        );
        let json = serde_json::to_string(&AudioRetention::Keep7Days).unwrap();
        assert_eq!(json, "\"keep7_days\"");
        assert_eq!(
            serde_json::from_str::<AudioRetention>(&json).unwrap(),
            AudioRetention::Keep7Days
        );
        let store = Store::open_in_memory().unwrap();
        let settings = Settings {
            audio_retention: AudioRetention::DeleteAfterTranscribe,
            ..Settings::default()
        };
        settings.save(&store).unwrap();
        assert_eq!(
            Settings::load(&store).unwrap().audio_retention,
            AudioRetention::DeleteAfterTranscribe
        );
    }

    #[test]
    fn provider_enum_keys_match_serde_names() {
        for provider in [CloudStt::Gemini, CloudStt::Deepgram] {
            assert_eq!(
                serde_json::to_string(&provider).unwrap(),
                format!("\"{}\"", provider.as_str())
            );
        }
        for provider in [
            CloudLlm::Gemini,
            CloudLlm::OpenAi,
            CloudLlm::Anthropic,
            CloudLlm::Custom,
        ] {
            assert_eq!(
                serde_json::to_string(&provider).unwrap(),
                format!("\"{}\"", provider.as_str())
            );
        }
    }

    #[test]
    fn legacy_models_migrate_mirror_and_preserve_across_provider_switches() {
        let store = Store::open_in_memory().unwrap();
        store
            .put(
                "settings",
                &serde_json::json!({
                    "cloud_stt": "deepgram",
                    "cloud_stt_model": "nova-3",
                    "cloud_llm": "open_ai",
                    "cloud_llm_model": "gpt-6-mini",
                    "custom_llm_model": "my-custom"
                }),
            )
            .unwrap();

        let loaded = Settings::load(&store).unwrap();
        assert_eq!(loaded.cloud_stt_model_for(CloudStt::Deepgram), "nova-3");
        assert_eq!(
            loaded.cloud_stt_models.get("deepgram").map(String::as_str),
            Some("nova-3")
        );
        assert_eq!(loaded.cloud_llm_model_for(CloudLlm::OpenAi), "gpt-6-mini");
        assert_eq!(loaded.cloud_llm_model_for(CloudLlm::Custom), "my-custom");

        // 제공자만 전환해도 이전 제공자 모델은 보존되고 새 제공자 단일 필드는 덮어쓰지 않는다.
        let mut switched = loaded;
        switched.cloud_llm = CloudLlm::Anthropic;
        switched.save(&store).unwrap();
        let after_switch = Settings::load(&store).unwrap();
        assert_eq!(after_switch.cloud_llm_model, "");
        assert_eq!(
            after_switch.cloud_llm_model_for(CloudLlm::OpenAi),
            "gpt-6-mini"
        );
        assert_eq!(
            after_switch.cloud_llm_model_for(CloudLlm::Custom),
            "my-custom"
        );

        // 헬퍼로 각 제공자 모델을 저장하고 Custom으로 전환 시 미러링되는지 확인.
        let mut edited = after_switch;
        edited.set_cloud_llm_model(CloudLlm::Anthropic, "claude-sonnet");
        edited.set_cloud_llm_model(CloudLlm::Gemini, "gemini-flash");
        edited.save(&store).unwrap();
        let saved = Settings::load(&store).unwrap();
        assert_eq!(saved.cloud_llm_model, "claude-sonnet");
        assert_eq!(saved.cloud_llm_model_for(CloudLlm::OpenAi), "gpt-6-mini");
        assert_eq!(saved.cloud_llm_model_for(CloudLlm::Gemini), "gemini-flash");
        assert_eq!(
            saved.cloud_llm_model_for(CloudLlm::Anthropic),
            "claude-sonnet"
        );

        // 구 단일 필드 수정(맵 미수정)도 정상 반영된다.
        let mut legacy_edit = saved;
        legacy_edit.cloud_llm_model = "claude-opus".into();
        legacy_edit.save(&store).unwrap();
        assert_eq!(
            Settings::load(&store)
                .unwrap()
                .cloud_llm_model_for(CloudLlm::Anthropic),
            "claude-opus"
        );

        // Custom 전환 및 모델 비우기.
        let mut to_custom = Settings::load(&store).unwrap();
        to_custom.cloud_llm = CloudLlm::Custom;
        to_custom.save(&store).unwrap();
        let on_custom = Settings::load(&store).unwrap();
        assert_eq!(on_custom.cloud_llm_model, "my-custom");
        assert_eq!(on_custom.custom_llm_model, "my-custom");

        let mut cleared = on_custom;
        cleared.set_cloud_llm_model(CloudLlm::Custom, "");
        cleared.save(&store).unwrap();
        let after_clear = Settings::load(&store).unwrap();
        assert!(after_clear.cloud_llm_model.is_empty());
        assert!(after_clear.custom_llm_model.is_empty());
        assert!(!after_clear.cloud_llm_models.contains_key("custom"));
    }

    #[test]
    fn custom_header_validation_rejects_reserved_crlf_and_bad_names() {
        assert_eq!(
            opencode_go_header(),
            CustomHeader {
                name: "x-opencode-session".into(),
                value: "weft-{{session_id}}".into(),
            }
        );
        assert!(validate_custom_header("x-opencode-session", "weft-{{session_id}}").is_ok());
        assert!(validate_custom_header("X-Team-Id", "alpha 1").is_ok());
        assert!(validate_custom_header("X-Empty-Val", "").is_ok());

        for name in [
            "",
            "X Bad",
            " X-Lead",
            "X-Trail ",
            "X:Colon",
            "X\r\nInjected",
            "Authorization",
            "authorization",
            "HOST",
            "Content-Length",
            "transfer-encoding",
        ] {
            assert!(validate_custom_header(name, "ok").is_err(), "{name:?}");
        }

        for bad_val in ["a\rb", "a\nb", "a\0b", "a\tb", "한글"] {
            let err = validate_custom_header("X-Test", bad_val).unwrap_err();
            assert!(!err.contains(bad_val));
        }
    }

    #[test]
    fn custom_headers_and_widget_input_source_default_and_roundtrip() {
        let store = Store::open_in_memory().unwrap();
        let defaults = Settings::load(&store).unwrap();
        assert!(defaults.custom_llm_headers.is_empty());
        assert!(defaults.widget_input_source.is_empty());

        let settings = Settings {
            custom_llm_headers: vec![opencode_go_header()],
            widget_input_source: " phone_mic ".into(),
            ..defaults
        };
        settings.save(&store).unwrap();
        let loaded = Settings::load(&store).unwrap();
        assert_eq!(loaded.custom_llm_headers, vec![opencode_go_header()]);
        assert_eq!(loaded.widget_input_source, "phone_mic");
    }

    #[test]
    fn custom_header_debug_redacts_arbitrary_values_only() {
        let canary = "super-secret-header-token-123";
        let secret_header = CustomHeader {
            name: "x-api-token".into(),
            value: canary.into(),
        };
        let debug_secret = format!("{secret_header:?}");
        assert!(
            !debug_secret.contains(canary),
            "Debug must redact arbitrary header value"
        );
        assert!(debug_secret.contains("[redacted]"));
        assert!(debug_secret.contains("x-api-token"));

        let preset_debug = format!("{:?}", opencode_go_header());
        assert!(preset_debug.contains(OPENCODE_GO_SESSION_VALUE));
    }

    #[test]
    fn button_toggle_source_and_acp_fields_default_normalize_and_roundtrip() {
        assert_eq!(Backend::Acp.as_str(), "acp");
        assert_eq!(Backend::parse("acp"), Some(Backend::Acp));
        assert_eq!(serde_json::to_string(&Backend::Acp).unwrap(), "\"acp\"");

        let store = Store::open_in_memory().unwrap();
        // 구 JSON(신규 필드 없음) 역직렬화 하위 호환.
        store
            .put(
                "settings",
                &serde_json::json!({"widget_input_source": "phone_mic"}),
            )
            .unwrap();
        let legacy = Settings::load(&store).unwrap();
        assert_eq!(legacy.widget_input_source, "phone_mic");
        assert_eq!(legacy.button_toggle_source, BUTTON_TOGGLE_SOURCE_OMI);
        assert!(legacy.acp_agent_id.is_empty());
        assert!(legacy.acp_custom_command.is_empty());
        assert!(legacy.acp_custom_args.is_empty());

        // 미지원 값은 "omi"로 안전 정규화, "phone_mic"만 허용하며 widget_input_source와 독립이다.
        for raw in ["", "   ", "omi", "system_only", "PHONE_MIC", "unknown"] {
            assert_eq!(
                normalize_button_toggle_source(raw),
                BUTTON_TOGGLE_SOURCE_OMI
            );
        }
        assert_eq!(
            normalize_button_toggle_source(" phone_mic "),
            BUTTON_TOGGLE_SOURCE_PHONE_MIC
        );

        let settings = Settings {
            widget_input_source: "phone_mic".into(),
            button_toggle_source: "invalid".into(),
            stt: Backend::Acp,
            stt_fallbacks: vec![Backend::Acp, Backend::Disabled, Backend::Cloud],
            llm: Backend::Acp,
            llm_fallbacks: vec![Backend::Acp, Backend::Disabled, Backend::Cloud],
            acp_agent_id: " opencode ".into(),
            acp_custom_command: " /usr/local/bin/my-acp ".into(),
            acp_custom_args: vec!["--flag".into(), "val with space".into()],
            ..Settings::default()
        };
        settings.save(&store).unwrap();
        let loaded = Settings::load(&store).unwrap();
        assert_eq!(loaded.widget_input_source, "phone_mic");
        assert_eq!(loaded.button_toggle_source, BUTTON_TOGGLE_SOURCE_OMI);
        // Backend::Acp는 LLM 전용: STT/STT Fallback에서는 제외·대체되고 LLM/LLM Fallback에서는 허용된다.
        assert_eq!(loaded.stt, Backend::OnDevice);
        assert_eq!(loaded.stt_fallbacks, vec![Backend::Cloud]);
        assert_eq!(loaded.llm, Backend::Acp);
        assert_eq!(loaded.llm_fallbacks, vec![Backend::Cloud]);
        assert_eq!(loaded.acp_agent_id, "opencode");
        assert_eq!(loaded.acp_custom_command, "/usr/local/bin/my-acp");
        assert_eq!(
            loaded.acp_custom_args,
            vec!["--flag".to_owned(), "val with space".to_owned()]
        );

        // phone_mic 선택과 LLM fallback 내 Acp 허용 확인.
        let phone = Settings {
            button_toggle_source: " phone_mic ".into(),
            widget_input_source: "omi".into(),
            llm: Backend::OnDevice,
            llm_fallbacks: vec![Backend::Acp, Backend::Cloud, Backend::Acp],
            ..loaded
        };
        phone.save(&store).unwrap();
        let loaded_phone = Settings::load(&store).unwrap();
        assert_eq!(loaded_phone.button_toggle_source, "phone_mic");
        assert_eq!(loaded_phone.widget_input_source, "omi");
        assert_eq!(
            loaded_phone.llm_fallbacks,
            vec![Backend::Acp, Backend::Cloud]
        );
    }
}
