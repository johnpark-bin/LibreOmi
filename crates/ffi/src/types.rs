//! 경계를 넘는 값. 코어의 타입은 `remote`로 그대로 내보인다.

use std::{collections::HashMap, io::ErrorKind};

use weft_core::{
    backend::BackendError,
    backup::BackupError,
    engine::EngineError,
    mcp::McpError,
    platform::PlatformError,
    protocol::Codec,
    sdcard::{Pending, SdError},
    store::{Recording, StoreError},
};
pub use weft_core::{
    backend::server::{EgressInfo, ModelStatus, QueueInfo, ServerInfo},
    backup::{BackupCounts, ImportMode, ImportReport},
    device::{DeviceStatus, DeviceStorage},
    diarization::{SpeakerProfile, SpeakerTurn},
    engine::{
        ActiveJob, QueueProgress, RetainedAudioAnchor, Snapshot as SessionSnapshot, StageProgress,
        Topic,
    },
    model::{
        Backend, ChatMessage, Conversation, ConversationSummary, DayBucket, Marker, MarkerKind,
        Memory, Segment, Source, Task,
    },
    path_rule::{PathRuleError, PathRuleKind},
    replacements::{CorrectionSuggestion, ReplacementRule},
    session::{Haptic, Link, Notice, State},
    settings::{
        AudioRetention, ButtonAction, CloudLlm, CloudStt, CohereOptions, CustomHeader,
        EgressPolicy, LlmPrice, LocalLlmOptions, NemotronOptions, OnDeviceModelOptions,
        QwenAsrOptions, SecretKey, SenseVoiceOptions, ServerProfile, TinyAsrOptions,
        WhisperOptions,
    },
    store::Job,
    transcript_format::{CopyOptions, CopyPreset},
};

#[uniffi::remote(Enum)]
pub enum Source {
    Omi,
    PhoneMic,
    Sdcard,
}

#[uniffi::remote(Enum)]
pub enum Backend {
    OnDevice,
    Cloud,
    Server,
    Disabled,
    Acp,
}

#[uniffi::remote(Enum)]
pub enum EgressPolicy {
    Standard,
    PrivateOnly,
    DeviceOnly,
}

#[uniffi::remote(Enum)]
pub enum AudioRetention {
    DeleteAfterTranscribe,
    Keep1Day,
    Keep7Days,
    Keep30Days,
    KeepUntilDeleted,
}

#[uniffi::remote(Enum)]
pub enum MarkerKind {
    Decision,
    Action,
    Question,
    Bookmark,
}

#[uniffi::remote(Record)]
pub struct Marker {
    pub id: i64,
    pub conversation_id: String,
    pub at_ms: i64,
    pub kind: MarkerKind,
    pub note: String,
    pub created_at: i64,
}

#[uniffi::remote(Record)]
pub struct DayBucket {
    pub day: String,
    pub count: u64,
    pub total_duration_ms: i64,
}

#[uniffi::remote(Record)]
pub struct RetainedAudioAnchor {
    pub stream_ms: i64,
    pub wall_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RetainedAudioInfo {
    pub path: String,
    pub duration_ms: Option<i64>,
    pub started_at_ms: Option<i64>,
    pub anchors: Vec<RetainedAudioAnchor>,
    pub total_samples: u64,
}

#[uniffi::remote(Enum)]
pub enum CopyPreset {
    MeetingFull,
    TranscriptOnly,
}

#[uniffi::remote(Record)]
pub struct CopyOptions {
    pub merge_consecutive_speaker: bool,
    pub use_corrected_text: bool,
    pub korean: bool,
}

#[uniffi::remote(Enum)]
pub enum CloudStt {
    Gemini,
    Deepgram,
}

#[uniffi::remote(Enum)]
pub enum CloudLlm {
    Gemini,
    OpenAi,
    Anthropic,
    Custom,
}

#[uniffi::remote(Enum)]
pub enum ButtonAction {
    None,
    ToggleRecording,
    SaveConversation,
    Ask,
}

#[uniffi::remote(Enum)]
pub enum PathRuleKind {
    Conversation,
    Daily,
}

#[uniffi::remote(Error)]
pub enum PathRuleError {
    Absolute,
    EmptyPart,
    BadPart { part: String },
    UnknownToken { token: String },
    ForbiddenCharacter { character: String },
    TooLong { part: String },
    MissingDate { token: String },
    NotForDaily { token: String },
}

#[uniffi::remote(Enum)]
pub enum SecretKey {
    Gemini,
    Deepgram,
    Anthropic,
    OpenAi,
    CustomLlm,
    ServerToken,
}

#[uniffi::remote(Enum)]
pub enum State {
    Idle,
    Starting,
    Listening,
    Asking,
    Answering,
    Stopping,
}

#[uniffi::remote(Enum)]
pub enum Link {
    Connecting,
    Ready,
    Down,
}

#[uniffi::remote(Enum)]
pub enum Haptic {
    Short,
    Medium,
    Long,
}

#[uniffi::remote(Enum)]
pub enum Notice {
    Saving,
    NothingToSave,
    QuestionUnheard,
}

#[uniffi::remote(Enum)]
pub enum Topic {
    Session,
    Conversations,
    Memories,
    Tasks,
    Chat,
    Jobs,
}

#[uniffi::remote(Enum)]
pub enum ImportMode {
    Merge,
    Replace,
}

#[uniffi::remote(Record)]
pub struct ImportReport {
    pub inserted: u32,
    pub updated: u32,
    pub skipped: u32,
    pub errors: Vec<String>,
}

#[uniffi::remote(Record)]
pub struct BackupCounts {
    pub conversations: u32,
    pub memories: u32,
    pub tasks: u32,
    pub chat_messages: u32,
}

#[uniffi::remote(Record)]
pub struct Segment {
    pub text: String,
    pub speaker_id: i64,
    pub start: f64,
    pub end: f64,
    pub is_user: bool,
    pub start_at: Option<i64>,
    pub end_at: Option<i64>,
    pub raw_text: Option<String>,
    pub user_edited: bool,
}

#[uniffi::remote(Record)]
pub struct ReplacementRule {
    pub from: String,
    pub to: String,
    pub ignore_case: bool,
}

#[uniffi::remote(Record)]
pub struct CorrectionSuggestion {
    pub from: String,
    pub to: String,
}

#[uniffi::remote(Record)]
pub struct SpeakerTurn {
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker_id: i64,
}

#[uniffi::remote(Record)]
pub struct TinyAsrOptions {
    pub language: String,
    pub threads: u8,
}

#[uniffi::remote(Record)]
pub struct CohereOptions {
    pub language: String,
    pub use_punct: bool,
    pub use_itn: bool,
    pub threads: u8,
}

#[uniffi::remote(Record)]
pub struct SenseVoiceOptions {
    pub language: String,
    pub use_itn: bool,
    pub threads: u8,
}

#[uniffi::remote(Record)]
pub struct WhisperOptions {
    pub language: String,
    pub threads: u8,
}

#[uniffi::remote(Record)]
pub struct QwenAsrOptions {
    pub language: String,
    pub chunk_seconds: u8,
    pub threads: u8,
    pub hotwords: String,
}

#[uniffi::remote(Record)]
pub struct NemotronOptions {
    pub latency_ms: u16,
    pub threads: u8,
}

#[uniffi::remote(Record)]
pub struct LocalLlmOptions {
    pub threads: u8,
    pub disable_thinking: bool,
    pub use_gpu: bool,
    pub context_size: u32,
}

#[uniffi::remote(Record)]
pub struct OnDeviceModelOptions {
    pub tinyasr: TinyAsrOptions,
    pub cohere: CohereOptions,
    pub sense_voice: SenseVoiceOptions,
    pub whisper: WhisperOptions,
    pub qwen_asr: QwenAsrOptions,
    pub nemotron: NemotronOptions,
    pub llm: LocalLlmOptions,
}

#[uniffi::remote(Record)]
pub struct SpeakerProfile {
    pub id: String,
    pub name: String,
    pub embedding: Vec<f32>,
    pub sample_count: u32,
    pub updated_at: i64,
}

#[uniffi::remote(Record)]
pub struct Conversation {
    pub id: String,
    pub created_at: i64,
    pub title: String,
    pub summary: String,
    pub segments: Vec<Segment>,
    pub source: Option<Source>,
    pub stt_backend: Option<Backend>,
    pub llm_backend: Option<Backend>,
    pub topics: Vec<String>,
    pub fragment: bool,
    pub speaker_names: HashMap<i64, String>,
}

#[uniffi::remote(Record)]
pub struct ConversationSummary {
    pub id: String,
    pub created_at: i64,
    pub title: String,
    pub summary: String,
    pub duration_ms: i64,
    pub source: Option<Source>,
    pub fragment: bool,
    pub preview: String,
}

#[uniffi::remote(Record)]
pub struct Memory {
    pub id: String,
    pub content: String,
    pub category: String,
    pub created_at: i64,
    pub source_conversation_id: Option<String>,
}

#[uniffi::remote(Record)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub due_date: Option<i64>,
    pub created_at: i64,
    pub source_conversation_id: Option<String>,
    pub is_completed: bool,
    pub notification_id: i64,
}

#[uniffi::remote(Record)]
pub struct ChatMessage {
    pub id: String,
    pub conversation_id: Option<String>,
    pub text: String,
    pub is_user: bool,
    pub created_at: i64,
}

#[uniffi::remote(Record)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub payload: String,
    pub attempts: u32,
    pub next_attempt_at: i64,
    pub held: bool,
    pub last_error: Option<String>,
    pub created_at: i64,
}

#[uniffi::remote(Record)]
pub struct StageProgress {
    pub completed: u32,
    pub active: u32,
    pub queued: u32,
    pub held: u32,
}

#[uniffi::remote(Record)]
pub struct ActiveJob {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub started_at: i64,
    pub progress: Option<f32>,
    pub duration_ms: Option<i64>,
}

#[uniffi::remote(Record)]
pub struct QueueProgress {
    pub completed: u32,
    pub active: u32,
    pub queued: u32,
    pub held: u32,
    pub progress: Option<f32>,
    pub eta_ms: Option<i64>,
    pub transcribe: StageProgress,
    pub summarize: StageProgress,
    pub note: StageProgress,
    pub active_jobs: Vec<ActiveJob>,
}

#[uniffi::remote(Record)]
pub struct SessionSnapshot {
    pub state: State,
    pub link: Link,
    pub source: Source,
    pub conversation_id: String,
    pub segments: Vec<Segment>,
    pub partial: String,
    pub packet_gaps: u64,
}

#[uniffi::remote(Record)]
pub struct LlmPrice {
    pub input: f64,
    pub output: f64,
}

#[uniffi::remote(Record)]
pub struct CustomHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchMatchRange {
    pub start_byte: u32,
    pub end_byte: u32,
    pub start_utf16: u32,
    pub end_utf16: u32,
}

impl From<weft_core::search::MatchRange> for SearchMatchRange {
    fn from(r: weft_core::search::MatchRange) -> Self {
        Self {
            start_byte: u32::try_from(r.start_byte).unwrap_or(u32::MAX),
            end_byte: u32::try_from(r.end_byte).unwrap_or(u32::MAX),
            start_utf16: u32::try_from(r.start_utf16).unwrap_or(u32::MAX),
            end_utf16: u32::try_from(r.end_utf16).unwrap_or(u32::MAX),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchSnippet {
    pub text: String,
    pub matches: Vec<SearchMatchRange>,
}

impl From<weft_core::search::Snippet> for SearchSnippet {
    fn from(s: weft_core::search::Snippet) -> Self {
        Self {
            text: s.text,
            matches: s.matches.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OpenCodeGoPreset {
    pub base_url: String,
    pub header_name: String,
    pub header_value: String,
}

#[uniffi::remote(Record)]
pub struct ServerProfile {
    pub id: String,
    pub name: String,
    pub url: String,
    pub enabled: bool,
}

/// UniFFI는 `BTreeMap` 대신 `HashMap`을 내보내므로 코어 `Settings`와 1:1 변환 래퍼를 둔다.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Settings {
    pub stt: Backend,
    pub llm: Backend,
    pub egress_policy: EgressPolicy,
    pub allow_model_download_in_device_only: bool,
    pub allow_loopback_mcp_in_device_only: bool,
    pub visible_calendar_ids: Vec<String>,
    pub use_calendar_context_for_summary: bool,
    pub session_idle_reminder_ms: i64,
    pub audio_retention: AudioRetention,
    pub stt_fallbacks: Vec<Backend>,
    pub llm_fallbacks: Vec<Backend>,
    pub speech_language: String,
    pub terms: Vec<String>,
    pub replacements: Vec<ReplacementRule>,
    pub cloud_stt: CloudStt,
    pub cloud_llm: CloudLlm,
    pub cloud_stt_model: String,
    pub cloud_llm_model: String,
    pub cloud_stt_models: HashMap<String, String>,
    pub cloud_llm_models: HashMap<String, String>,
    pub custom_llm_url: String,
    pub custom_llm_model: String,
    pub custom_llm_headers: Vec<CustomHeader>,
    pub widget_input_source: String,
    pub button_toggle_source: String,
    pub acp_agent_id: String,
    pub acp_custom_command: String,
    pub acp_custom_args: Vec<String>,
    pub server_url: String,
    pub servers: Vec<ServerProfile>,
    pub on_device_stt_model: String,
    pub tinyasr_threads: u8,
    pub on_device_llm_model: String,
    pub model_options: OnDeviceModelOptions,
    pub diarization_enabled: bool,
    pub diarization_embedding_model: String,
    pub diarization_threshold: f32,
    pub diarization_max_speakers: u8,
    pub diarization_threads: u8,
    pub vault_folder: String,
    pub note_path_rule: String,
    pub daily_path_rule: String,
    pub daily_notes: bool,
    pub saved_device_id: String,
    pub saved_device_name: String,
    pub recording_paused: bool,
    pub button_single_tap: ButtonAction,
    pub button_double_tap: ButtonAction,
    pub mcp_enabled: bool,
    pub app_language: String,
    pub notify_battery: bool,
    pub notify_task_reminders: bool,
    pub notify_processing: bool,
    pub exact_task_reminders: bool,
    pub capture_ble_session: bool,
    pub rationale_shown: bool,
    pub battery_prompt_shown: bool,
    pub llm_prices: HashMap<String, LlmPrice>,
}

impl From<weft_core::settings::Settings> for Settings {
    fn from(s: weft_core::settings::Settings) -> Self {
        Self {
            stt: s.stt,
            llm: s.llm,
            egress_policy: s.egress_policy,
            allow_model_download_in_device_only: s.allow_model_download_in_device_only,
            allow_loopback_mcp_in_device_only: s.allow_loopback_mcp_in_device_only,
            visible_calendar_ids: s.visible_calendar_ids,
            use_calendar_context_for_summary: s.use_calendar_context_for_summary,
            session_idle_reminder_ms: s.session_idle_reminder_ms,
            audio_retention: s.audio_retention,
            stt_fallbacks: s.stt_fallbacks,
            llm_fallbacks: s.llm_fallbacks,
            speech_language: s.speech_language,
            terms: s.terms,
            replacements: s.replacements,
            cloud_stt: s.cloud_stt,
            cloud_llm: s.cloud_llm,
            cloud_stt_model: s.cloud_stt_model,
            cloud_llm_model: s.cloud_llm_model,
            cloud_stt_models: s.cloud_stt_models.into_iter().collect(),
            cloud_llm_models: s.cloud_llm_models.into_iter().collect(),
            custom_llm_url: s.custom_llm_url,
            custom_llm_model: s.custom_llm_model,
            custom_llm_headers: s.custom_llm_headers,
            widget_input_source: s.widget_input_source,
            button_toggle_source: s.button_toggle_source,
            acp_agent_id: s.acp_agent_id,
            acp_custom_command: s.acp_custom_command,
            acp_custom_args: s.acp_custom_args,
            server_url: s.server_url,
            servers: s.servers,
            on_device_stt_model: s.on_device_stt_model,
            tinyasr_threads: s.tinyasr_threads,
            on_device_llm_model: s.on_device_llm_model,
            model_options: s.model_options,
            diarization_enabled: s.diarization_enabled,
            diarization_embedding_model: s.diarization_embedding_model,
            diarization_threshold: s.diarization_threshold,
            diarization_max_speakers: s.diarization_max_speakers,
            diarization_threads: s.diarization_threads,
            vault_folder: s.vault_folder,
            note_path_rule: s.note_path_rule,
            daily_path_rule: s.daily_path_rule,
            daily_notes: s.daily_notes,
            saved_device_id: s.saved_device_id,
            saved_device_name: s.saved_device_name,
            recording_paused: s.recording_paused,
            button_single_tap: s.button_single_tap,
            button_double_tap: s.button_double_tap,
            mcp_enabled: s.mcp_enabled,
            app_language: s.app_language,
            notify_battery: s.notify_battery,
            notify_task_reminders: s.notify_task_reminders,
            notify_processing: s.notify_processing,
            exact_task_reminders: s.exact_task_reminders,
            capture_ble_session: s.capture_ble_session,
            rationale_shown: s.rationale_shown,
            battery_prompt_shown: s.battery_prompt_shown,
            llm_prices: s.llm_prices,
        }
    }
}

impl From<Settings> for weft_core::settings::Settings {
    fn from(s: Settings) -> Self {
        Self {
            stt: s.stt,
            llm: s.llm,
            egress_policy: s.egress_policy,
            allow_model_download_in_device_only: s.allow_model_download_in_device_only,
            allow_loopback_mcp_in_device_only: s.allow_loopback_mcp_in_device_only,
            visible_calendar_ids: s.visible_calendar_ids,
            use_calendar_context_for_summary: s.use_calendar_context_for_summary,
            session_idle_reminder_ms: s.session_idle_reminder_ms,
            audio_retention: s.audio_retention,
            stt_fallbacks: s.stt_fallbacks,
            llm_fallbacks: s.llm_fallbacks,
            speech_language: s.speech_language,
            terms: s.terms,
            replacements: s.replacements,
            cloud_stt: s.cloud_stt,
            cloud_llm: s.cloud_llm,
            cloud_stt_model: s.cloud_stt_model,
            cloud_llm_model: s.cloud_llm_model,
            cloud_stt_models: s.cloud_stt_models.into_iter().collect(),
            cloud_llm_models: s.cloud_llm_models.into_iter().collect(),
            custom_llm_url: s.custom_llm_url,
            custom_llm_model: s.custom_llm_model,
            custom_llm_headers: s.custom_llm_headers,
            widget_input_source: s.widget_input_source,
            button_toggle_source: s.button_toggle_source,
            acp_agent_id: s.acp_agent_id,
            acp_custom_command: s.acp_custom_command,
            acp_custom_args: s.acp_custom_args,
            server_url: s.server_url,
            servers: s.servers,
            on_device_stt_model: s.on_device_stt_model,
            tinyasr_threads: s.tinyasr_threads,
            on_device_llm_model: s.on_device_llm_model,
            model_options: s.model_options,
            diarization_enabled: s.diarization_enabled,
            diarization_embedding_model: s.diarization_embedding_model,
            diarization_threshold: s.diarization_threshold,
            diarization_max_speakers: s.diarization_max_speakers,
            diarization_threads: s.diarization_threads,
            vault_folder: s.vault_folder,
            note_path_rule: s.note_path_rule,
            daily_path_rule: s.daily_path_rule,
            daily_notes: s.daily_notes,
            saved_device_id: s.saved_device_id,
            saved_device_name: s.saved_device_name,
            recording_paused: s.recording_paused,
            button_single_tap: s.button_single_tap,
            button_double_tap: s.button_double_tap,
            mcp_enabled: s.mcp_enabled,
            app_language: s.app_language,
            notify_battery: s.notify_battery,
            notify_task_reminders: s.notify_task_reminders,
            notify_processing: s.notify_processing,
            exact_task_reminders: s.exact_task_reminders,
            capture_ble_session: s.capture_ble_session,
            rationale_shown: s.rationale_shown,
            battery_prompt_shown: s.battery_prompt_shown,
            llm_prices: s.llm_prices,
        }
    }
}

#[uniffi::remote(Record)]
pub struct ModelStatus {
    pub model: String,
    pub ready: bool,
}

#[uniffi::remote(Record)]
pub struct QueueInfo {
    pub queued: u32,
    pub running: u32,
    pub pending_audio_ms: u64,
    pub overloaded: bool,
}

#[uniffi::remote(Record)]
pub struct EgressInfo {
    pub local_only_capable: bool,
    pub stt_uses_external: bool,
    pub llm_uses_external: bool,
    pub llm_uses_acp: bool,
}

#[uniffi::remote(Record)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub stt: ModelStatus,
    pub llm: ModelStatus,
    pub queue: Option<QueueInfo>,
    pub egress: Option<EgressInfo>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Gatt {
    pub omi_service: String,
    pub audio_data: String,
    pub audio_codec: String,
    pub settings_service: String,
    pub led_dim: String,
    pub mic_gain: String,
    pub speaker_service: String,
    pub speaker_data: String,
    pub button_service: String,
    pub button_trigger: String,
    pub storage_service: String,
    pub storage_data: String,
    pub storage_control: String,
    pub time_sync: String,
    pub battery_service: String,
    pub battery_level: String,
    pub device_info_service: String,
    pub model_number: String,
    pub firmware_revision: String,
    pub hardware_revision: String,
    pub manufacturer_name: String,
    /// 이보다 작으면 오디오 패킷이 잘린다. 연결을 거부한다.
    pub minimum_mtu: u32,
}

#[uniffi::remote(Record)]
pub struct DeviceStorage {
    pub used_bytes: u64,
    pub pending_seconds: u32,
    pub free_bytes: Option<u64>,
    pub free_seconds: Option<u32>,
    pub clock_valid: Option<bool>,
}

#[uniffi::remote(Record)]
pub struct DeviceStatus {
    pub checked_at: i64,
    pub battery: Option<u8>,
    pub storage: Option<DeviceStorage>,
}

/// 기기에 남은 녹음. `sd_start`에 그대로 넘긴다.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SdPending {
    pub codec: u8,
    pub offset: u32,
    pub total: u32,
    pub seconds: u32,
    /// 링 저장소를 쓰는 펌웨어다. 옮기는 만큼 기기에서 지워진다.
    pub ring: bool,
}

impl From<Pending> for SdPending {
    fn from(p: Pending) -> Self {
        Self {
            codec: p.codec.id(),
            offset: p.offset,
            total: p.total,
            seconds: p.seconds,
            ring: p.ring,
        }
    }
}

impl TryFrom<SdPending> for Pending {
    type Error = CoreError;

    fn try_from(p: SdPending) -> Result<Self, CoreError> {
        Ok(Self {
            codec: Codec::from_id(p.codec).ok_or(CoreError::UnsupportedCodec)?,
            offset: p.offset,
            total: p.total,
            seconds: p.seconds,
            ring: p.ring,
        })
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct WaitingRecording {
    pub id: String,
    pub source: Source,
    /// SD 카드면 추정한 값이다.
    pub started_at: i64,
    /// 오디오 길이(밀리초). 파일이 없거나 읽을 수 없으면 `None`.
    pub duration_ms: Option<i64>,
}

impl WaitingRecording {
    pub fn from_recording(r: Recording, duration_ms: Option<i64>) -> Self {
        Self {
            id: r.id,
            source: r.source,
            started_at: r.started_at,
            duration_ms,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SttUsage {
    pub model: String,
    pub seconds: f64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct LlmUsage {
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct UsageReport {
    /// 달러. 단가를 모르는 모델이 있으면 `None`이다.
    pub cost: Option<f64>,
    pub stt: Vec<SttUsage>,
    pub llm: Vec<LlmUsage>,
}

/// 백엔드 실패의 종류. 화면이 문구를 고르는 기준이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FailureKind {
    /// 네트워크나 업체 쪽 문제. 자동으로 다시 한다.
    Retryable,
    /// 키나 설정을 고쳐야 한다.
    Permanent,
    /// 전송 정책(`EgressPolicy`)에 의해 차단됐다.
    BlockedByPolicy,
    /// 키, 주소, 모델이 없다. `message`가 무엇이 없는지 말한다.
    NotConfigured,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Failure {
    pub kind: FailureKind,
    pub message: String,
}

impl From<BackendError> for Failure {
    fn from(e: BackendError) -> Self {
        let (kind, message) = match e {
            BackendError::Retryable(m) => (FailureKind::Retryable, m),
            BackendError::Permanent(m) => (FailureKind::Permanent, m),
            BackendError::NotConfigured(what) => (FailureKind::NotConfigured, what.to_owned()),
            BackendError::BlockedByPolicy(m) => (FailureKind::BlockedByPolicy, m),
            BackendError::Cancelled => (FailureKind::Cancelled, String::new()),
        };
        Self { kind, message }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SdFailure {
    Stalled,
    /// 다 받지 못했다. 기기의 녹음은 그대로 있다.
    Incomplete {
        received: u32,
        expected: u32,
    },
    Empty,
    Device {
        code: u8,
    },
    Disk,
}

impl From<SdError> for SdFailure {
    fn from(e: SdError) -> Self {
        match e {
            SdError::Stalled => Self::Stalled,
            SdError::Incomplete { received, expected } => Self::Incomplete { received, expected },
            SdError::Empty => Self::Empty,
            SdError::Device(code) => Self::Device { code },
            SdError::Disk => Self::Disk,
        }
    }
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    #[error("storage: {reason}")]
    Storage { reason: String },
    /// 이미 녹음 중이다.
    #[error("a session is already running")]
    Busy,
    #[error("unsupported codec")]
    UnsupportedCodec,
    #[error("nothing to transfer")]
    NothingPending,
    /// LibreOmi 내보내기 파일이 아니다.
    #[error("not a LibreOmi export: {reason}")]
    BadBackup { reason: String },
    /// 비밀 저장소가 실패했다.
    #[error("secret store: {reason}")]
    Secret { reason: String },
    #[error("backend: {reason}")]
    Backend { kind: FailureKind, reason: String },
    #[error("the core has stopped")]
    Stopped,
}

impl From<StoreError> for CoreError {
    fn from(e: StoreError) -> Self {
        Self::Storage {
            reason: e.to_string(),
        }
    }
}

/// MCP를 켜지 못한 이유.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum McpFailure {
    /// Tailscale의 주소가 아니거나 IP 주소로 읽을 수 없다.
    #[error("not a tailnet address")]
    NotTailnet,
    /// 폰에 그 주소가 없다. Tailscale이 꺼졌거나 주소가 바뀌었다.
    #[error("the address is not available")]
    AddressUnavailable,
    /// 다른 앱이 포트를 쓴다.
    #[error("the port is in use")]
    PortInUse,
    #[error("{reason}")]
    Other { reason: String },
}

impl From<McpError> for McpFailure {
    fn from(e: McpError) -> Self {
        match e {
            McpError::NotTailnet => Self::NotTailnet,
            McpError::Io(e) if e.kind() == ErrorKind::AddrNotAvailable => Self::AddressUnavailable,
            McpError::Io(e) if e.kind() == ErrorKind::AddrInUse => Self::PortInUse,
            e => Self::Other {
                reason: e.to_string(),
            },
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct McpStatus {
    /// 클라이언트에 넣을 주소. 꺼져 있으면 `None`.
    pub url: Option<String>,
    pub has_token: bool,
}

impl From<PlatformError> for CoreError {
    fn from(e: PlatformError) -> Self {
        Self::Secret {
            reason: e.to_string(),
        }
    }
}

impl From<BackupError> for CoreError {
    fn from(e: BackupError) -> Self {
        match e {
            BackupError::Format(reason) => Self::BadBackup { reason },
            BackupError::Store(e) => e.into(),
        }
    }
}

impl From<BackendError> for CoreError {
    fn from(e: BackendError) -> Self {
        let Failure { kind, message } = e.into();
        Self::Backend {
            kind,
            reason: message,
        }
    }
}

impl From<EngineError> for CoreError {
    fn from(e: EngineError) -> Self {
        match e {
            EngineError::Store(e) => e.into(),
            EngineError::Io(e) => Self::Storage {
                reason: e.to_string(),
            },
            EngineError::Backend(e) => e.into(),
            EngineError::Busy => Self::Busy,
            EngineError::UnsupportedCodec => Self::UnsupportedCodec,
            EngineError::NothingPending => Self::NothingPending,
            EngineError::Stopped => Self::Stopped,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrips_new_fields_between_core_and_ffi() {
        let mut core = weft_core::settings::Settings {
            llm: Backend::Acp,
            llm_fallbacks: vec![Backend::Cloud],
            custom_llm_headers: vec![weft_core::settings::opencode_go_header()],
            widget_input_source: "phone_mic".into(),
            button_toggle_source: "omi".into(),
            acp_agent_id: "opencode".into(),
            acp_custom_command: "/usr/local/bin/acp".into(),
            acp_custom_args: vec!["--safe".into()],
            ..weft_core::settings::Settings::default()
        };
        core.set_cloud_stt_model(CloudStt::Deepgram, "nova-3");
        core.set_cloud_llm_model(CloudLlm::OpenAi, "gpt-6-mini");

        let ffi: Settings = core.clone().into();
        assert_eq!(ffi.llm, Backend::Acp);
        assert_eq!(ffi.button_toggle_source, "omi");
        assert_eq!(ffi.acp_agent_id, "opencode");
        assert_eq!(ffi.acp_custom_command, "/usr/local/bin/acp");
        assert_eq!(ffi.acp_custom_args, vec!["--safe".to_owned()]);
        assert_eq!(
            ffi.cloud_stt_models.get("deepgram").map(String::as_str),
            Some("nova-3")
        );
        assert_eq!(
            ffi.cloud_llm_models.get("open_ai").map(String::as_str),
            Some("gpt-6-mini")
        );
        assert_eq!(
            ffi.custom_llm_headers,
            vec![weft_core::settings::opencode_go_header()]
        );
        assert_eq!(ffi.widget_input_source, "phone_mic");

        let back: weft_core::settings::Settings = ffi.into();
        assert_eq!(back, core);

        let preset = crate::opencode_go_preset();
        assert_eq!(preset.base_url, weft_core::settings::OPENCODE_GO_BASE_URL);
        assert_eq!(
            preset.header_name,
            weft_core::settings::OPENCODE_GO_SESSION_HEADER
        );
        assert_eq!(
            preset.header_value,
            weft_core::settings::OPENCODE_GO_SESSION_VALUE
        );
        assert!(crate::validate_custom_header(&preset.header_name, &preset.header_value).is_ok());
        assert!(crate::validate_custom_header("Authorization", "secret").is_err());

        let ranges = crate::search_match_ranges("😀 한글 Weft weft", "weft 한글");
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[0].start_utf16, 3);
        assert_eq!(ranges[0].end_utf16, 5);
        assert_eq!(
            crate::search_count(vec!["제목 Weft".into(), "본문 weft".into()], "weft"),
            2
        );
        let snippet = crate::conversation_search_snippet(
            "매우 긴 앞부분 문장입니다. 중간에 Weft 키워드가 있습니다. 매우 긴 뒷부분 문장입니다.",
            "weft",
            20,
        );
        assert_eq!(snippet.matches.len(), 1);
        let m = &snippet.matches[0];
        assert_eq!(
            &snippet.text[m.start_byte as usize..m.end_byte as usize],
            "Weft"
        );
    }
}
