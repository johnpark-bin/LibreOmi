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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudLlm {
    Gemini,
    OpenAi,
    Anthropic,
    /// 주소를 직접 넣는 OpenAI 호환 서비스. 키가 없어도 된다.
    Custom,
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
    /// 비어 있으면 업체별 기본 모델.
    pub cloud_stt_model: String,
    pub cloud_llm_model: String,
    pub custom_llm_url: String,
    pub custom_llm_model: String,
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
            custom_llm_url: String::new(),
            custom_llm_model: String::new(),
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
        Ok(settings)
    }

    pub fn save(&self, store: &Store) -> Result<()> {
        let prev: Option<Self> = store.get("settings")?;
        let normalized = self.normalized(prev.as_ref());
        store.put("settings", &normalized)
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
        let stt = if self.stt == Backend::Disabled {
            Backend::OnDevice
        } else {
            self.stt
        };
        let stt_fallbacks = clean_fallbacks(stt, &self.stt_fallbacks);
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
        Self {
            stt,
            terms,
            replacements,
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
}
