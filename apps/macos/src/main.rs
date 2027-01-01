//! Weft macOS 데스크톱 앱(GPUI 0.3.0) — 실제 OS 런타임 통합 셸.

mod assets;
mod i18n;
mod menus;
mod platform;
mod prefs;
mod search_nav;
mod state;
mod theme;
mod transcribe;
mod ui;
mod vad_chunker;

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable, FontWeight,
    HighlightStyle, InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle,
    StatefulInteractiveElement, Styled, StyledText, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, prelude::FluentBuilder, px, size,
};
use weft_core::{
    audio::AudioLevel,
    backup::{self, ImportMode},
    diarization::SpeakerProfile,
    engine::Engine,
    model::{
        Backend, ChatMessage, Conversation, ConversationSummary, Marker, MarkerKind, Memory,
        Source, Task, new_id,
    },
    platform::SecretStore,
    replacements::{CorrectionSuggestion, ReplacementRule},
    sdcard::Pending as SdPending,
    settings::{
        ButtonAction, CloudLlm, CloudStt, CustomHeader, DIARIZATION_EMBEDDING_CAMPPLUS,
        DIARIZATION_EMBEDDING_TITANET, EgressPolicy, OnDeviceModelOptions, SecretKey,
        ServerProfile, clamp_diarization_max_speakers, clamp_diarization_threshold,
        clamp_llm_context_size, clamp_qwen_chunk_seconds, normalize_diarization_embedding,
        normalize_nemotron_latency_ms, server_token_key,
    },
    store::Job,
    transcript_format::{
        CopyOptions, CopyPreset, format_datetime, format_duration_ms, format_list_datetime,
        format_recording_range, format_relative_offset, format_segment_timestamp, format_time_hms,
        local_tz_offset_minutes,
    },
};

use crate::{
    i18n::{Key, Lang, t},
    menus::{
        About, AddBookmark, BringAllToFront, CloseWindow, CopyTranscript, EditConversation,
        ExportBackup, Find, FindInConversation, HideApp, HideOthers, ImportBackup, ImportFile,
        Minimize, OpenMainWindow, OpenSettings, PauseResume, PolicyDeviceOnly, PolicyPrivateOnly,
        PolicyStandard, Quit, ShowAll, ShowLicenses, ShowPrivacy, ShowShortcuts,
        SourceMicAndSystem, SourceMicOnly, SourceOmiBle, SourceSystemOnly, ToggleFullscreen,
        ToggleRecording, ToggleScreenShareHide, ToggleSidebar, ViewCalendar, ViewChat, ViewHistory,
        ViewLive, ViewMemories, ViewTasks, ZoomIn, ZoomOut, ZoomReset, ZoomWindow,
    },
    platform::{
        audio_capture::{MicCaptureHandle, list_cpal_input_devices},
        audio_import,
        audio_input::AudioInputDevice,
        audio_player::AudioPlayer,
        ble::{
            BleSnapshot, OmiBleAdapter, OmiCentralManager, bluetooth_auth_state, clamp_omi_led_dim,
            clamp_omi_mic_gain, omi_gatt_ids,
        },
        calendar::{
            CalendarAuthState, CalendarEvent, LocalCalendar, account_selection_counts,
            apply_calendar_date_click, apply_calendar_month_shift, cell_day_range_ms,
            civil_from_unix_ms, conv_overlaps_day, days_from_civil, days_in_month,
            event_overlaps_day, filter_events, format_cell_day_label, group_calendars_by_source,
            list_local_calendars, month_grid_42_cells, query_calendar_auth_state,
            query_events_safe, request_calendar_access, toggle_account_calendars,
        },
        keychain::KeychainSecrets,
        local_runtime::shared_llama_supervisor,
        menubar::{
            MENU_CAPTURE_MODES, MenuCommand, QueueCounts, StatusBarItem, WidgetSnapshot,
            parse_weft_url, source_menu_label,
        },
        model_download::{
            TINYASR_HELPER_PACKS, TINYASR_LANGUAGE_PACKS, download_pack_verified, pack_installed,
        },
        offline_models::{
            COHERE_NANO_MODEL_ID, COHERE_STT_MODEL_ID, DIAR_CAMPPLUS_MODEL_ID,
            DIAR_PYANNOTE_SEG_MODEL_ID, DIAR_TITANET_LARGE_MODEL_ID, DownloadProgress,
            HIGH_ACCURACY_OFFLINE_MODELS, LLAMA_RUNTIME_ID, LLAMA_RUNTIME_MACOS_ARM64,
            LocalRuntimeStatus, OfflineFamily, OfflineModelSpec, OfflineRole, OfflineRuntimeKind,
            QWEN3_ASR_0_6B_MODEL_ID, QWEN3_ASR_1_7B_MODEL_ID, SENSEVOICE_MODEL_ID,
            SHERPA_RUNTIME_ID, SHERPA_RUNTIME_MACOS_ARM64, WHISPER_SMALL_MODEL_ID,
            WHISPER_TURBO_MODEL_ID, delete_offline_model, detect_local_runtimes,
            download_llama_runtime_verified, download_offline_model_verified,
            download_sherpa_runtime_verified, find_offline_model, format_gb,
            nemotron_model_id_for_latency, offline_model_installed, offline_model_partial,
        },
        retention::{
            AudioTimelineSync, RECOVERY_PCM_FILE, RecoveryMeta, RecoveryOutcome,
            find_retained_audio, recover_interrupted_session, remove_recovery_files,
            sweep_expired_recordings, wav_duration_seconds, write_pcm_file_as_wav,
            write_recovery_meta,
        },
        system_audio::{
            CaptureMode, DualChannelMixer, ProcessTapCaptureHandle, process_tap_supported,
        },
        whisper_stt::{WHISPER_INSTALL_HINT, whisper_cli_path},
        widget_bridge::{widget_state_path, write_widget_snapshot},
        window::{
            choose_audio_file, choose_folder, choose_open_json, choose_save_json,
            send_local_notification, set_screen_share_hidden,
        },
    },
    theme::{Palette, palette},
    transcribe::{LiveMetrics, format_clock_ms},
    ui::{
        about::{BuildInfo, render_about},
        text_input::TextInput,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Live,
    History,
    Calendar,
    Memories,
    Tasks,
    Chat,
    Settings,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Processing,
    Audio,
    Models,
    CloudModels,
    Acp,
    Servers,
    Calendar,
    Replacements,
    Queue,
    Vault,
    Mcp,
    Backup,
    Stats,
    Permissions,
    Speakers,
}

fn source_label_key(mode: CaptureMode) -> Key {
    match mode {
        CaptureMode::MicOnly => Key::SourceMicOnly,
        CaptureMode::SystemOnly => Key::SourceSystemOnly,
        CaptureMode::MicAndSystem => Key::SourceMicAndSystem,
        CaptureMode::OmiBle => Key::SourceOmiBle,
    }
}

fn source_icon(mode: CaptureMode) -> &'static str {
    match mode {
        CaptureMode::MicOnly => "icons/mic.svg",
        CaptureMode::SystemOnly => "icons/monitor.svg",
        CaptureMode::MicAndSystem => "icons/headphones.svg",
        CaptureMode::OmiBle => "icons/bluetooth.svg",
    }
}

fn nav_icon(page: Page) -> &'static str {
    match page {
        Page::Live => "icons/mic.svg",
        Page::History => "icons/history.svg",
        Page::Calendar => "icons/calendar.svg",
        Page::Memories => "icons/lightbulb.svg",
        Page::Tasks => "icons/list-checks.svg",
        Page::Chat => "icons/message-circle.svg",
        Page::Settings => "icons/settings.svg",
        Page::About => "icons/info.svg",
    }
}

fn en_month_name(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

fn settings_tab_description(tab: SettingsTab, lang: Lang) -> &'static str {
    match tab {
        SettingsTab::General => i18n::tr(
            lang,
            "앱 표시 언어(기본: OS 설정, 비한국어는 English)와 데스크톱 동작·위젯 안내를 관리합니다.",
            "Manage the display language (defaults to OS locale, English for non-Korean) and desktop behavior/widget info.",
        ),
        SettingsTab::Processing => i18n::tr(
            lang,
            "외부 전송 정책, STT/LLM 1순위 경로, 대화 자동 요약, 전사 언어, 원본 오디오 보관 기간을 설정합니다.",
            "Configure egress policy, primary STT/LLM routes, automatic summaries, transcription language, and raw audio retention.",
        ),
        SettingsTab::Audio => i18n::tr(
            lang,
            "마이크·시스템 소리 캡처·Omi BLE 웨어러블 장치 연결과 진단 상태를 확인합니다.",
            "Check microphone, system audio capture, and Omi BLE wearable connections and diagnostics.",
        ),
        SettingsTab::Models => i18n::tr(
            lang,
            "6대 전사(TinyASR·SenseVoice·Cohere·Qwen3-ASR·Whisper·Nemotron), 3대 추론(Gemma·Qwen·Hy-MT), 공용 화자 구분(pyannote·CAM++·TitaNet) 모델을 공용 저장소에 관리합니다.",
            "Manage 6 STT (TinyASR, SenseVoice, Cohere, Qwen3-ASR, Whisper, Nemotron), 3 LLM (Gemma, Qwen, Hy-MT), and shared diarization (pyannote, CAM++, TitaNet) models in the shared store.",
        ),
        SettingsTab::CloudModels => i18n::tr(
            lang,
            "클라우드 전사·요약 제공자별 API 키(Keychain), 선택 모델, 모델 목록 조회, Custom 헤더와 연결 테스트를 관리합니다.",
            "Manage per-provider API keys (Keychain), saved models, model discovery, Custom headers, and connection tests.",
        ),
        SettingsTab::Acp => i18n::tr(
            lang,
            "로컬 코딩 하네스(Claude Code, Codex, Antigravity, OpenCode, 사용자 지정 ACP)를 직접 연결해 요약·질문에 사용합니다.",
            "Connect local coding harnesses (Claude Code, Codex, Antigravity, OpenCode, or custom ACP) directly for summaries and chat.",
        ),
        SettingsTab::Servers => i18n::tr(
            lang,
            "자체 서버 프로파일을 추가하고 이름·주소·활성 여부·Keychain 토큰·우선순위를 편집하거나 연결을 시험합니다.",
            "Add self-hosted server profiles and edit names, URLs, enabled state, Keychain tokens, priority, and connection tests.",
        ),
        SettingsTab::Calendar => i18n::tr(
            lang,
            "macOS 로컬 캘린더 일정을 원래 색상과 함께 읽기 전용으로 표시하고, 선택적으로 요약 참고 맥락에 포함할지 고릅니다.",
            "Show local macOS calendar events read-only with original colors, and optionally include them as summary context.",
        ),
        SettingsTab::Replacements => i18n::tr(
            lang,
            "자주 틀리는 고유명사(용어 힌트)와 자동 치환 규칙을 관리해 전사 정확도를 높입니다.",
            "Manage proper nouns (term hints) and automatic replacement rules to improve transcription accuracy.",
        ),
        SettingsTab::Queue => i18n::tr(
            lang,
            "전사·요약·노트 저장 중 대기하거나 보류된 작업을 확인하고 다시 시도합니다.",
            "Inspect and retry pending or held transcription, summary, and note sync jobs.",
        ),
        SettingsTab::Vault => i18n::tr(
            lang,
            "대화와 날짜별 요약을 Markdown(.md)으로 저장할 Obsidian 폴더와 경로 규칙을 관리합니다.",
            "Manage the Obsidian folder and path rules for exporting conversations and daily notes as Markdown (.md).",
        ),
        SettingsTab::Mcp => i18n::tr(
            lang,
            "로컬(127.0.0.1:7444)에서만 동작하는 읽기 전용 MCP 서버를 켜고 끄거나 토큰을 발급·폐기합니다.",
            "Start/stop the read-only local MCP server (127.0.0.1:7444) and issue or revoke bearer tokens.",
        ),
        SettingsTab::Backup => i18n::tr(
            lang,
            "대화·메모리·태스크·설정을 JSON 백업 파일로 내보내거나 합쳐 가져옵니다.",
            "Export conversations, memories, tasks, and settings to a JSON backup file, or merge one in.",
        ),
        SettingsTab::Stats => i18n::tr(
            lang,
            "현재 로컬 데이터베이스에 저장된 기록 건수를 한눈에 확인합니다.",
            "View record counts stored in your local database at a glance.",
        ),
        SettingsTab::Permissions => i18n::tr(
            lang,
            "마이크·블루투스·로컬 캘린더·시스템 오디오·알림 권한 상태를 확인하고 요청하거나 시스템 설정을 엽니다.",
            "Check microphone, Bluetooth, local calendar, system audio, and notification permissions, request access, or open System Settings.",
        ),
        SettingsTab::Speakers => i18n::tr(
            lang,
            "현재는 이름 사전(수동 등록·변경·삭제)으로 동작합니다. 자동 음성 임베딩 매칭은 추후 지원 예정입니다.",
            "Currently operates as a manual name directory (add, rename, delete). Automatic voice embedding matching is planned.",
        ),
    }
}

struct SessionPcmRecorder {
    file: std::fs::File,
    sync: AudioTimelineSync,
}

struct PendingAudioSave {
    origin_ms: i64,
    wav_path: std::path::PathBuf,
    sync: AudioTimelineSync,
}

struct SelectedAudioCache {
    conversation_id: String,
    path: std::path::PathBuf,
    duration_s: Option<f64>,
    sync: Option<AudioTimelineSync>,
}

struct CloudTestResult {
    ok: bool,
    route_label: String,
    model_label: String,
    elapsed_ms: u64,
    error: Option<String>,
}

struct ServerTestResult {
    server_id: String,
    ok: bool,
    summary: String,
    elapsed_ms: u64,
}

fn append_pcm_and_sync(slot: &Arc<Mutex<Option<SessionPcmRecorder>>>, pcm: &[i16], wall_ms: i64) {
    use std::io::Write;
    if pcm.is_empty() {
        return;
    }
    if let Ok(mut guard) = slot.lock()
        && let Some(rec) = guard.as_mut()
    {
        let _ = rec.file.write_all(&weft_core::audio::pcm_to_bytes(pcm));
        let _ = rec.file.flush();
        rec.sync.record_chunk(pcm.len(), wall_ms);
    }
}

fn segment_display_seconds(
    seg: &weft_core::model::Segment,
    conv: &Conversation,
    sync: Option<&AudioTimelineSync>,
) -> f64 {
    if let Some(at) = seg.start_at {
        if let Some(secs) = sync.and_then(|s| s.stream_seconds_unclamped_for_wall_ms(at)) {
            return secs;
        }
        return ((at - conv.created_at) as f64 / 1_000.0).max(0.0);
    }
    seg.start.max(0.0)
}

fn segment_seek_seconds(
    seg: &weft_core::model::Segment,
    conv: &Conversation,
    sync: Option<&AudioTimelineSync>,
) -> f64 {
    if let Some(at) = seg.start_at {
        if let Some(secs) = sync.and_then(|s| s.stream_seconds_for_wall_ms(at)) {
            return secs;
        }
        return ((at - conv.created_at) as f64 / 1_000.0).max(0.0);
    }
    seg.start.max(0.0)
}

fn retention_label(ret: weft_core::settings::AudioRetention, lang: Lang) -> &'static str {
    match ret {
        weft_core::settings::AudioRetention::DeleteAfterTranscribe => {
            i18n::tr(lang, "즉시 삭제", "Delete Immediately")
        }
        weft_core::settings::AudioRetention::Keep1Day => i18n::tr(lang, "1일", "1 day"),
        weft_core::settings::AudioRetention::Keep7Days => i18n::tr(lang, "7일", "7 days"),
        weft_core::settings::AudioRetention::Keep30Days => i18n::tr(lang, "30일", "30 days"),
        weft_core::settings::AudioRetention::KeepUntilDeleted => {
            i18n::tr(lang, "직접 삭제", "Keep Until Deleted")
        }
    }
}

fn find_matching_recovered_conversation(
    engine: Option<&Engine>,
    meta_cid: Option<&str>,
    started_at_ms: i64,
) -> Option<String> {
    let engine = engine?;
    engine
        .with_store(|s| {
            if let Some(cid) = meta_cid.filter(|c| !c.is_empty())
                && s.conversation(cid)?.is_some()
            {
                return Ok(Some(cid.to_owned()));
            }
            if started_at_ms > 0 {
                let convs = s.conversations("", 50, 0)?;
                for conv in convs {
                    let within = conv.created_at >= started_at_ms.saturating_sub(5_000)
                        && conv.created_at <= started_at_ms.saturating_add(3_600_000);
                    if within
                        && s.get::<String>(&format!("retained_audio:{}", conv.id))?
                            .is_none()
                    {
                        return Ok(Some(conv.id));
                    }
                }
            }
            Ok(None)
        })
        .ok()
        .flatten()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

static PENDING_URLS: OnceLock<Mutex<VecDeque<MenuCommand>>> = OnceLock::new();

fn enqueue_url_command(cmd: MenuCommand) {
    let q = PENDING_URLS.get_or_init(|| Mutex::new(VecDeque::new()));
    if let Ok(mut guard) = q.lock() {
        guard.push_back(cmd);
    }
}

fn drain_url_commands() -> Vec<MenuCommand> {
    let mut out = Vec::new();
    if let Some(q) = PENDING_URLS.get()
        && let Ok(mut guard) = q.lock()
    {
        while let Some(cmd) = guard.pop_front() {
            out.push(cmd);
        }
    }
    out
}

#[derive(Default)]
struct LiveAudioStats {
    recorded_ms: u64,
    last_level: Option<AudioLevel>,
}

#[derive(Debug, Clone)]
struct LastCorrectionUndo {
    conversation_id: String,
    from: String,
    to: String,
    prev_replacements: Vec<ReplacementRule>,
    prev_segments: Vec<weft_core::model::Segment>,
}

#[derive(Debug, Clone, PartialEq)]
enum SdSyncUiState {
    Idle,
    Syncing(f32),
    Done,
    Failed(String),
}

struct WeftView {
    engine: Option<Arc<Engine>>,
    engine_feed: Option<Arc<Mutex<state::EngineEventFeed>>>,
    mcp: weft_core::mcp::Mcp,
    mcp_last_token: Option<String>,
    allow_loopback_mcp: bool,
    global_shortcuts_enabled: bool,
    meeting_detection_banner_enabled: bool,
    live_partial: String,
    live_segments: Vec<weft_core::model::Segment>,
    status_item: Option<StatusBarItem>,
    mic_handle: Option<MicCaptureHandle>,
    tap_handle: Option<ProcessTapCaptureHandle>,
    tap_error: Option<String>,
    ble_central: Option<OmiCentralManager>,
    sd_syncing_flag: Arc<AtomicBool>,
    sd_sync_state: SdSyncUiState,
    sd_pending: Option<SdPending>,
    sd_confirm_clear: bool,
    last_ble_snap: Option<BleSnapshot>,
    audio_player: AudioPlayer,
    playing_conversation_id: Option<String>,
    playing_segment: Option<(String, usize)>,
    selected_audio: Option<SelectedAudioCache>,
    session_pcm_file: Arc<Mutex<Option<SessionPcmRecorder>>>,
    active_recording_conv_id: Option<String>,
    active_recording_started_at_ms: i64,
    pending_audio_saves: Vec<PendingAudioSave>,
    audio_retention: weft_core::settings::AudioRetention,
    app_language: String,
    note_path_rule: String,
    daily_path_rule: String,
    use_calendar_context: bool,
    recovered_wav_path: Option<std::path::PathBuf>,
    speech_language: String,
    cal_year: i32,
    cal_month: u32,
    cal_selected_day: u32,
    download_tx: mpsc::Sender<(String, Result<(), String>)>,
    download_rx: mpsc::Receiver<(String, Result<(), String>)>,
    downloading_pack: Option<String>,
    download_cancel: Arc<AtomicBool>,
    download_progress: DownloadProgress,
    confirm_offline_download: Option<&'static str>,
    confirm_merge_speakers: Option<String>,
    confirm_reprocess_id: Option<String>,
    history_select_mode: bool,
    history_selected_ids: BTreeSet<String>,
    history_confirm_bulk_delete: bool,
    show_raw_segments: BTreeSet<(String, usize)>,
    selected_correction_suggestions: Vec<CorrectionSuggestion>,
    last_correction_undo: Option<LastCorrectionUndo>,
    rename_speaker_id: i64,
    local_runtimes: LocalRuntimeStatus,
    whisper_cli_path: Option<std::path::PathBuf>,
    mic_stop_flag: Arc<AtomicBool>,
    live_audio_stats: Arc<Mutex<LiveAudioStats>>,
    page: Page,
    settings_tab: SettingsTab,
    lang: Lang,
    root_focus: FocusHandle,
    zoom_level: f32,
    sidebar_open: bool,
    hide_screen_share: bool,
    show_omi_diagnostics: bool,
    recording: bool,
    paused: bool,
    capture_mode: CaptureMode,
    widget_input_source: String,
    egress_policy: EgressPolicy,
    stt_backend: Backend,
    llm_backend: Backend,
    stt_fallbacks: Vec<Backend>,
    llm_fallbacks: Vec<Backend>,
    on_device_stt_model: String,
    on_device_llm_model: String,
    tinyasr_threads: u8,
    model_options: OnDeviceModelOptions,
    diarization_enabled: bool,
    diarization_embedding_model: String,
    diarization_threshold: f32,
    diarization_max_speakers: u8,
    diarization_threads: u8,
    models_filter: prefs::ModelFilter,
    toggled_model_cards: BTreeMap<&'static str, bool>,
    button_single_tap: ButtonAction,
    button_double_tap: ButtonAction,
    llm_disabled: bool,
    cloud_stt: CloudStt,
    cloud_llm: CloudLlm,
    cloud_stt_models: BTreeMap<String, String>,
    cloud_llm_models: BTreeMap<String, String>,
    custom_llm_url: String,
    custom_llm_model: String,
    custom_llm_headers: Vec<CustomHeader>,
    cloud_secret_status: BTreeMap<&'static str, bool>,
    cloud_key_confirm_delete: Option<SecretKey>,
    custom_header_error: Option<String>,
    cloud_models_tx: mpsc::Sender<(CloudLlm, Result<Vec<String>, String>)>,
    cloud_models_rx: mpsc::Receiver<(CloudLlm, Result<Vec<String>, String>)>,
    cloud_models_loading: Option<CloudLlm>,
    cloud_fetched_models: BTreeMap<String, Vec<String>>,
    cloud_models_errors: BTreeMap<String, String>,
    cloud_test_tx: mpsc::Sender<CloudTestResult>,
    cloud_test_rx: mpsc::Receiver<CloudTestResult>,
    cloud_test_running: bool,
    cloud_test_result: Option<CloudTestResult>,
    acp_agent_id: String,
    acp_custom_command: String,
    acp_custom_args: Vec<String>,
    acp_custom_error: Option<String>,
    acp_status: Option<weft_core::backend::acp::AcpAgentStatus>,
    acp_test_tx: mpsc::Sender<CloudTestResult>,
    acp_test_rx: mpsc::Receiver<CloudTestResult>,
    acp_test_running: bool,
    acp_test_result: Option<CloudTestResult>,
    permission_entries: Vec<platform::permissions::PermissionEntry>,
    notification_permission: platform::permissions::PermissionStatus,
    permissions_tx: mpsc::Sender<(
        platform::permissions::PermissionKind,
        platform::permissions::PermissionStatus,
        bool,
    )>,
    permissions_rx: mpsc::Receiver<(
        platform::permissions::PermissionKind,
        platform::permissions::PermissionStatus,
        bool,
    )>,
    permissions_pending_async: bool,
    server_token_status: BTreeMap<String, bool>,
    server_editing_id: Option<String>,
    server_edit_error: Option<String>,
    server_confirm_delete: Option<String>,
    server_token_confirm_delete: Option<String>,
    server_test_tx: mpsc::Sender<ServerTestResult>,
    server_test_rx: mpsc::Receiver<ServerTestResult>,
    server_testing_ids: BTreeSet<String>,
    server_test_results: BTreeMap<String, ServerTestResult>,
    gain_db: f32,
    input_devices: Vec<AudioInputDevice>,
    selected_device_uid: Option<String>,
    ble: OmiBleAdapter,
    metrics: LiveMetrics,
    conversations: Vec<ConversationSummary>,
    history_query: String,
    history_search_snippets: BTreeMap<String, weft_core::search::Snippet>,
    selected_conversation: Option<Conversation>,
    selected_markers: Vec<Marker>,
    editing_segment: Option<(String, usize)>,
    editing_conversation_id: Option<String>,
    conv_edit_error: Option<String>,
    conv_search_open: bool,
    conv_search_query: String,
    conv_search_active_match: usize,
    conv_search_scroll_token: u64,
    conv_search_last_scrolled_token: std::cell::Cell<u64>,
    history_detail_scroll: ScrollHandle,
    calendar_detail_scroll: ScrollHandle,
    cal_conversations: Vec<ConversationSummary>,
    cal_selected_conversation_id: Option<String>,
    memories: Vec<Memory>,
    tasks: Vec<Task>,
    chat_messages: Vec<ChatMessage>,
    memory_input_error: Option<String>,
    editing_memory_id: Option<String>,
    memory_edit_error: Option<String>,
    task_input_error: Option<String>,
    editing_task_id: Option<String>,
    task_edit_error: Option<String>,
    chat_input_error: Option<String>,
    chat_thinking: bool,
    chat_error: Option<ChatErrorNotice>,
    jobs: Vec<Job>,
    speaker_profiles: Vec<SpeakerProfile>,
    servers: Vec<ServerProfile>,
    terms: Vec<String>,
    replacements: Vec<ReplacementRule>,
    vault_folder: String,
    daily_notes: bool,
    visible_calendar_ids: Vec<String>,
    local_calendars: Vec<LocalCalendar>,
    local_events: Vec<CalendarEvent>,
    cal_events: Vec<CalendarEvent>,
    calendar_auth: CalendarAuthState,
    status_toast: Option<String>,
    toast_last_text: Option<String>,
    toast_set_at: Option<std::time::Instant>,
    // 실제 GPUI EntityInputHandler 입력 위젯들
    search_input: Entity<TextInput>,
    conv_search_input: Entity<TextInput>,
    marker_input: Entity<TextInput>,
    speaker_input: Entity<TextInput>,
    segment_edit_input: Entity<TextInput>,
    conv_edit_title_input: Entity<TextInput>,
    conv_edit_summary_input: Entity<TextInput>,
    memory_input: Entity<TextInput>,
    memory_edit_input: Entity<TextInput>,
    task_input: Entity<TextInput>,
    task_edit_title_input: Entity<TextInput>,
    task_edit_due_input: Entity<TextInput>,
    chat_input: Entity<TextInput>,
    server_name_input: Entity<TextInput>,
    server_url_input: Entity<TextInput>,
    server_token_input: Entity<TextInput>,
    server_edit_name_input: Entity<TextInput>,
    server_edit_url_input: Entity<TextInput>,
    server_edit_token_input: Entity<TextInput>,
    key_gemini_input: Entity<TextInput>,
    key_deepgram_input: Entity<TextInput>,
    key_openai_input: Entity<TextInput>,
    key_anthropic_input: Entity<TextInput>,
    key_custom_llm_input: Entity<TextInput>,
    cloud_stt_gemini_model_input: Entity<TextInput>,
    cloud_stt_deepgram_model_input: Entity<TextInput>,
    cloud_llm_gemini_model_input: Entity<TextInput>,
    cloud_llm_openai_model_input: Entity<TextInput>,
    cloud_llm_anthropic_model_input: Entity<TextInput>,
    custom_llm_url_input: Entity<TextInput>,
    custom_llm_model_input: Entity<TextInput>,
    custom_header_name_input: Entity<TextInput>,
    custom_header_value_input: Entity<TextInput>,
    acp_custom_command_input: Entity<TextInput>,
    acp_custom_args_input: Entity<TextInput>,
    term_input: Entity<TextInput>,
    repl_from_input: Entity<TextInput>,
    repl_to_input: Entity<TextInput>,
    model_search_input: Entity<TextInput>,
    qwen_hotwords_input: Entity<TextInput>,
    speaker_profile_name_input: Entity<TextInput>,
    note_rule_input: Entity<TextInput>,
    daily_rule_input: Entity<TextInput>,
    build_info: BuildInfo,
    about_copied: bool,
    quit_confirm_open: bool,
}

impl WeftView {
    fn new(cx: &mut Context<Self>) -> Self {
        let (engine, engine_feed) = match state::open_engine() {
            Ok((e, f)) => (Some(Arc::new(e)), Some(f)),
            Err(err) => {
                log::error!("event=engine_open_failed error={err}");
                (None, None)
            }
        };
        let (
            egress_policy,
            app_language,
            lang,
            stt_backend,
            llm_backend,
            stt_fallbacks,
            llm_fallbacks,
            on_device_stt_model,
            on_device_llm_model,
            tinyasr_threads,
            model_options,
            diarization_enabled,
            diarization_embedding_model,
            diarization_threshold,
            diarization_max_speakers,
            diarization_threads,
            button_single_tap,
            button_double_tap,
            cloud_stt,
            cloud_llm,
            cloud_stt_models,
            cloud_llm_models,
            cloud_stt_gemini_init,
            cloud_stt_deepgram_init,
            cloud_llm_gemini_init,
            cloud_llm_openai_init,
            cloud_llm_anthropic_init,
            custom_llm_url,
            custom_llm_model,
            custom_llm_headers,
            audio_retention,
            speech_language,
            visible_calendar_ids,
            use_calendar_context,
            servers,
            terms,
            replacements,
            vault_folder,
            note_path_rule,
            daily_path_rule,
            daily_notes,
            acp_agent_id,
            acp_custom_command,
            acp_custom_args,
        ) = engine
            .as_ref()
            .and_then(|e| e.settings().ok())
            .map(|s| {
                let lang = Lang::from_setting(&s.app_language);
                let stt_gemini = s.cloud_stt_model_for(CloudStt::Gemini).to_owned();
                let stt_deepgram = s.cloud_stt_model_for(CloudStt::Deepgram).to_owned();
                let llm_gemini = s.cloud_llm_model_for(CloudLlm::Gemini).to_owned();
                let llm_openai = s.cloud_llm_model_for(CloudLlm::OpenAi).to_owned();
                let llm_anthropic = s.cloud_llm_model_for(CloudLlm::Anthropic).to_owned();
                let llm_custom = s.cloud_llm_model_for(CloudLlm::Custom).to_owned();
                (
                    s.egress_policy,
                    s.app_language,
                    lang,
                    s.stt,
                    s.llm,
                    s.stt_fallbacks,
                    s.llm_fallbacks,
                    s.on_device_stt_model,
                    s.on_device_llm_model,
                    s.tinyasr_threads,
                    s.model_options,
                    s.diarization_enabled,
                    s.diarization_embedding_model,
                    s.diarization_threshold,
                    s.diarization_max_speakers,
                    s.diarization_threads,
                    s.button_single_tap,
                    s.button_double_tap,
                    s.cloud_stt,
                    s.cloud_llm,
                    s.cloud_stt_models,
                    s.cloud_llm_models,
                    stt_gemini,
                    stt_deepgram,
                    llm_gemini,
                    llm_openai,
                    llm_anthropic,
                    s.custom_llm_url,
                    llm_custom,
                    s.custom_llm_headers,
                    s.audio_retention,
                    s.speech_language,
                    s.visible_calendar_ids,
                    s.use_calendar_context_for_summary,
                    s.servers,
                    s.terms,
                    s.replacements,
                    s.vault_folder,
                    s.note_path_rule,
                    s.daily_path_rule,
                    s.daily_notes,
                    s.acp_agent_id,
                    s.acp_custom_command,
                    s.acp_custom_args,
                )
            })
            .unwrap_or((
                EgressPolicy::Standard,
                String::new(),
                Lang::from_system(),
                Backend::OnDevice,
                Backend::Cloud,
                Vec::new(),
                Vec::new(),
                weft_core::backend::tinyasr::MODEL_ID.to_owned(),
                String::new(),
                0u8,
                OnDeviceModelOptions::default(),
                true,
                DIARIZATION_EMBEDDING_CAMPPLUS.to_owned(),
                weft_core::settings::DEFAULT_DIARIZATION_THRESHOLD,
                weft_core::settings::DEFAULT_DIARIZATION_MAX_SPEAKERS,
                0u8,
                prefs::DEFAULT_SINGLE_TAP_ACTION,
                prefs::DEFAULT_DOUBLE_TAP_ACTION,
                CloudStt::Gemini,
                CloudLlm::Gemini,
                BTreeMap::new(),
                BTreeMap::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                Vec::new(),
                weft_core::settings::AudioRetention::Keep7Days,
                String::new(),
                Vec::new(),
                false,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                String::new(),
                String::new(),
                String::new(),
                true,
                String::new(),
                String::new(),
                Vec::new(),
            ));
        let llm_disabled = llm_backend == Backend::Disabled;

        let now = now_ms();
        let recordings_dir = state::app_data_dir().join("recordings");
        let _ = std::fs::create_dir_all(&recordings_dir);
        let recovery_outcome = recover_interrupted_session(&recordings_dir, now, |cid, started| {
            find_matching_recovered_conversation(engine.as_deref(), cid, started)
        });
        let mut sweep_protect_ids = engine
            .as_ref()
            .and_then(|e| e.pinned_conversation_ids().ok())
            .unwrap_or_default();
        let mut recovered_wav_path = None;
        let mut recovered_linked_toast = None;
        match recovery_outcome {
            RecoveryOutcome::Linked {
                conversation_id,
                wav_path,
            } => {
                if let Some(file_name) = wav_path.file_name().and_then(|n| n.to_str())
                    && let Some(e) = &engine
                {
                    let _ = e.with_store(|s| {
                        s.put(&format!("retained_audio:{conversation_id}"), &file_name)
                    });
                }
                sweep_protect_ids.push(conversation_id);
                recovered_linked_toast =
                    Some(i18n::tr(lang, "비정상 종료된 녹음의 원본 오디오를 대화에 자동 연결했습니다", "Recovered raw audio from an interrupted recording and linked it to its conversation").to_owned());
            }
            RecoveryOutcome::Unlinked { wav_path } => {
                recovered_wav_path = Some(wav_path);
            }
            RecoveryOutcome::None => {}
        }
        let swept =
            sweep_expired_recordings(&recordings_dir, audio_retention, now, &sweep_protect_ids);
        if swept > 0 {
            log::info!("event=audio_retention_sweep removed={swept}");
        }

        let input_devices = list_cpal_input_devices();
        let saved_mic_uid = engine.as_ref().and_then(|e| {
            e.with_store(|s| s.get::<String>(prefs::KEY_SELECTED_MIC_UID))
                .ok()
                .flatten()
        });
        let saved_mic_name = engine.as_ref().and_then(|e| {
            e.with_store(|s| s.get::<String>(prefs::KEY_SELECTED_MIC_NAME))
                .ok()
                .flatten()
        });
        let mic_res = prefs::resolve_input_device(
            &input_devices,
            saved_mic_uid.as_deref(),
            saved_mic_name.as_deref(),
        );
        let selected_device_uid = mic_res.selected_uid;
        let mic_fallback_toast = mic_res.fell_back_from.map(|missing| {
            let fallback_name = mic_res.selected_name.unwrap_or_else(|| {
                i18n::tr(lang, "시스템 기본 입력", "System Default Input").into()
            });
            match lang {
                Lang::Ko => {
                    format!(
                        "이전 입력 장치({missing})가 없어 기본 장치로 바꿨습니다: {fallback_name}"
                    )
                }
                Lang::En => format!(
                    "Previous input device ({missing}) is unavailable; switched to {fallback_name}"
                ),
            }
        });
        let calendar_auth = query_calendar_auth_state();
        let local_calendars = list_local_calendars();
        let local_events = query_events_safe(
            calendar_auth,
            now - 365 * 86_400_000,
            now + 365 * 86_400_000,
        );
        menus::install_menus(cx, lang);
        let status_item = StatusBarItem::install(lang);
        let (download_tx, download_rx) = mpsc::channel();
        let (cloud_models_tx, cloud_models_rx) = mpsc::channel();
        let (cloud_test_tx, cloud_test_rx) = mpsc::channel();
        let (acp_test_tx, acp_test_rx) = mpsc::channel();
        let (permissions_tx, permissions_rx) = mpsc::channel();
        let (server_test_tx, server_test_rx) = mpsc::channel();
        let notification_permission = if platform::permissions::has_app_bundle() {
            platform::permissions::PermissionStatus::NotDetermined
        } else {
            platform::permissions::PermissionStatus::Supported
        };
        let permission_entries =
            platform::permissions::query_sync_permissions(notification_permission);
        let local_runtimes = detect_local_runtimes();
        let detected_whisper_cli = whisper_cli_path();

        let search_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "대화 검색… (⌘F)", "Search conversations… (⌘F)"),
                false,
                cx,
            )
        });
        let conv_search_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "대화 내 검색… (⌘F)", "Find in conversation… (⌘F)"),
                false,
                cx,
            )
        });
        let marker_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "북마크/메모 내용…", "Bookmark or note text…"),
                false,
                cx,
            )
        });
        let speaker_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "선택한 화자의 새 이름…",
                    "New name for selected speaker…",
                ),
                false,
                cx,
            )
        });
        let segment_edit_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "구간 전사 텍스트 편집…", "Edit segment transcript…"),
                false,
                cx,
            )
        });
        let conv_edit_title_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "대화 제목 입력…", "Enter conversation title…"),
                false,
                cx,
            )
        });
        let conv_edit_summary_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "대화 요약 입력 (선택)…", "Enter summary (optional)…"),
                false,
                cx,
            )
        });
        let memory_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "새 메모리 내용…", "New memory content…"),
                false,
                cx,
            )
        });
        let memory_edit_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "메모리 내용 편집…", "Edit memory content…"),
                false,
                cx,
            )
        });
        let task_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "새 할 일 제목…", "New task title…"),
                false,
                cx,
            )
        });
        let task_edit_title_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "할 일 제목 편집…", "Edit task title…"),
                false,
                cx,
            )
        });
        let task_edit_due_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "기한 (YYYY-MM-DD 또는 YYYY-MM-DD HH:MM, 비우면 없음)",
                    "Due (YYYY-MM-DD or YYYY-MM-DD HH:MM, empty for none)",
                ),
                false,
                cx,
            )
        });
        let chat_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "기록에 관해 질문하기…", "Ask about your recordings…"),
                false,
                cx,
            )
        });
        let server_name_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "표시 이름 (선택, 예: 집 서버)",
                    "Display name (optional, e.g., Home Server)",
                ),
                false,
                cx,
            )
        });
        let server_url_input = cx.new(|cx| TextInput::new("https://host:8443", false, cx));
        let server_token_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "서버 토큰 (Keychain 저장)",
                    "Server token (stored in Keychain)",
                ),
                true,
                cx,
            )
        });
        let server_edit_name_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "표시 이름 (비어 있으면 호스트/ID 표시)",
                    "Display name (defaults to host/ID)",
                ),
                false,
                cx,
            )
        });
        let server_edit_url_input = cx.new(|cx| TextInput::new("https://host:8443", false, cx));
        let server_edit_token_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "새 서버 토큰 (교체 시 입력, Keychain 저장)",
                    "New server token (to replace, stored in Keychain)",
                ),
                true,
                cx,
            )
        });
        let key_gemini_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "Gemini API 키 (Keychain 저장)",
                    "Gemini API key (stored in Keychain)",
                ),
                true,
                cx,
            )
        });
        let key_deepgram_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "Deepgram API 키 (Keychain 저장)",
                    "Deepgram API key (stored in Keychain)",
                ),
                true,
                cx,
            )
        });
        let key_openai_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "OpenAI API 키 (Keychain 저장)",
                    "OpenAI API key (stored in Keychain)",
                ),
                true,
                cx,
            )
        });
        let key_anthropic_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "Anthropic API 키 (Keychain 저장)",
                    "Anthropic API key (stored in Keychain)",
                ),
                true,
                cx,
            )
        });
        let key_custom_llm_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "Custom API 키 (선택, Keychain 저장)",
                    "Custom API key (optional, stored in Keychain)",
                ),
                true,
                cx,
            )
        });
        let make_model_input = |init: String, ph: &'static str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut input = TextInput::new(ph, false, cx);
                if !init.is_empty() {
                    input.set_value(init, cx);
                }
                input
            })
        };
        let cloud_stt_gemini_model_input = make_model_input(
            cloud_stt_gemini_init,
            i18n::tr(
                lang,
                "모델명 (비어 있으면 기본값)",
                "Model name (blank for default)",
            ),
            cx,
        );
        let cloud_stt_deepgram_model_input = make_model_input(
            cloud_stt_deepgram_init,
            i18n::tr(
                lang,
                "모델명 (비어 있으면 기본값)",
                "Model name (blank for default)",
            ),
            cx,
        );
        let cloud_llm_gemini_model_input = make_model_input(
            cloud_llm_gemini_init,
            i18n::tr(
                lang,
                "모델명 (비어 있으면 기본값)",
                "Model name (blank for default)",
            ),
            cx,
        );
        let cloud_llm_openai_model_input = make_model_input(
            cloud_llm_openai_init,
            i18n::tr(
                lang,
                "모델명 (비어 있으면 기본값)",
                "Model name (blank for default)",
            ),
            cx,
        );
        let cloud_llm_anthropic_model_input = make_model_input(
            cloud_llm_anthropic_init,
            i18n::tr(
                lang,
                "모델명 (비어 있으면 기본값)",
                "Model name (blank for default)",
            ),
            cx,
        );
        let custom_llm_url_input = cx.new(|cx| {
            let mut input = TextInput::new(
                i18n::tr(
                    lang,
                    "Custom OpenAI 호환 URL",
                    "Custom OpenAI-compatible URL",
                ),
                false,
                cx,
            );
            if !custom_llm_url.is_empty() {
                input.set_value(custom_llm_url.clone(), cx);
            }
            input
        });
        let custom_llm_model_input = cx.new(|cx| {
            let mut input = TextInput::new(
                i18n::tr(lang, "Custom 모델명", "Custom model name"),
                false,
                cx,
            );
            if !custom_llm_model.is_empty() {
                input.set_value(custom_llm_model.clone(), cx);
            }
            input
        });
        let acp_custom_command_input = cx.new(|cx| {
            let mut input = TextInput::new(
                i18n::tr(
                    lang,
                    "실행 파일 경로 (예: /usr/local/bin/my-acp)",
                    "Executable path (e.g., /usr/local/bin/my-acp)",
                ),
                false,
                cx,
            );
            if !acp_custom_command.is_empty() {
                input.set_value(acp_custom_command.clone(), cx);
            }
            input
        });
        let acp_custom_args_init = prefs::format_acp_args(&acp_custom_args);
        let acp_custom_args_input = cx.new(|cx| {
            let mut input = TextInput::new(
                i18n::tr(
                    lang,
                    "인자 (예: acp --stdio, 셸 미사용)",
                    "Arguments (e.g., acp --stdio, no shell)",
                ),
                false,
                cx,
            );
            if !acp_custom_args_init.is_empty() {
                input.set_value(acp_custom_args_init.clone(), cx);
            }
            input
        });
        let acp_status = diagnose_acp_status(
            &acp_agent_id,
            &acp_custom_command,
            &acp_custom_args,
            &state::app_data_dir().join("acp"),
        );
        let custom_header_name_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "헤더 이름 (예: x-opencode-session)",
                    "Header name (e.g., x-opencode-session)",
                ),
                false,
                cx,
            )
        });
        let custom_header_value_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "헤더 값 (예: weft-{{session_id}})",
                    "Header value (e.g., weft-{{session_id}})",
                ),
                true,
                cx,
            )
        });
        let term_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "용어/고유명사 추가…", "Add term / proper noun…"),
                false,
                cx,
            )
        });
        let repl_from_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "교정 전 표현 (예: 위프트)",
                    "Original text (e.g., Wift)",
                ),
                false,
                cx,
            )
        });
        let repl_to_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(lang, "교정 후 표현 (예: Weft)", "Replacement (e.g., Weft)"),
                false,
                cx,
            )
        });
        let model_search_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "언어 이름·코드 검색 (예: 한국어, en, ar)…",
                    "Search language name or code (e.g., Korean, en, ar)…",
                ),
                false,
                cx,
            )
        });
        let qwen_hotwords_init = model_options.qwen_asr.hotwords.clone();
        let qwen_hotwords_input = cx.new(|cx| {
            let mut input = TextInput::new(
                i18n::tr(
                    lang,
                    "용어 힌트 (쉼표 구분, 예: Weft, Omi)…",
                    "Hotwords (comma-separated, e.g., Weft, Omi)…",
                ),
                false,
                cx,
            );
            if !qwen_hotwords_init.is_empty() {
                input.set_value(qwen_hotwords_init, cx);
            }
            input
        });
        let speaker_profile_name_input = cx.new(|cx| {
            TextInput::new(
                i18n::tr(
                    lang,
                    "등록할 화자 이름 (예: 홍길동)…",
                    "Speaker name to register (e.g., Alex Kim)…",
                ),
                false,
                cx,
            )
        });
        let note_rule_input = cx.new(|cx| {
            let mut input = TextInput::new(
                weft_core::path_rule::PathRuleKind::Conversation.default_rule(),
                false,
                cx,
            );
            if !note_path_rule.is_empty() {
                input.set_value(note_path_rule.clone(), cx);
            }
            input
        });
        let daily_rule_input = cx.new(|cx| {
            let mut input = TextInput::new(
                weft_core::path_rule::PathRuleKind::Daily.default_rule(),
                false,
                cx,
            );
            if !daily_path_rule.is_empty() {
                input.set_value(daily_path_rule.clone(), cx);
            }
            input
        });
        let (cal_year, cal_month, cal_selected_day) =
            civil_from_unix_ms(now, local_tz_offset_minutes(now));

        let (allow_loopback_mcp, widget_input_source) = engine
            .as_ref()
            .and_then(|e| e.settings().ok())
            .map(|s| (s.allow_loopback_mcp_in_device_only, s.widget_input_source))
            .unwrap_or((false, String::new()));
        let global_shortcuts_enabled = engine
            .as_ref()
            .and_then(|e| {
                e.with_store(|s| s.get::<bool>("macos_global_shortcuts_enabled"))
                    .ok()
                    .flatten()
            })
            .unwrap_or(false);
        let meeting_detection_banner_enabled = engine
            .as_ref()
            .and_then(|e| {
                e.with_store(|s| s.get::<bool>("macos_meeting_detection_banner_enabled"))
                    .ok()
                    .flatten()
            })
            .unwrap_or(false);
        let mcp = weft_core::mcp::Mcp::new(
            state::app_data_dir().join(weft_core::store::FILE_NAME),
            Arc::new(KeychainSecrets::default()),
        );
        let zoom_level = prefs::clamp_zoom_level(engine.as_ref().and_then(|e| {
            e.with_store(|s| s.get::<f32>(prefs::KEY_ZOOM_LEVEL))
                .ok()
                .flatten()
        }));
        let sidebar_open = engine
            .as_ref()
            .and_then(|e| {
                e.with_store(|s| s.get::<bool>(prefs::KEY_SIDEBAR_OPEN))
                    .ok()
                    .flatten()
            })
            .unwrap_or(true);
        let show_omi_diagnostics = engine
            .as_ref()
            .and_then(|e| {
                e.with_store(|s| s.get::<bool>(prefs::KEY_SHOW_OMI_DIAGNOSTICS))
                    .ok()
                    .flatten()
            })
            .unwrap_or(false);
        let capture_mode = engine
            .as_ref()
            .and_then(|e| {
                e.with_store(|s| s.get::<String>(prefs::KEY_CAPTURE_MODE))
                    .ok()
                    .flatten()
            })
            .map(|raw| prefs::capture_mode_from_key(&raw))
            .unwrap_or(CaptureMode::MicOnly);
        let gain_db = prefs::clamp_gain_db(engine.as_ref().and_then(|e| {
            e.with_store(|s| s.get::<f32>(prefs::KEY_GAIN_DB))
                .ok()
                .flatten()
        }));
        let mut view = Self {
            engine,
            engine_feed,
            mcp,
            mcp_last_token: None,
            allow_loopback_mcp,
            global_shortcuts_enabled,
            meeting_detection_banner_enabled,
            live_partial: String::new(),
            live_segments: Vec::new(),
            status_item,
            mic_handle: None,
            tap_handle: None,
            tap_error: None,
            ble_central: None,
            sd_syncing_flag: Arc::new(AtomicBool::new(false)),
            sd_sync_state: SdSyncUiState::Idle,
            sd_pending: None,
            sd_confirm_clear: false,
            last_ble_snap: None,
            audio_player: AudioPlayer::default(),
            playing_conversation_id: None,
            playing_segment: None,
            selected_audio: None,
            session_pcm_file: Arc::new(Mutex::new(None)),
            active_recording_conv_id: None,
            active_recording_started_at_ms: 0,
            pending_audio_saves: Vec::new(),
            audio_retention,
            app_language,
            note_path_rule,
            daily_path_rule,
            use_calendar_context,
            recovered_wav_path,
            speech_language,
            cal_year,
            cal_month,
            cal_selected_day,
            download_tx,
            download_rx,
            downloading_pack: None,
            download_cancel: Arc::new(AtomicBool::new(false)),
            download_progress: Arc::new(Mutex::new((0, 0))),
            confirm_offline_download: None,
            confirm_merge_speakers: None,
            confirm_reprocess_id: None,
            history_select_mode: false,
            history_selected_ids: BTreeSet::new(),
            history_confirm_bulk_delete: false,
            show_raw_segments: BTreeSet::new(),
            selected_correction_suggestions: Vec::new(),
            last_correction_undo: None,
            rename_speaker_id: 0,
            local_runtimes,
            whisper_cli_path: detected_whisper_cli,
            mic_stop_flag: Arc::new(AtomicBool::new(false)),
            live_audio_stats: Arc::new(Mutex::new(LiveAudioStats::default())),
            page: Page::Live,
            settings_tab: SettingsTab::Processing,
            lang,
            root_focus: cx.focus_handle(),
            zoom_level,
            sidebar_open,
            hide_screen_share: false,
            show_omi_diagnostics,
            recording: false,
            paused: false,
            capture_mode,
            widget_input_source,
            egress_policy,
            stt_backend,
            llm_backend,
            stt_fallbacks,
            llm_fallbacks,
            on_device_stt_model,
            on_device_llm_model,
            tinyasr_threads,
            model_options,
            diarization_enabled,
            diarization_embedding_model,
            diarization_threshold,
            diarization_max_speakers,
            diarization_threads,
            models_filter: prefs::ModelFilter::All,
            toggled_model_cards: BTreeMap::new(),
            button_single_tap,
            button_double_tap,
            llm_disabled,
            cloud_stt,
            cloud_llm,
            cloud_stt_models,
            cloud_llm_models,
            custom_llm_url,
            custom_llm_model,
            custom_llm_headers,
            cloud_secret_status: BTreeMap::new(),
            cloud_key_confirm_delete: None,
            custom_header_error: None,
            cloud_models_tx,
            cloud_models_rx,
            cloud_models_loading: None,
            cloud_fetched_models: BTreeMap::new(),
            cloud_models_errors: BTreeMap::new(),
            cloud_test_tx,
            cloud_test_rx,
            cloud_test_running: false,
            cloud_test_result: None,
            acp_agent_id,
            acp_custom_command,
            acp_custom_args,
            acp_custom_error: None,
            acp_status,
            acp_test_tx,
            acp_test_rx,
            acp_test_running: false,
            acp_test_result: None,
            permission_entries,
            notification_permission,
            permissions_tx,
            permissions_rx,
            permissions_pending_async: false,
            server_token_status: BTreeMap::new(),
            server_editing_id: None,
            server_edit_error: None,
            server_confirm_delete: None,
            server_token_confirm_delete: None,
            server_test_tx,
            server_test_rx,
            server_testing_ids: BTreeSet::new(),
            server_test_results: BTreeMap::new(),
            gain_db,
            input_devices,
            selected_device_uid,
            ble: OmiBleAdapter::default(),
            metrics: LiveMetrics::default(),
            conversations: Vec::new(),
            history_query: String::new(),
            history_search_snippets: BTreeMap::new(),
            selected_conversation: None,
            selected_markers: Vec::new(),
            editing_segment: None,
            editing_conversation_id: None,
            conv_edit_error: None,
            conv_search_open: false,
            conv_search_query: String::new(),
            conv_search_active_match: 0,
            conv_search_scroll_token: 0,
            conv_search_last_scrolled_token: std::cell::Cell::new(0),
            history_detail_scroll: ScrollHandle::new(),
            calendar_detail_scroll: ScrollHandle::new(),
            cal_conversations: Vec::new(),
            cal_selected_conversation_id: None,
            memories: Vec::new(),
            tasks: Vec::new(),
            chat_messages: Vec::new(),
            memory_input_error: None,
            editing_memory_id: None,
            memory_edit_error: None,
            task_input_error: None,
            editing_task_id: None,
            task_edit_error: None,
            chat_input_error: None,
            chat_thinking: false,
            chat_error: None,
            jobs: Vec::new(),
            speaker_profiles: Vec::new(),
            servers,
            terms,
            replacements,
            vault_folder,
            daily_notes,
            visible_calendar_ids,
            local_calendars,
            local_events,
            cal_events: Vec::new(),
            calendar_auth,
            status_toast: recovered_linked_toast.or(mic_fallback_toast).or_else(|| {
                (swept > 0).then(|| match lang {
                    Lang::Ko => format!("만료된 로컬 오디오 {swept}건을 자동 삭제했습니다"),
                    Lang::En => {
                        format!("Automatically removed {swept} expired local audio file(s)")
                    }
                })
            }),
            toast_last_text: None,
            toast_set_at: None,
            search_input,
            conv_search_input,
            marker_input,
            speaker_input,
            segment_edit_input,
            conv_edit_title_input,
            conv_edit_summary_input,
            memory_input,
            memory_edit_input,
            task_input,
            task_edit_title_input,
            task_edit_due_input,
            chat_input,
            server_name_input,
            server_url_input,
            server_token_input,
            server_edit_name_input,
            server_edit_url_input,
            server_edit_token_input,
            key_gemini_input,
            key_deepgram_input,
            key_openai_input,
            key_anthropic_input,
            key_custom_llm_input,
            cloud_stt_gemini_model_input,
            cloud_stt_deepgram_model_input,
            cloud_llm_gemini_model_input,
            cloud_llm_openai_model_input,
            cloud_llm_anthropic_model_input,
            custom_llm_url_input,
            custom_llm_model_input,
            custom_header_name_input,
            custom_header_value_input,
            acp_custom_command_input,
            acp_custom_args_input,
            term_input,
            repl_from_input,
            repl_to_input,
            model_search_input,
            qwen_hotwords_input,
            speaker_profile_name_input,
            note_rule_input,
            daily_rule_input,
            build_info: BuildInfo::current(),
            about_copied: false,
            quit_confirm_open: false,
        };
        view.refresh_data(cx);
        view.sync_widget_snapshot();
        // 빈 입력 오류는 사용자가 다시 입력을 시작하면 즉시 해제한다.
        let mi = view.memory_input.clone();
        cx.observe(&mi, |this, inp, cx| {
            if this.memory_input_error.is_some() && !inp.read(cx).value().trim().is_empty() {
                this.memory_input_error = None;
                cx.notify();
            }
        })
        .detach();
        let ti = view.task_input.clone();
        cx.observe(&ti, |this, inp, cx| {
            if this.task_input_error.is_some() && !inp.read(cx).value().trim().is_empty() {
                this.task_input_error = None;
                cx.notify();
            }
        })
        .detach();
        let ci = view.chat_input.clone();
        cx.observe(&ci, |this, inp, cx| {
            if this.chat_input_error.is_some() && !inp.read(cx).value().trim().is_empty() {
                this.chat_input_error = None;
                cx.notify();
            }
        })
        .detach();
        let si = view.search_input.clone();
        cx.observe(&si, |this, inp, cx| {
            let next = inp.read(cx).value().trim().to_owned();
            if this.history_query != next {
                this.history_query = next;
                this.refresh_data(cx);
                cx.notify();
            }
        })
        .detach();
        let csi = view.conv_search_input.clone();
        cx.observe(&csi, |this, inp, cx| {
            let next = inp.read(cx).value().trim().to_owned();
            if this.conv_search_query != next {
                this.conv_search_query = next;
                this.conv_search_active_match = search_nav::reset_match_index();
                this.conv_search_scroll_token = this.conv_search_scroll_token.wrapping_add(1);
                cx.notify();
            }
        })
        .detach();
        // 메뉴 막대 NSMenu 명령, weft:// 딥링크, 모델 다운로드 완료, BLE/Process Tap 상태를 주기적으로 반영한다.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        view.poll_background_events(cx);
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
        view
    }

    fn poll_background_events(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang;
        let mut changed = false;
        let mut cmds = drain_url_commands();
        if let Some(item) = &self.status_item {
            cmds.extend(item.drain_commands());
        }
        for cmd in cmds {
            self.handle_menu_command(cmd, cx);
            changed = true;
        }
        while let Ok((pack_id, res)) = self.download_rx.try_recv() {
            if self.downloading_pack.as_deref() == Some(pack_id.as_str()) {
                self.downloading_pack = None;
                if let Ok(mut g) = self.download_progress.lock() {
                    *g = (0, 0);
                }
            }
            match res {
                Ok(()) => {
                    if pack_id == LLAMA_RUNTIME_ID {
                        self.local_runtimes = detect_local_runtimes();
                        self.whisper_cli_path = whisper_cli_path();
                        self.status_toast = Some(match lang {
                            Lang::Ko => format!(
                                "llama.cpp b13678 런타임({pack_id}) 설치 및 SHA-256 검증 완료"
                            ),
                            Lang::En => format!(
                                "Installed and SHA-256 verified llama.cpp b13678 runtime ({pack_id})"
                            ),
                        });
                    } else if pack_id == SHERPA_RUNTIME_ID {
                        self.local_runtimes = detect_local_runtimes();
                        self.whisper_cli_path = whisper_cli_path();
                        self.status_toast = Some(match lang {
                            Lang::Ko => format!(
                                "sherpa-onnx v2.0.4 런타임({pack_id}) 설치 및 SHA-256 검증 완료"
                            ),
                            Lang::En => format!(
                                "Installed and SHA-256 verified sherpa-onnx v2.0.4 runtime ({pack_id})"
                            ),
                        });
                    } else {
                        self.status_toast = Some(match lang {
                            Lang::Ko => format!("{pack_id} 설치 및 SHA-256 검증 완료"),
                            Lang::En => format!("Installed and SHA-256 verified {pack_id}"),
                        });
                    }
                }
                Err(err) => {
                    self.status_toast = Some(match lang {
                        Lang::Ko => format!("{pack_id} 다운로드 실패: {err}"),
                        Lang::En => format!("Failed to download {pack_id}: {err}"),
                    });
                }
            }
            changed = true;
        }
        // 토스트 자동 해제(5초). 문구가 바뀔 때마다 타이머를 재설정한다.
        match &self.status_toast {
            Some(text) => {
                if self.toast_last_text.as_deref() != Some(text.as_str()) {
                    self.toast_last_text = Some(text.clone());
                    self.toast_set_at = Some(std::time::Instant::now());
                } else if self
                    .toast_set_at
                    .is_some_and(|at| at.elapsed() >= Duration::from_secs(5))
                {
                    self.status_toast = None;
                    self.toast_last_text = None;
                    self.toast_set_at = None;
                    changed = true;
                }
            }
            None => {
                self.toast_last_text = None;
                self.toast_set_at = None;
            }
        }
        while let Ok((provider, res)) = self.cloud_models_rx.try_recv() {
            if self.cloud_models_loading == Some(provider) {
                self.cloud_models_loading = None;
            }
            let key = provider.as_str().to_owned();
            match res {
                Ok(models) => {
                    let count = models.len();
                    self.cloud_models_errors.remove(&key);
                    self.cloud_fetched_models.insert(key, models);
                    self.status_toast = Some(match lang {
                        Lang::Ko => format!("모델 {count}개를 불러왔습니다"),
                        Lang::En => format!("Loaded {count} model(s)"),
                    });
                }
                Err(err) => {
                    self.cloud_models_errors.insert(key, err.clone());
                    self.status_toast = Some(match lang {
                        Lang::Ko => format!("모델 목록 조회 실패: {err}"),
                        Lang::En => format!("Failed to load models: {err}"),
                    });
                }
            }
            changed = true;
        }
        while let Ok(res) = self.cloud_test_rx.try_recv() {
            self.cloud_test_running = false;
            self.status_toast = Some(if res.ok {
                match lang {
                    Lang::Ko => format!("연결 테스트 성공 ({} ms)", res.elapsed_ms),
                    Lang::En => format!("Connection test succeeded ({} ms)", res.elapsed_ms),
                }
            } else {
                let reason = res.error.as_deref().unwrap_or("");
                match lang {
                    Lang::Ko => format!("연결 테스트 실패: {reason}"),
                    Lang::En => format!("Connection test failed: {reason}"),
                }
            });
            self.cloud_test_result = Some(res);
            changed = true;
        }
        while let Ok(res) = self.acp_test_rx.try_recv() {
            self.acp_test_running = false;
            self.status_toast = Some(if res.ok {
                match lang {
                    Lang::Ko => format!("로컬 ACP 연결 테스트 성공 ({} ms)", res.elapsed_ms),
                    Lang::En => format!(
                        "Local ACP connection test succeeded ({} ms)",
                        res.elapsed_ms
                    ),
                }
            } else {
                let reason = res.error.as_deref().unwrap_or("");
                match lang {
                    Lang::Ko => format!("로컬 ACP 연결 테스트 실패: {reason}"),
                    Lang::En => format!("Local ACP connection test failed: {reason}"),
                }
            });
            self.acp_test_result = Some(res);
            changed = true;
        }
        while let Ok(res) = self.server_test_rx.try_recv() {
            self.server_testing_ids.remove(&res.server_id);
            let sid = res.server_id.clone();
            self.status_toast = Some(if res.ok {
                match lang {
                    Lang::Ko => format!("{sid} 연결 OK ({} ms)", res.elapsed_ms),
                    Lang::En => format!("{sid} connection OK ({} ms)", res.elapsed_ms),
                }
            } else {
                match lang {
                    Lang::Ko => format!("{sid} 시험 실패: {}", res.summary),
                    Lang::En => format!("{sid} test failed: {}", res.summary),
                }
            });
            self.server_test_results.insert(sid, res);
            changed = true;
        }
        while let Ok((kind, status, notify_toast)) = self.permissions_rx.try_recv() {
            self.permissions_pending_async = false;
            match kind {
                platform::permissions::PermissionKind::Notifications => {
                    self.notification_permission = status;
                }
                platform::permissions::PermissionKind::Calendar => {
                    self.calendar_auth = query_calendar_auth_state();
                }
                _ => {}
            }
            self.permission_entries =
                platform::permissions::query_sync_permissions(self.notification_permission);
            if notify_toast {
                self.status_toast = Some(format!(
                    "{}: {}",
                    platform::permissions::permission_title(kind, lang),
                    platform::permissions::permission_status_label(status, lang)
                ));
            }
            changed = true;
        }
        if self.downloading_pack.is_some()
            || self.cloud_models_loading.is_some()
            || self.cloud_test_running
            || self.acp_test_running
            || self.permissions_pending_async
            || !self.server_testing_ids.is_empty()
        {
            changed = true;
        }
        if self.playing_conversation_id.is_some() && !self.audio_player.is_playing() {
            self.playing_conversation_id = None;
            self.playing_segment = None;
            changed = true;
        }
        let (feed_err, feed_changed, sd_events, chat_events) = self
            .engine_feed
            .as_ref()
            .and_then(|feed| feed.lock().ok())
            .map(|mut f| {
                let err = f.last_error.take();
                let chg = std::mem::take(&mut f.data_changed);
                let sd = std::mem::take(&mut f.sd_events);
                let chat = std::mem::take(&mut f.chat_events);
                (err, chg, sd, chat)
            })
            .unwrap_or((None, false, Vec::new(), Vec::new()));
        if let Some(err) = feed_err {
            self.status_toast = Some(err.format(self.lang));
            changed = true;
        }
        if !sd_events.is_empty() {
            for ev in sd_events {
                self.handle_sd_bridge_event(ev, cx);
            }
            changed = true;
        }
        let mut need_refresh = feed_changed;
        if !chat_events.is_empty() {
            for ev in &chat_events {
                if let Some(toast) =
                    apply_chat_bridge_event(&mut self.chat_thinking, &mut self.chat_error, ev, lang)
                {
                    self.status_toast = Some(toast);
                }
                if matches!(
                    ev,
                    state::ChatBridgeEvent::Answer | state::ChatBridgeEvent::Failed(_)
                ) {
                    need_refresh = true;
                }
            }
            changed = true;
        }
        if need_refresh {
            self.refresh_data(cx);
            changed = true;
        }
        if self.recording {
            let prev_sec = self.metrics.recorded_ms / 1_000;
            if let Ok(stats) = self.live_audio_stats.lock() {
                self.metrics.recorded_ms = stats.recorded_ms;
            }
            if let Some(engine) = &self.engine {
                let snap = engine.snapshot();
                if self.active_recording_conv_id.is_none() && !snap.conversation_id.is_empty() {
                    self.active_recording_conv_id = Some(snap.conversation_id.clone());
                    let _ = write_recovery_meta(
                        &state::app_data_dir().join("recordings"),
                        &RecoveryMeta {
                            conversation_id: Some(snap.conversation_id.clone()),
                            started_at_ms: self.active_recording_started_at_ms,
                        },
                    );
                }
                if snap.partial != self.live_partial
                    || snap.segments.len() != self.live_segments.len()
                {
                    self.live_partial = snap.partial;
                    self.live_segments = snap.segments;
                }
            }
            if self.metrics.recorded_ms / 1_000 != prev_sec {
                self.sync_widget_snapshot();
            }
            changed = true;
        }
        if self.tap_handle.is_some() {
            changed = true;
        }
        if let Some(central) = &self.ble_central {
            let snap = central.snapshot();
            if snap.scanning || self.last_ble_snap.as_ref() != Some(&snap) {
                if let Some(raw) = snap.storage_control_raw.as_deref()
                    && let Some(info) = self.ble.update_storage(raw, snap.codec_id)
                {
                    let _ = info;
                    self.sd_pending = Engine::sd_pending(raw, snap.codec_id).ok();
                } else if snap.connected_id.is_none() {
                    self.ble.pending_recordings = 0;
                    self.sd_pending = None;
                }
                self.last_ble_snap = Some(snap);
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn effective_widget_input_source(&self) -> CaptureMode {
        prefs::normalize_widget_input_source(&self.widget_input_source, self.capture_mode)
    }

    fn set_widget_input_source(&mut self, mode: CaptureMode, cx: &mut Context<Self>) {
        let key = prefs::capture_mode_to_key(mode);
        if let Some(engine) = &self.engine
            && let Ok(mut s) = engine.settings()
        {
            s.widget_input_source = key.to_owned();
            let _ = engine.save_settings(&s);
        }
        self.widget_input_source = key.to_owned();
        if !self.recording {
            self.capture_mode = mode;
            if let Some(engine) = &self.engine {
                let _ = engine.with_store(|s| s.put(prefs::KEY_CAPTURE_MODE, &key));
            }
        }
        self.sync_widget_snapshot();
        cx.notify();
    }

    fn start_recording_with_source(&mut self, mode: CaptureMode, cx: &mut Context<Self>) {
        let lang = self.lang;
        if self.recording {
            let current = source_menu_label(lang, self.capture_mode);
            let requested = source_menu_label(lang, mode);
            self.status_toast = Some(if self.capture_mode == mode {
                match lang {
                    Lang::Ko => format!("이미 {current}(으)로 녹음 중입니다"),
                    Lang::En => format!("Already recording with {current}"),
                }
            } else {
                match lang {
                    Lang::Ko => format!(
                        "현재 {current}(으)로 녹음 중입니다. 종료 후 {requested}(으)로 시작하세요"
                    ),
                    Lang::En => format!(
                        "Currently recording with {current}. Stop before switching to {requested}"
                    ),
                }
            });
            cx.notify();
            return;
        }
        self.set_widget_input_source(mode, cx);
        self.toggle_recording(cx);
    }

    fn handle_menu_command(&mut self, cmd: MenuCommand, cx: &mut Context<Self>) {
        let lang = self.lang;
        match cmd {
            MenuCommand::ToggleRecording => {
                cx.activate(true);
                if !self.recording {
                    self.capture_mode = self.effective_widget_input_source();
                }
                self.toggle_recording(cx);
            }
            MenuCommand::PauseResume => {
                self.toggle_pause(cx);
            }
            MenuCommand::SetInputSource(mode) => {
                self.set_widget_input_source(mode, cx);
                let label = source_menu_label(lang, mode);
                self.status_toast = Some(if self.recording {
                    match lang {
                        Lang::Ko => {
                            format!("다음 녹음의 입력 소스를 {label}(으)로 변경했습니다")
                        }
                        Lang::En => {
                            format!("Next recording input source set to {label}")
                        }
                    }
                } else {
                    match lang {
                        Lang::Ko => format!("입력 소스를 {label}(으)로 변경했습니다"),
                        Lang::En => format!("Input source set to {label}"),
                    }
                });
                cx.notify();
            }
            MenuCommand::StartRecordingWithSource(mode) => {
                cx.activate(true);
                self.start_recording_with_source(mode, cx);
            }
            MenuCommand::OpenMainWindow => {
                cx.activate(true);
                self.page = Page::Live;
                cx.notify();
            }
            MenuCommand::OpenQueue => {
                cx.activate(true);
                self.page = Page::Settings;
                self.settings_tab = SettingsTab::Queue;
                self.refresh_data(cx);
                cx.notify();
            }
            MenuCommand::Quit => {
                if self.recording {
                    cx.activate(true);
                    self.quit_confirm_open = true;
                    cx.notify();
                } else {
                    cx.quit();
                }
            }
        }
    }

    fn calendar_grid_range_ms(&self) -> (i64, i64, i32) {
        let cells = month_grid_42_cells(self.cal_year, self.cal_month);
        let first = cells[0];
        let last = cells[41];
        let mid = cells[21];
        let approx_mid_ms =
            crate::platform::calendar::days_from_civil(mid.year, mid.month, mid.day) * 86_400_000;
        let mid_tz = local_tz_offset_minutes(approx_mid_ms);
        let first_tz = local_tz_offset_minutes(
            crate::platform::calendar::days_from_civil(first.year, first.month, first.day)
                * 86_400_000,
        );
        let last_tz = local_tz_offset_minutes(
            crate::platform::calendar::days_from_civil(last.year, last.month, last.day)
                * 86_400_000,
        );
        let (start_ms, _) = cell_day_range_ms(first.year, first.month, first.day, first_tz);
        let (_, end_ms) = cell_day_range_ms(last.year, last.month, last.day, last_tz);
        (start_ms, end_ms, mid_tz)
    }

    fn refresh_calendar_data(&mut self) {
        let (grid_start, grid_end, _mid_tz) = self.calendar_grid_range_ms();
        if let Some(engine) = &self.engine {
            let _ = engine.with_store(|s| {
                if let Ok(convs) = s.conversations_in_range(grid_start, grid_end) {
                    self.cal_conversations = convs;
                }
                Ok(())
            });
        }
        self.cal_events = query_events_safe(self.calendar_auth, grid_start, grid_end);
    }

    fn shift_calendar_month(&mut self, delta: i32, cx: &mut Context<Self>) {
        apply_calendar_month_shift(
            &mut self.cal_year,
            &mut self.cal_month,
            &mut self.cal_selected_day,
            &mut self.cal_selected_conversation_id,
            delta,
        );
        self.refresh_calendar_data();
        cx.notify();
    }

    fn refresh_data(&mut self, cx: &App) {
        let query = self.search_input.read(cx).value().trim().to_owned();
        self.history_query = query.clone();
        let query_tokens = weft_core::search::tokenize_query(&query);
        let Some(engine) = &self.engine else {
            self.history_search_snippets.clear();
            return;
        };
        let (grid_start, grid_end, _mid_tz) = self.calendar_grid_range_ms();
        let mut next_snippets = BTreeMap::new();
        let _ = engine.with_store(|s| {
            if query_tokens.len() > 1 {
                if let Ok(candidates) = s.conversations("", 200, 0) {
                    let mut matched = Vec::new();
                    for summary in candidates {
                        if let Ok(Some(conv)) = s.conversation(&summary.id) {
                            let markers = s.markers_for(&summary.id).unwrap_or_default();
                            if search_nav::conversation_matches_all_tokens(&conv, &markers, &query)
                            {
                                if let Some(snip) = search_nav::best_search_snippet(
                                    &conv,
                                    &markers,
                                    &query,
                                    search_nav::LIST_SNIPPET_MAX_CHARS,
                                ) {
                                    next_snippets.insert(summary.id.clone(), snip);
                                }
                                matched.push(summary);
                                if matched.len() >= 100 {
                                    break;
                                }
                            }
                        }
                    }
                    self.conversations = matched;
                }
            } else if let Ok(list) = s.conversations(&query, 100, 0) {
                if !query_tokens.is_empty() {
                    for summary in &list {
                        if let Ok(Some(conv)) = s.conversation(&summary.id) {
                            let markers = s.markers_for(&summary.id).unwrap_or_default();
                            if let Some(snip) = search_nav::best_search_snippet(
                                &conv,
                                &markers,
                                &query,
                                search_nav::LIST_SNIPPET_MAX_CHARS,
                            ) {
                                next_snippets.insert(summary.id.clone(), snip);
                            }
                        }
                    }
                }
                self.conversations = list;
            }
            if let Ok(mems) = s.memories() {
                self.memories = mems;
            }
            if let Ok(tasks) = s.tasks() {
                self.tasks = tasks;
            }
            if let Ok(msgs) = s.chat(100) {
                self.chat_messages = msgs;
            }
            if let Ok(jobs) = s.jobs() {
                self.jobs = jobs;
            }
            if let Ok(profiles) = s.speaker_profiles() {
                self.speaker_profiles = profiles;
            }
            if let Ok(convs) = s.conversations_in_range(grid_start, grid_end) {
                self.cal_conversations = convs;
            }
            Ok(())
        });
        if let Ok(s) = engine.settings() {
            state::update_shared_on_device_config(&s);
            self.stt_backend = s.stt;
            self.llm_backend = s.llm;
            self.stt_fallbacks = s.stt_fallbacks;
            self.llm_fallbacks = s.llm_fallbacks;
            self.on_device_stt_model = s.on_device_stt_model.clone();
            self.on_device_llm_model = s.on_device_llm_model.clone();
            self.tinyasr_threads = s.tinyasr_threads;
            self.model_options = s.model_options.normalized();
            self.diarization_enabled = s.diarization_enabled;
            self.diarization_embedding_model = s.diarization_embedding_model.clone();
            self.diarization_threshold = s.diarization_threshold;
            self.diarization_max_speakers = s.diarization_max_speakers;
            self.diarization_threads = s.diarization_threads;
            self.local_runtimes = detect_local_runtimes();
            self.whisper_cli_path = whisper_cli_path();
            self.button_single_tap = s.button_single_tap;
            self.button_double_tap = s.button_double_tap;
            self.llm_disabled = s.llm == Backend::Disabled;
            self.cloud_stt = s.cloud_stt;
            self.cloud_llm = s.cloud_llm;
            self.cloud_stt_models = s.cloud_stt_models;
            self.cloud_llm_models = s.cloud_llm_models;
            self.custom_llm_url = s.custom_llm_url;
            self.custom_llm_model = s.custom_llm_model;
            self.custom_llm_headers = s.custom_llm_headers;
            self.audio_retention = s.audio_retention;
            self.app_language = s.app_language;
            self.note_path_rule = s.note_path_rule;
            self.daily_path_rule = s.daily_path_rule;
            self.use_calendar_context = s.use_calendar_context_for_summary;
            self.speech_language = s.speech_language;
            self.servers = s.servers;
            self.terms = s.terms;
            self.replacements = s.replacements;
            self.vault_folder = s.vault_folder;
            self.daily_notes = s.daily_notes;
            self.visible_calendar_ids = s.visible_calendar_ids;
            self.allow_loopback_mcp = s.allow_loopback_mcp_in_device_only;
            self.acp_agent_id = s.acp_agent_id;
            self.acp_custom_command = s.acp_custom_command;
            self.acp_custom_args = s.acp_custom_args;
        }
        self.history_search_snippets = next_snippets;
        if let Some(cid) = self.selected_conversation.as_ref().map(|c| c.id.clone()) {
            self.selected_correction_suggestions =
                engine.correction_suggestions(&cid).unwrap_or_default();
        }
        self.history_selected_ids
            .retain(|id| self.conversations.iter().any(|c| &c.id == id));
        if let Ok(stats) = self.live_audio_stats.lock() {
            self.metrics.recorded_ms = stats.recorded_ms;
        }
        self.resolve_pending_audio_saves();
        self.refresh_selected_audio();
        self.sync_calendar_context_to_store();
        self.refresh_secret_statuses();
        self.refresh_acp_status();
        self.sync_widget_snapshot();
    }

    fn secret_store_get(&self, key: &str) -> Result<Option<String>, String> {
        if let Some(engine) = &self.engine {
            engine.secrets().get(key).map_err(|e| e.to_string())
        } else {
            KeychainSecrets::default()
                .get(key)
                .map_err(|e| e.to_string())
        }
    }

    fn secret_store_set(&self, key: &str, value: &str) -> Result<(), String> {
        if let Some(engine) = &self.engine {
            engine.secrets().set(key, value).map_err(|e| e.to_string())
        } else {
            KeychainSecrets::default()
                .set(key, value)
                .map_err(|e| e.to_string())
        }
    }

    fn refresh_secret_statuses(&mut self) {
        self.cloud_secret_status.clear();
        for key in [
            SecretKey::Gemini,
            SecretKey::Deepgram,
            SecretKey::OpenAi,
            SecretKey::Anthropic,
            SecretKey::CustomLlm,
        ] {
            let configured = self
                .secret_store_get(key.as_str())
                .ok()
                .flatten()
                .is_some_and(|v| prefs::secret_is_configured(Some(&v)));
            self.cloud_secret_status.insert(key.as_str(), configured);
        }
        self.server_token_status.clear();
        for srv in &self.servers {
            let configured = self
                .secret_store_get(&server_token_key(&srv.id))
                .ok()
                .flatten()
                .is_some_and(|v| prefs::secret_is_configured(Some(&v)));
            self.server_token_status.insert(srv.id.clone(), configured);
        }
    }

    fn save_cloud_secret(
        &mut self,
        key: SecretKey,
        input: &Entity<TextInput>,
        cx: &mut Context<Self>,
    ) {
        let secret = input.read(cx).value().trim().to_owned();
        if secret.is_empty() {
            self.status_toast = Some(
                i18n::tr(
                    self.lang,
                    "빈 키는 저장하지 않습니다. 삭제하려면 삭제 버튼을 쓰세요.",
                    "Empty keys are not saved. Use Delete to remove a stored key.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        match self.secret_store_set(key.as_str(), &secret) {
            Ok(()) => {
                input.update(cx, |i, cx| i.clear(cx));
                self.cloud_key_confirm_delete = None;
                self.cloud_secret_status.insert(key.as_str(), true);
                self.status_toast = Some(match self.lang {
                    Lang::Ko => format!("{} API 키 저장됨 (Keychain)", secret_key_label(key)),
                    Lang::En => format!("{} API key saved (Keychain)", secret_key_label(key)),
                });
            }
            Err(err) => {
                let scrubbed = prefs::sanitize_secret_error(&err, &[&secret]);
                self.status_toast = Some(match self.lang {
                    Lang::Ko => format!("Keychain 저장 실패: {scrubbed}"),
                    Lang::En => format!("Keychain save failed: {scrubbed}"),
                });
            }
        }
        cx.notify();
    }

    fn delete_cloud_secret(&mut self, key: SecretKey, cx: &mut Context<Self>) {
        match self.secret_store_set(key.as_str(), "") {
            Ok(()) => {
                self.cloud_key_confirm_delete = None;
                self.cloud_secret_status.insert(key.as_str(), false);
                self.status_toast = Some(match self.lang {
                    Lang::Ko => format!("{} API 키 삭제됨", secret_key_label(key)),
                    Lang::En => format!("{} API key deleted", secret_key_label(key)),
                });
            }
            Err(err) => {
                let scrubbed = prefs::sanitize_secret_error(&err, &[]);
                self.status_toast = Some(match self.lang {
                    Lang::Ko => format!("Keychain 삭제 실패: {scrubbed}"),
                    Lang::En => format!("Keychain delete failed: {scrubbed}"),
                });
            }
        }
        cx.notify();
    }

    fn save_cloud_stt_model(&mut self, provider: CloudStt, model: &str, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine
            && let Ok(mut s) = engine.settings()
        {
            s.set_cloud_stt_model(provider, model);
            let _ = engine.save_settings(&s);
            self.cloud_stt_models = s.cloud_stt_models;
            self.status_toast = Some(match self.lang {
                Lang::Ko => format!("{} STT 모델을 저장했습니다", cloud_stt_label(provider)),
                Lang::En => format!("Saved {} STT model", cloud_stt_label(provider)),
            });
            cx.notify();
        }
    }

    fn save_cloud_llm_model(&mut self, provider: CloudLlm, model: &str, cx: &mut Context<Self>) {
        let trimmed = model.trim().to_owned();
        if let Some(engine) = &self.engine
            && let Ok(mut s) = engine.settings()
        {
            s.set_cloud_llm_model(provider, &trimmed);
            let _ = engine.save_settings(&s);
            self.cloud_llm_models = s.cloud_llm_models;
            if provider == CloudLlm::Custom {
                self.custom_llm_model = trimmed.clone();
            }
            self.status_toast = Some(match self.lang {
                Lang::Ko => format!("{} 모델을 저장했습니다", cloud_llm_label(provider)),
                Lang::En => format!("Saved {} model", cloud_llm_label(provider)),
            });
            cx.notify();
        }
    }

    fn start_fetch_cloud_llm_models(&mut self, provider: CloudLlm, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        if self.cloud_models_loading.is_some() {
            return;
        }
        self.cloud_models_loading = Some(provider);
        self.cloud_models_errors.remove(provider.as_str());
        let tx = self.cloud_models_tx.clone();
        std::thread::spawn(move || {
            let res = engine.list_cloud_llm_models(Some(provider)).map_err(|err| {
                let mut redacts = Vec::new();
                let sk = match provider {
                    CloudLlm::Gemini => SecretKey::Gemini,
                    CloudLlm::OpenAi => SecretKey::OpenAi,
                    CloudLlm::Anthropic => SecretKey::Anthropic,
                    CloudLlm::Custom => SecretKey::CustomLlm,
                };
                if let Ok(Some(v)) = engine.secrets().get(sk.as_str()) {
                    redacts.push(v);
                }
                if provider == CloudLlm::Custom
                    && let Ok(s) = engine.settings()
                {
                    for h in s.custom_llm_headers {
                        if !h.value.trim().is_empty() {
                            redacts.push(h.value);
                        }
                    }
                }
                let refs: Vec<&str> = redacts.iter().map(String::as_str).collect();
                prefs::sanitize_secret_error(&err.to_string(), &refs)
            });
            let _ = tx.send((provider, res));
        });
        cx.notify();
    }

    fn cloud_test_route_and_model(&self) -> (String, String) {
        let lang = self.lang;
        let provider = cloud_llm_label(self.cloud_llm).to_owned();
        let model = match self.cloud_llm {
            CloudLlm::Custom => self.custom_llm_model.trim().to_owned(),
            other => self
                .cloud_llm_models
                .get(other.as_str())
                .cloned()
                .unwrap_or_default(),
        };
        let model_label = if model.is_empty() {
            i18n::tr(lang, "기본 모델", "default model").to_owned()
        } else {
            model
        };
        (provider, model_label)
    }

    fn start_test_llm(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let configured = cloud_llm_test_ready(
            self.cloud_llm,
            &self.custom_llm_url,
            &self.custom_llm_model,
            &self.cloud_secret_status,
        );
        if !can_test_cloud_llm(self.egress_policy, self.cloud_test_running, configured) {
            if let Some(msg) = cloud_test_disabled_reason(
                self.egress_policy,
                self.cloud_llm,
                configured,
                self.lang,
            ) {
                self.status_toast = Some(msg.into());
                cx.notify();
            }
            return;
        }
        let provider = self.cloud_llm;
        let (route_label, model_label) = self.cloud_test_route_and_model();
        self.cloud_test_running = true;
        self.cloud_test_result = None;
        let tx = self.cloud_test_tx.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let result = engine.test_cloud_llm(provider);
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let payload = match result {
                Ok(()) => CloudTestResult {
                    ok: true,
                    route_label,
                    model_label,
                    elapsed_ms,
                    error: None,
                },
                Err(err) => {
                    let mut redacts = Vec::new();
                    for sk in [
                        SecretKey::Gemini,
                        SecretKey::Deepgram,
                        SecretKey::OpenAi,
                        SecretKey::Anthropic,
                        SecretKey::CustomLlm,
                    ] {
                        if let Ok(Some(v)) = engine.secrets().get(sk.as_str()) {
                            redacts.push(v);
                        }
                    }
                    if let Ok(s) = engine.settings() {
                        for h in s.custom_llm_headers {
                            if !h.value.trim().is_empty() {
                                redacts.push(h.value);
                            }
                        }
                        for srv in s.servers {
                            if let Ok(Some(tok)) = engine.secrets().get(&server_token_key(&srv.id))
                            {
                                redacts.push(tok);
                            }
                        }
                    }
                    let refs: Vec<&str> = redacts.iter().map(String::as_str).collect();
                    CloudTestResult {
                        ok: false,
                        route_label,
                        model_label,
                        elapsed_ms,
                        error: Some(prefs::sanitize_secret_error(&err.to_string(), &refs)),
                    }
                }
            };
            let _ = tx.send(payload);
        });
        cx.notify();
    }

    fn acp_dir(&self) -> std::path::PathBuf {
        state::app_data_dir().join("acp")
    }

    fn refresh_acp_status(&mut self) {
        self.acp_status = diagnose_acp_status(
            &self.acp_agent_id,
            &self.acp_custom_command,
            &self.acp_custom_args,
            &self.acp_dir(),
        );
    }

    fn refresh_permissions(&mut self, notify_toast: bool, cx: &mut Context<Self>) {
        self.calendar_auth = query_calendar_auth_state();
        self.permission_entries =
            platform::permissions::query_sync_permissions(self.notification_permission);
        if platform::permissions::has_app_bundle() {
            self.permissions_pending_async = true;
            let tx = self.permissions_tx.clone();
            platform::permissions::query_notification_permission_async(move |status| {
                let _ = tx.send((
                    platform::permissions::PermissionKind::Notifications,
                    status,
                    notify_toast,
                ));
            });
        }
        cx.notify();
    }

    fn request_permission(
        &mut self,
        kind: platform::permissions::PermissionKind,
        cx: &mut Context<Self>,
    ) {
        use platform::permissions::PermissionKind;
        match kind {
            PermissionKind::Microphone => {
                self.permissions_pending_async = true;
                let tx = self.permissions_tx.clone();
                platform::permissions::request_microphone_permission(move |status| {
                    let _ = tx.send((PermissionKind::Microphone, status, true));
                });
                cx.notify();
            }
            PermissionKind::Bluetooth => {
                let _ = self.ensure_ble_central();
                self.refresh_permissions(false, cx);
                self.status_toast = Some(
                    i18n::tr(
                        self.lang,
                        "블루투스 권한 프롬프트를 확인한 뒤 '새로고침'을 눌러 주세요.",
                        "Accept the Bluetooth prompt, then click Refresh to update status.",
                    )
                    .into(),
                );
                cx.notify();
            }
            PermissionKind::Calendar => {
                platform::permissions::request_calendar_permission();
                self.refresh_permissions(false, cx);
                self.status_toast = Some(
                    i18n::tr(
                        self.lang,
                        "캘린더 권한 프롬프트를 확인한 뒤 '새로고침'을 눌러 주세요.",
                        "Accept the Calendar prompt, then click Refresh to update status.",
                    )
                    .into(),
                );
                cx.notify();
            }
            PermissionKind::Notifications => {
                self.permissions_pending_async = true;
                let tx = self.permissions_tx.clone();
                platform::permissions::request_notification_permission(move |status| {
                    let _ = tx.send((PermissionKind::Notifications, status, true));
                });
                cx.notify();
            }
            PermissionKind::SystemAudio => {
                self.open_permission_settings(kind, cx);
            }
        }
    }

    fn open_permission_settings(
        &mut self,
        kind: platform::permissions::PermissionKind,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = platform::permissions::open_system_settings(kind) {
            self.status_toast = Some(match self.lang {
                Lang::Ko => format!("시스템 설정을 열지 못했습니다: {err}"),
                Lang::En => format!("Could not open System Settings: {err}"),
            });
        } else {
            self.status_toast = Some(
                i18n::tr(
                    self.lang,
                    "시스템 설정의 해당 권한 항목을 열었습니다.",
                    "Opened the matching permission pane in System Settings.",
                )
                .into(),
            );
        }
        cx.notify();
    }

    fn render_permissions_tab(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        use platform::permissions::{
            PermissionKind, PermissionStatus, has_app_bundle, permission_can_request_directly,
            permission_purpose, permission_requirement_label, permission_status_label,
            permission_title,
        };
        let lang = self.lang;
        let bundled = has_app_bundle();
        let header_card = ui::components::inset_group(p).child(ui::components::setting_row(
            i18n::tr(lang, "권한 상태 요약", "Permission Status Overview"),
            i18n::tr(
                lang,
                "이 탭을 열 때마다 상태를 자동 갱신합니다. 시스템 설정에서 바꾼 뒤에는 '새로고침'을 눌러 주세요.",
                "Statuses refresh automatically when opening this tab. Click Refresh after changing permissions in System Settings.",
            ),
            ui::components::soft_button(
                i18n::tr(lang, "새로고침", "Refresh"),
                Some("icons/refresh-cw.svg"),
                false,
                p,
                cx.listener(|this, _, _, cx| {
                    this.refresh_permissions(false, cx);
                    this.status_toast = Some(
                        i18n::tr(
                            this.lang,
                            "권한 상태를 다시 확인했습니다.",
                            "Refreshed permission statuses.",
                        )
                        .into(),
                    );
                    cx.notify();
                }),
            ),
            p,
        ));

        let mut list_card = ui::components::inset_group(p);
        for (idx, entry) in self.permission_entries.iter().enumerate() {
            if idx > 0 {
                list_card = list_card.child(ui::components::hairline(p));
            }
            let kind = entry.kind;
            let (st_fg, st_bg) = match entry.status {
                PermissionStatus::Authorized => (p.on_ok, p.ok),
                PermissionStatus::Supported => (p.on_accent_soft, p.accent_soft),
                PermissionStatus::Denied => (p.danger, p.elevated),
                PermissionStatus::NotDetermined => (p.text, p.elevated),
                PermissionStatus::Unsupported => (p.muted, p.elevated),
            };
            let (req_fg, req_bg) = if entry.required {
                (p.on_accent_soft, p.accent_soft)
            } else {
                (p.muted, p.elevated)
            };
            let can_request = permission_can_request_directly(kind, entry.status)
                && (kind != PermissionKind::Notifications || bundled);

            let mut actions = div()
                .flex()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap(px(6.));
            if can_request {
                actions = actions.child(ui::components::primary_button(
                    i18n::tr(lang, "권한 요청", "Request Access"),
                    Some("icons/shield-check.svg"),
                    p,
                    cx.listener(move |this, _, _, cx| {
                        this.request_permission(kind, cx);
                    }),
                ));
            }
            actions = actions.child(ui::components::soft_button(
                i18n::tr(lang, "시스템 설정 열기", "Open System Settings"),
                Some("icons/settings.svg"),
                false,
                p,
                cx.listener(move |this, _, _, cx| {
                    this.open_permission_settings(kind, cx);
                }),
            ));

            let row = div()
                .flex()
                .items_center()
                .justify_between()
                .w_full()
                .min_w_0()
                .gap(px(16.))
                .px(px(18.))
                .py(px(14.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(p.text)
                                        .child(permission_title(kind, lang)),
                                )
                                .child(status_chip(
                                    permission_status_label(entry.status, lang),
                                    st_fg,
                                    st_bg,
                                ))
                                .child(status_chip(
                                    permission_requirement_label(entry.required, lang),
                                    req_fg,
                                    req_bg,
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child(permission_purpose(kind, lang)),
                        ),
                )
                .child(actions);
            list_card = list_card.child(row);
        }

        let mut col = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(14.))
            .child(header_card)
            .child(ui::components::section_label(
                i18n::tr(lang, "시스템 권한 목록", "System Permissions"),
                p,
            ))
            .child(list_card);
        if !bundled {
            col = col.child(div().px(px(4.)).text_xs().text_color(p.subtle).child(i18n::tr(
                lang,
                "참고: 개발 바이너리(비번들)로 실행 중이므로 알림은 시스템 알림 명령 폴백으로 동작합니다. Weft.app에서 실행하면 알림 센터 권한을 직접 조회·요청할 수 있습니다.",
                "Note: Running as an unbundled dev binary, so notifications use the system notification command fallback. Launch Weft.app to query and request Notification Center permission directly.",
            )));
        }
        col
    }

    fn select_acp_agent(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.acp_agent_id = id.to_owned();
        self.acp_custom_error = None;
        self.acp_test_result = None;
        if let Some(engine) = &self.engine
            && let Ok(mut s) = engine.settings()
        {
            s.acp_agent_id = id.to_owned();
            if let Err(err) = engine.save_settings(&s) {
                let reason = err.to_string();
                self.status_toast = Some(match self.lang {
                    Lang::Ko => format!("ACP 에이전트 저장 실패: {reason}"),
                    Lang::En => format!("Failed to save ACP agent: {reason}"),
                });
                cx.notify();
                return;
            }
        }
        self.refresh_acp_status();
        let label = acp_preset_label(id, self.lang);
        self.status_toast = Some(match self.lang {
            Lang::Ko => format!("로컬 ACP 에이전트: {label}"),
            Lang::En => format!("Local ACP agent: {label}"),
        });
        cx.notify();
    }

    fn save_acp_custom_command(&mut self, cx: &mut Context<Self>) {
        let program = self
            .acp_custom_command_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let raw_args = self.acp_custom_args_input.read(cx).value().to_owned();
        let parsed_args = match prefs::parse_acp_args(&raw_args) {
            Ok(args) => args,
            Err(err) => {
                let msg = acp_args_error_text(err, self.lang).to_owned();
                self.acp_custom_error = Some(msg.clone());
                self.status_toast = Some(msg);
                cx.notify();
                return;
            }
        };
        if let Err(reason) =
            weft_core::backend::acp::validate_custom_command(&program, &parsed_args)
        {
            let msg = acp_custom_command_error_text(reason, self.lang).to_owned();
            self.acp_custom_error = Some(msg.clone());
            self.status_toast = Some(msg);
            cx.notify();
            return;
        }
        if let Some(engine) = &self.engine
            && let Ok(mut s) = engine.settings()
        {
            s.acp_agent_id = weft_core::backend::acp::CUSTOM_AGENT_ID.to_owned();
            s.acp_custom_command = program.clone();
            s.acp_custom_args = parsed_args.clone();
            if let Err(err) = engine.save_settings(&s) {
                let msg = acp_custom_command_error_text(&err.to_string(), self.lang).to_owned();
                self.acp_custom_error = Some(msg.clone());
                self.status_toast = Some(msg);
                cx.notify();
                return;
            }
        }
        self.acp_agent_id = weft_core::backend::acp::CUSTOM_AGENT_ID.to_owned();
        self.acp_custom_command = program;
        self.acp_custom_args = parsed_args;
        self.acp_custom_error = None;
        self.acp_test_result = None;
        self.refresh_acp_status();
        self.status_toast = Some(
            i18n::tr(
                self.lang,
                "사용자 지정 ACP 커맨드를 저장했습니다.",
                "Saved custom ACP command.",
            )
            .into(),
        );
        cx.notify();
    }

    fn start_test_acp_llm(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let ready = self.acp_status.as_ref().is_some_and(|s| s.ready);
        if !prefs::can_test_acp_llm(self.egress_policy, self.acp_test_running, ready) {
            if let Some(msg) = acp_test_disabled_reason(
                self.egress_policy,
                &self.acp_agent_id,
                self.acp_status.as_ref(),
                self.lang,
            ) {
                self.status_toast = Some(msg.into());
                cx.notify();
            }
            return;
        }
        let route_label = acp_preset_label(&self.acp_agent_id, self.lang).to_owned();
        let model_label = if self.acp_agent_id == weft_core::backend::acp::CUSTOM_AGENT_ID {
            i18n::tr(self.lang, "사용자 지정", "custom").to_owned()
        } else {
            self.acp_agent_id.clone()
        };
        self.acp_test_running = true;
        self.acp_test_result = None;
        let tx = self.acp_test_tx.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let result = engine.test_acp_llm();
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let payload = match result {
                Ok(()) => CloudTestResult {
                    ok: true,
                    route_label,
                    model_label,
                    elapsed_ms,
                    error: None,
                },
                Err(err) => {
                    let mut redacts = Vec::new();
                    for sk in [
                        SecretKey::Gemini,
                        SecretKey::Deepgram,
                        SecretKey::OpenAi,
                        SecretKey::Anthropic,
                        SecretKey::CustomLlm,
                    ] {
                        if let Ok(Some(v)) = engine.secrets().get(sk.as_str()) {
                            redacts.push(v);
                        }
                    }
                    if let Ok(s) = engine.settings() {
                        for arg in prefs::acp_arg_redactions(&s.acp_custom_args) {
                            redacts.push(arg.to_owned());
                        }
                        for srv in s.servers {
                            if let Ok(Some(tok)) = engine.secrets().get(&server_token_key(&srv.id))
                            {
                                redacts.push(tok);
                            }
                        }
                    }
                    let refs: Vec<&str> = redacts.iter().map(String::as_str).collect();
                    CloudTestResult {
                        ok: false,
                        route_label,
                        model_label,
                        elapsed_ms,
                        error: Some(prefs::sanitize_secret_error(&err.to_string(), &refs)),
                    }
                }
            };
            let _ = tx.send(payload);
        });
        cx.notify();
    }

    fn start_test_server_profile(&mut self, server_id: String, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        if self.server_testing_ids.contains(&server_id) {
            return;
        }
        self.server_testing_ids.insert(server_id.clone());
        let tx = self.server_test_tx.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let res = engine.test_server_profile(&server_id);
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let payload = match res {
                Ok(info) => ServerTestResult {
                    server_id,
                    ok: true,
                    summary: format!("{} ({})", info.name, info.version),
                    elapsed_ms,
                },
                Err(err) => {
                    let mut redacts = Vec::new();
                    if let Ok(Some(tok)) = engine.secrets().get(&server_token_key(&server_id)) {
                        redacts.push(tok);
                    }
                    let refs: Vec<&str> = redacts.iter().map(String::as_str).collect();
                    ServerTestResult {
                        server_id,
                        ok: false,
                        summary: prefs::sanitize_secret_error(&err.to_string(), &refs),
                        elapsed_ms,
                    }
                }
            };
            let _ = tx.send(payload);
        });
        cx.notify();
    }

    fn custom_header_error_text(&self, err: &'static str) -> &'static str {
        let lang = self.lang;
        match err {
            "header name is empty" => i18n::tr(
                lang,
                "헤더 이름을 입력하세요.",
                "Header name cannot be empty.",
            ),
            "header name is reserved" => i18n::tr(
                lang,
                "예약 헤더(Authorization, Host, Content-Length, Transfer-Encoding)는 덮어쓸 수 없습니다.",
                "Reserved headers (Authorization, Host, Content-Length, Transfer-Encoding) cannot be overridden.",
            ),
            "header name contains invalid characters" => i18n::tr(
                lang,
                "헤더 이름에 허용되지 않은 문자가 있습니다(영문·숫자·일부 기호만 허용).",
                "Header name contains invalid characters (ASCII token characters only).",
            ),
            "header value contains invalid characters" => i18n::tr(
                lang,
                "헤더 값에 제어 문자·개행·비-ASCII 문자를 넣을 수 없습니다.",
                "Header value cannot contain control, newline, or non-ASCII characters.",
            ),
            _ => i18n::tr(lang, "유효하지 않은 헤더입니다.", "Invalid header."),
        }
    }

    fn server_edit_error_text(&self, err: prefs::ServerEditError) -> &'static str {
        let lang = self.lang;
        match err {
            prefs::ServerEditError::EmptyUrl => i18n::tr(
                lang,
                "서버 주소를 입력하세요.",
                "Server URL cannot be empty.",
            ),
            prefs::ServerEditError::InvalidScheme => i18n::tr(
                lang,
                "서버 주소는 http:// 또는 https://로 시작해야 합니다.",
                "Server URL must start with http:// or https://.",
            ),
            prefs::ServerEditError::NotFound => i18n::tr(
                lang,
                "대상 서버 프로파일을 찾을 수 없습니다.",
                "Server profile not found.",
            ),
        }
    }

    fn bind_retained_audio(
        &self,
        conv_id: &str,
        src_wav: &std::path::Path,
        sync: Option<&AudioTimelineSync>,
    ) {
        let rec_dir = state::app_data_dir().join("recordings");
        let _ = std::fs::create_dir_all(&rec_dir);
        let file_name = format!("{conv_id}.wav");
        let dst = rec_dir.join(&file_name);
        if src_wav != dst && std::fs::rename(src_wav, &dst).is_err() {
            return;
        }
        if let Some(engine) = &self.engine {
            let _ = engine.with_store(|s| {
                s.put(&format!("retained_audio:{conv_id}"), &file_name)?;
                if let Some(sync_data) = sync {
                    s.put(&format!("retained_audio_anchors:{conv_id}"), sync_data)?;
                }
                Ok(())
            });
        }
    }

    fn resolve_pending_audio_saves(&mut self) {
        if self.pending_audio_saves.is_empty() {
            return;
        }
        let pending_list = std::mem::take(&mut self.pending_audio_saves);
        let mut remaining = Vec::new();
        for pending in pending_list {
            let matched = self.conversations.iter().find(|c| {
                c.created_at >= pending.origin_ms.saturating_sub(5_000)
                    && c.created_at <= pending.origin_ms.saturating_add(3_600_000)
            });
            if let Some(conv) = matched {
                self.bind_retained_audio(&conv.id, &pending.wav_path, Some(&pending.sync));
            } else {
                remaining.push(pending);
            }
        }
        self.pending_audio_saves = remaining;
    }

    fn sync_calendar_context_to_store(&self) {
        let Some(engine) = &self.engine else {
            return;
        };
        #[derive(serde::Serialize)]
        struct CalCtx<'a> {
            title: &'a str,
            start_ms: i64,
            end_ms: i64,
        }
        let payload: Vec<CalCtx<'_>> = if self.use_calendar_context {
            self.local_events
                .iter()
                .filter(|ev| {
                    self.visible_calendar_ids.contains(&ev.calendar_id)
                        && !ev.title.trim().is_empty()
                })
                .map(|ev| CalCtx {
                    title: ev.title.trim(),
                    start_ms: ev.start_at,
                    end_ms: ev.end_at,
                })
                .collect()
        } else {
            Vec::new()
        };
        let _ = engine.with_store(|s| s.put("calendar_context_events", &payload));
    }

    fn refresh_selected_audio(&mut self) {
        let Some(cid) = self.selected_conversation.as_ref().map(|c| c.id.clone()) else {
            self.selected_audio = None;
            return;
        };
        let path = self
            .engine
            .as_ref()
            .and_then(|e| e.retained_audio_path(&cid).ok().flatten())
            .or_else(|| find_retained_audio(&state::app_data_dir().join("recordings"), &cid));
        self.selected_audio = path.map(|path| {
            let duration_s = wav_duration_seconds(&path);
            let sync = self.engine.as_ref().and_then(|e| {
                e.with_store(|s| {
                    s.get::<AudioTimelineSync>(&format!("retained_audio_anchors:{cid}"))
                })
                .ok()
                .flatten()
            });
            SelectedAudioCache {
                conversation_id: cid,
                path,
                duration_s,
                sync,
            }
        });
    }

    fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang;
        if self.recording {
            self.mic_stop_flag.store(true, Ordering::Relaxed);
            if let Some(handle) = self.mic_handle.take() {
                handle.stop();
            }
            let _ = self.tap_handle.take();
            if let Some(central) = &self.ble_central {
                central.set_audio_callback(|_| {});
            }
            // 정지 명령 전에 확정된 대화 ID를 확보해 비동기 저장 완료와 경합하지 않게 한다.
            let known_conv_id = self.active_recording_conv_id.take().or_else(|| {
                self.engine
                    .as_ref()
                    .map(|e| e.snapshot().conversation_id)
                    .filter(|id| !id.is_empty())
            });
            let origin_ms = self.active_recording_started_at_ms;
            self.active_recording_started_at_ms = 0;
            let sync_snapshot = if let Ok(mut guard) = self.session_pcm_file.lock() {
                guard.take().map(|rec| rec.sync)
            } else {
                None
            };
            if let Some(engine) = &self.engine {
                engine.stop();
            }
            // 보관 정책이 즉시 삭제가 아니거나 고정(Pin)된 대화면 방금 녹음한 PCM을 WAV로 보존한다.
            let rec_dir = state::app_data_dir().join("recordings");
            let raw_tmp = rec_dir.join(RECOVERY_PCM_FILE);
            let is_pinned = known_conv_id
                .as_deref()
                .and_then(|id| {
                    self.engine
                        .as_ref()
                        .and_then(|e| e.is_conversation_pinned(id).ok())
                })
                .unwrap_or(false);
            let keep_audio = self.audio_retention
                != weft_core::settings::AudioRetention::DeleteAfterTranscribe
                || is_pinned;
            let mut saved_audio = false;
            let mut diarize_audio: Option<(std::path::PathBuf, bool, bool)> = None;
            let can_diarize_live = self.capture_mode != CaptureMode::MicAndSystem
                && self.engine.as_ref().is_some_and(|e| {
                    e.settings().is_ok_and(|s| {
                        weft_core::diarization::should_run_on_device_diarization(
                            &s,
                            &self.on_device_stt_model,
                        )
                    })
                });
            if raw_tmp.is_file() && keep_audio {
                if let Some(cid) = &known_conv_id {
                    let wav_path = rec_dir.join(format!("{cid}.wav"));
                    if write_pcm_file_as_wav(&raw_tmp, &wav_path).is_some() {
                        self.bind_retained_audio(cid, &wav_path, sync_snapshot.as_ref());
                        saved_audio = true;
                        if can_diarize_live {
                            diarize_audio = Some((wav_path, true, false));
                        }
                    }
                } else {
                    let pending_wav = rec_dir.join(format!(".pending-{origin_ms}.wav"));
                    if write_pcm_file_as_wav(&raw_tmp, &pending_wav).is_some() {
                        if can_diarize_live {
                            diarize_audio = Some((pending_wav.clone(), true, false));
                        }
                        self.pending_audio_saves.push(PendingAudioSave {
                            origin_ms,
                            wav_path: pending_wav,
                            sync: sync_snapshot.clone().unwrap_or_default(),
                        });
                        saved_audio = true;
                    }
                }
            }
            // 원음을 보관하지 않더라도 실시간 종료 시 전체 PCM 재화자구분을 위해 임시 파일로 분리한다.
            if diarize_audio.is_none() && raw_tmp.is_file() && can_diarize_live {
                let tag = known_conv_id.as_deref().unwrap_or("live");
                let tmp_pcm = rec_dir.join(format!(".diarize-{tag}-{origin_ms}.pcm"));
                if std::fs::rename(&raw_tmp, &tmp_pcm).is_ok() {
                    diarize_audio = Some((tmp_pcm, false, true));
                }
            }
            remove_recovery_files(&rec_dir);
            if let (Some((audio_path, is_wav, delete_after)), Some(engine)) =
                (diarize_audio, self.engine.clone())
            {
                let model_id = self.on_device_stt_model.clone();
                let target_cid = known_conv_id.clone();
                let sync_for_diar = sync_snapshot.clone();
                std::thread::spawn(move || {
                    struct TempGuard(Option<std::path::PathBuf>);
                    impl Drop for TempGuard {
                        fn drop(&mut self) {
                            if let Some(path) = self.0.take() {
                                let _ = std::fs::remove_file(path);
                            }
                        }
                    }
                    let _guard = TempGuard(delete_after.then(|| audio_path.clone()));
                    let Ok(settings) = engine.settings() else {
                        return;
                    };
                    let cancel = weft_core::backend::Cancel::default();
                    let models_root = state::shared_models_dir();
                    let Ok(turns) = platform::diarizer::diarize_live_session_file(
                        &models_root,
                        None,
                        &settings,
                        &model_id,
                        &audio_path,
                        is_wav,
                        sync_for_diar.as_ref(),
                        origin_ms,
                        &cancel,
                    ) else {
                        return;
                    };
                    if turns.is_empty() {
                        return;
                    }
                    // `engine.stop()` 직후 비동기 저장 완료를 짧게 기다려 대화 ID를 확정한다.
                    for _ in 0..20 {
                        let resolved_cid = target_cid.clone().or_else(|| {
                            engine
                                .with_store(|s| s.conversations("", 10, 0))
                                .ok()
                                .and_then(|list| {
                                    list.into_iter()
                                        .find(|c| c.created_at >= origin_ms - 5_000)
                                        .map(|c| c.id)
                                })
                        });
                        if let Some(cid) = resolved_cid
                            && matches!(engine.with_store(|s| s.conversation(&cid)), Ok(Some(_)))
                        {
                            if let Ok(changed) = engine.apply_speaker_turns(&cid, &turns) {
                                log::info!(
                                    "event=macos_live_diarization_applied conv={} turns={} changed={}",
                                    cid,
                                    turns.len(),
                                    changed
                                );
                            }
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(150));
                    }
                });
            }
            self.refresh_data(cx);
            self.recording = false;
            self.paused = false;
            let msg = if saved_audio {
                i18n::tr(
                    lang,
                    "녹음을 종료하고 저장했습니다 (원본 오디오 보관됨)",
                    "Recording stopped and saved (raw audio retained)",
                )
            } else {
                i18n::tr(
                    lang,
                    "녹음을 종료하고 저장했습니다",
                    "Recording stopped and saved",
                )
            };
            self.status_toast = Some(msg.into());
            send_local_notification("Weft", msg);
        } else {
            let eng_opt = self.engine.clone();
            let stats = self.live_audio_stats.clone();
            let pcm_slot = self.session_pcm_file.clone();
            // 비정상 종료/오류 시 유실 방지를 위해 보관 정책과 무관하게 항상 복구용 PCM에 기록한다.
            let rec_dir = state::app_data_dir().join("recordings");
            let _ = std::fs::create_dir_all(&rec_dir);
            if let Ok(file) = std::fs::File::create(rec_dir.join(RECOVERY_PCM_FILE))
                && let Ok(mut guard) = pcm_slot.lock()
            {
                *guard = Some(SessionPcmRecorder {
                    file,
                    sync: AudioTimelineSync::default(),
                });
            }
            let source = match self.capture_mode {
                CaptureMode::OmiBle => Source::Omi,
                _ => Source::PhoneMic,
            };
            self.active_recording_started_at_ms = now_ms();
            self.active_recording_conv_id = None;
            if let Some(engine) = &self.engine {
                let _ = engine.start(source, None);
                let cid = engine.snapshot().conversation_id;
                if !cid.is_empty() {
                    self.active_recording_conv_id = Some(cid);
                }
            }
            let _ = write_recovery_meta(
                &rec_dir,
                &RecoveryMeta {
                    conversation_id: self.active_recording_conv_id.clone(),
                    started_at_ms: self.active_recording_started_at_ms,
                },
            );
            if let Ok(mut st) = self.live_audio_stats.lock() {
                *st = LiveAudioStats::default();
            }
            self.metrics.recorded_ms = 0;

            match self.capture_mode {
                CaptureMode::MicOnly => {
                    let preferred = self
                        .input_devices
                        .iter()
                        .find(|d| self.selected_device_uid.as_deref() == Some(d.uid.as_str()))
                        .map(|d| d.name.as_str());
                    match MicCaptureHandle::start_with_sink(
                        preferred,
                        self.gain_db,
                        false,
                        move |pkt| {
                            let chunk_ms = (pkt.pcm.len() as u64 * 1_000) / 16_000;
                            if let Ok(mut st) = stats.lock() {
                                st.recorded_ms = st.recorded_ms.saturating_add(chunk_ms);
                                st.last_level = Some(pkt.level);
                            }
                            append_pcm_and_sync(&pcm_slot, &pkt.pcm, now_ms());
                            if let Some(engine) = &eng_opt {
                                engine.mic_pcm(&weft_core::audio::pcm_to_bytes(&pkt.pcm));
                            }
                        },
                    ) {
                        Ok(handle) => {
                            let active_name = handle.device_name.clone();
                            self.mic_stop_flag.store(false, Ordering::Relaxed);
                            self.mic_handle = Some(handle);
                            self.recording = true;
                            self.paused = false;
                            self.status_toast = Some(match lang {
                                Lang::Ko => format!("녹음 시작 ({active_name})"),
                                Lang::En => format!("Recording started ({active_name})"),
                            });
                        }
                        Err(err) => {
                            if let Some(engine) = &self.engine {
                                engine.stop();
                            }
                            if let Ok(mut guard) = self.session_pcm_file.lock() {
                                *guard = None;
                            }
                            remove_recovery_files(&rec_dir);
                            self.active_recording_conv_id = None;
                            self.active_recording_started_at_ms = 0;
                            self.status_toast = Some(match lang {
                                Lang::Ko => format!("녹음 시작 실패: {err}"),
                                Lang::En => format!("Failed to start recording: {err}"),
                            });
                        }
                    }
                }
                CaptureMode::SystemOnly => {
                    let mut meter =
                        weft_core::audio::MicDsp::new(weft_core::audio::MicDspConfig::default());
                    match ProcessTapCaptureHandle::start_global_mono(move |pcm| {
                        let chunk_ms = (pcm.len() as u64 * 1_000) / 16_000;
                        let mut scratch = pcm.to_vec();
                        let level = meter.process_frame(&mut scratch);
                        if let Ok(mut st) = stats.lock() {
                            st.recorded_ms = st.recorded_ms.saturating_add(chunk_ms);
                            st.last_level = Some(level);
                        }
                        append_pcm_and_sync(&pcm_slot, &scratch, now_ms());
                        if let Some(engine) = &eng_opt {
                            engine.mic_pcm(&weft_core::audio::pcm_to_bytes(&scratch));
                        }
                    }) {
                        Ok(tap) => {
                            self.tap_error = None;
                            self.tap_handle = Some(tap);
                            self.recording = true;
                            self.paused = false;
                            self.status_toast = Some(
                                i18n::tr(
                                    lang,
                                    "시스템 오디오 녹음을 시작했습니다",
                                    "Started system audio recording",
                                )
                                .into(),
                            );
                        }
                        Err(err) => {
                            self.tap_error = Some(err.clone());
                            if let Some(engine) = &self.engine {
                                engine.stop();
                            }
                            if let Ok(mut guard) = self.session_pcm_file.lock() {
                                *guard = None;
                            }
                            remove_recovery_files(&rec_dir);
                            self.active_recording_conv_id = None;
                            self.active_recording_started_at_ms = 0;
                            self.status_toast = Some(match lang {
                                Lang::Ko => format!("시스템 오디오 시작 실패: {err}"),
                                Lang::En => format!("Failed to start system audio: {err}"),
                            });
                        }
                    }
                }
                CaptureMode::MicAndSystem => {
                    let preferred = self
                        .input_devices
                        .iter()
                        .find(|d| self.selected_device_uid.as_deref() == Some(d.uid.as_str()))
                        .map(|d| d.name.as_str());
                    let mixer = Arc::new(Mutex::new(DualChannelMixer::new(0.0)));
                    let mixer_mic = mixer.clone();
                    let mixer_sys = mixer;
                    let mic_eng = eng_opt.clone();
                    let mic_stats = stats.clone();
                    let mic_pcm_slot = pcm_slot.clone();
                    let mic_active = Arc::new(AtomicBool::new(false));
                    let mic_active_tap = mic_active.clone();
                    let mic_res = MicCaptureHandle::start_with_sink(
                        preferred,
                        self.gain_db,
                        false,
                        move |pkt| {
                            let mut pcm = pkt.pcm;
                            let level = if let Ok(mut mx) = mixer_mic.lock() {
                                mx.mix_mic_frame(&mut pcm)
                            } else {
                                pkt.level
                            };
                            let chunk_ms = (pcm.len() as u64 * 1_000) / 16_000;
                            if let Ok(mut st) = mic_stats.lock() {
                                st.recorded_ms = st.recorded_ms.saturating_add(chunk_ms);
                                st.last_level = Some(level);
                            }
                            append_pcm_and_sync(&mic_pcm_slot, &pcm, now_ms());
                            if let Some(engine) = &mic_eng {
                                engine.mic_pcm(&weft_core::audio::pcm_to_bytes(&pcm));
                            }
                        },
                    );
                    let mut tap_meter =
                        weft_core::audio::MicDsp::new(weft_core::audio::MicDspConfig::default());
                    let tap_res = ProcessTapCaptureHandle::start_global_mono(move |pcm| {
                        if mic_active_tap.load(Ordering::Relaxed) {
                            if let Ok(mut mx) = mixer_sys.lock() {
                                mx.push_system(pcm);
                            }
                        } else {
                            // 마이크 초기화 실패 시 시스템 탭 단독 경로에서도 원음·전사 데이터를 모두 남긴다.
                            let chunk_ms = (pcm.len() as u64 * 1_000) / 16_000;
                            let mut scratch = pcm.to_vec();
                            let level = tap_meter.process_frame(&mut scratch);
                            if let Ok(mut st) = stats.lock() {
                                st.recorded_ms = st.recorded_ms.saturating_add(chunk_ms);
                                st.last_level = Some(level);
                            }
                            append_pcm_and_sync(&pcm_slot, &scratch, now_ms());
                            if let Some(engine) = &eng_opt {
                                engine.mic_pcm(&weft_core::audio::pcm_to_bytes(&scratch));
                            }
                        }
                    });
                    match (mic_res, tap_res) {
                        (Ok(mic), Ok(tap)) => {
                            mic_active.store(true, Ordering::Relaxed);
                            self.mic_stop_flag.store(false, Ordering::Relaxed);
                            self.mic_handle = Some(mic);
                            self.tap_error = None;
                            self.tap_handle = Some(tap);
                            self.recording = true;
                            self.paused = false;
                            self.status_toast = Some(
                                i18n::tr(
                                    lang,
                                    "마이크 + 시스템 오디오 녹음을 시작했습니다",
                                    "Started mic + system audio recording",
                                )
                                .into(),
                            );
                        }
                        (Ok(mic), Err(tap_err)) => {
                            mic_active.store(true, Ordering::Relaxed);
                            self.mic_stop_flag.store(false, Ordering::Relaxed);
                            self.mic_handle = Some(mic);
                            self.tap_error = Some(tap_err.clone());
                            self.recording = true;
                            self.paused = false;
                            self.status_toast = Some(match lang {
                                Lang::Ko => format!(
                                    "마이크 녹음 시작(시스템 탭 실패로 마이크만 진행): {tap_err}"
                                ),
                                Lang::En => format!(
                                    "Started mic recording only (system tap failed): {tap_err}"
                                ),
                            });
                        }
                        (Err(mic_err), Ok(tap)) => {
                            mic_active.store(false, Ordering::Relaxed);
                            self.tap_error = None;
                            self.tap_handle = Some(tap);
                            self.recording = true;
                            self.paused = false;
                            self.status_toast = Some(match lang {
                                Lang::Ko => {
                                    format!("시스템 오디오 녹음 시작(마이크 실패): {mic_err}")
                                }
                                Lang::En => {
                                    format!("Started system audio only (mic failed): {mic_err}")
                                }
                            });
                        }
                        (Err(mic_err), Err(tap_err)) => {
                            self.tap_error = Some(tap_err.clone());
                            if let Some(engine) = &self.engine {
                                engine.stop();
                            }
                            if let Ok(mut guard) = self.session_pcm_file.lock() {
                                *guard = None;
                            }
                            remove_recovery_files(&rec_dir);
                            self.active_recording_conv_id = None;
                            self.active_recording_started_at_ms = 0;
                            self.status_toast = Some(match lang {
                                Lang::Ko => {
                                    format!("녹음 시작 실패: 마이크({mic_err}) / 탭({tap_err})")
                                }
                                Lang::En => format!(
                                    "Failed to start recording: mic ({mic_err}) / tap ({tap_err})"
                                ),
                            });
                        }
                    }
                }
                CaptureMode::OmiBle => {
                    let central = self.ensure_ble_central();
                    let ble_eng = eng_opt;
                    let ble_decoder =
                        Arc::new(Mutex::new(weft_core::audio::OpusDecoder::new().ok()));
                    let ble_stats = stats;
                    let ble_pcm_slot = pcm_slot;
                    central.set_audio_callback(move |bytes| {
                        let now = now_ms();
                        if let Some(packet) = weft_core::protocol::parse_audio(bytes)
                            && let Ok(mut guard) = ble_decoder.lock()
                            && let Some(dec) = guard.as_mut()
                            && let Ok(pcm) = dec.decode(packet.payload)
                        {
                            let chunk_ms = (pcm.len() as u64 * 1_000) / 16_000;
                            if let Ok(mut st) = ble_stats.lock() {
                                st.recorded_ms = st.recorded_ms.saturating_add(chunk_ms);
                            }
                            append_pcm_and_sync(&ble_pcm_slot, &pcm, now);
                        }
                        if let Some(engine) = &ble_eng {
                            engine.audio_packet(bytes);
                        }
                    });
                    if central.snapshot().connected_id.is_none() {
                        central.start_scan();
                        self.ble.start_scan();
                        self.status_toast =
                            Some(i18n::tr(lang, "Omi BLE 스캔 후 연결되면 자동으로 녹음을 시작합니다", "Scanning for Omi BLE; recording will start automatically once connected").into());
                    } else {
                        self.status_toast = Some(
                            i18n::tr(
                                lang,
                                "Omi BLE 녹음을 시작했습니다",
                                "Started Omi BLE recording",
                            )
                            .into(),
                        );
                    }
                    self.recording = true;
                    self.paused = false;
                }
            }
        }
        self.sync_widget_snapshot();
        cx.notify();
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if !self.recording {
            return;
        }
        self.paused = !self.paused;
        if let Some(handle) = &self.mic_handle {
            handle.set_paused(self.paused);
        }
        self.sync_widget_snapshot();
        cx.notify();
    }

    fn ensure_ble_central(&mut self) -> &OmiCentralManager {
        if self.ble_central.is_none() {
            let central = OmiCentralManager::new();
            let btn_eng = self.engine.clone();
            central.set_button_callback(move |bytes| {
                if let Some(engine) = &btn_eng {
                    engine.button(bytes);
                }
            });
            let sd_eng = self.engine.clone();
            central.set_sd_packet_callback(move |bytes| {
                if let Some(engine) = &sd_eng {
                    engine.sd_packet(bytes);
                }
            });
            let disc_eng = self.engine.clone();
            let disc_flag = self.sd_syncing_flag.clone();
            central.set_disconnect_callback(move || {
                if disc_flag.swap(false, Ordering::SeqCst)
                    && let Some(engine) = &disc_eng
                {
                    engine.sd_disconnected();
                }
            });
            self.ble_central = Some(central);
        }
        self.ble_central
            .as_ref()
            .expect("ble_central initialized above")
    }

    fn handle_sd_bridge_event(&mut self, ev: state::SdBridgeEvent, cx: &mut Context<Self>) {
        match ev {
            state::SdBridgeEvent::Command(bytes) => {
                if let Some(c) = &self.ble_central {
                    let _ = c.send_storage_command(&bytes);
                }
            }
            state::SdBridgeEvent::Clear(bytes) => {
                let ok = self
                    .ble_central
                    .as_ref()
                    .is_some_and(|c| c.send_storage_command(&bytes));
                if let Some(engine) = &self.engine {
                    engine.sd_cleared(ok);
                }
            }
            state::SdBridgeEvent::Progress(pct) => {
                self.sd_sync_state = SdSyncUiState::Syncing(pct.clamp(0.0, 1.0));
            }
            state::SdBridgeEvent::Done => {
                self.sd_syncing_flag.store(false, Ordering::SeqCst);
                if let Some(c) = &self.ble_central {
                    let _ = c.set_storage_notify(false);
                    let _ = c.refresh_storage_control();
                }
                self.sd_sync_state = SdSyncUiState::Done;
                self.status_toast = Some(
                    i18n::tr(
                        self.lang,
                        "Omi SD 카드 녹음 동기화를 완료했습니다",
                        "Omi SD card sync completed",
                    )
                    .into(),
                );
                self.refresh_data(cx);
            }
            state::SdBridgeEvent::Failed(err) => {
                self.sd_syncing_flag.store(false, Ordering::SeqCst);
                if let Some(c) = &self.ble_central {
                    let _ = c.set_storage_notify(false);
                }
                let msg = sd_error_message(&err, self.lang);
                self.sd_sync_state = SdSyncUiState::Failed(msg.clone());
                self.status_toast = Some(match self.lang {
                    Lang::Ko => format!("Omi SD 동기화 실패: {msg}"),
                    Lang::En => format!("Omi SD sync failed: {msg}"),
                });
            }
        }
    }

    fn current_conv_search_index(&self) -> search_nav::ConversationSearchIndex {
        let Some(conv) = &self.selected_conversation else {
            return search_nav::ConversationSearchIndex::default();
        };
        let include_summary = self.editing_conversation_id.as_deref() != Some(conv.id.as_str());
        search_nav::build_conversation_search_index(
            conv,
            &self.selected_markers,
            &self.show_raw_segments,
            include_summary,
            &self.conv_search_query,
        )
    }

    fn open_conversation_from_history(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select_conversation(id, cx);
        if !self.history_query.is_empty() {
            let q = self.history_query.clone();
            self.conv_search_open = true;
            self.conv_search_query = q.clone();
            self.conv_search_input
                .update(cx, |inp, cx| inp.set_value(q, cx));
            self.conv_search_active_match = search_nav::reset_match_index();
            self.conv_search_scroll_token = self.conv_search_scroll_token.wrapping_add(1);
            cx.notify();
        } else if self.conv_search_open && !self.conv_search_query.is_empty() {
            self.conv_search_active_match = search_nav::reset_match_index();
            self.conv_search_scroll_token = self.conv_search_scroll_token.wrapping_add(1);
            cx.notify();
        }
    }

    fn open_conversation_in_calendar(&mut self, id: &str, cx: &mut Context<Self>) {
        self.cal_selected_conversation_id = Some(id.to_owned());
        self.select_conversation(id, cx);
        if self.conv_search_open && !self.conv_search_query.is_empty() {
            self.conv_search_active_match = search_nav::reset_match_index();
            self.conv_search_scroll_token = self.conv_search_scroll_token.wrapping_add(1);
            cx.notify();
        }
    }

    fn toggle_conv_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.conv_search_open {
            self.close_conv_search(window, cx);
        } else {
            self.open_and_focus_conv_search(window, cx);
        }
    }

    fn open_and_focus_conv_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.conv_search_open = true;
        if !self.conv_search_query.is_empty() {
            self.conv_search_scroll_token = self.conv_search_scroll_token.wrapping_add(1);
        }
        let fh = self.conv_search_input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        cx.notify();
    }

    fn close_conv_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.conv_search_open = false;
        self.root_focus.focus(window, cx);
        cx.notify();
    }

    fn step_conv_search_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        let index = self.current_conv_search_index();
        if index.total == 0 {
            self.conv_search_active_match = 0;
            cx.notify();
            return;
        }
        self.conv_search_active_match =
            search_nav::step_match_index(self.conv_search_active_match, index.total, forward);
        self.conv_search_scroll_token = self.conv_search_scroll_token.wrapping_add(1);
        cx.notify();
    }

    fn select_conversation(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.editing_conversation_id.as_deref() != Some(id) {
            self.editing_conversation_id = None;
            self.conv_edit_error = None;
            self.confirm_reprocess_id = None;
        }
        if self
            .last_correction_undo
            .as_ref()
            .is_some_and(|u| u.conversation_id != id)
        {
            self.last_correction_undo = None;
        }
        if let Some(engine) = &self.engine {
            self.selected_conversation = engine.with_store(|s| s.conversation(id)).ok().flatten();
            self.selected_markers = engine.markers_for(id).unwrap_or_default();
            self.selected_correction_suggestions =
                engine.correction_suggestions(id).unwrap_or_default();
        }
        self.refresh_selected_audio();
        cx.notify();
    }

    fn accept_correction_with_undo(
        &mut self,
        conv_id: &str,
        from: &str,
        to: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(engine) = &self.engine else {
            return;
        };
        let prev_replacements = engine
            .settings()
            .map(|s| s.replacements)
            .unwrap_or_default();
        let prev_segments = engine
            .with_store(|s| s.conversation(conv_id))
            .ok()
            .flatten()
            .map(|c| c.segments)
            .unwrap_or_default();
        match engine.accept_correction_suggestion(conv_id, from, to) {
            Ok(changed) => {
                self.last_correction_undo = Some(LastCorrectionUndo {
                    conversation_id: conv_id.to_owned(),
                    from: from.to_owned(),
                    to: to.to_owned(),
                    prev_replacements,
                    prev_segments,
                });
                self.refresh_data(cx);
                self.select_conversation(conv_id, cx);
                self.status_toast = Some(if changed > 0 {
                    match self.lang {
                        Lang::Ko => format!("교정 사전에 추가하고 {changed}개 조각에 적용했습니다"),
                        Lang::En => {
                            format!("Added to dictionary and updated {changed} segment(s)")
                        }
                    }
                } else {
                    i18n::tr(
                        self.lang,
                        "교정 사전에 추가했습니다 (바뀐 발화 없음)",
                        "Added to dictionary (no segments changed)",
                    )
                    .into()
                });
            }
            Err(err) => {
                self.status_toast = Some(match self.lang {
                    Lang::Ko => format!("교정 수락 실패: {err}"),
                    Lang::En => format!("Failed to accept suggestion: {err}"),
                });
                cx.notify();
            }
        }
    }

    fn undo_last_correction(&mut self, cx: &mut Context<Self>) {
        let Some(undo) = self.last_correction_undo.take() else {
            return;
        };
        let Some(engine) = &self.engine else {
            return;
        };
        if let Ok(mut s) = engine.settings() {
            s.replacements = undo.prev_replacements;
            let _ = engine.save_settings(&s);
        }
        let cid = undo.conversation_id.clone();
        let _ = engine.with_store(|store| {
            if let Some(mut conv) = store.conversation(&cid)? {
                conv.segments = undo.prev_segments;
                store.save_conversation(&conv)?;
            }
            let key = weft_core::replacements::suggestions_key(&cid);
            let mut list: Vec<CorrectionSuggestion> = store.get(&key)?.unwrap_or_default();
            if !list
                .iter()
                .any(|item| item.from.trim().eq_ignore_ascii_case(undo.from.trim()))
            {
                list.push(CorrectionSuggestion {
                    from: undo.from,
                    to: undo.to,
                });
                store.put(&key, &list)?;
            }
            Ok(())
        });
        self.refresh_data(cx);
        self.select_conversation(&cid, cx);
        self.status_toast = Some(
            i18n::tr(
                self.lang,
                "방금 적용한 교정을 되돌렸습니다",
                "Undid the last applied correction",
            )
            .into(),
        );
    }

    fn save_button_action(
        &mut self,
        is_double: bool,
        action: ButtonAction,
        cx: &mut Context<Self>,
    ) {
        let Some(engine) = &self.engine else {
            return;
        };
        if let Ok(mut s) = engine.settings() {
            if is_double {
                s.button_double_tap = action;
                self.button_double_tap = action;
            } else {
                s.button_single_tap = action;
                self.button_single_tap = action;
            }
            let _ = engine.save_settings(&s);
            self.status_toast = Some(
                i18n::tr(
                    self.lang,
                    "Omi 버튼 설정을 저장했습니다",
                    "Saved Omi button setting",
                )
                .into(),
            );
            cx.notify();
        }
    }

    fn save_fallbacks(&mut self, is_llm: bool, next: Vec<Backend>, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else {
            return;
        };
        if let Ok(mut s) = engine.settings() {
            if is_llm {
                let cleaned = weft_core::settings::clean_fallbacks(s.llm, &next);
                s.llm_fallbacks = cleaned.clone();
                self.llm_fallbacks = cleaned;
            } else {
                let cleaned = weft_core::settings::clean_fallbacks(s.stt, &next);
                s.stt_fallbacks = cleaned.clone();
                self.stt_fallbacks = cleaned;
            }
            let _ = engine.save_settings(&s);
            cx.notify();
        }
    }

    fn save_tinyasr_threads(&mut self, threads: u8, cx: &mut Context<Self>) {
        let clamped = prefs::clamp_tinyasr_threads(threads);
        self.tinyasr_threads = clamped;
        self.model_options.tinyasr.threads = clamped;
        if let Some(engine) = &self.engine
            && let Ok(mut s) = engine.settings()
        {
            s.tinyasr_threads = clamped;
            s.model_options.tinyasr.threads = clamped;
            let _ = engine.save_settings(&s);
            state::update_shared_on_device_config(&s);
        }
        self.status_toast = Some(if clamped == 0 {
            i18n::tr(self.lang, "TinyASR 스레드: 자동", "TinyASR threads: Auto").into()
        } else {
            match self.lang {
                Lang::Ko => format!("TinyASR 스레드: {clamped}개"),
                Lang::En => format!("TinyASR threads: {clamped}"),
            }
        });
        cx.notify();
    }

    fn update_model_options(
        &mut self,
        mutate: impl FnOnce(&mut OnDeviceModelOptions),
        toast: String,
        cx: &mut Context<Self>,
    ) {
        mutate(&mut self.model_options);
        self.model_options = self.model_options.normalized();
        self.tinyasr_threads = self.model_options.tinyasr.threads;
        if let Some(engine) = &self.engine
            && let Ok(mut s) = engine.settings()
        {
            s.model_options = self.model_options.clone();
            s.tinyasr_threads = self.tinyasr_threads;
            let _ = engine.save_settings(&s);
            state::update_shared_on_device_config(&s);
        }
        self.status_toast = Some(toast);
        cx.notify();
    }

    fn update_diarization_settings(
        &mut self,
        mutate: impl FnOnce(&mut weft_core::settings::Settings),
        toast: String,
        cx: &mut Context<Self>,
    ) {
        let mut snapshot = weft_core::settings::Settings {
            diarization_enabled: self.diarization_enabled,
            diarization_embedding_model: self.diarization_embedding_model.clone(),
            diarization_threshold: self.diarization_threshold,
            diarization_max_speakers: self.diarization_max_speakers,
            diarization_threads: self.diarization_threads,
            model_options: self.model_options.clone(),
            ..weft_core::settings::Settings::default()
        };
        mutate(&mut snapshot);
        snapshot.diarization_embedding_model =
            normalize_diarization_embedding(&snapshot.diarization_embedding_model).to_owned();
        snapshot.diarization_threshold =
            clamp_diarization_threshold(snapshot.diarization_threshold);
        snapshot.diarization_max_speakers =
            clamp_diarization_max_speakers(snapshot.diarization_max_speakers);
        snapshot.diarization_threads = snapshot.diarization_threads.min(8);

        self.diarization_enabled = snapshot.diarization_enabled;
        self.diarization_embedding_model = snapshot.diarization_embedding_model.clone();
        self.diarization_threshold = snapshot.diarization_threshold;
        self.diarization_max_speakers = snapshot.diarization_max_speakers;
        self.diarization_threads = snapshot.diarization_threads;

        if let Some(engine) = &self.engine
            && let Ok(mut s) = engine.settings()
        {
            s.diarization_enabled = self.diarization_enabled;
            s.diarization_embedding_model = self.diarization_embedding_model.clone();
            s.diarization_threshold = self.diarization_threshold;
            s.diarization_max_speakers = self.diarization_max_speakers;
            s.diarization_threads = self.diarization_threads;
            let _ = engine.save_settings(&s);
            state::update_shared_on_device_config(&s);
        }
        self.status_toast = Some(toast);
        cx.notify();
    }

    fn delete_selected_history_bulk(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.history_selected_ids.iter().cloned().collect();
        if ids.is_empty() {
            return;
        }
        if let Some(playing) = self.playing_conversation_id.as_deref()
            && ids.iter().any(|id| id == playing)
        {
            self.audio_player.stop();
            self.playing_conversation_id = None;
            self.playing_segment = None;
        }
        if let Some(engine) = &self.engine {
            for id in &ids {
                let _ = engine.delete_conversation(id);
            }
        }
        if self
            .cal_selected_conversation_id
            .as_ref()
            .is_some_and(|cid| ids.iter().any(|id| id == cid))
        {
            self.cal_selected_conversation_id = None;
        }
        if self
            .selected_conversation
            .as_ref()
            .is_some_and(|c| ids.iter().any(|id| id == &c.id))
        {
            self.selected_conversation = None;
            self.selected_audio = None;
            self.selected_markers.clear();
            self.selected_correction_suggestions.clear();
            self.editing_conversation_id = None;
        }
        let count = ids.len();
        self.history_selected_ids.clear();
        self.history_confirm_bulk_delete = false;
        self.history_select_mode = false;
        self.refresh_data(cx);
        self.status_toast = Some(match self.lang {
            Lang::Ko => format!("선택한 대화 {count}건을 삭제했습니다"),
            Lang::En => format!("Deleted {count} selected conversation(s)"),
        });
        cx.notify();
    }

    fn open_conversation_editor(
        &mut self,
        focus_title: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(conv) = self.selected_conversation.clone() else {
            return;
        };
        let title = conv.title;
        let summary = conv.summary;
        self.conv_edit_title_input
            .update(cx, |inp, cx| inp.set_value(title, cx));
        self.conv_edit_summary_input
            .update(cx, |inp, cx| inp.set_value(summary, cx));
        self.editing_conversation_id = Some(conv.id);
        self.conv_edit_error = None;
        if focus_title {
            let fh = self.conv_edit_title_input.read(cx).focus_handle(cx);
            fh.focus(window, cx);
        }
        cx.notify();
    }

    fn save_conversation_edit(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.editing_conversation_id.clone() else {
            return;
        };
        let raw_title = self.conv_edit_title_input.read(cx).value().to_owned();
        let raw_summary = self.conv_edit_summary_input.read(cx).value().to_owned();
        let (title, summary) = prefs::normalize_conversation_edit(&raw_title, &raw_summary);
        let Some(engine) = &self.engine else {
            return;
        };
        match engine.edit_conversation(&id, &title, &summary) {
            Ok(()) => {
                self.editing_conversation_id = None;
                self.conv_edit_error = None;
                self.refresh_data(cx);
                self.select_conversation(&id, cx);
                self.status_toast = Some(
                    i18n::tr(
                        self.lang,
                        "제목·요약을 저장했습니다",
                        "Saved title and summary",
                    )
                    .into(),
                );
                cx.notify();
            }
            Err(err) => {
                self.conv_edit_error = Some(match self.lang {
                    Lang::Ko => format!("저장 실패: {err}"),
                    Lang::En => format!("Save failed: {err}"),
                });
                cx.notify();
            }
        }
    }

    fn cancel_conversation_edit(&mut self, cx: &mut Context<Self>) {
        self.editing_conversation_id = None;
        self.conv_edit_error = None;
        cx.notify();
    }

    fn show_toast(&mut self, message: impl Into<String>) {
        self.status_toast = Some(message.into());
    }

    fn open_source_conversation(&mut self, conv_id: &str, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else {
            self.show_toast(data_action_error_message(
                DataAction::OpenSourceConversation,
                self.lang,
            ));
            cx.notify();
            return;
        };
        match engine.with_store(|s| s.conversation(conv_id)) {
            Ok(Some(_)) => {
                self.page = Page::History;
                self.select_conversation(conv_id, cx);
            }
            Ok(None) => {
                self.show_toast(i18n::tr(
                    self.lang,
                    "원본 대화를 찾을 수 없습니다 (삭제되었을 수 있습니다)",
                    "Source conversation not found (it may have been deleted)",
                ));
                cx.notify();
            }
            Err(_) => {
                log::warn!("event=open_source_conversation_failed");
                self.show_toast(data_action_error_message(
                    DataAction::OpenSourceConversation,
                    self.lang,
                ));
                cx.notify();
            }
        }
    }

    fn submit_new_memory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.memory_input.read(cx).value().to_owned();
        let content = match validate_non_empty_input(&raw, EmptyInputKind::Memory, self.lang) {
            Ok(v) => v,
            Err(msg) => {
                self.memory_input_error = Some(msg.to_owned());
                self.show_toast(msg);
                let fh = self.memory_input.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                cx.notify();
                return;
            }
        };
        let Some(engine) = &self.engine else {
            let msg = data_action_error_message(DataAction::AddMemory, self.lang);
            self.memory_input_error = Some(msg.to_owned());
            self.show_toast(msg);
            cx.notify();
            return;
        };
        let mem = Memory {
            id: new_id(),
            content,
            category: "fact".into(),
            created_at: now_ms(),
            source_conversation_id: None,
        };
        match engine.with_store(|s| s.save_memory(&mem)) {
            Ok(()) => {
                self.memory_input_error = None;
                self.memory_input.update(cx, |i, cx| i.clear(cx));
                self.refresh_data(cx);
                self.show_toast(i18n::tr(self.lang, "메모리를 추가했습니다", "Memory added"));
            }
            Err(_) => {
                log::warn!("event=memory_save_failed");
                let msg = data_action_error_message(DataAction::AddMemory, self.lang);
                self.memory_input_error = Some(msg.to_owned());
                self.show_toast(msg);
            }
        }
        cx.notify();
    }

    fn start_edit_memory(&mut self, mem: &Memory, window: &mut Window, cx: &mut Context<Self>) {
        let content = mem.content.clone();
        self.memory_edit_input
            .update(cx, |inp, cx| inp.set_value(content, cx));
        self.editing_memory_id = Some(mem.id.clone());
        self.memory_edit_error = None;
        let fh = self.memory_edit_input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        cx.notify();
    }

    fn save_memory_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing_memory_id.clone() else {
            return;
        };
        let raw = self.memory_edit_input.read(cx).value().to_owned();
        let content = match validate_non_empty_input(&raw, EmptyInputKind::Memory, self.lang) {
            Ok(v) => v,
            Err(msg) => {
                self.memory_edit_error = Some(msg.to_owned());
                self.show_toast(msg);
                let fh = self.memory_edit_input.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                cx.notify();
                return;
            }
        };
        let Some(engine) = &self.engine else {
            let msg = data_action_error_message(DataAction::EditMemory, self.lang);
            self.memory_edit_error = Some(msg.to_owned());
            self.show_toast(msg);
            cx.notify();
            return;
        };
        match engine.with_store(|s| s.update_memory(&id, &content)) {
            Ok(()) => {
                self.editing_memory_id = None;
                self.memory_edit_error = None;
                self.refresh_data(cx);
                self.show_toast(i18n::tr(
                    self.lang,
                    "메모리를 수정했습니다",
                    "Memory updated",
                ));
            }
            Err(_) => {
                log::warn!("event=memory_update_failed");
                let msg = data_action_error_message(DataAction::EditMemory, self.lang);
                self.memory_edit_error = Some(msg.to_owned());
                self.show_toast(msg);
            }
        }
        cx.notify();
    }

    fn cancel_memory_edit(&mut self, cx: &mut Context<Self>) {
        self.editing_memory_id = None;
        self.memory_edit_error = None;
        cx.notify();
    }

    fn delete_memory_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else {
            self.show_toast(data_action_error_message(
                DataAction::DeleteMemory,
                self.lang,
            ));
            cx.notify();
            return;
        };
        match engine.with_store(|s| s.delete_memory(id)) {
            Ok(()) => {
                if self.editing_memory_id.as_deref() == Some(id) {
                    self.editing_memory_id = None;
                    self.memory_edit_error = None;
                }
                self.refresh_data(cx);
                self.show_toast(i18n::tr(
                    self.lang,
                    "메모리를 삭제했습니다",
                    "Memory deleted",
                ));
            }
            Err(_) => {
                log::warn!("event=memory_delete_failed");
                self.show_toast(data_action_error_message(
                    DataAction::DeleteMemory,
                    self.lang,
                ));
            }
        }
        cx.notify();
    }

    fn submit_new_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.task_input.read(cx).value().to_owned();
        let title = match validate_non_empty_input(&raw, EmptyInputKind::Task, self.lang) {
            Ok(v) => v,
            Err(msg) => {
                self.task_input_error = Some(msg.to_owned());
                self.show_toast(msg);
                let fh = self.task_input.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                cx.notify();
                return;
            }
        };
        let Some(engine) = &self.engine else {
            let msg = data_action_error_message(DataAction::AddTask, self.lang);
            self.task_input_error = Some(msg.to_owned());
            self.show_toast(msg);
            cx.notify();
            return;
        };
        let now = now_ms();
        let task = Task {
            id: new_id(),
            title,
            description: None,
            due_date: None,
            created_at: now,
            source_conversation_id: None,
            is_completed: false,
            notification_id: weft_core::model::notification_id_for(now),
        };
        match engine.with_store(|s| s.save_task(&task)) {
            Ok(()) => {
                self.task_input_error = None;
                self.task_input.update(cx, |i, cx| i.clear(cx));
                self.refresh_data(cx);
                self.show_toast(i18n::tr(self.lang, "태스크를 추가했습니다", "Task added"));
            }
            Err(_) => {
                log::warn!("event=task_save_failed");
                let msg = data_action_error_message(DataAction::AddTask, self.lang);
                self.task_input_error = Some(msg.to_owned());
                self.show_toast(msg);
            }
        }
        cx.notify();
    }

    fn start_edit_task(&mut self, task: &Task, window: &mut Window, cx: &mut Context<Self>) {
        let title = task.title.clone();
        let due_text = task
            .due_date
            .map(|ms| format_task_due_date(ms, local_tz_offset_minutes(ms)))
            .unwrap_or_default();
        self.task_edit_title_input
            .update(cx, |inp, cx| inp.set_value(title, cx));
        self.task_edit_due_input
            .update(cx, |inp, cx| inp.set_value(due_text, cx));
        self.editing_task_id = Some(task.id.clone());
        self.task_edit_error = None;
        let fh = self.task_edit_title_input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        cx.notify();
    }

    fn save_task_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing_task_id.clone() else {
            return;
        };
        let raw_title = self.task_edit_title_input.read(cx).value().to_owned();
        let title = match validate_non_empty_input(&raw_title, EmptyInputKind::Task, self.lang) {
            Ok(v) => v,
            Err(msg) => {
                self.task_edit_error = Some(msg.to_owned());
                self.show_toast(msg);
                let fh = self.task_edit_title_input.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                cx.notify();
                return;
            }
        };
        let raw_due = self.task_edit_due_input.read(cx).value().to_owned();
        let due_date = match parse_task_due_date_input(&raw_due, local_tz_offset_minutes) {
            Ok(d) => d,
            Err(err) => {
                let msg = task_due_parse_error_message(err, self.lang);
                self.task_edit_error = Some(msg.to_owned());
                self.show_toast(msg);
                let fh = self.task_edit_due_input.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                cx.notify();
                return;
            }
        };
        let Some(engine) = &self.engine else {
            let msg = data_action_error_message(DataAction::EditTask, self.lang);
            self.task_edit_error = Some(msg.to_owned());
            self.show_toast(msg);
            cx.notify();
            return;
        };
        let existing = match engine.with_store(|s| s.task(&id)) {
            Ok(Some(t)) => t,
            Ok(None) => {
                self.editing_task_id = None;
                self.task_edit_error = None;
                self.refresh_data(cx);
                self.show_toast(i18n::tr(
                    self.lang,
                    "태스크가 이미 삭제되었습니다",
                    "Task has already been deleted",
                ));
                cx.notify();
                return;
            }
            Err(_) => {
                log::warn!("event=task_load_for_edit_failed");
                let msg = data_action_error_message(DataAction::EditTask, self.lang);
                self.task_edit_error = Some(msg.to_owned());
                self.show_toast(msg);
                cx.notify();
                return;
            }
        };
        let updated = Task {
            title,
            due_date,
            ..existing
        };
        match engine.with_store(|s| s.save_task(&updated)) {
            Ok(()) => {
                self.editing_task_id = None;
                self.task_edit_error = None;
                self.refresh_data(cx);
                self.show_toast(i18n::tr(self.lang, "태스크를 수정했습니다", "Task updated"));
            }
            Err(_) => {
                log::warn!("event=task_update_failed");
                let msg = data_action_error_message(DataAction::EditTask, self.lang);
                self.task_edit_error = Some(msg.to_owned());
                self.show_toast(msg);
            }
        }
        cx.notify();
    }

    fn cancel_task_edit(&mut self, cx: &mut Context<Self>) {
        self.editing_task_id = None;
        self.task_edit_error = None;
        cx.notify();
    }

    fn toggle_task_by_id(&mut self, id: &str, completed: bool, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else {
            self.show_toast(data_action_error_message(DataAction::ToggleTask, self.lang));
            cx.notify();
            return;
        };
        match engine.with_store(|s| s.set_task_completed(id, completed)) {
            Ok(()) => {
                self.refresh_data(cx);
            }
            Err(_) => {
                log::warn!("event=task_toggle_failed");
                self.show_toast(data_action_error_message(DataAction::ToggleTask, self.lang));
            }
        }
        cx.notify();
    }

    fn delete_task_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else {
            self.show_toast(data_action_error_message(DataAction::DeleteTask, self.lang));
            cx.notify();
            return;
        };
        match engine.with_store(|s| s.delete_task(id)) {
            Ok(()) => {
                if self.editing_task_id.as_deref() == Some(id) {
                    self.editing_task_id = None;
                    self.task_edit_error = None;
                }
                self.refresh_data(cx);
                self.show_toast(i18n::tr(self.lang, "태스크를 삭제했습니다", "Task deleted"));
            }
            Err(_) => {
                log::warn!("event=task_delete_failed");
                self.show_toast(data_action_error_message(DataAction::DeleteTask, self.lang));
            }
        }
        cx.notify();
    }

    fn submit_chat_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_thinking {
            self.show_toast(i18n::tr(
                self.lang,
                "답변을 생성 중입니다. 잠시만 기다려 주세요.",
                "Generating an answer. Please wait a moment.",
            ));
            cx.notify();
            return;
        }
        let raw = self.chat_input.read(cx).value().to_owned();
        let q = match validate_non_empty_input(&raw, EmptyInputKind::Chat, self.lang) {
            Ok(v) => v,
            Err(msg) => {
                self.chat_input_error = Some(msg.to_owned());
                self.show_toast(msg);
                let fh = self.chat_input.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                cx.notify();
                return;
            }
        };
        let Some(engine) = &self.engine else {
            let notice = chat_engine_unavailable_notice(self.lang);
            self.show_toast(notice.message.clone());
            self.chat_error = Some(notice);
            cx.notify();
            return;
        };
        self.chat_input_error = None;
        self.chat_error = None;
        self.chat_thinking = true;
        match engine.ask(&q) {
            Ok(()) => {
                self.chat_input.update(cx, |i, cx| i.clear(cx));
                self.refresh_data(cx);
            }
            Err(err) => {
                self.chat_thinking = false;
                log::warn!("event=chat_ask_failed");
                let notice = classify_chat_engine_error(&err, self.lang);
                self.show_toast(notice.message.clone());
                self.chat_error = Some(notice);
            }
        }
        cx.notify();
    }

    fn open_chat_shortcut(&mut self, shortcut: ChatShortcut, cx: &mut Context<Self>) {
        self.page = Page::Settings;
        self.settings_tab = shortcut.settings_tab();
        cx.notify();
    }

    fn render_chat_notice_card(
        &self,
        notice: &ChatErrorNotice,
        is_error: bool,
        dismissible: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.lang;
        let icon_color = if is_error { p.danger } else { p.warn };
        let mut actions = div().flex().flex_wrap().items_center().gap(px(8.));
        for shortcut in &notice.shortcuts {
            let sc = *shortcut;
            let icon = match sc {
                ChatShortcut::Processing => "icons/sliders-horizontal.svg",
                ChatShortcut::Models => "icons/box.svg",
                ChatShortcut::CloudModels => "icons/cloud.svg",
                ChatShortcut::Acp => "icons/plug.svg",
                ChatShortcut::Servers => "icons/server.svg",
            };
            actions = actions.child(ui::components::soft_button(
                sc.label(lang),
                Some(icon),
                false,
                p,
                cx.listener(move |this, _, _, cx| {
                    this.open_chat_shortcut(sc, cx);
                }),
            ));
        }
        let mut header_row = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .flex_1()
                    .min_w_0()
                    .child(div().flex_shrink_0().child(assets::icon(
                        "icons/info.svg",
                        15.,
                        icon_color,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(icon_color)
                            .child(notice.title.clone()),
                    ),
            );
        if dismissible {
            header_row = header_row.child(
                div()
                    .flex_shrink_0()
                    .p(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.chat_error = None;
                            cx.notify();
                        }),
                    )
                    .child(assets::icon("icons/x.svg", 13., p.subtle)),
            );
        }
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(8.))
            .px(px(16.))
            .py(px(12.))
            .rounded(px(12.))
            .bg(p.surface)
            .border_1()
            .border_color(if is_error { p.danger } else { p.border })
            .child(header_row)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_xs()
                    .text_color(p.text)
                    .child(notice.message.clone()),
            )
            .when(!notice.shortcuts.is_empty(), |d| d.child(actions))
    }

    fn render_memories(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let lang = self.lang;
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(assets::icon("icons/lightbulb.svg", 20., p.accent))
                            .child(
                                div()
                                    .text_xl()
                                    .text_color(p.text)
                                    .child(t(lang, Key::NavMemories)),
                            ),
                    )
                    .child(div().text_xs().text_color(p.muted).child(i18n::tr(
                        lang,
                        "대화에서 추출되거나 직접 저장한 핵심 사실·맥락입니다.",
                        "Key facts and context extracted from conversations or added manually.",
                    ))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .on_key_down(cx.listener(
                                        |this, event: &gpui::KeyDownEvent, window, cx| {
                                            let composing =
                                                this.memory_input.read(cx).buffer.marked.is_some();
                                            if is_plain_enter_submit(event, composing) {
                                                this.submit_new_memory(window, cx);
                                            }
                                        },
                                    ))
                                    .child(self.memory_input.clone()),
                            )
                            .child(div().flex_shrink_0().child(ui::components::primary_button(
                                i18n::tr(lang, "추가", "Add"),
                                Some("icons/plus.svg"),
                                p,
                                cx.listener(|this, _, window, cx| {
                                    this.submit_new_memory(window, cx);
                                }),
                            ))),
                    )
                    .when_some(self.memory_input_error.clone(), |d, err| {
                        d.child(div().text_xs().text_color(p.danger).child(err))
                    }),
            );
        if self.memories.is_empty() {
            col = col.child(
                ui::components::inset_group(p).child(ui::components::empty_state(
                    "icons/lightbulb.svg",
                    i18n::tr(lang, "저장된 메모리가 없습니다", "No memories saved"),
                    i18n::tr(
                        lang,
                        "위 입력란에 기억할 사실을 적거나 대화를 녹음해 보세요.",
                        "Write a fact above or record a conversation to populate memories.",
                    ),
                    p,
                )),
            );
        } else {
            let mut group = ui::components::inset_group(p);
            let memories = self.memories.clone();
            for (i, mem) in memories.iter().enumerate() {
                if i > 0 {
                    group = group.child(ui::components::hairline(p));
                }
                if self.editing_memory_id.as_deref() == Some(mem.id.as_str()) {
                    group = group.child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.))
                            .px(px(16.))
                            .py(px(12.))
                            .bg(p.elevated)
                            .border_1()
                            .border_color(p.accent)
                            .on_key_down(cx.listener(
                                |this, event: &gpui::KeyDownEvent, window, cx| {
                                    let composing =
                                        this.memory_edit_input.read(cx).buffer.marked.is_some();
                                    if composing {
                                        return;
                                    }
                                    if is_plain_enter_submit(event, false) {
                                        this.save_memory_edit(window, cx);
                                    } else if event.keystroke.key.as_str() == "escape" {
                                        this.cancel_memory_edit(cx);
                                    }
                                },
                            ))
                            .child(div().text_xs().text_color(p.muted).child(i18n::tr(
                                lang,
                                "메모리 수정",
                                "Edit memory",
                            )))
                            .child(self.memory_edit_input.clone())
                            .when_some(self.memory_edit_error.clone(), |d, err| {
                                d.child(div().text_xs().text_color(p.danger).child(err))
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(ui::components::primary_button(
                                        i18n::tr(lang, "저장", "Save"),
                                        Some("icons/check.svg"),
                                        p,
                                        cx.listener(|this, _, window, cx| {
                                            this.save_memory_edit(window, cx);
                                        }),
                                    ))
                                    .child(ui::components::soft_button(
                                        i18n::tr(lang, "취소", "Cancel"),
                                        Some("icons/x.svg"),
                                        false,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            this.cancel_memory_edit(cx);
                                        }),
                                    )),
                            ),
                    );
                    continue;
                }
                let edit_mem = mem.clone();
                let del_id = mem.id.clone();
                let src_cid = mem
                    .source_conversation_id
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned);
                let created_label =
                    format_list_datetime(mem.created_at, local_tz_offset_minutes(mem.created_at));
                group = group.child(
                    div()
                        .flex()
                        .justify_between()
                        .items_start()
                        .gap(px(12.))
                        .px(px(16.))
                        .py(px(12.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_sm()
                                        .text_color(p.text)
                                        .child(mem.content.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(10.))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.subtle)
                                                .child(created_label),
                                        )
                                        .when_some(src_cid, |row, cid| {
                                            row.child(
                                                div()
                                                    .flex()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded(px(6.))
                                                    .bg(p.elevated)
                                                    .text_xs()
                                                    .text_color(p.accent)
                                                    .cursor_pointer()
                                                    .on_mouse_down(
                                                        gpui::MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.open_source_conversation(&cid, cx);
                                                        }),
                                                    )
                                                    .child(assets::icon(
                                                        "icons/file-text.svg",
                                                        11.,
                                                        p.accent,
                                                    ))
                                                    .child(i18n::tr(
                                                        lang,
                                                        "원본 대화",
                                                        "Source conversation",
                                                    )),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .p(px(6.))
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, window, cx| {
                                                this.start_edit_memory(&edit_mem, window, cx);
                                            }),
                                        )
                                        .child(assets::icon("icons/pencil.svg", 14., p.subtle)),
                                )
                                .child(
                                    div()
                                        .p(px(6.))
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.delete_memory_by_id(&del_id, cx);
                                            }),
                                        )
                                        .child(assets::icon("icons/trash.svg", 14., p.subtle)),
                                ),
                        ),
                );
            }
            col = col.child(group);
        }
        col.into_any_element()
    }

    fn render_tasks(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let lang = self.lang;
        let now = now_ms();
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(assets::icon("icons/list-checks.svg", 20., p.accent))
                            .child(
                                div()
                                    .text_xl()
                                    .text_color(p.text)
                                    .child(t(lang, Key::NavTasks)),
                            ),
                    )
                    .child(div().text_xs().text_color(p.muted).child(i18n::tr(
                        lang,
                        "회의나 기록에서 나온 할 일을 체크하며 관리합니다.",
                        "Track and check off action items from meetings and notes.",
                    ))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .on_key_down(cx.listener(
                                        |this, event: &gpui::KeyDownEvent, window, cx| {
                                            let composing =
                                                this.task_input.read(cx).buffer.marked.is_some();
                                            if is_plain_enter_submit(event, composing) {
                                                this.submit_new_task(window, cx);
                                            }
                                        },
                                    ))
                                    .child(self.task_input.clone()),
                            )
                            .child(div().flex_shrink_0().child(ui::components::primary_button(
                                i18n::tr(lang, "추가", "Add"),
                                Some("icons/plus.svg"),
                                p,
                                cx.listener(|this, _, window, cx| {
                                    this.submit_new_task(window, cx);
                                }),
                            ))),
                    )
                    .when_some(self.task_input_error.clone(), |d, err| {
                        d.child(div().text_xs().text_color(p.danger).child(err))
                    }),
            );
        if self.tasks.is_empty() {
            col = col.child(
                ui::components::inset_group(p).child(ui::components::empty_state(
                    "icons/list-checks.svg",
                    i18n::tr(lang, "등록된 태스크가 없습니다", "No tasks yet"),
                    i18n::tr(
                        lang,
                        "위 입력란에 할 일을 추가하거나 대화를 요약해 보세요.",
                        "Add a task above or summarize a conversation to generate action items.",
                    ),
                    p,
                )),
            );
        } else {
            let (pending, completed) = sort_tasks_for_display(&self.tasks);
            for (section_title, items) in [
                (
                    match lang {
                        Lang::Ko => format!("할 일 ({})", pending.len()),
                        Lang::En => format!("Pending ({})", pending.len()),
                    },
                    pending,
                ),
                (
                    match lang {
                        Lang::Ko => format!("완료됨 ({})", completed.len()),
                        Lang::En => format!("Completed ({})", completed.len()),
                    },
                    completed,
                ),
            ] {
                if items.is_empty() {
                    continue;
                }
                col = col.child(ui::components::section_label(section_title, p));
                let mut group = ui::components::inset_group(p);
                for (i, task) in items.iter().enumerate() {
                    if i > 0 {
                        group = group.child(ui::components::hairline(p));
                    }
                    if self.editing_task_id.as_deref() == Some(task.id.as_str()) {
                        group = group.child(
                            div()
                                .flex()
                                .flex_col()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.))
                                .px(px(16.))
                                .py(px(12.))
                                .bg(p.elevated)
                                .border_1()
                                .border_color(p.accent)
                                .on_key_down(cx.listener(
                                    |this, event: &gpui::KeyDownEvent, window, cx| {
                                        let composing = this
                                            .task_edit_title_input
                                            .read(cx)
                                            .buffer
                                            .marked
                                            .is_some()
                                            || this
                                                .task_edit_due_input
                                                .read(cx)
                                                .buffer
                                                .marked
                                                .is_some();
                                        if composing {
                                            return;
                                        }
                                        if is_plain_enter_submit(event, false) {
                                            this.save_task_edit(window, cx);
                                        } else if event.keystroke.key.as_str() == "escape" {
                                            this.cancel_task_edit(cx);
                                        }
                                    },
                                ))
                                .child(div().text_xs().text_color(p.muted).child(i18n::tr(
                                    lang,
                                    "태스크 수정",
                                    "Edit task",
                                )))
                                .child(self.task_edit_title_input.clone())
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(div().text_xs().text_color(p.muted).child(i18n::tr(
                                            lang,
                                            "기한 (YYYY-MM-DD 또는 YYYY-MM-DD HH:MM, 로컬 시각)",
                                            "Due date (YYYY-MM-DD or YYYY-MM-DD HH:MM, local time)",
                                        )))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .child(self.task_edit_due_input.clone()),
                                                )
                                                .child(div().flex_shrink_0().child(
                                                    ui::components::soft_button(
                                                        i18n::tr(
                                                            lang,
                                                            "내일 09:00",
                                                            "Tomorrow 09:00",
                                                        ),
                                                        Some("icons/calendar.svg"),
                                                        false,
                                                        p,
                                                        cx.listener(|this, _, _, cx| {
                                                            let ms = tomorrow_morning_ms(
                                                                now_ms(),
                                                                local_tz_offset_minutes,
                                                            );
                                                            let text = format_task_due_date(
                                                                ms,
                                                                local_tz_offset_minutes(ms),
                                                            );
                                                            this.task_edit_due_input.update(
                                                                cx,
                                                                |inp, cx| {
                                                                    inp.set_value(text, cx);
                                                                },
                                                            );
                                                            this.task_edit_error = None;
                                                            cx.notify();
                                                        }),
                                                    ),
                                                ))
                                                .child(div().flex_shrink_0().child(
                                                    ui::components::soft_button(
                                                        i18n::tr(lang, "기한 해제", "Clear due"),
                                                        Some("icons/x.svg"),
                                                        false,
                                                        p,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.task_edit_due_input.update(
                                                                cx,
                                                                |inp, cx| {
                                                                    inp.clear(cx);
                                                                },
                                                            );
                                                            this.task_edit_error = None;
                                                            cx.notify();
                                                        }),
                                                    ),
                                                )),
                                        ),
                                )
                                .when_some(self.task_edit_error.clone(), |d, err| {
                                    d.child(div().text_xs().text_color(p.danger).child(err))
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(ui::components::primary_button(
                                            i18n::tr(lang, "저장", "Save"),
                                            Some("icons/check.svg"),
                                            p,
                                            cx.listener(|this, _, window, cx| {
                                                this.save_task_edit(window, cx);
                                            }),
                                        ))
                                        .child(ui::components::soft_button(
                                            i18n::tr(lang, "취소", "Cancel"),
                                            Some("icons/x.svg"),
                                            false,
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                this.cancel_task_edit(cx);
                                            }),
                                        )),
                                ),
                        );
                        continue;
                    }
                    let id = task.id.clone();
                    let del_id = task.id.clone();
                    let edit_task = task.clone();
                    let done = task.is_completed;
                    let overdue = is_task_overdue(task, now);
                    let due_label = task.due_date.map(|ms| {
                        let formatted = format_task_due_date(ms, local_tz_offset_minutes(ms));
                        if overdue {
                            match lang {
                                Lang::Ko => format!("기한 지남 · {formatted}"),
                                Lang::En => format!("Overdue · {formatted}"),
                            }
                        } else {
                            formatted
                        }
                    });
                    let src_cid = task
                        .source_conversation_id
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_owned);
                    let desc = task
                        .description
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    group = group.child(
                        div()
                            .flex()
                            .justify_between()
                            .items_start()
                            .gap(px(12.))
                            .px(px(16.))
                            .py(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(px(10.))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .mt(px(1.))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(18.))
                                            .h(px(18.))
                                            .rounded(px(999.))
                                            .bg(if done { p.accent } else { p.elevated })
                                            .border_1()
                                            .border_color(if done { p.accent } else { p.border })
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.toggle_task_by_id(&id, !done, cx);
                                                }),
                                            )
                                            .when(done, |d| {
                                                d.child(assets::icon(
                                                    "icons/check.svg",
                                                    11.,
                                                    p.on_accent,
                                                ))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.))
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_sm()
                                                    .text_color(if done {
                                                        p.subtle
                                                    } else {
                                                        p.text
                                                    })
                                                    .child(task.title.clone()),
                                            )
                                            .when_some(desc, |d, text| {
                                                d.child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .text_xs()
                                                        .text_color(p.muted)
                                                        .child(text),
                                                )
                                            })
                                            .when(due_label.is_some() || src_cid.is_some(), |d| {
                                                d.child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .items_center()
                                                        .gap(px(8.))
                                                        .when_some(due_label, |row, label| {
                                                            row.child(
                                                                div()
                                                                    .flex()
                                                                    .flex_shrink_0()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .text_xs()
                                                                    .text_color(if overdue {
                                                                        p.danger
                                                                    } else {
                                                                        p.subtle
                                                                    })
                                                                    .child(assets::icon(
                                                                        "icons/calendar.svg",
                                                                        11.,
                                                                        if overdue {
                                                                            p.danger
                                                                        } else {
                                                                            p.subtle
                                                                        },
                                                                    ))
                                                                    .child(label),
                                                            )
                                                        })
                                                        .when_some(src_cid, |row, cid| {
                                                            row.child(
                                                                div()
                                                                    .flex()
                                                                    .flex_shrink_0()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .px(px(6.))
                                                                    .py(px(2.))
                                                                    .rounded(px(6.))
                                                                    .bg(p.elevated)
                                                                    .text_xs()
                                                                    .text_color(p.accent)
                                                                    .cursor_pointer()
                                                                    .on_mouse_down(
                                                                        gpui::MouseButton::Left,
                                                                        cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                this.open_source_conversation(&cid, cx);
                                                                            },
                                                                        ),
                                                                    )
                                                                    .child(assets::icon(
                                                                        "icons/file-text.svg",
                                                                        11.,
                                                                        p.accent,
                                                                    ))
                                                                    .child(i18n::tr(
                                                                        lang,
                                                                        "원본 대화",
                                                                        "Source conversation",
                                                                    )),
                                                            )
                                                        }),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .p(px(6.))
                                            .rounded(px(6.))
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(move |this, _, window, cx| {
                                                    this.start_edit_task(&edit_task, window, cx);
                                                }),
                                            )
                                            .child(assets::icon("icons/pencil.svg", 14., p.subtle)),
                                    )
                                    .child(
                                        div()
                                            .p(px(6.))
                                            .rounded(px(6.))
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.delete_task_by_id(&del_id, cx);
                                                }),
                                            )
                                            .child(assets::icon("icons/trash.svg", 14., p.subtle)),
                                    ),
                            ),
                    );
                }
                col = col.child(group);
            }
        }
        col.into_any_element()
    }

    fn render_chat(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let lang = self.lang;
        let has_active_server = self.servers.iter().any(|s| s.is_active());
        let acp_ready = self.acp_status.as_ref().is_some_and(|s| s.ready);
        let blocker = chat_llm_blocker(
            self.llm_backend,
            &self.llm_fallbacks,
            self.llm_disabled,
            self.egress_policy,
            has_active_server,
            acp_ready,
            self.on_device_llm_readiness(),
            self.cloud_llm,
            &self.custom_llm_url,
            &self.custom_llm_model,
            &self.cloud_secret_status,
            lang,
        );
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(assets::icon("icons/message-circle.svg", 20., p.accent))
                            .child(
                                div()
                                    .text_xl()
                                    .text_color(p.text)
                                    .child(t(lang, Key::NavChat)),
                            ),
                    )
                    .child(div().text_xs().text_color(p.muted).child(i18n::tr(
                        lang,
                        "저장된 대화·메모리를 바탕으로 질문하고 답변을 확인합니다.",
                        "Ask questions grounded in your saved conversations and memories.",
                    ))),
            )
            .when_some(blocker, |d, notice| {
                d.child(self.render_chat_notice_card(&notice, false, false, p, cx))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .on_key_down(cx.listener(
                                        |this, event: &gpui::KeyDownEvent, window, cx| {
                                            let composing =
                                                this.chat_input.read(cx).buffer.marked.is_some();
                                            if is_plain_enter_submit(event, composing) {
                                                this.submit_chat_question(window, cx);
                                            }
                                        },
                                    ))
                                    .child(self.chat_input.clone()),
                            )
                            .child(div().flex_shrink_0().child(if self.chat_thinking {
                                ui::components::disabled_button(
                                    i18n::tr(lang, "생성 중…", "Thinking…"),
                                    Some("icons/hourglass.svg"),
                                    p,
                                )
                            } else {
                                ui::components::primary_button(
                                    i18n::tr(lang, "질문", "Ask"),
                                    Some("icons/message-circle.svg"),
                                    p,
                                    cx.listener(|this, _, window, cx| {
                                        this.submit_chat_question(window, cx);
                                    }),
                                )
                            })),
                    )
                    .when_some(self.chat_input_error.clone(), |d, err| {
                        d.child(div().text_xs().text_color(p.danger).child(err))
                    }),
            );
        if self.chat_messages.is_empty() && !self.chat_thinking && self.chat_error.is_none() {
            col = col.child(
                ui::components::inset_group(p).child(ui::components::empty_state(
                    "icons/message-circle.svg",
                    i18n::tr(lang, "아직 대화가 없습니다", "No messages yet"),
                    i18n::tr(
                        lang,
                        "지난 회의 내용이나 기억해 둔 정보를 자유롭게 물어보세요.",
                        "Ask anything about past meetings or saved memories.",
                    ),
                    p,
                )),
            );
        } else {
            for msg in &self.chat_messages {
                col = col.child(
                    div()
                        .flex()
                        .w_full()
                        .min_w_0()
                        .when(msg.is_user, |d| d.justify_end())
                        .child(
                            div()
                                .max_w(px(560.))
                                .min_w_0()
                                .px(px(14.))
                                .py(px(10.))
                                .rounded(px(12.))
                                .bg(if msg.is_user {
                                    p.accent_soft
                                } else {
                                    p.surface
                                })
                                .text_sm()
                                .text_color(if msg.is_user {
                                    p.on_accent_soft
                                } else {
                                    p.text
                                })
                                .child(msg.text.clone()),
                        ),
                );
            }
            if self.chat_thinking {
                col = col.child(
                    div().flex().w_full().child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(14.))
                            .py(px(10.))
                            .rounded(px(12.))
                            .bg(p.surface)
                            .text_sm()
                            .text_color(p.subtle)
                            .child(assets::icon("icons/hourglass.svg", 14., p.accent))
                            .child(i18n::tr(lang, "답변 생성 중…", "Generating answer…")),
                    ),
                );
            }
            if let Some(err) = self.chat_error.clone() {
                col = col.child(self.render_chat_notice_card(&err, true, true, p, cx));
            }
        }
        col.into_any_element()
    }

    fn set_policy(&mut self, policy: EgressPolicy, cx: &mut Context<Self>) {
        self.egress_policy = policy;
        if let Some(engine) = &self.engine
            && let Ok(mut settings) = engine.settings()
        {
            settings.egress_policy = policy;
            let _ = engine.save_settings(&settings);
        }
        self.sync_widget_snapshot();
        cx.notify();
    }

    fn set_llm_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.llm_disabled = disabled;
        if let Some(engine) = &self.engine
            && let Ok(mut settings) = engine.settings()
        {
            settings.llm = if disabled {
                Backend::Disabled
            } else {
                Backend::Cloud
            };
            let _ = engine.save_settings(&settings);
        }
        cx.notify();
    }

    fn adjust_gain(&mut self, delta_db: f32, cx: &mut Context<Self>) {
        self.gain_db = prefs::clamp_gain_db(Some(self.gain_db + delta_db));
        if let Some(handle) = &self.mic_handle {
            handle.set_gain_db(self.gain_db);
        }
        if let Some(engine) = &self.engine {
            let _ = engine.with_store(|s| s.put(prefs::KEY_GAIN_DB, &self.gain_db));
        }
        cx.notify();
    }

    fn set_capture_mode(&mut self, mode: CaptureMode, cx: &mut Context<Self>) {
        self.capture_mode = mode;
        if let Some(engine) = &self.engine {
            let key = prefs::capture_mode_to_key(mode);
            let _ = engine.with_store(|s| s.put(prefs::KEY_CAPTURE_MODE, &key));
        }
        self.sync_widget_snapshot();
        cx.notify();
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        if let Some(engine) = &self.engine {
            let _ = engine.with_store(|s| s.put(prefs::KEY_SIDEBAR_OPEN, &self.sidebar_open));
        }
        cx.notify();
    }

    fn set_zoom_level(&mut self, next: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_level = prefs::clamp_zoom_level(Some(next));
        window.set_rem_size(px(16.0 * self.zoom_level));
        if let Some(engine) = &self.engine {
            let _ = engine.with_store(|s| s.put(prefs::KEY_ZOOM_LEVEL, &self.zoom_level));
        }
        self.status_toast = Some(match self.lang {
            Lang::Ko => format!("화면 크기: {:.0}%", self.zoom_level * 100.0),
            Lang::En => format!("Zoom: {:.0}%", self.zoom_level * 100.0),
        });
        cx.notify();
    }

    fn import_audio_via_dialog(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang;
        let Some(path) = choose_audio_file(self.lang) else {
            return;
        };
        match audio_import::decode_to_16k_mono_pcm(&path) {
            Ok(pcm) => {
                let secs = pcm.len() / 16_000;
                self.status_toast = Some(match lang {
                    Lang::Ko => format!("오디오 디코딩 완료 ({}초, 16 kHz mono)", secs),
                    Lang::En => format!("Audio decoded ({}s, 16 kHz mono)", secs),
                });
                if let Some(engine) = &self.engine {
                    let _ = engine.start(Source::PhoneMic, None);
                    let imported_conv_id = engine.snapshot().conversation_id;
                    for chunk in pcm.chunks(3_200) {
                        engine.mic_pcm(&weft_core::audio::pcm_to_bytes(chunk));
                    }
                    engine.stop();
                    if self.audio_retention
                        != weft_core::settings::AudioRetention::DeleteAfterTranscribe
                        && !imported_conv_id.is_empty()
                    {
                        let rec_dir = state::app_data_dir().join("recordings");
                        let _ = std::fs::create_dir_all(&rec_dir);
                        let wav_path = rec_dir.join(format!("{imported_conv_id}.wav"));
                        let pcm_bytes = weft_core::audio::pcm_to_bytes(&pcm);
                        if let Ok(data_len) = u32::try_from(pcm_bytes.len()) {
                            let mut wav = weft_core::audio::wav_header(data_len).to_vec();
                            wav.extend_from_slice(&pcm_bytes);
                            if std::fs::write(&wav_path, wav).is_ok() {
                                self.bind_retained_audio(&imported_conv_id, &wav_path, None);
                            }
                        }
                    }
                    self.refresh_data(cx);
                }
            }
            Err(err) => {
                self.status_toast = Some(match lang {
                    Lang::Ko => format!("파일 가져오기 실패: {err}"),
                    Lang::En => format!("File import failed: {err}"),
                });
            }
        }
        cx.notify();
    }

    fn export_backup_via_dialog(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang;
        let Some(engine) = &self.engine else {
            return;
        };
        let default_name = backup::file_name(now_ms());
        let Some(path) = choose_save_json(&default_name, self.lang) else {
            return;
        };
        let result = engine.with_store(|s| {
            backup::export(s, now_ms()).map_err(|e| {
                weft_core::store::StoreError::Json(serde_json::Error::io(std::io::Error::other(
                    e.to_string(),
                )))
            })
        });
        match result.and_then(|json| {
            std::fs::write(&path, json)
                .map_err(|e| weft_core::store::StoreError::Json(serde_json::Error::io(e)))
        }) {
            Ok(()) => {
                self.status_toast = Some(match lang {
                    Lang::Ko => format!("백업 저장됨: {}", path.display()),
                    Lang::En => format!("Backup saved: {}", path.display()),
                })
            }
            Err(err) => {
                self.status_toast = Some(match lang {
                    Lang::Ko => format!("백업 실패: {err}"),
                    Lang::En => format!("Backup failed: {err}"),
                })
            }
        }
        cx.notify();
    }

    fn import_backup_via_dialog(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang;
        let Some(engine) = &self.engine else {
            return;
        };
        let Some(path) = choose_open_json(self.lang) else {
            return;
        };
        let Ok(json) = std::fs::read_to_string(&path) else {
            self.status_toast = Some(
                i18n::tr(
                    lang,
                    "백업 파일을 읽을 수 없습니다",
                    "Could not read backup file",
                )
                .into(),
            );
            cx.notify();
            return;
        };
        let res = engine.with_store(|s| {
            backup::import(s, &json, ImportMode::Merge).map_err(|e| {
                weft_core::store::StoreError::Json(serde_json::Error::io(std::io::Error::other(
                    e.to_string(),
                )))
            })
        });
        match res {
            Ok(report) => {
                self.refresh_data(cx);
                self.status_toast = Some(match lang {
                    Lang::Ko => format!(
                        "가져오기 완료: 추가 {}건, 갱신 {}건, 건너뜀 {}건",
                        report.inserted, report.updated, report.skipped
                    ),
                    Lang::En => format!(
                        "Import complete: {} added, {} updated, {} skipped",
                        report.inserted, report.updated, report.skipped
                    ),
                });
            }
            Err(err) => {
                self.status_toast = Some(match lang {
                    Lang::Ko => format!("가져오기 실패: {err}"),
                    Lang::En => format!("Import failed: {err}"),
                })
            }
        }
        cx.notify();
    }

    fn copy_live_transcript(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang;
        if self.live_segments.is_empty() && self.live_partial.trim().is_empty() {
            self.status_toast = Some(
                i18n::tr(
                    lang,
                    "복사할 실시간 전사가 없습니다",
                    "No live transcript to copy",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let origin_ms = if self.active_recording_started_at_ms > 0 {
            self.active_recording_started_at_ms
        } else {
            self.live_segments
                .first()
                .and_then(|s| s.start_at)
                .unwrap_or(0)
        };
        let mut lines = Vec::new();
        if origin_ms > 0 {
            let started = format_datetime(origin_ms, local_tz_offset_minutes(origin_ms));
            lines.push(match lang {
                Lang::Ko => format!("실시간 전사 ({started})"),
                Lang::En => format!("Live Transcript ({started})"),
            });
        }
        for seg in &self.live_segments {
            let seg_abs_ms = seg.start_at.or_else(|| {
                (origin_ms > 0).then(|| {
                    origin_ms.saturating_add((seg.start.max(0.0) * 1_000.0).round() as i64)
                })
            });
            let ts = match seg_abs_ms {
                Some(abs_ms) if origin_ms > 0 => format_segment_timestamp(
                    abs_ms,
                    abs_ms.saturating_sub(origin_ms),
                    local_tz_offset_minutes(abs_ms),
                ),
                Some(abs_ms) => format_time_hms(abs_ms, local_tz_offset_minutes(abs_ms)),
                None => format_relative_offset((seg.start.max(0.0) * 1_000.0).round() as i64),
            };
            lines.push(format!("[{ts}] {}", seg.text));
        }
        if !self.live_partial.trim().is_empty() {
            lines.push(self.live_partial.trim().to_owned());
        }
        cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
        self.status_toast =
            Some(i18n::tr(lang, "실시간 전사를 복사했습니다", "Copied live transcript").into());
        cx.notify();
    }

    fn copy_selected_transcript(&mut self, preset: CopyPreset, cx: &mut Context<Self>) {
        let lang = self.lang;
        let Some(conv) = &self.selected_conversation else {
            self.status_toast =
                Some(i18n::tr(lang, "선택된 대화가 없습니다", "No conversation selected").into());
            cx.notify();
            return;
        };
        let text = if let Some(engine) = &self.engine {
            engine
                .format_transcript_for_copy(
                    &conv.id,
                    preset,
                    CopyOptions {
                        merge_consecutive_speaker: true,
                        use_corrected_text: true,
                        korean: self.lang == Lang::Ko,
                    },
                    local_tz_offset_minutes(conv.created_at),
                )
                .unwrap_or_default()
        } else {
            String::new()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.status_toast =
            Some(i18n::tr(lang, "전체 대화를 복사했습니다", "Copied full transcript").into());
        cx.notify();
    }

    fn widget_snapshot(&self) -> WidgetSnapshot {
        let queue = self
            .engine
            .as_ref()
            .and_then(|e| e.queue_progress().ok())
            .map(|qp| QueueCounts::from_progress(&qp))
            .unwrap_or_else(|| {
                let held = self.jobs.iter().filter(|j| j.held).count() as u32;
                let queued = self.jobs.len().saturating_sub(held as usize) as u32;
                QueueCounts {
                    active: 0,
                    queued,
                    held,
                    progress_pct: None,
                    eta_seconds: None,
                }
            });
        WidgetSnapshot::from_state(
            self.recording,
            self.paused,
            self.metrics.recorded_ms / 1_000,
            self.egress_policy,
            prefs::resolve_widget_snapshot_source(
                self.recording,
                self.capture_mode,
                &self.widget_input_source,
            ),
            self.lang,
            queue,
        )
    }

    fn refresh_localized_ui(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang;
        menus::install_menus(cx, lang);
        self.sync_widget_snapshot();
        let updates: &[(&Entity<TextInput>, &str)] = &[
            (
                &self.search_input,
                i18n::tr(lang, "대화 검색… (⌘F)", "Search conversations… (⌘F)"),
            ),
            (
                &self.conv_search_input,
                i18n::tr(lang, "대화 내 검색… (⌘F)", "Find in conversation… (⌘F)"),
            ),
            (
                &self.marker_input,
                i18n::tr(lang, "북마크/메모 내용…", "Bookmark or note text…"),
            ),
            (
                &self.speaker_input,
                i18n::tr(lang, "화자 1 새 이름…", "New name for Speaker 1…"),
            ),
            (
                &self.segment_edit_input,
                i18n::tr(lang, "구간 전사 텍스트 편집…", "Edit segment transcript…"),
            ),
            (
                &self.conv_edit_title_input,
                i18n::tr(lang, "대화 제목 입력…", "Enter conversation title…"),
            ),
            (
                &self.conv_edit_summary_input,
                i18n::tr(lang, "대화 요약 입력 (선택)…", "Enter summary (optional)…"),
            ),
            (
                &self.memory_input,
                i18n::tr(lang, "새 메모리 내용…", "New memory content…"),
            ),
            (
                &self.memory_edit_input,
                i18n::tr(lang, "메모리 내용 편집…", "Edit memory content…"),
            ),
            (
                &self.task_input,
                i18n::tr(lang, "새 할 일 제목…", "New task title…"),
            ),
            (
                &self.task_edit_title_input,
                i18n::tr(lang, "할 일 제목 편집…", "Edit task title…"),
            ),
            (
                &self.task_edit_due_input,
                i18n::tr(
                    lang,
                    "기한 (YYYY-MM-DD 또는 YYYY-MM-DD HH:MM, 비우면 없음)",
                    "Due (YYYY-MM-DD or YYYY-MM-DD HH:MM, empty for none)",
                ),
            ),
            (
                &self.chat_input,
                i18n::tr(lang, "기록에 관해 질문하기…", "Ask about your recordings…"),
            ),
            (
                &self.server_name_input,
                i18n::tr(
                    lang,
                    "표시 이름 (선택, 예: 집 서버)",
                    "Display name (optional, e.g., Home Server)",
                ),
            ),
            (
                &self.server_token_input,
                i18n::tr(
                    lang,
                    "서버 토큰 (Keychain 저장)",
                    "Server token (stored in Keychain)",
                ),
            ),
            (
                &self.server_edit_name_input,
                i18n::tr(
                    lang,
                    "표시 이름 (비어 있으면 호스트/ID 표시)",
                    "Display name (defaults to host/ID)",
                ),
            ),
            (
                &self.server_edit_token_input,
                i18n::tr(
                    lang,
                    "새 서버 토큰 (교체 시 입력, Keychain 저장)",
                    "New server token (to replace, stored in Keychain)",
                ),
            ),
            (
                &self.key_gemini_input,
                i18n::tr(
                    lang,
                    "Gemini API 키 (Keychain 저장)",
                    "Gemini API key (stored in Keychain)",
                ),
            ),
            (
                &self.key_deepgram_input,
                i18n::tr(
                    lang,
                    "Deepgram API 키 (Keychain 저장)",
                    "Deepgram API key (stored in Keychain)",
                ),
            ),
            (
                &self.key_openai_input,
                i18n::tr(
                    lang,
                    "OpenAI API 키 (Keychain 저장)",
                    "OpenAI API key (stored in Keychain)",
                ),
            ),
            (
                &self.key_anthropic_input,
                i18n::tr(
                    lang,
                    "Anthropic API 키 (Keychain 저장)",
                    "Anthropic API key (stored in Keychain)",
                ),
            ),
            (
                &self.key_custom_llm_input,
                i18n::tr(
                    lang,
                    "Custom API 키 (선택, Keychain 저장)",
                    "Custom API key (optional, stored in Keychain)",
                ),
            ),
            (
                &self.cloud_stt_gemini_model_input,
                i18n::tr(
                    lang,
                    "모델명 (비어 있으면 기본값)",
                    "Model name (blank for default)",
                ),
            ),
            (
                &self.cloud_stt_deepgram_model_input,
                i18n::tr(
                    lang,
                    "모델명 (비어 있으면 기본값)",
                    "Model name (blank for default)",
                ),
            ),
            (
                &self.cloud_llm_gemini_model_input,
                i18n::tr(
                    lang,
                    "모델명 (비어 있으면 기본값)",
                    "Model name (blank for default)",
                ),
            ),
            (
                &self.cloud_llm_openai_model_input,
                i18n::tr(
                    lang,
                    "모델명 (비어 있으면 기본값)",
                    "Model name (blank for default)",
                ),
            ),
            (
                &self.cloud_llm_anthropic_model_input,
                i18n::tr(
                    lang,
                    "모델명 (비어 있으면 기본값)",
                    "Model name (blank for default)",
                ),
            ),
            (
                &self.custom_llm_url_input,
                i18n::tr(
                    lang,
                    "Custom OpenAI 호환 URL",
                    "Custom OpenAI-compatible URL",
                ),
            ),
            (
                &self.custom_llm_model_input,
                i18n::tr(lang, "Custom 모델명", "Custom model name"),
            ),
            (
                &self.acp_custom_command_input,
                i18n::tr(
                    lang,
                    "실행 파일 경로 (예: /usr/local/bin/my-acp)",
                    "Executable path (e.g., /usr/local/bin/my-acp)",
                ),
            ),
            (
                &self.acp_custom_args_input,
                i18n::tr(
                    lang,
                    "인자 (예: acp --stdio, 셸 미사용)",
                    "Arguments (e.g., acp --stdio, no shell)",
                ),
            ),
            (
                &self.custom_header_name_input,
                i18n::tr(
                    lang,
                    "헤더 이름 (예: x-opencode-session)",
                    "Header name (e.g., x-opencode-session)",
                ),
            ),
            (
                &self.custom_header_value_input,
                i18n::tr(
                    lang,
                    "헤더 값 (예: weft-{{session_id}})",
                    "Header value (e.g., weft-{{session_id}})",
                ),
            ),
            (
                &self.term_input,
                i18n::tr(lang, "용어/고유명사 추가…", "Add term / proper noun…"),
            ),
            (
                &self.repl_from_input,
                i18n::tr(
                    lang,
                    "교정 전 표현 (예: 위프트)",
                    "Original text (e.g., Wift)",
                ),
            ),
            (
                &self.repl_to_input,
                i18n::tr(lang, "교정 후 표현 (예: Weft)", "Replacement (e.g., Weft)"),
            ),
            (
                &self.model_search_input,
                i18n::tr(
                    lang,
                    "언어 이름·코드 검색 (예: 한국어, en, ar)…",
                    "Search language name or code (e.g., Korean, en, ar)…",
                ),
            ),
            (
                &self.qwen_hotwords_input,
                i18n::tr(
                    lang,
                    "용어 힌트 (쉼표 구분, 예: Weft, Omi)…",
                    "Hotwords (comma-separated, e.g., Weft, Omi)…",
                ),
            ),
            (
                &self.speaker_profile_name_input,
                i18n::tr(
                    lang,
                    "등록할 화자 이름 (예: 홍길동)…",
                    "Speaker name to register (e.g., Alex Kim)…",
                ),
            ),
        ];
        for (input, placeholder) in updates {
            let text = placeholder.to_owned();
            input.update(cx, |ti, cx| ti.set_placeholder(text, cx));
        }
    }

    fn sync_widget_snapshot(&self) {
        let snap = self.widget_snapshot();
        let path = widget_state_path(&state::app_data_dir());
        let _ = write_widget_snapshot(&path, &snap);
        if let Some(item) = &self.status_item {
            let selected_source = if self.recording {
                self.capture_mode
            } else {
                self.effective_widget_input_source()
            };
            item.update(
                self.lang,
                self.recording,
                self.paused,
                self.metrics.recorded_ms / 1_000,
                selected_source,
            );
        }
    }

    fn policy_label(&self) -> &'static str {
        let k = match self.egress_policy {
            EgressPolicy::Standard => Key::PolicyStandard,
            EgressPolicy::PrivateOnly => Key::PolicyPrivateOnly,
            EgressPolicy::DeviceOnly => Key::PolicyDeviceOnly,
        };
        t(self.lang, k)
    }

    fn select_input_device(&mut self, uid: String, cx: &mut Context<Self>) {
        let lang = self.lang;
        let display_name = self
            .input_devices
            .iter()
            .find(|d| d.uid == uid)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| uid.clone());
        self.selected_device_uid = Some(uid.clone());
        if let Some(engine) = &self.engine {
            let _ = engine.with_store(|s| {
                s.put(prefs::KEY_SELECTED_MIC_UID, &uid)?;
                s.put(prefs::KEY_SELECTED_MIC_NAME, &display_name)
            });
        }
        self.status_toast = Some(match lang {
            Lang::Ko => format!("입력 장치 선택됨: {display_name}"),
            Lang::En => format!("Input device selected: {display_name}"),
        });
        cx.notify();
    }

    fn refresh_input_devices(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang;
        let prev_uid = self.selected_device_uid.clone();
        let prev_name = prev_uid
            .as_deref()
            .and_then(|u| self.input_devices.iter().find(|d| d.uid == u))
            .map(|d| d.name.clone());
        self.input_devices = list_cpal_input_devices();
        let saved_uid = prev_uid.or_else(|| {
            self.engine.as_ref().and_then(|e| {
                e.with_store(|s| s.get::<String>(prefs::KEY_SELECTED_MIC_UID))
                    .ok()
                    .flatten()
            })
        });
        let saved_name = prev_name.or_else(|| {
            self.engine.as_ref().and_then(|e| {
                e.with_store(|s| s.get::<String>(prefs::KEY_SELECTED_MIC_NAME))
                    .ok()
                    .flatten()
            })
        });
        let resolved = prefs::resolve_input_device(
            &self.input_devices,
            saved_uid.as_deref(),
            saved_name.as_deref(),
        );
        self.selected_device_uid = resolved.selected_uid;
        self.status_toast = Some(if let Some(missing) = resolved.fell_back_from {
            let fallback_name = resolved.selected_name.unwrap_or_else(|| {
                i18n::tr(lang, "시스템 기본 입력", "System Default Input").into()
            });
            match lang {
                Lang::Ko => format!(
                    "입력 장치({missing})가 사라져 기본 장치({fallback_name})로 전환했습니다"
                ),
                Lang::En => {
                    format!("Input device ({missing}) disconnected; switched to {fallback_name}")
                }
            }
        } else {
            match lang {
                Lang::Ko => format!(
                    "입력 장치 {}개를 다시 조회했습니다",
                    self.input_devices.len()
                ),
                Lang::En => format!("Refreshed {} input device(s)", self.input_devices.len()),
            }
        });
        cx.notify();
    }

    fn start_pack_download(
        &mut self,
        spec: &'static crate::platform::model_download::ModelPackSpec,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        if self.downloading_pack.is_some() {
            return;
        }
        let root = state::shared_models_dir();
        let eng = self.engine.clone();
        let tx = self.download_tx.clone();
        let policy = self.egress_policy;
        let pack_id = spec.id.to_owned();
        self.downloading_pack = Some(pack_id.clone());
        self.status_toast = Some(if policy == EgressPolicy::DeviceOnly {
            match lang {
                Lang::Ko => format!(
                    "{} 다운로드 시작 (음성 전송 없이 공개 모델만 SHA-256 검증)…",
                    spec.id
                ),
                Lang::En => format!(
                    "Downloading {} (public model only, SHA-256 verified, no audio sent)…",
                    spec.id
                ),
            }
        } else {
            match lang {
                Lang::Ko => format!("{} 다운로드 시작 (SHA-256 검증)…", spec.id),
                Lang::En => format!("Downloading {} (SHA-256 verified)…", spec.id),
            }
        });
        std::thread::spawn(move || {
            // 사용자 명시 클릭 시 DeviceOnly 모드에서도 공개 오픈웨이트 모델 다운로드를 허용한다.
            let res = download_pack_verified(spec, &root, policy, true);
            if res.is_ok()
                && let Some(e) = eng
            {
                e.set_tinyasr_dir(Some(root));
                if let Ok(mut s) = e.settings()
                    && s.on_device_stt_model.trim().is_empty()
                {
                    s.on_device_stt_model = weft_core::backend::tinyasr::MODEL_ID.to_owned();
                    let _ = e.save_settings(&s);
                }
            }
            let _ = tx.send((pack_id, res));
        });
        cx.notify();
    }

    fn start_offline_model_download(
        &mut self,
        spec: &'static OfflineModelSpec,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        if self.downloading_pack.is_some() {
            return;
        }
        let root = state::shared_models_dir();
        let tx = self.download_tx.clone();
        let policy = self.egress_policy;
        let pack_id = spec.id.to_owned();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new((0u64, spec.total_bytes())));
        self.download_cancel = cancel.clone();
        self.download_progress = progress.clone();
        self.confirm_offline_download = None;
        self.downloading_pack = Some(pack_id.clone());
        let size_text = format_gb(spec.total_bytes());
        self.status_toast = Some(if policy == EgressPolicy::DeviceOnly {
            match lang {
                Lang::Ko => format!(
                    "{} ({size_text}) 다운로드 시작 (음성 전송 없이 공개 모델만 SHA-256 검증)…",
                    spec.localized_label(lang)
                ),
                Lang::En => format!(
                    "Downloading {} ({size_text}, public model only, SHA-256 verified, no audio sent)…",
                    spec.localized_label(lang)
                ),
            }
        } else {
            match lang {
                Lang::Ko => format!(
                    "{} ({size_text}) 다운로드 시작 (이어받기 · SHA-256 검증)…",
                    spec.localized_label(lang)
                ),
                Lang::En => format!(
                    "Downloading {} ({size_text}, resumable, SHA-256 verified)…",
                    spec.localized_label(lang)
                ),
            }
        });
        std::thread::spawn(move || {
            let res = download_offline_model_verified(
                spec,
                &root,
                policy,
                true,
                &cancel,
                Some(&progress),
            );
            let _ = tx.send((pack_id, res));
        });
        cx.notify();
    }

    fn delete_offline_model_pack(
        &mut self,
        spec: &'static OfflineModelSpec,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let root = state::shared_models_dir();
        match delete_offline_model(&root, spec) {
            Ok(_) => {
                self.status_toast = Some(match lang {
                    Lang::Ko => format!("공용 저장소에서 {} 삭제됨", spec.localized_label(lang)),
                    Lang::En => format!("Removed {} from shared store", spec.localized_label(lang)),
                });
            }
            Err(err) => {
                self.status_toast = Some(match lang {
                    Lang::Ko => format!("모델 삭제 실패: {err}"),
                    Lang::En => format!("Failed to delete model: {err}"),
                });
            }
        }
        cx.notify();
    }

    fn save_on_device_stt_model(&mut self, model_id: &str, cx: &mut Context<Self>) {
        let model_id = model_id.trim().to_owned();
        if model_id.is_empty() {
            return;
        }
        self.on_device_stt_model = model_id.clone();
        if let Some(engine) = &self.engine
            && let Ok(mut s) = engine.settings()
        {
            s.on_device_stt_model = model_id.clone();
            let _ = engine.save_settings(&s);
        }
        let label = prefs::on_device_stt_model_label(&model_id, self.lang);
        let readiness = self.on_device_stt_readiness();
        self.status_toast = Some(if readiness.is_ready() {
            match self.lang {
                Lang::Ko => format!("온디바이스 전사 모델: {label}"),
                Lang::En => format!("On-device STT model: {label}"),
            }
        } else {
            let hint = on_device_readiness_hint(readiness, self.lang);
            match self.lang {
                Lang::Ko => format!("온디바이스 전사 모델: {label} ({hint})"),
                Lang::En => format!("On-device STT model: {label} ({hint})"),
            }
        });
        cx.notify();
    }

    fn save_on_device_llm_model(&mut self, model_id: &str, cx: &mut Context<Self>) {
        let model_id = model_id.trim().to_owned();
        self.on_device_llm_model = model_id.clone();
        if let Some(engine) = &self.engine
            && let Ok(mut s) = engine.settings()
        {
            s.on_device_llm_model = model_id.clone();
            let _ = engine.save_settings(&s);
        }
        let label = prefs::on_device_llm_model_label(&model_id, self.lang);
        let readiness = self.on_device_llm_readiness();
        self.status_toast = Some(if model_id.is_empty() || readiness.is_ready() {
            match self.lang {
                Lang::Ko => format!("온디바이스 요약 모델: {label}"),
                Lang::En => format!("On-device LLM model: {label}"),
            }
        } else {
            let hint = on_device_readiness_hint(readiness, self.lang);
            match self.lang {
                Lang::Ko => format!("온디바이스 요약 모델: {label} ({hint})"),
                Lang::En => format!("On-device LLM model: {label} ({hint})"),
            }
        });
        cx.notify();
    }

    fn start_llama_runtime_download(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang;
        if self.downloading_pack.is_some() {
            return;
        }
        let app_data = state::app_data_dir();
        let tx = self.download_tx.clone();
        let policy = self.egress_policy;
        let pack_id = LLAMA_RUNTIME_ID.to_owned();
        let total = LLAMA_RUNTIME_MACOS_ARM64.size;
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new((0u64, total)));
        self.download_cancel = cancel.clone();
        self.download_progress = progress.clone();
        self.downloading_pack = Some(pack_id.clone());
        let size_text = format!("{:.1} MB", total as f64 / 1e6);
        self.status_toast = Some(if policy == EgressPolicy::DeviceOnly {
            match lang {
                Lang::Ko => format!(
                    "llama.cpp b13678 런타임 ({size_text}) 다운로드 시작 (음성 전송 없이 공개 런타임만 SHA-256 검증)…"
                ),
                Lang::En => format!(
                    "Downloading llama.cpp b13678 runtime ({size_text}, public runtime only, SHA-256 verified, no audio sent)…"
                ),
            }
        } else {
            match lang {
                Lang::Ko => format!(
                    "llama.cpp b13678 런타임 ({size_text}) 다운로드 시작 (이어받기 · SHA-256 검증)…"
                ),
                Lang::En => format!(
                    "Downloading llama.cpp b13678 runtime ({size_text}, resumable, SHA-256 verified)…"
                ),
            }
        });
        std::thread::spawn(move || {
            let res =
                download_llama_runtime_verified(&app_data, policy, true, &cancel, Some(&progress))
                    .map(|_| ());
            let _ = tx.send((pack_id, res));
        });
        cx.notify();
    }

    fn start_sherpa_runtime_download(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang;
        if self.downloading_pack.is_some() {
            return;
        }
        let app_data = state::app_data_dir();
        let tx = self.download_tx.clone();
        let policy = self.egress_policy;
        let pack_id = SHERPA_RUNTIME_ID.to_owned();
        let total = SHERPA_RUNTIME_MACOS_ARM64.size;
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new((0u64, total)));
        self.download_cancel = cancel.clone();
        self.download_progress = progress.clone();
        self.downloading_pack = Some(pack_id.clone());
        let size_text = format!("{:.1} MB", total as f64 / 1e6);
        self.status_toast = Some(if policy == EgressPolicy::DeviceOnly {
            match lang {
                Lang::Ko => format!(
                    "sherpa-onnx v2.0.4 런타임 ({size_text}) 다운로드 시작 (음성 전송 없이 공개 런타임만 SHA-256 검증)…"
                ),
                Lang::En => format!(
                    "Downloading sherpa-onnx v2.0.4 runtime ({size_text}, public runtime only, SHA-256 verified, no audio sent)…"
                ),
            }
        } else {
            match lang {
                Lang::Ko => format!(
                    "sherpa-onnx v2.0.4 런타임 ({size_text}) 다운로드 시작 (이어받기 · SHA-256 검증)…"
                ),
                Lang::En => format!(
                    "Downloading sherpa-onnx v2.0.4 runtime ({size_text}, resumable, SHA-256 verified)…"
                ),
            }
        });
        std::thread::spawn(move || {
            let res =
                download_sherpa_runtime_verified(&app_data, policy, true, &cancel, Some(&progress))
                    .map(|_| ());
            let _ = tx.send((pack_id, res));
        });
        cx.notify();
    }

    fn refresh_local_runtimes(&mut self, cx: &mut Context<Self>) {
        self.local_runtimes = detect_local_runtimes();
        self.whisper_cli_path = whisper_cli_path();
        self.status_toast = Some(
            i18n::tr(
                self.lang,
                "로컬 추론 런타임 상태를 새로고침했습니다.",
                "Refreshed local inference runtime status.",
            )
            .into(),
        );
        cx.notify();
    }

    fn on_device_stt_readiness(&self) -> state::OnDeviceReadiness {
        let root = state::shared_models_dir();
        state::on_device_stt_readiness(
            &self.on_device_stt_model,
            &root,
            self.local_runtimes.llama_server.is_some(),
            self.whisper_cli_path.is_some(),
            self.local_runtimes.sherpa_runtime.is_some(),
        )
    }

    fn on_device_llm_readiness(&self) -> state::OnDeviceReadiness {
        let root = state::shared_models_dir();
        state::on_device_llm_readiness(
            &self.on_device_llm_model,
            &root,
            self.local_runtimes.llama_server.is_some(),
        )
    }

    fn has_any_on_device_stt_model(&self) -> bool {
        self.on_device_stt_readiness().is_ready()
    }

    fn model_family_expanded(&self, key: &'static str, default_open: bool) -> bool {
        self.toggled_model_cards
            .get(key)
            .copied()
            .unwrap_or(default_open)
    }

    fn render_thread_selector(
        &self,
        current: u8,
        lang: Lang,
        p: Palette,
        on_select: impl Fn(&mut Self, u8, &mut Context<Self>) + 'static + Clone,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut track = ui::components::segmented_track(p).flex_wrap();
        for n in prefs::TINYASR_THREAD_OPTIONS {
            let label = if n == 0 {
                i18n::tr(lang, "자동(0)", "Auto(0)").to_owned()
            } else {
                n.to_string()
            };
            let cb = on_select.clone();
            track = track.child(ui::components::segmented_item(
                label,
                None,
                current == n,
                p,
                cx.listener(move |this, _, _, cx| cb(this, n, cx)),
            ));
        }
        track
    }

    fn render_lang_selector(
        &self,
        options: &[&'static str],
        current: &str,
        lang: Lang,
        p: Palette,
        on_select: impl Fn(&mut Self, &'static str, &mut Context<Self>) + 'static + Clone,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut track = ui::components::segmented_track(p).flex_wrap();
        for &code in options {
            let label = if code == "yue" {
                i18n::tr(lang, "광둥어", "Cantonese")
            } else {
                speech_language_label(code, lang)
            };
            let active = current.trim() == code;
            let cb = on_select.clone();
            track = track.child(ui::components::segmented_item(
                label,
                None,
                active,
                p,
                cx.listener(move |this, _, _, cx| cb(this, code, cx)),
            ));
        }
        track
    }

    #[allow(clippy::too_many_arguments)]
    fn render_offline_model_row(
        &self,
        spec: &'static OfflineModelSpec,
        models_root: &std::path::Path,
        llama_present: bool,
        whisper_present: bool,
        sherpa_present: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.lang;
        let installed = offline_model_installed(models_root, spec);
        let partial = offline_model_partial(models_root, spec);
        let is_downloading = self.downloading_pack.as_deref() == Some(spec.id);
        let is_confirming = self.confirm_offline_download == Some(spec.id);
        let total_bytes = spec.total_bytes();
        let size_text = format_gb(total_bytes);
        let needs_confirm = total_bytes >= 2_000_000_000 && !partial;
        let dl_progress = self.download_progress.lock().ok().map(|g| *g);
        let (done_bytes, dl_total) = dl_progress.unwrap_or((0, total_bytes));
        let pct_u8 = (done_bytes.min(dl_total) * 100)
            .checked_div(dl_total)
            .unwrap_or(0) as u8;
        let pct_f = if dl_total > 0 {
            (done_bytes as f32 / dl_total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let desc: String = if is_downloading {
            match lang {
                Lang::Ko => format!(
                    "다운로드 중: {} / {} ({pct_u8}%) · 완료 시 SHA-256 검증",
                    format_gb(done_bytes),
                    format_gb(dl_total.max(total_bytes)),
                ),
                Lang::En => format!(
                    "Downloading: {} / {} ({pct_u8}%) · SHA-256 verified on completion",
                    format_gb(done_bytes),
                    format_gb(dl_total.max(total_bytes)),
                ),
            }
        } else if is_confirming {
            match lang {
                Lang::Ko => format!(
                    "대용량 모델({size_text})입니다. 디스크 여유 공간을 확인하고 내려받을까요?"
                ),
                Lang::En => {
                    format!("Large download ({size_text}). Check available disk space and proceed?")
                }
            }
        } else if installed {
            offline_model_installed_desc(spec.id, llama_present, sherpa_present, lang).into()
        } else if partial {
            i18n::tr(
                lang,
                "일부 파일만 설치됨 · 이어받기를 눌러 나머지 파일을 검증 후 받으세요.",
                "Partially installed · Click Resume to fetch and verify remaining files.",
            )
            .into()
        } else {
            spec.localized_description(lang).into()
        };

        let is_selected = match spec.role {
            OfflineRole::Stt => {
                prefs::is_on_device_stt_selected(&self.on_device_stt_model, spec.id)
            }
            OfflineRole::Llm => {
                prefs::is_on_device_llm_selected(&self.on_device_llm_model, spec.id)
            }
            OfflineRole::Diarization => match spec.id {
                DIAR_PYANNOTE_SEG_MODEL_ID => self.diarization_enabled,
                DIAR_CAMPPLUS_MODEL_ID => {
                    normalize_diarization_embedding(&self.diarization_embedding_model)
                        == DIARIZATION_EMBEDDING_CAMPPLUS
                }
                DIAR_TITANET_LARGE_MODEL_ID => {
                    normalize_diarization_embedding(&self.diarization_embedding_model)
                        == DIARIZATION_EMBEDDING_TITANET
                }
                _ => false,
            },
        };
        let spec_readiness = match spec.role {
            OfflineRole::Stt => state::on_device_stt_readiness(
                spec.id,
                models_root,
                llama_present,
                whisper_present,
                sherpa_present,
            ),
            OfflineRole::Llm => state::on_device_llm_readiness(spec.id, models_root, llama_present),
            OfflineRole::Diarization => {
                if !installed {
                    state::OnDeviceReadiness::ModelMissing
                } else if !sherpa_present {
                    state::OnDeviceReadiness::RuntimeMissing
                } else {
                    state::OnDeviceReadiness::Ready
                }
            }
        };

        let select_action =
            if spec.role == OfflineRole::Diarization && spec.id == DIAR_PYANNOTE_SEG_MODEL_ID {
                status_chip(
                    if self.diarization_enabled {
                        i18n::tr(lang, "자동 적용", "Auto Enabled")
                    } else {
                        i18n::tr(lang, "꺼짐", "Off")
                    },
                    if self.diarization_enabled && spec_readiness.is_ready() {
                        p.on_ok
                    } else {
                        p.muted
                    },
                    if self.diarization_enabled && spec_readiness.is_ready() {
                        p.ok
                    } else {
                        p.elevated
                    },
                )
                .into_any_element()
            } else if is_selected {
                selected_on_device_badge(spec_readiness, lang, p).into_any_element()
            } else {
                let role = spec.role;
                let model_id = spec.id;
                ui::components::soft_button(
                    i18n::tr(lang, "선택", "Select"),
                    Some("icons/check.svg"),
                    false,
                    p,
                    cx.listener(move |this, _, _, cx| match role {
                        OfflineRole::Stt => this.save_on_device_stt_model(model_id, cx),
                        OfflineRole::Llm => this.save_on_device_llm_model(model_id, cx),
                        OfflineRole::Diarization => {
                            let emb = if model_id == DIAR_TITANET_LARGE_MODEL_ID {
                                DIARIZATION_EMBEDDING_TITANET
                            } else {
                                DIARIZATION_EMBEDDING_CAMPPLUS
                            };
                            let toast = match this.lang {
                                Lang::Ko => format!("화자 구분 임베딩: {emb}"),
                                Lang::En => format!("Diarization embedding: {emb}"),
                            };
                            this.update_diarization_settings(
                                |s| s.diarization_embedding_model = emb.to_owned(),
                                toast,
                                cx,
                            );
                        }
                    }),
                )
                .into_any_element()
            };

        let control = if is_downloading {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(select_action)
                .child(ui::components::soft_button(
                    i18n::tr(lang, "취소", "Cancel"),
                    Some("icons/x.svg"),
                    true,
                    p,
                    cx.listener(|this, _, _, cx| {
                        this.download_cancel.store(true, Ordering::Relaxed);
                        this.status_toast = Some(
                            i18n::tr(
                                this.lang,
                                "다운로드 취소를 요청했습니다 (받은 부분은 이어받을 수 있습니다)",
                                "Cancellation requested (partial progress is kept for resume)",
                            )
                            .into(),
                        );
                        cx.notify();
                    }),
                ))
                .into_any_element()
        } else if is_confirming {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(ui::components::primary_button(
                    i18n::tr(lang, "확인", "Confirm"),
                    Some("icons/download.svg"),
                    p,
                    cx.listener(move |this, _, _, cx| {
                        this.start_offline_model_download(spec, cx);
                    }),
                ))
                .child(ui::components::soft_button(
                    i18n::tr(lang, "취소", "Cancel"),
                    None,
                    false,
                    p,
                    cx.listener(|this, _, _, cx| {
                        this.confirm_offline_download = None;
                        cx.notify();
                    }),
                ))
                .into_any_element()
        } else if installed {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(select_action)
                .child(status_chip(
                    i18n::tr(lang, "설치됨", "Installed"),
                    p.on_ok,
                    p.ok,
                ))
                .child(ui::components::soft_button(
                    i18n::tr(lang, "삭제", "Delete"),
                    Some("icons/trash.svg"),
                    true,
                    p,
                    cx.listener(move |this, _, _, cx| {
                        this.delete_offline_model_pack(spec, cx);
                    }),
                ))
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(select_action)
                .child(ui::components::soft_button(
                    if partial {
                        i18n::tr(lang, "이어받기", "Resume")
                    } else {
                        i18n::tr(lang, "설치", "Install")
                    },
                    Some("icons/download.svg"),
                    false,
                    p,
                    cx.listener(move |this, _, _, cx| {
                        if needs_confirm {
                            this.confirm_offline_download = Some(spec.id);
                            cx.notify();
                        } else {
                            this.start_offline_model_download(spec, cx);
                        }
                    }),
                ))
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(6.))
            .px(px(18.))
            .py(px(14.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .w_full()
                    .min_w_0()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text)
                            .child(spec.localized_label(lang)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(999.))
                            .bg(if spec.recommended {
                                p.accent_soft
                            } else {
                                p.elevated
                            })
                            .text_xs()
                            .text_color(if spec.recommended {
                                p.on_accent_soft
                            } else {
                                p.muted
                            })
                            .child(spec.localized_badge(lang)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(999.))
                            .bg(p.elevated)
                            .text_xs()
                            .text_color(p.subtle)
                            .child(size_text),
                    )
                    .when(spec.high_ram, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(999.))
                                .bg(p.elevated)
                                .text_xs()
                                .text_color(p.warn)
                                .child(match lang {
                                    Lang::Ko => format!("고메모리 주의 ({})", spec.ram_hint),
                                    Lang::En => format!("High RAM ({})", spec.ram_hint),
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .min_w_0()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.muted)
                            .child(desc),
                    )
                    .child(div().flex_shrink_0().child(control)),
            )
            .when(is_downloading, |d| {
                d.child(
                    div()
                        .w_full()
                        .h(px(4.))
                        .rounded(px(999.))
                        .bg(p.elevated)
                        .child(
                            div()
                                .h(px(4.))
                                .w(gpui::relative(pct_f))
                                .rounded(px(999.))
                                .bg(p.accent),
                        ),
                )
            })
    }

    fn render_family_header(
        &self,
        key: &'static str,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        expanded: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.lang;
        div()
            .flex()
            .items_center()
            .justify_between()
            .w_full()
            .min_w_0()
            .gap(px(12.))
            .px(px(18.))
            .py(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(div().text_sm().text_color(p.text).child(title.into()))
                    .child(div().text_xs().text_color(p.subtle).child(subtitle.into())),
            )
            .child(div().flex_shrink_0().child(ui::components::soft_button(
                if expanded {
                    i18n::tr(lang, "세부 설정 숨기기", "Hide Settings")
                } else {
                    i18n::tr(lang, "세부 설정", "Settings")
                },
                Some(if expanded {
                    "icons/arrow-up.svg"
                } else {
                    "icons/arrow-down.svg"
                }),
                false,
                p,
                cx.listener(move |this, _, _, cx| {
                    this.toggled_model_cards.insert(key, !expanded);
                    cx.notify();
                }),
            )))
    }

    fn render_models_tab(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let lang = self.lang;
        let models_root = state::shared_models_dir();
        let home_prefix = std::env::var("HOME").ok();
        let short_path = |path: &std::path::Path| {
            let s = path.display().to_string();
            if let Some(h) = &home_prefix
                && !h.is_empty()
                && let Some(rest) = s.strip_prefix(h.as_str())
                && (rest.is_empty() || rest.starts_with('/'))
            {
                return format!("~{rest}");
            }
            s
        };
        let llama_present = self.local_runtimes.llama_server.is_some();
        let whisper_present = self.whisper_cli_path.is_some();
        let sherpa_present = self.local_runtimes.sherpa_runtime.is_some();
        let stt_readiness = self.on_device_stt_readiness();
        let llm_readiness = self.on_device_llm_readiness();
        let diar_ready = crate::platform::diarizer::diarization_ready(
            &models_root,
            &self.diarization_embedding_model,
            sherpa_present,
        );

        let query = self.model_search_input.read(cx).value().trim().to_owned();
        let installed_lang_count = TINYASR_LANGUAGE_PACKS
            .iter()
            .filter(|s| pack_installed(&models_root, s))
            .count();
        let mut filtered_langs: Vec<_> = TINYASR_LANGUAGE_PACKS
            .iter()
            .filter(|s| s.matches_query(&query))
            .collect();
        filtered_langs.sort_by_key(|s| (!pack_installed(&models_root, s), !s.is_primary, s.key));

        let mut col = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(14.))
            .when(self.egress_policy == EgressPolicy::DeviceOnly, |d| {
                d.child(
                    div()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(10.))
                        .bg(p.accent_soft)
                        .text_xs()
                        .text_color(p.on_accent_soft)
                        .child(i18n::tr(
                            lang,
                            "기기 내 완결 모드: 음성·전사문 전송은 계속 차단되며, 공개 모델·런타임 파일만 사용자 요청 시 SHA-256 검증 후 내려받습니다.",
                            "Device Only mode: audio and transcript uploads remain blocked; only public model and runtime files are downloaded on request with SHA-256 verification.",
                        )),
                )
            })
            .child(div().text_xs().text_color(p.subtle).child(match lang {
                Lang::Ko => format!("공용 저장 위치: {}", short_path(&models_root)),
                Lang::En => format!("Shared store: {}", short_path(&models_root)),
            }))
            .child(
                ui::components::inset_group(p)
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "현재 선택 요약", "Active Selection"),
                        match lang {
                            Lang::Ko => format!(
                                "전사: {} ({}) · 추론: {} · 화자 구분: {}",
                                prefs::on_device_stt_model_label(&self.on_device_stt_model, lang),
                                on_device_readiness_hint(stt_readiness, lang),
                                on_device_llm_summary_text(
                                    &self.on_device_llm_model,
                                    llm_readiness,
                                    lang
                                ),
                                if !self.diarization_enabled {
                                    "꺼짐"
                                } else if diar_ready {
                                    "준비됨"
                                } else {
                                    "모델/런타임 필요"
                                },
                            ),
                            Lang::En => format!(
                                "STT: {} ({}) · LLM: {} · Diarization: {}",
                                prefs::on_device_stt_model_label(&self.on_device_stt_model, lang),
                                on_device_readiness_hint(stt_readiness, lang),
                                on_device_llm_summary_text(
                                    &self.on_device_llm_model,
                                    llm_readiness,
                                    lang
                                ),
                                if !self.diarization_enabled {
                                    "Off"
                                } else if diar_ready {
                                    "Ready"
                                } else {
                                    "Setup Needed"
                                },
                            ),
                        },
                        ui::components::soft_button(
                            i18n::tr(lang, "처리 구성으로 이동", "Open Processing"),
                            Some("icons/sliders-horizontal.svg"),
                            false,
                            p,
                            cx.listener(|this, _, _, cx| {
                                this.settings_tab = SettingsTab::Processing;
                                cx.notify();
                            }),
                        ),
                        p,
                    )),
            )
            .child(
                div().flex().items_center().justify_between().w_full().min_w_0().child(
                    {
                        let mut track = ui::components::segmented_track(p).flex_wrap();
                        for filter in prefs::ModelFilter::ALL {
                            track = track.child(ui::components::segmented_item(
                                filter.label(lang),
                                None,
                                self.models_filter == filter,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    this.models_filter = filter;
                                    cx.notify();
                                }),
                            ));
                        }
                        track
                    },
                ),
            );

        // --- 그룹 1: 전사 모델 (STT) ------------------------------------------
        if self.models_filter.shows_stt() {
            col = col.child(ui::components::section_label(
                i18n::tr(lang, "전사 모델 (STT)", "Transcription Models (STT)"),
                p,
            ));

            // 1) TinyASR 카드 (언어팩·스레드·언어 고정을 TinyASR 카드 하위로 귀속)
            let tinyasr_selected = prefs::is_on_device_stt_selected(
                &self.on_device_stt_model,
                weft_core::backend::tinyasr::MODEL_ID,
            );
            let tinyasr_readiness = state::on_device_stt_readiness(
                weft_core::backend::tinyasr::MODEL_ID,
                &models_root,
                llama_present,
                whisper_present,
                sherpa_present,
            );
            let tinyasr_open = self.model_family_expanded("tinyasr", tinyasr_selected);
            let mut tinyasr_card = ui::components::inset_group(p)
                .child(ui::components::setting_row(
                    i18n::tr(lang, "TinyASR (내장 실시간)", "TinyASR (Built-in Live)"),
                    if tinyasr_readiness.is_ready() {
                        match lang {
                            Lang::Ko => format!(
                                "설치된 언어팩 {installed_lang_count}개 · 초경량 실시간 전사 준비됨"
                            ),
                            Lang::En => format!(
                                "{installed_lang_count} language pack(s) installed · Ready for lightweight live STT"
                            ),
                        }
                    } else {
                        match lang {
                            Lang::Ko => format!(
                                "설치된 언어팩 {installed_lang_count}개 · 세부 설정에서 보조 모델과 언어팩을 설치하세요"
                            ),
                            Lang::En => format!(
                                "{installed_lang_count} language pack(s) installed · Open settings to install helpers and language packs"
                            ),
                        }
                    },
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(if tinyasr_selected {
                            selected_on_device_badge(tinyasr_readiness, lang, p).into_any_element()
                        } else {
                            ui::components::soft_button(
                                i18n::tr(lang, "선택", "Select"),
                                Some("icons/check.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    this.save_on_device_stt_model(
                                        weft_core::backend::tinyasr::MODEL_ID,
                                        cx,
                                    );
                                }),
                            )
                            .into_any_element()
                        })
                        .child(ui::components::soft_button(
                            if tinyasr_open {
                                i18n::tr(lang, "숨기기", "Hide")
                            } else {
                                i18n::tr(lang, "세부 설정", "Settings")
                            },
                            Some(if tinyasr_open {
                                "icons/arrow-up.svg"
                            } else {
                                "icons/arrow-down.svg"
                            }),
                            false,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                this.toggled_model_cards.insert("tinyasr", !tinyasr_open);
                                cx.notify();
                            }),
                        )),
                    p,
                ));
            if tinyasr_open {
                let tiny_lang = self.model_options.tinyasr.language.clone();
                let tiny_threads = self.model_options.tinyasr.threads;
                tinyasr_card = tinyasr_card
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "스레드 수", "Thread Count"),
                        i18n::tr(
                            lang,
                            "TinyASR 추론에 사용할 CPU 스레드 수입니다(0=자동).",
                            "CPU threads for TinyASR inference (0 = Auto).",
                        ),
                        self.render_thread_selector(
                            tiny_threads,
                            lang,
                            p,
                            |this, n, cx| this.save_tinyasr_threads(n, cx),
                            cx,
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "언어 고정", "Language Pin"),
                        i18n::tr(
                            lang,
                            "TinyASR 전용 언어 고정(비우면 자동 감지).",
                            "Pin language for TinyASR (leave Auto to detect).",
                        ),
                        self.render_lang_selector(
                            &prefs::MODEL_LANGUAGE_OPTIONS,
                            &tiny_lang,
                            lang,
                            p,
                            |this, code, cx| {
                                let label = speech_language_label(code, this.lang);
                                let toast = match this.lang {
                                    Lang::Ko => format!("TinyASR 언어: {label}"),
                                    Lang::En => format!("TinyASR language: {label}"),
                                };
                                this.update_model_options(
                                    |o| o.tinyasr.language = code.to_owned(),
                                    toast,
                                    cx,
                                );
                            },
                            cx,
                        ),
                        p,
                    ));
                for spec in TINYASR_HELPER_PACKS.iter() {
                    let installed = pack_installed(&models_root, spec);
                    let is_downloading = self.downloading_pack.as_deref() == Some(spec.id);
                    tinyasr_card = tinyasr_card.child(ui::components::hairline(p)).child(
                        ui::components::setting_row(
                            spec.localized_label(lang),
                            if is_downloading {
                                i18n::tr(
                                    lang,
                                    "SHA-256 검증하며 내려받는 중…",
                                    "Downloading with SHA-256 verification…",
                                )
                            } else if installed {
                                i18n::tr(lang, "설치됨", "Installed")
                            } else {
                                spec.localized_description(lang)
                            },
                            ui::components::soft_button(
                                if is_downloading {
                                    i18n::tr(lang, "받는 중…", "Downloading…")
                                } else if installed {
                                    i18n::tr(lang, "재설치", "Reinstall")
                                } else {
                                    i18n::tr(lang, "설치", "Install")
                                },
                                Some(if installed && !is_downloading {
                                    "icons/refresh-cw.svg"
                                } else {
                                    "icons/download.svg"
                                }),
                                false,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    this.start_pack_download(spec, cx);
                                }),
                            ),
                            p,
                        ),
                    );
                }
                tinyasr_card = tinyasr_card.child(ui::components::hairline(p)).child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.))
                        .px(px(18.))
                        .py(px(12.))
                        .child(div().text_xs().text_color(p.subtle).child(match lang {
                            Lang::Ko => format!(
                                "언어팩 ({installed_lang_count} / {}개 설치됨)",
                                TINYASR_LANGUAGE_PACKS.len()
                            ),
                            Lang::En => format!(
                                "Language Packs ({installed_lang_count} / {} installed)",
                                TINYASR_LANGUAGE_PACKS.len()
                            ),
                        }))
                        .child(self.model_search_input.clone()),
                );
                if filtered_langs.is_empty() {
                    tinyasr_card = tinyasr_card.child(ui::components::empty_state(
                        "icons/search.svg",
                        i18n::tr(
                            lang,
                            "일치하는 언어팩이 없습니다",
                            "No matching language packs",
                        ),
                        i18n::tr(
                            lang,
                            "다른 언어 이름이나 ISO 코드(예: ko, en, de, fr, ar)로 검색해 보세요.",
                            "Try another language name or ISO code (e.g., ko, en, de, fr, ar).",
                        ),
                        p,
                    ));
                } else {
                    for spec in filtered_langs.into_iter() {
                        let installed = pack_installed(&models_root, spec);
                        let is_downloading = self.downloading_pack.as_deref() == Some(spec.id);
                        tinyasr_card = tinyasr_card.child(ui::components::hairline(p)).child(
                            ui::components::setting_row(
                                spec.localized_label(lang),
                                if is_downloading {
                                    i18n::tr(
                                        lang,
                                        "SHA-256 검증하며 내려받는 중…",
                                        "Downloading with SHA-256 verification…",
                                    )
                                } else if installed {
                                    i18n::tr(
                                        lang,
                                        "설치됨 · 기기 안에서 바로 사용 가능",
                                        "Installed · Ready for offline use",
                                    )
                                } else {
                                    spec.localized_description(lang)
                                },
                                ui::components::soft_button(
                                    if is_downloading {
                                        i18n::tr(lang, "받는 중…", "Downloading…")
                                    } else if installed {
                                        i18n::tr(lang, "재설치", "Reinstall")
                                    } else {
                                        i18n::tr(lang, "설치", "Install")
                                    },
                                    Some(if installed && !is_downloading {
                                        "icons/refresh-cw.svg"
                                    } else {
                                        "icons/download.svg"
                                    }),
                                    false,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        this.start_pack_download(spec, cx);
                                    }),
                                ),
                                p,
                            ),
                        );
                    }
                }
            }
            col = col.child(tinyasr_card);

            // 2) SenseVoice Small 카드
            let sv_selected =
                prefs::is_on_device_stt_selected(&self.on_device_stt_model, SENSEVOICE_MODEL_ID);
            let sv_open = self.model_family_expanded("sensevoice", sv_selected);
            let mut sv_card = ui::components::inset_group(p).child(self.render_family_header(
                "sensevoice",
                "SenseVoice Small",
                i18n::tr(
                    lang,
                    "한·영·일·중·광둥어 자동 감지 고속 전사 · SenseVoice-Large 공식 가중치 미공개",
                    "Fast ko/en/ja/zh/yue auto-detect STT · SenseVoice-Large official weights unreleased",
                ),
                sv_open,
                p,
                cx,
            ));
            if let Some(spec) = find_offline_model(SENSEVOICE_MODEL_ID) {
                sv_card = sv_card.child(ui::components::hairline(p)).child(
                    self.render_offline_model_row(
                        spec,
                        &models_root,
                        llama_present,
                        whisper_present,
                        sherpa_present,
                        p,
                        cx,
                    ),
                );
            }
            if sv_open {
                let sv_lang = self.model_options.sense_voice.language.clone();
                let sv_itn = self.model_options.sense_voice.use_itn;
                let sv_threads = self.model_options.sense_voice.threads;
                sv_card = sv_card
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "언어", "Language"),
                        i18n::tr(
                            lang,
                            "SenseVoice 인식 언어(자동 권장).",
                            "Recognition language (Auto recommended).",
                        ),
                        self.render_lang_selector(
                            &prefs::SENSEVOICE_LANGUAGE_OPTIONS,
                            &sv_lang,
                            lang,
                            p,
                            |this, code, cx| {
                                let toast = match this.lang {
                                    Lang::Ko => format!(
                                        "SenseVoice 언어: {}",
                                        speech_language_label(code, this.lang)
                                    ),
                                    Lang::En => format!(
                                        "SenseVoice language: {}",
                                        speech_language_label(code, this.lang)
                                    ),
                                };
                                this.update_model_options(
                                    |o| o.sense_voice.language = code.to_owned(),
                                    toast,
                                    cx,
                                );
                            },
                            cx,
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(
                            lang,
                            "역텍스트 정규화 (ITN)",
                            "Inverse Text Normalization (ITN)",
                        ),
                        i18n::tr(
                            lang,
                            "숫자·구두점을 표기형으로 자동 변환합니다.",
                            "Automatically formats spoken numbers and punctuation.",
                        ),
                        ui::components::toggle_switch(
                            sv_itn,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                let next = !sv_itn;
                                let toast = i18n::tr(
                                    this.lang,
                                    "SenseVoice ITN 설정 저장됨",
                                    "Saved SenseVoice ITN setting",
                                )
                                .to_owned();
                                this.update_model_options(
                                    |o| o.sense_voice.use_itn = next,
                                    toast,
                                    cx,
                                );
                            }),
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "스레드 수", "Thread Count"),
                        i18n::tr(
                            lang,
                            "추론에 사용할 CPU 스레드 수(0=자동).",
                            "CPU threads for inference (0 = Auto).",
                        ),
                        self.render_thread_selector(
                            sv_threads,
                            lang,
                            p,
                            |this, n, cx| {
                                let toast = match this.lang {
                                    Lang::Ko => format!("SenseVoice 스레드: {n}"),
                                    Lang::En => format!("SenseVoice threads: {n}"),
                                };
                                this.update_model_options(|o| o.sense_voice.threads = n, toast, cx);
                            },
                            cx,
                        ),
                        p,
                    ));
            }
            col = col.child(sv_card);

            // 3) Cohere Transcribe 카드 (2B GGUF + Nano ONNX)
            let cohere_selected =
                prefs::is_on_device_stt_selected(&self.on_device_stt_model, COHERE_STT_MODEL_ID)
                    || prefs::is_on_device_stt_selected(
                        &self.on_device_stt_model,
                        COHERE_NANO_MODEL_ID,
                    );
            let cohere_open = self.model_family_expanded("cohere", cohere_selected);
            let mut cohere_card = ui::components::inset_group(p).child(self.render_family_header(
                "cohere",
                "Cohere Transcribe",
                i18n::tr(
                    lang,
                    "한국어·한영 혼용 고정확도 2B(llama-server) 및 경량 Nano(sherpa-onnx)",
                    "High-accuracy 2B (llama-server) and compact Nano (sherpa-onnx)",
                ),
                cohere_open,
                p,
                cx,
            ));
            for id in [COHERE_STT_MODEL_ID, COHERE_NANO_MODEL_ID] {
                if let Some(spec) = find_offline_model(id) {
                    cohere_card = cohere_card.child(ui::components::hairline(p)).child(
                        self.render_offline_model_row(
                            spec,
                            &models_root,
                            llama_present,
                            whisper_present,
                            sherpa_present,
                            p,
                            cx,
                        ),
                    );
                }
            }
            if cohere_open {
                let coh_lang = self.model_options.cohere.language.clone();
                let coh_punct = self.model_options.cohere.use_punct;
                let coh_itn = self.model_options.cohere.use_itn;
                let coh_threads = self.model_options.cohere.threads;
                cohere_card = cohere_card
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "언어", "Language"),
                        i18n::tr(
                            lang,
                            "Nano 모델은 명시 언어를 권장합니다(미지정 시 영어 폴백).",
                            "Explicit language is recommended for Nano (falls back to English).",
                        ),
                        self.render_lang_selector(
                            &prefs::MODEL_LANGUAGE_OPTIONS,
                            &coh_lang,
                            lang,
                            p,
                            |this, code, cx| {
                                let toast = match this.lang {
                                    Lang::Ko => format!(
                                        "Cohere 언어: {}",
                                        speech_language_label(code, this.lang)
                                    ),
                                    Lang::En => format!(
                                        "Cohere language: {}",
                                        speech_language_label(code, this.lang)
                                    ),
                                };
                                this.update_model_options(
                                    |o| o.cohere.language = code.to_owned(),
                                    toast,
                                    cx,
                                );
                            },
                            cx,
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "자동 구두점", "Punctuation"),
                        i18n::tr(
                            lang,
                            "전사문에 쉼표·마침표를 자동 삽입합니다.",
                            "Automatically inserts punctuation in transcripts.",
                        ),
                        ui::components::toggle_switch(
                            coh_punct,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                let next = !coh_punct;
                                let toast = i18n::tr(
                                    this.lang,
                                    "Cohere 구두점 설정 저장됨",
                                    "Saved Cohere punctuation setting",
                                )
                                .to_owned();
                                this.update_model_options(|o| o.cohere.use_punct = next, toast, cx);
                            }),
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(
                            lang,
                            "역텍스트 정규화 (ITN)",
                            "Inverse Text Normalization (ITN)",
                        ),
                        i18n::tr(
                            lang,
                            "숫자·단위를 표기형으로 변환합니다.",
                            "Converts spoken numbers and units to written form.",
                        ),
                        ui::components::toggle_switch(
                            coh_itn,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                let next = !coh_itn;
                                let toast = i18n::tr(
                                    this.lang,
                                    "Cohere ITN 설정 저장됨",
                                    "Saved Cohere ITN setting",
                                )
                                .to_owned();
                                this.update_model_options(|o| o.cohere.use_itn = next, toast, cx);
                            }),
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "스레드 수", "Thread Count"),
                        i18n::tr(
                            lang,
                            "추론에 사용할 CPU 스레드 수(0=자동).",
                            "CPU threads for inference (0 = Auto).",
                        ),
                        self.render_thread_selector(
                            coh_threads,
                            lang,
                            p,
                            |this, n, cx| {
                                let toast = match this.lang {
                                    Lang::Ko => format!("Cohere 스레드: {n}"),
                                    Lang::En => format!("Cohere threads: {n}"),
                                };
                                this.update_model_options(|o| o.cohere.threads = n, toast, cx);
                            },
                            cx,
                        ),
                        p,
                    ));
            }
            col = col.child(cohere_card);

            // 4) Qwen3-ASR 카드 (0.6B ONNX + 1.7B GGUF)
            let qwen_selected = prefs::is_on_device_stt_selected(
                &self.on_device_stt_model,
                QWEN3_ASR_0_6B_MODEL_ID,
            ) || prefs::is_on_device_stt_selected(
                &self.on_device_stt_model,
                QWEN3_ASR_1_7B_MODEL_ID,
            );
            let qwen_open = self.model_family_expanded("qwen_asr", qwen_selected);
            let mut qwen_card = ui::components::inset_group(p).child(self.render_family_header(
                "qwen_asr",
                "Qwen3-ASR",
                i18n::tr(
                    lang,
                    "VAD 청킹 기반 시뮬레이션 스트리밍 · 고메모리 사용량 주의",
                    "Simulated streaming via VAD chunking · High RAM usage notice",
                ),
                qwen_open,
                p,
                cx,
            ));
            for id in [QWEN3_ASR_0_6B_MODEL_ID, QWEN3_ASR_1_7B_MODEL_ID] {
                if let Some(spec) = find_offline_model(id) {
                    qwen_card = qwen_card.child(ui::components::hairline(p)).child(
                        self.render_offline_model_row(
                            spec,
                            &models_root,
                            llama_present,
                            whisper_present,
                            sherpa_present,
                            p,
                            cx,
                        ),
                    );
                }
            }
            if qwen_open {
                let qw_lang = self.model_options.qwen_asr.language.clone();
                let qw_chunk = clamp_qwen_chunk_seconds(self.model_options.qwen_asr.chunk_seconds);
                let qw_threads = self.model_options.qwen_asr.threads;
                qwen_card = qwen_card
                    .child(ui::components::hairline(p))
                    .child(
                        div()
                            .px(px(18.))
                            .py(px(10.))
                            .bg(p.elevated)
                            .text_xs()
                            .text_color(p.warn)
                            .child(i18n::tr(
                                lang,
                                "주의: Qwen3-ASR는 공식 스트리밍 가중치가 없어 VAD 청크 단위로 처리하며, 메모리를 많이 사용합니다(0.6B ~1.9 GB / 1.7B ~3.2 GB).",
                                "Note: Qwen3-ASR uses VAD chunking (no official streaming weights) and consumes high RAM (0.6B ~1.9 GB / 1.7B ~3.2 GB).",
                            )),
                    )
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "언어", "Language"),
                        i18n::tr(lang, "전사 대상 언어(비우면 전역 설정).", "Target language (Auto uses global setting)."),
                        self.render_lang_selector(
                            &prefs::MODEL_LANGUAGE_OPTIONS,
                            &qw_lang,
                            lang,
                            p,
                            |this, code, cx| {
                                let toast = match this.lang {
                                    Lang::Ko => format!("Qwen3-ASR 언어: {}", speech_language_label(code, this.lang)),
                                    Lang::En => format!("Qwen3-ASR language: {}", speech_language_label(code, this.lang)),
                                };
                                this.update_model_options(|o| o.qwen_asr.language = code.to_owned(), toast, cx);
                            },
                            cx,
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "청크 최대 길이", "Max Chunk Length"),
                        i18n::tr(lang, "VAD로 자를 발화 청크 상한(초).", "Maximum VAD speech chunk duration (seconds)."),
                        {
                            let mut track = ui::components::segmented_track(p).flex_wrap();
                            for secs in prefs::QWEN_CHUNK_SECONDS_OPTIONS {
                                track = track.child(ui::components::segmented_item(
                                    format!("{secs}s"),
                                    None,
                                    qw_chunk == secs,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let toast = match this.lang {
                                            Lang::Ko => format!("Qwen3-ASR 청크: {secs}초"),
                                            Lang::En => format!("Qwen3-ASR chunk: {secs}s"),
                                        };
                                        this.update_model_options(|o| o.qwen_asr.chunk_seconds = secs, toast, cx);
                                    }),
                                ));
                            }
                            track
                        },
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "용어 힌트 (Hotwords)", "Hotwords"),
                        i18n::tr(lang, "고유명사·전문 용어를 쉼표로 구분해 전달합니다.", "Comma-separated proper nouns or domain terms."),
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .w(px(280.))
                            .child(div().flex_1().min_w_0().child(self.qwen_hotwords_input.clone()))
                            .child(ui::components::soft_button(
                                i18n::tr(lang, "저장", "Save"),
                                None,
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    let val = this.qwen_hotwords_input.read(cx).value().trim().to_owned();
                                    let toast = i18n::tr(this.lang, "Qwen3-ASR 용어 힌트 저장됨", "Saved Qwen3-ASR hotwords").to_owned();
                                    this.update_model_options(|o| o.qwen_asr.hotwords = val, toast, cx);
                                }),
                            )),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "스레드 수", "Thread Count"),
                        i18n::tr(lang, "추론에 사용할 CPU 스레드 수(0=자동).", "CPU threads for inference (0 = Auto)."),
                        self.render_thread_selector(
                            qw_threads,
                            lang,
                            p,
                            |this, n, cx| {
                                let toast = match this.lang {
                                    Lang::Ko => format!("Qwen3-ASR 스레드: {n}"),
                                    Lang::En => format!("Qwen3-ASR threads: {n}"),
                                };
                                this.update_model_options(|o| o.qwen_asr.threads = n, toast, cx);
                            },
                            cx,
                        ),
                        p,
                    ));
            }
            col = col.child(qwen_card);

            // 5) Whisper 카드 (small Q8 + large-v3-turbo Q8)
            let wh_selected =
                prefs::is_on_device_stt_selected(&self.on_device_stt_model, WHISPER_SMALL_MODEL_ID)
                    || prefs::is_on_device_stt_selected(
                        &self.on_device_stt_model,
                        WHISPER_TURBO_MODEL_ID,
                    );
            let wh_open = self.model_family_expanded("whisper", wh_selected);
            let mut wh_card = ui::components::inset_group(p).child(self.render_family_header(
                "whisper",
                "Whisper",
                i18n::tr(
                    lang,
                    "whisper-cli 외부 실행 기반 경량 small 및 large-v3-turbo (Metal 가속)",
                    "whisper-cli powered small and large-v3-turbo (Metal accelerated)",
                ),
                wh_open,
                p,
                cx,
            ));
            for id in [WHISPER_SMALL_MODEL_ID, WHISPER_TURBO_MODEL_ID] {
                if let Some(spec) = find_offline_model(id) {
                    wh_card = wh_card.child(ui::components::hairline(p)).child(
                        self.render_offline_model_row(
                            spec,
                            &models_root,
                            llama_present,
                            whisper_present,
                            sherpa_present,
                            p,
                            cx,
                        ),
                    );
                }
            }
            if wh_open {
                let wh_lang = self.model_options.whisper.language.clone();
                let wh_threads = self.model_options.whisper.threads;
                wh_card = wh_card
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "언어", "Language"),
                        i18n::tr(
                            lang,
                            "Whisper 인식 언어(비우면 자동 감지).",
                            "Whisper language (Auto detects speech).",
                        ),
                        self.render_lang_selector(
                            &prefs::MODEL_LANGUAGE_OPTIONS,
                            &wh_lang,
                            lang,
                            p,
                            |this, code, cx| {
                                let toast = match this.lang {
                                    Lang::Ko => format!(
                                        "Whisper 언어: {}",
                                        speech_language_label(code, this.lang)
                                    ),
                                    Lang::En => format!(
                                        "Whisper language: {}",
                                        speech_language_label(code, this.lang)
                                    ),
                                };
                                this.update_model_options(
                                    |o| o.whisper.language = code.to_owned(),
                                    toast,
                                    cx,
                                );
                            },
                            cx,
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "스레드 수", "Thread Count"),
                        i18n::tr(
                            lang,
                            "whisper-cli CPU 스레드 수(0=자동).",
                            "CPU threads for whisper-cli (0 = Auto).",
                        ),
                        self.render_thread_selector(
                            wh_threads,
                            lang,
                            p,
                            |this, n, cx| {
                                let toast = match this.lang {
                                    Lang::Ko => format!("Whisper 스레드: {n}"),
                                    Lang::En => format!("Whisper threads: {n}"),
                                };
                                this.update_model_options(|o| o.whisper.threads = n, toast, cx);
                            },
                            cx,
                        ),
                        p,
                    ));
            }
            col = col.child(wh_card);

            // 6) Nemotron 3.5 Streaming 카드
            let nem_latency = normalize_nemotron_latency_ms(self.model_options.nemotron.latency_ms);
            let active_nem_id = nemotron_model_id_for_latency(nem_latency);
            let nem_selected = prefs::is_nemotron_model_id(&self.on_device_stt_model);
            let nem_open = self.model_family_expanded("nemotron", nem_selected);
            let mut nem_card = ui::components::inset_group(p).child(self.render_family_header(
                "nemotron",
                "Nemotron 3.5 Streaming",
                i18n::tr(
                    lang,
                    "저지연 스트리밍 청크 전사 (160/320/560/1120ms · sherpa-onnx)",
                    "Low-latency streaming chunk STT (160/320/560/1120ms · sherpa-onnx)",
                ),
                nem_open,
                p,
                cx,
            ));
            if let Some(spec) = find_offline_model(active_nem_id) {
                nem_card = nem_card.child(ui::components::hairline(p)).child(
                    self.render_offline_model_row(
                        spec,
                        &models_root,
                        llama_present,
                        whisper_present,
                        sherpa_present,
                        p,
                        cx,
                    ),
                );
            }
            if nem_open {
                let nem_threads = self.model_options.nemotron.threads;
                nem_card = nem_card
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "지연 청크 (ms)", "Latency Chunk (ms)"),
                        i18n::tr(
                            lang,
                            "낮을수록 반응이 빠르고 높을수록 정확도와 처리량이 올라갑니다.",
                            "Lower responds faster; higher improves accuracy and throughput.",
                        ),
                        {
                            let mut track = ui::components::segmented_track(p).flex_wrap();
                            for ms in prefs::NEMOTRON_LATENCY_OPTIONS {
                                track = track.child(ui::components::segmented_item(
                                    format!("{ms}ms"),
                                    None,
                                    nem_latency == ms,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let target_id = nemotron_model_id_for_latency(ms);
                                        let toast = match this.lang {
                                            Lang::Ko => format!("Nemotron 청크: {ms}ms"),
                                            Lang::En => format!("Nemotron chunk: {ms}ms"),
                                        };
                                        this.update_model_options(
                                            |o| o.nemotron.latency_ms = ms,
                                            toast,
                                            cx,
                                        );
                                        if prefs::is_nemotron_model_id(&this.on_device_stt_model) {
                                            this.save_on_device_stt_model(target_id, cx);
                                        }
                                    }),
                                ));
                            }
                            track
                        },
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "스레드 수", "Thread Count"),
                        i18n::tr(
                            lang,
                            "추론에 사용할 CPU 스레드 수(0=자동).",
                            "CPU threads for inference (0 = Auto).",
                        ),
                        self.render_thread_selector(
                            nem_threads,
                            lang,
                            p,
                            |this, n, cx| {
                                let toast = match this.lang {
                                    Lang::Ko => format!("Nemotron 스레드: {n}"),
                                    Lang::En => format!("Nemotron threads: {n}"),
                                };
                                this.update_model_options(|o| o.nemotron.threads = n, toast, cx);
                            },
                            cx,
                        ),
                        p,
                    ));
            }
            col = col.child(nem_card);
        }

        // --- 그룹 2: 추론 · 번역 모델 (LLM) -----------------------------------
        if self.models_filter.shows_llm() {
            col = col.child(ui::components::section_label(
                i18n::tr(
                    lang,
                    "추론 · 번역 모델 (LLM)",
                    "Reasoning & Translation Models (LLM)",
                ),
                p,
            ));
            let llm_open =
                self.model_family_expanded("llm", !self.on_device_llm_model.trim().is_empty());
            let mut llm_card = ui::components::inset_group(p).child(self.render_family_header(
                "llm",
                i18n::tr(
                    lang,
                    "로컬 LLM 공통 설정 (Gemma · Qwen · Hy-MT)",
                    "Shared Local LLM Options (Gemma · Qwen · Hy-MT)",
                ),
                i18n::tr(
                    lang,
                    "llama-server 단일 감독기로 메모리를 보호하며 STT와 순차 전환됩니다.",
                    "Managed by a single llama-server supervisor switching sequentially with STT.",
                ),
                llm_open,
                p,
                cx,
            ));
            if llm_open {
                let llm_threads = self.model_options.llm.threads;
                let llm_no_think = self.model_options.llm.disable_thinking;
                let llm_gpu = self.model_options.llm.use_gpu;
                let llm_ctx = clamp_llm_context_size(self.model_options.llm.context_size);
                llm_card = llm_card
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "사고 모드 끄기", "Disable Thinking Mode"),
                        i18n::tr(
                            lang,
                            "요약·JSON 추출 속도 향상을 위해 불필요한 사고 토큰을 끕니다.",
                            "Passes --reasoning off to speed up summaries and JSON output.",
                        ),
                        ui::components::toggle_switch(
                            llm_no_think,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                let next = !llm_no_think;
                                let toast = i18n::tr(
                                    this.lang,
                                    "사고 모드 설정 저장됨",
                                    "Saved thinking mode setting",
                                )
                                .to_owned();
                                this.update_model_options(
                                    |o| o.llm.disable_thinking = next,
                                    toast,
                                    cx,
                                );
                            }),
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "GPU / Metal 가속", "GPU / Metal Acceleration"),
                        i18n::tr(
                            lang,
                            "끄면 CPU 전용(-ngl 0)으로 실행해 VRAM 부족을 회피합니다.",
                            "Disable to run CPU-only (-ngl 0) when memory is tight.",
                        ),
                        ui::components::toggle_switch(
                            llm_gpu,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                let next = !llm_gpu;
                                let toast = i18n::tr(
                                    this.lang,
                                    "GPU 가속 설정 저장됨",
                                    "Saved GPU acceleration setting",
                                )
                                .to_owned();
                                this.update_model_options(|o| o.llm.use_gpu = next, toast, cx);
                            }),
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "컨텍스트 길이", "Context Size"),
                        i18n::tr(
                            lang,
                            "긴 회의록 처리량과 메모리 점유율 사이의 균형을 조절합니다.",
                            "Balances long-transcript capacity against memory usage.",
                        ),
                        {
                            let mut track = ui::components::segmented_track(p).flex_wrap();
                            for ctx in prefs::LLM_CONTEXT_OPTIONS {
                                track = track.child(ui::components::segmented_item(
                                    format!("{}K", ctx / 1_024),
                                    None,
                                    llm_ctx == ctx,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let toast = match this.lang {
                                            Lang::Ko => format!("LLM 컨텍스트: {ctx}"),
                                            Lang::En => format!("LLM context: {ctx}"),
                                        };
                                        this.update_model_options(
                                            |o| o.llm.context_size = ctx,
                                            toast,
                                            cx,
                                        );
                                    }),
                                ));
                            }
                            track
                        },
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "스레드 수", "Thread Count"),
                        i18n::tr(
                            lang,
                            "llama-server CPU 스레드 수(0=자동).",
                            "CPU threads for llama-server (0 = Auto).",
                        ),
                        self.render_thread_selector(
                            llm_threads,
                            lang,
                            p,
                            |this, n, cx| {
                                let toast = match this.lang {
                                    Lang::Ko => format!("LLM 스레드: {n}"),
                                    Lang::En => format!("LLM threads: {n}"),
                                };
                                this.update_model_options(|o| o.llm.threads = n, toast, cx);
                            },
                            cx,
                        ),
                        p,
                    ));
            }
            for (family_label, family) in [
                ("Gemma 4", OfflineFamily::Gemma),
                ("Qwen3 / Qwen3.5", OfflineFamily::Qwen),
                ("Hy-MT3", OfflineFamily::HyMt),
            ] {
                llm_card = llm_card.child(ui::components::hairline(p)).child(
                    div()
                        .px(px(18.))
                        .pt(px(10.))
                        .pb(px(2.))
                        .text_xs()
                        .text_color(p.subtle)
                        .child(family_label),
                );
                for spec in HIGH_ACCURACY_OFFLINE_MODELS
                    .iter()
                    .filter(|m| m.role == OfflineRole::Llm && m.family == family)
                {
                    llm_card = llm_card.child(self.render_offline_model_row(
                        spec,
                        &models_root,
                        llama_present,
                        whisper_present,
                        sherpa_present,
                        p,
                        cx,
                    ));
                }
            }
            col = col.child(llm_card);
        }

        // --- 그룹 3: 공용 화자 구분 모델 (Diarization) ------------------------
        if self.models_filter.shows_diarization() {
            col = col.child(ui::components::section_label(
                i18n::tr(
                    lang,
                    "공용 화자 구분 모델 (Diarization)",
                    "Shared Speaker Diarization Models",
                ),
                p,
            ));
            let diar_emb = normalize_diarization_embedding(&self.diarization_embedding_model);
            let diar_th = clamp_diarization_threshold(self.diarization_threshold);
            let diar_max = clamp_diarization_max_speakers(self.diarization_max_speakers);
            let diar_threads = self.diarization_threads;
            let mut diar_card = ui::components::inset_group(p)
                .child(ui::components::setting_row(
                    i18n::tr(lang, "공용 화자 구분 자동 적용", "Auto Speaker Diarization"),
                    i18n::tr(
                        lang,
                        "자체 화자 분리가 없는 모든 온디바이스 STT 결과에 자동으로 화자 ID를 부여합니다(미설치 시 안전 건너뜀).",
                        "Automatically assigns speaker IDs for all on-device STT engines without native diarization (skips safely if missing).",
                    ),
                    ui::components::toggle_switch(
                        self.diarization_enabled,
                        p,
                        cx.listener(|this, _, _, cx| {
                            let next = !this.diarization_enabled;
                            let toast = if next {
                                i18n::tr(this.lang, "공용 화자 구분 켜짐", "Shared diarization enabled")
                            } else {
                                i18n::tr(this.lang, "공용 화자 구분 꺼짐", "Shared diarization disabled")
                            }
                            .to_owned();
                            this.update_diarization_settings(|s| s.diarization_enabled = next, toast, cx);
                        }),
                    ),
                    p,
                ))
                .child(ui::components::hairline(p))
                .child(ui::components::setting_row(
                    i18n::tr(lang, "화자 임베딩 모델", "Speaker Embedding"),
                    i18n::tr(lang, "경량 기본 CAM++ 또는 고정밀 대안 TitaNet Large 중 선택합니다.", "Choose lightweight default CAM++ or high-precision TitaNet Large."),
                    {
                        let mut track = ui::components::segmented_track(p);
                        for (val, label) in [
                            (DIARIZATION_EMBEDDING_CAMPPLUS, "CAM++"),
                            (DIARIZATION_EMBEDDING_TITANET, "TitaNet Large"),
                        ] {
                            track = track.child(ui::components::segmented_item(
                                label,
                                None,
                                diar_emb == val,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    let toast = match this.lang {
                                        Lang::Ko => format!("임베딩 모델: {label}"),
                                        Lang::En => format!("Embedding model: {label}"),
                                    };
                                    this.update_diarization_settings(
                                        |s| s.diarization_embedding_model = val.to_owned(),
                                        toast,
                                        cx,
                                    );
                                }),
                            ));
                        }
                        track
                    },
                    p,
                ))
                .child(ui::components::hairline(p))
                .child(ui::components::setting_row(
                    i18n::tr(lang, "클러스터링 임계값", "Clustering Threshold"),
                    i18n::tr(lang, "낮을수록 화자를 더 잘게 나누고, 높을수록 보수적으로 묶습니다.", "Lower splits more speakers; higher merges more conservatively."),
                    {
                        let mut track = ui::components::segmented_track(p).flex_wrap();
                        for th in prefs::DIARIZATION_THRESHOLD_OPTIONS {
                            let active = (diar_th - th).abs() < 0.025;
                            track = track.child(ui::components::segmented_item(
                                format!("{th:.2}"),
                                None,
                                active,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    let toast = match this.lang {
                                        Lang::Ko => format!("임계값: {th:.2}"),
                                        Lang::En => format!("Threshold: {th:.2}"),
                                    };
                                    this.update_diarization_settings(|s| s.diarization_threshold = th, toast, cx);
                                }),
                            ));
                        }
                        track
                    },
                    p,
                ))
                .child(ui::components::hairline(p))
                .child(ui::components::setting_row(
                    i18n::tr(lang, "최대 화자 수", "Max Speakers"),
                    i18n::tr(lang, "0이면 음성에서 자동으로 화자 수를 추정합니다.", "0 estimates speaker count automatically."),
                    {
                        let mut track = ui::components::segmented_track(p).flex_wrap();
                        for count in prefs::DIARIZATION_MAX_SPEAKER_OPTIONS {
                            let label = if count == 0 {
                                i18n::tr(lang, "자동(0)", "Auto(0)").to_owned()
                            } else {
                                count.to_string()
                            };
                            track = track.child(ui::components::segmented_item(
                                label,
                                None,
                                diar_max == count,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    let toast = match this.lang {
                                        Lang::Ko => format!("최대 화자 수: {count}"),
                                        Lang::En => format!("Max speakers: {count}"),
                                    };
                                    this.update_diarization_settings(|s| s.diarization_max_speakers = count, toast, cx);
                                }),
                            ));
                        }
                        track
                    },
                    p,
                ))
                .child(ui::components::hairline(p))
                .child(ui::components::setting_row(
                    i18n::tr(lang, "스레드 수", "Thread Count"),
                    i18n::tr(lang, "화자 분할·임베딩 CPU 스레드 수(0=자동).", "CPU threads for segmentation and embedding (0 = Auto)."),
                    self.render_thread_selector(
                        diar_threads,
                        lang,
                        p,
                        |this, n, cx| {
                            let toast = match this.lang {
                                Lang::Ko => format!("화자 구분 스레드: {n}"),
                                Lang::En => format!("Diarization threads: {n}"),
                            };
                            this.update_diarization_settings(|s| s.diarization_threads = n, toast, cx);
                        },
                        cx,
                    ),
                    p,
                ));
            for id in [
                DIAR_PYANNOTE_SEG_MODEL_ID,
                DIAR_CAMPPLUS_MODEL_ID,
                DIAR_TITANET_LARGE_MODEL_ID,
            ] {
                if let Some(spec) = find_offline_model(id) {
                    diar_card = diar_card.child(ui::components::hairline(p)).child(
                        self.render_offline_model_row(
                            spec,
                            &models_root,
                            llama_present,
                            whisper_present,
                            sherpa_present,
                            p,
                            cx,
                        ),
                    );
                }
            }
            col = col.child(diar_card);
        }

        // --- 로컬 추론 런타임 (항상 하단에 배치) -------------------------------
        let llama_status = self.local_runtimes.llama_server.as_deref().map(short_path);
        let sherpa_status = self
            .local_runtimes
            .sherpa_runtime
            .as_deref()
            .map(short_path);
        let whisper_status = self.whisper_cli_path.as_deref().map(short_path);
        let server_status = self.local_runtimes.weft_server.as_deref().map(short_path);
        let llama_downloading = self.downloading_pack.as_deref() == Some(LLAMA_RUNTIME_ID);
        let sherpa_downloading = self.downloading_pack.as_deref() == Some(SHERPA_RUNTIME_ID);
        let (dl_done, dl_total) = self
            .download_progress
            .lock()
            .ok()
            .map(|g| *g)
            .unwrap_or((0, 0));

        let runtime_card = ui::components::inset_group(p)
            .child(ui::components::setting_row(
                "llama.cpp b13678 (llama-server)",
                if llama_downloading {
                    let tot = dl_total.max(LLAMA_RUNTIME_MACOS_ARM64.size);
                    let pct = (dl_done.min(tot) * 100).checked_div(tot).unwrap_or(0);
                    match lang {
                        Lang::Ko => format!("다운로드 중 ({pct}%) · SHA-256 검증"),
                        Lang::En => format!("Downloading ({pct}%) · SHA-256 verified"),
                    }
                } else if let Some(path) = &llama_status {
                    match lang {
                        Lang::Ko => format!("감지됨: {path} (Cohere 2B · Qwen3-ASR 1.7B · LLM 3계열 공용)"),
                        Lang::En => format!("Detected: {path} (Cohere 2B / Qwen3-ASR 1.7B / LLM models)"),
                    }
                } else {
                    i18n::tr(
                        lang,
                        "미설치 · Cohere 2B, Qwen3-ASR 1.7B 및 LLM 모델 실행에 필요합니다 (17.9 MB).",
                        "Not installed · Required for Cohere 2B, Qwen3-ASR 1.7B, and LLM models (17.9 MB).",
                    )
                    .into()
                },
                if llama_downloading {
                    ui::components::soft_button(
                        i18n::tr(lang, "취소", "Cancel"),
                        Some("icons/x.svg"),
                        true,
                        p,
                        cx.listener(|this, _, _, cx| {
                            this.download_cancel.store(true, Ordering::Relaxed);
                            cx.notify();
                        }),
                    )
                    .into_any_element()
                } else if llama_status.is_some() {
                    ui::components::soft_button(
                        i18n::tr(lang, "새로고침", "Refresh"),
                        Some("icons/refresh-cw.svg"),
                        false,
                        p,
                        cx.listener(|this, _, _, cx| this.refresh_local_runtimes(cx)),
                    )
                    .into_any_element()
                } else {
                    ui::components::primary_button(
                        i18n::tr(lang, "런타임 설치", "Install Runtime"),
                        Some("icons/download.svg"),
                        p,
                        cx.listener(|this, _, _, cx| this.start_llama_runtime_download(cx)),
                    )
                    .into_any_element()
                },
                p,
            ))
            .child(ui::components::hairline(p))
            .child(ui::components::setting_row(
                "sherpa-onnx v2.0.4",
                if sherpa_downloading {
                    let tot = dl_total.max(SHERPA_RUNTIME_MACOS_ARM64.size);
                    let pct = (dl_done.min(tot) * 100).checked_div(tot).unwrap_or(0);
                    match lang {
                        Lang::Ko => format!("다운로드 중 ({pct}%) · SHA-256 검증"),
                        Lang::En => format!("Downloading ({pct}%) · SHA-256 verified"),
                    }
                } else if let Some(path) = &sherpa_status {
                    match lang {
                        Lang::Ko => format!("감지됨: {path} (SenseVoice · Nano · Qwen 0.6B · Nemotron · 화자 구분)"),
                        Lang::En => format!("Detected: {path} (SenseVoice / Nano / Qwen 0.6B / Nemotron / Diarization)"),
                    }
                } else {
                    i18n::tr(
                        lang,
                        "미설치 · SenseVoice, Cohere Nano, Qwen3-ASR 0.6B, Nemotron 및 화자 구분에 필요합니다 (30.1 MB).",
                        "Not installed · Required for SenseVoice, Cohere Nano, Qwen3-ASR 0.6B, Nemotron, and diarization (30.1 MB).",
                    )
                    .into()
                },
                if sherpa_downloading {
                    ui::components::soft_button(
                        i18n::tr(lang, "취소", "Cancel"),
                        Some("icons/x.svg"),
                        true,
                        p,
                        cx.listener(|this, _, _, cx| {
                            this.download_cancel.store(true, Ordering::Relaxed);
                            cx.notify();
                        }),
                    )
                    .into_any_element()
                } else if sherpa_status.is_some() {
                    ui::components::soft_button(
                        i18n::tr(lang, "새로고침", "Refresh"),
                        Some("icons/refresh-cw.svg"),
                        false,
                        p,
                        cx.listener(|this, _, _, cx| this.refresh_local_runtimes(cx)),
                    )
                    .into_any_element()
                } else {
                    ui::components::primary_button(
                        i18n::tr(lang, "런타임 설치", "Install Runtime"),
                        Some("icons/download.svg"),
                        p,
                        cx.listener(|this, _, _, cx| this.start_sherpa_runtime_download(cx)),
                    )
                    .into_any_element()
                },
                p,
            ))
            .child(ui::components::hairline(p))
            .child(ui::components::setting_row(
                "Whisper (whisper-cli)",
                if let Some(path) = &whisper_status {
                    match lang {
                        Lang::Ko => format!("감지됨: {path} (Whisper small / large-v3-turbo Q8)"),
                        Lang::En => format!("Detected: {path} (Whisper small / large-v3-turbo Q8)"),
                    }
                } else {
                    match lang {
                        Lang::Ko => format!(
                            "미설치 · 터미널에서 `{WHISPER_INSTALL_HINT}` 실행 후 새로고침하세요."
                        ),
                        Lang::En => format!(
                            "Not installed · Run `{WHISPER_INSTALL_HINT}` in Terminal, then click Refresh."
                        ),
                    }
                },
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(whisper_status.is_none(), |d| {
                        d.child(ui::components::soft_button(
                            i18n::tr(lang, "명령 복사", "Copy Command"),
                            Some("icons/copy.svg"),
                            false,
                            p,
                            cx.listener(|this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    WHISPER_INSTALL_HINT.to_owned(),
                                ));
                                this.status_toast = Some(match this.lang {
                                    Lang::Ko => format!("복사됨: {WHISPER_INSTALL_HINT}"),
                                    Lang::En => format!("Copied: {WHISPER_INSTALL_HINT}"),
                                });
                                cx.notify();
                            }),
                        ))
                    })
                    .child(ui::components::soft_button(
                        i18n::tr(lang, "새로고침", "Refresh"),
                        Some("icons/refresh-cw.svg"),
                        false,
                        p,
                        cx.listener(|this, _, _, cx| this.refresh_local_runtimes(cx)),
                    )),
                p,
            ))
            .child(ui::components::hairline(p))
            .child(ui::components::setting_row(
                "weft-server",
                if let Some(path) = &server_status {
                    match lang {
                        Lang::Ko => format!("감지됨: {path} (공용 모델 자동 공유)"),
                        Lang::En => format!("Detected: {path} (shares models automatically)"),
                    }
                } else {
                    i18n::tr(
                        lang,
                        "미감지 (선택 사항 · 설치 시 공용 모델 저장소를 공유합니다)",
                        "Not detected (optional · shares the model store when installed)",
                    )
                    .into()
                },
                status_chip(
                    if server_status.is_some() {
                        i18n::tr(lang, "감지됨", "Detected")
                    } else {
                        i18n::tr(lang, "미감지", "Not Detected")
                    },
                    if server_status.is_some() { p.on_ok } else { p.subtle },
                    if server_status.is_some() { p.ok } else { p.elevated },
                ),
                p,
            ));

        col.child(ui::components::section_label(
            i18n::tr(lang, "로컬 추론 런타임", "Local Inference Runtimes"),
            p,
        ))
        .child(runtime_card)
        .child(div().text_xs().text_color(p.subtle).child(i18n::tr(
            lang,
            "공용 모델 저장소는 환경 변수 WEFT_MODELS_DIR로 변경할 수 있으며, 기본 경로(~/.local/share/weft/models)는 Weft.app과 weft-server가 함께 공유합니다. 오픈소스 라이선스: SenseVoice(FunASR), Nemotron(OpenMDW-1.1), NeMo TitaNet(CC-BY-4.0).",
            "Override the shared model store with WEFT_MODELS_DIR; the default (~/.local/share/weft/models) is shared by Weft.app and weft-server. Licenses: SenseVoice (FunASR), Nemotron (OpenMDW-1.1), NeMo TitaNet (CC-BY-4.0).",
        )))
    }

    fn render_live(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let lang = self.lang;
        let tr = |k: Key| t(self.lang, k);
        let rt_text = match self.metrics.realtime_factor() {
            Some(rt) => format!("{rt:.1}× RT"),
            None => i18n::tr(lang, "측정 대기", "Awaiting data").into(),
        };
        let device_name = self
            .input_devices
            .iter()
            .find(|d| self.selected_device_uid.as_deref() == Some(d.uid.as_str()))
            .map(|d| d.name.clone())
            .unwrap_or_else(|| i18n::tr(lang, "시스템 기본 입력", "System Default Input").into());
        let tap_status = if process_tap_supported() {
            i18n::tr(
                lang,
                "시스템 소리 캡처 지원",
                "System audio capture supported",
            )
        } else {
            i18n::tr(lang, "macOS 14.4+ 필요", "Requires macOS 14.4+")
        };
        let target_pack_key = if !self.speech_language.trim().is_empty() {
            self.speech_language.trim()
        } else if lang == Lang::En {
            "en"
        } else {
            "ko"
        };
        let target_pack = TINYASR_LANGUAGE_PACKS
            .iter()
            .find(|pk| pk.key == target_pack_key)
            .or_else(|| TINYASR_LANGUAGE_PACKS.iter().find(|pk| pk.key == "en"));
        let target_pack_id = target_pack.map(|pk| pk.id).unwrap_or("tinyasr-en");
        let target_pack_label = target_pack
            .map(|pk| pk.localized_label(lang))
            .unwrap_or_else(|| i18n::tr(lang, "영어", "English"));
        let target_pack_size = target_pack_label
            .rsplit('·')
            .next()
            .map(str::trim)
            .filter(|s| s.contains("MiB") || s.contains("MB") || s.contains("GB"))
            .unwrap_or("35 MiB");
        let target_pack_file = target_pack.map(|pk| pk.final_file).unwrap_or("en.tzf");
        let stt_readiness = self.on_device_stt_readiness();
        let active_stt_label = prefs::on_device_stt_model_label(&self.on_device_stt_model, lang);
        let live_banner = live_on_device_banner_state(&self.on_device_stt_model, stt_readiness);
        let missing_model =
            self.stt_backend == Backend::OnDevice && !self.has_any_on_device_stt_model();
        let target_downloading = match live_banner {
            LiveOnDeviceBanner::TinyAsrModelMissing => {
                self.downloading_pack.as_deref() == Some(target_pack_id)
            }
            LiveOnDeviceBanner::CohereRuntimeMissing => {
                self.downloading_pack.as_deref() == Some(LLAMA_RUNTIME_ID)
            }
            LiveOnDeviceBanner::SherpaRuntimeMissing => {
                self.downloading_pack.as_deref() == Some(SHERPA_RUNTIME_ID)
            }
            _ => false,
        };
        let level_opt = self
            .live_audio_stats
            .lock()
            .ok()
            .and_then(|st| st.last_level);
        let (db, clipped) = level_opt
            .map(|l| (l.rms_dbfs, l.clipped))
            .unwrap_or((-96.0, false));
        let pct = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        let uses_mic = matches!(
            self.capture_mode,
            CaptureMode::MicOnly | CaptureMode::MicAndSystem
        );

        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(assets::icon("icons/mic.svg", 20., p.accent))
                    .child(div().text_xl().text_color(p.text).child(tr(Key::NavLive))),
            )
            .child({
                let mut track = ui::components::segmented_track(p).flex_wrap();
                track = track.child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.))
                        .text_xs()
                        .text_color(p.subtle)
                        .child(i18n::tr(lang, "Mac 오디오", "Mac Audio")),
                );
                for mode in [
                    CaptureMode::MicOnly,
                    CaptureMode::SystemOnly,
                    CaptureMode::MicAndSystem,
                ] {
                    let active = self.capture_mode == mode;
                    track = track.child(ui::components::segmented_item(
                        tr(source_label_key(mode)),
                        Some(source_icon(mode)),
                        active,
                        p,
                        cx.listener(move |this, _, _, cx| {
                            this.set_capture_mode(mode, cx);
                        }),
                    ));
                }
                track = track
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(1.))
                            .h(px(18.))
                            .mx(px(8.))
                            .bg(p.border),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.))
                            .text_xs()
                            .text_color(p.subtle)
                            .child(i18n::tr(lang, "외부 기기", "External")),
                    )
                    .child(ui::components::segmented_item(
                        tr(source_label_key(CaptureMode::OmiBle)),
                        Some(source_icon(CaptureMode::OmiBle)),
                        self.capture_mode == CaptureMode::OmiBle,
                        p,
                        cx.listener(move |this, _, _, cx| {
                            this.set_capture_mode(CaptureMode::OmiBle, cx);
                        }),
                    ));
                track
            })
            .when_some(self.recovered_wav_path.clone(), |d, rec_path| {
                let rec_del = rec_path.clone();
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .px(px(16.))
                        .py(px(12.))
                        .rounded(px(12.))
                        .bg(p.accent_soft)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text)
                                        .child(i18n::tr(lang, "이전 비정상 종료된 녹음을 복구했습니다", "Recovered an interrupted recording")),
                                )
                                .child(div().text_xs().text_color(p.muted).child(match lang { Lang::Ko => format!("파일: {} — 지금 바로 전사하거나 삭제할 수 있습니다.",
                                    rec_path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("recovered.wav")
                                ), Lang::En => format!("File: {} — you can transcribe it now or delete it.",
                                    rec_path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("recovered.wav")
                                ) })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .flex_shrink_0()
                                .child(ui::components::primary_button(
                                    i18n::tr(lang, "지금 전사하기", "Transcribe Now"),
                                    Some("icons/play.svg"),
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        match audio_import::decode_to_16k_mono_pcm(&rec_path) {
                                            Ok(pcm) => {
                                                if let Some(engine) = &this.engine {
                                                    let origin_ms = now_ms();
                                                    let _ = engine.start(Source::PhoneMic, None);
                                                    let cid = engine.snapshot().conversation_id;
                                                    for chunk in pcm.chunks(3_200) {
                                                        engine.mic_pcm(
                                                            &weft_core::audio::pcm_to_bytes(chunk),
                                                        );
                                                    }
                                                    engine.stop();
                                                    if this.audio_retention
                                                        != weft_core::settings::AudioRetention::DeleteAfterTranscribe
                                                    {
                                                        if !cid.is_empty() {
                                                            this.bind_retained_audio(
                                                                &cid, &rec_path, None,
                                                            );
                                                        } else {
                                                            let rec_dir = state::app_data_dir()
                                                                .join("recordings");
                                                            let pending_wav = rec_dir.join(
                                                                format!(".pending-{origin_ms}.wav"),
                                                            );
                                                            if std::fs::rename(
                                                                &rec_path,
                                                                &pending_wav,
                                                            )
                                                            .is_ok()
                                                            {
                                                                this.pending_audio_saves.push(
                                                                    PendingAudioSave {
                                                                        origin_ms,
                                                                        wav_path: pending_wav,
                                                                        sync: AudioTimelineSync::default(),
                                                                    },
                                                                );
                                                            }
                                                        }
                                                    }
                                                }
                                                let _ = std::fs::remove_file(&rec_path);
                                                this.recovered_wav_path = None;
                                                this.refresh_data(cx);
                                                this.status_toast =
                                                    Some(i18n::tr(this.lang, "복구된 녹음 전사를 시작했습니다", "Started transcribing recovered recording").into());
                                            }
                                            Err(err) => {
                                                this.status_toast =
                                                    Some(match this.lang { Lang::Ko => format!("복구 파일 전사 실패: {err}"), Lang::En => format!("Failed to transcribe recovered file: {err}") });
                                            }
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(ui::components::soft_button(
                                    i18n::tr(lang, "삭제", "Delete"),
                                    Some("icons/trash.svg"),
                                    true,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let _ = std::fs::remove_file(&rec_del);
                                        this.recovered_wav_path = None;
                                        this.status_toast =
                                            Some(i18n::tr(this.lang, "복구 녹음 파일을 삭제했습니다", "Deleted recovered recording file").into());
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
            })
            .when(missing_model, |d| {
                let (banner_title, banner_desc) = match live_banner {
                    LiveOnDeviceBanner::TinyAsrModelMissing => (
                        match lang {
                            Lang::Ko => format!(
                                "온디바이스 전사 모델({target_pack_label})이 설치되지 않았습니다"
                            ),
                            Lang::En => format!(
                                "On-device transcription model ({target_pack_label}) is not installed"
                            ),
                        },
                        if target_downloading {
                            match lang {
                                Lang::Ko => format!(
                                    "공개 모델({target_pack_file})을 SHA-256 검증하며 내려받는 중입니다…"
                                ),
                                Lang::En => format!(
                                    "Downloading public model ({target_pack_file}) with SHA-256 verification…"
                                ),
                            }
                        } else {
                            i18n::tr(
                                lang,
                                "모델을 받지 않고 녹음하면 전사가 대기 상태로 남습니다. 음성 전송 없이 공개 모델만 받습니다.",
                                "Recordings remain queued without a model. Only the public model is downloaded; no audio is uploaded.",
                            )
                            .into()
                        },
                    ),
                    LiveOnDeviceBanner::CohereRuntimeMissing => (
                        i18n::tr(
                            lang,
                            "Cohere Transcribe 2 실행을 위한 llama.cpp 런타임이 필요합니다",
                            "llama.cpp runtime is required for Cohere Transcribe 2",
                        )
                        .into(),
                        if target_downloading {
                            i18n::tr(
                                lang,
                                "llama.cpp b13678 런타임을 SHA-256 검증하며 내려받는 중입니다…",
                                "Downloading llama.cpp b13678 runtime with SHA-256 verification…",
                            )
                            .into()
                        } else {
                            i18n::tr(
                                lang,
                                "모델 파일은 준비됐습니다. llama.cpp b13678 런타임(17.9 MB)을 설치하세요.",
                                "Model files are ready. Install the llama.cpp b13678 runtime (17.9 MB).",
                            )
                            .into()
                        },
                    ),
                    LiveOnDeviceBanner::CohereModelMissing => (
                        i18n::tr(
                            lang,
                            "온디바이스 전사 모델(Cohere Transcribe 2 2B Q8)이 설치되지 않았습니다",
                            "On-device STT model (Cohere Transcribe 2 2B Q8) is not installed",
                        )
                        .into(),
                        i18n::tr(
                            lang,
                            "'온디바이스 모델' 탭에서 Cohere Transcribe 2 2B Q8 모델을 내려받으세요.",
                            "Download Cohere Transcribe 2 2B Q8 in the On-Device Models tab.",
                        )
                        .into(),
                    ),
                    LiveOnDeviceBanner::WhisperRuntimeMissing => (
                        i18n::tr(
                            lang,
                            "Whisper 실행을 위한 whisper-cli 런타임이 필요합니다",
                            "whisper-cli runtime is required for Whisper large-v3-turbo Q8",
                        )
                        .into(),
                        match lang {
                            Lang::Ko => {
                                format!("터미널에서 `{WHISPER_INSTALL_HINT}` 명령으로 설치하세요.")
                            }
                            Lang::En => {
                                format!("Install it in Terminal with `{WHISPER_INSTALL_HINT}`.")
                            }
                        },
                    ),
                    LiveOnDeviceBanner::WhisperModelMissing => (
                        i18n::tr(
                            lang,
                            "온디바이스 전사 모델(Whisper large-v3-turbo Q8)이 설치되지 않았습니다",
                            "On-device STT model (Whisper large-v3-turbo Q8) is not installed",
                        )
                        .into(),
                        i18n::tr(
                            lang,
                            "'온디바이스 모델' 탭에서 Whisper 모델을 내려받으세요.",
                            "Download a Whisper model in the On-Device Models tab.",
                        )
                        .into(),
                    ),
                    LiveOnDeviceBanner::SherpaRuntimeMissing => (
                        i18n::tr(
                            lang,
                            "선택한 모델 실행을 위한 sherpa-onnx v2.0.4 런타임이 필요합니다",
                            "sherpa-onnx v2.0.4 runtime is required for the selected model",
                        )
                        .into(),
                        i18n::tr(
                            lang,
                            "모델 파일은 준비됐습니다. sherpa-onnx v2.0.4 런타임(30.1 MB)을 설치하세요.",
                            "Model files are ready. Install the sherpa-onnx v2.0.4 runtime (30.1 MB).",
                        )
                        .into(),
                    ),
                    LiveOnDeviceBanner::SherpaModelMissing => (
                        match lang {
                            Lang::Ko => format!(
                                "온디바이스 전사 모델({active_stt_label})이 설치되지 않았습니다"
                            ),
                            Lang::En => format!(
                                "On-device STT model ({active_stt_label}) is not installed"
                            ),
                        },
                        i18n::tr(
                            lang,
                            "'온디바이스 모델' 탭에서 해당 모델을 내려받으세요.",
                            "Download this model in the On-Device Models tab.",
                        )
                        .into(),
                    ),
                    LiveOnDeviceBanner::Unsupported | LiveOnDeviceBanner::None => (
                        i18n::tr(
                            lang,
                            "선택된 온디바이스 전사 모델을 사용할 수 없습니다",
                            "Selected on-device STT model is unavailable",
                        )
                        .into(),
                        i18n::tr(
                            lang,
                            "'온디바이스 모델' 탭에서 TinyASR, Cohere 2B 또는 Whisper turbo를 선택하세요.",
                            "Select TinyASR, Cohere 2B, or Whisper turbo in the On-Device Models tab.",
                        )
                        .into(),
                    ),
                };
                let mut actions = div().flex().items_center().gap(px(6.)).flex_shrink_0();
                match live_banner {
                    LiveOnDeviceBanner::TinyAsrModelMissing => {
                        actions = actions.child(
                            ui::components::soft_button(
                                if target_downloading {
                                    i18n::tr(lang, "받는 중…", "Downloading…").into()
                                } else {
                                    match lang {
                                        Lang::Ko => format!("모델 받기 ({target_pack_size})"),
                                        Lang::En => format!("Download ({target_pack_size})"),
                                    }
                                },
                                Some("icons/download.svg"),
                                false,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(pack) = TINYASR_LANGUAGE_PACKS
                                        .iter()
                                        .find(|pk| pk.id == target_pack_id)
                                    {
                                        this.start_pack_download(pack, cx);
                                    }
                                }),
                            )
                            .bg(p.thumb),
                        );
                    }
                    LiveOnDeviceBanner::CohereRuntimeMissing => {
                        actions = actions.child(
                            ui::components::soft_button(
                                if target_downloading {
                                    i18n::tr(lang, "받는 중…", "Downloading…")
                                } else {
                                    i18n::tr(lang, "런타임 설치", "Install Runtime")
                                },
                                Some("icons/download.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    this.start_llama_runtime_download(cx);
                                }),
                            )
                            .bg(p.thumb),
                        );
                    }
                    LiveOnDeviceBanner::WhisperRuntimeMissing => {
                        actions = actions.child(
                            ui::components::soft_button(
                                i18n::tr(lang, "명령 복사", "Copy Command"),
                                Some("icons/copy.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        WHISPER_INSTALL_HINT.to_owned(),
                                    ));
                                    this.status_toast = Some(match this.lang {
                                        Lang::Ko => format!("복사됨: {WHISPER_INSTALL_HINT}"),
                                        Lang::En => format!("Copied: {WHISPER_INSTALL_HINT}"),
                                    });
                                    cx.notify();
                                }),
                            )
                            .bg(p.thumb),
                        );
                    }
                    LiveOnDeviceBanner::SherpaRuntimeMissing => {
                        actions = actions.child(
                            ui::components::soft_button(
                                if target_downloading {
                                    i18n::tr(lang, "받는 중…", "Downloading…")
                                } else {
                                    i18n::tr(lang, "런타임 설치", "Install Runtime")
                                },
                                Some("icons/download.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    this.start_sherpa_runtime_download(cx);
                                }),
                            )
                            .bg(p.thumb),
                        );
                    }
                    LiveOnDeviceBanner::CohereModelMissing
                    | LiveOnDeviceBanner::WhisperModelMissing
                    | LiveOnDeviceBanner::SherpaModelMissing
                    | LiveOnDeviceBanner::Unsupported
                    | LiveOnDeviceBanner::None => {}
                }
                actions = actions.child(
                    ui::components::soft_button(
                        i18n::tr(lang, "온디바이스 모델", "On-Device Models"),
                        None,
                        false,
                        p,
                        cx.listener(|this, _, _, cx| {
                            this.page = Page::Settings;
                            this.settings_tab = SettingsTab::Models;
                            this.refresh_local_runtimes(cx);
                            cx.notify();
                        }),
                    )
                    .bg(p.thumb),
                );
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .px(px(16.))
                        .py(px(12.))
                        .rounded(px(12.))
                        .bg(p.accent_soft)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.on_accent_soft)
                                        .child(banner_title),
                                )
                                .child(div().text_xs().text_color(p.muted).child(banner_desc)),
                        )
                        .child(actions),
                )
            })
            // 녹음 주 동작 히어로 카드
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .p(px(20.))
                    .rounded(px(16.))
                    .border_1()
                    .border_color(if self.paused {
                        p.warn
                    } else if self.recording {
                        p.recording
                    } else {
                        p.border
                    })
                    .bg(p.surface)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(16.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(div().text_xs().text_color(if self.paused {
                                        p.warn
                                    } else {
                                        p.muted
                                    }).child(if self.paused {
                                        i18n::tr(lang, "녹음 일시 중지됨 · 이어서 녹음하려면 재개를 누르세요", "Recording paused · Press Resume to continue")
                                    } else if self.recording {
                                        i18n::tr(lang, "녹음 진행 중 · 중지하면 로컬에 저장됩니다", "Recording in progress · Stop to save locally")
                                    } else {
                                        i18n::tr(lang, "준비됨 · 소스와 마이크를 확인하고 시작하세요", "Ready · Check input source and microphone to begin")
                                    }))
                                    .when(self.stt_backend == Backend::OnDevice, |d| {
                                        let status_suffix = if stt_readiness.is_ready() {
                                            i18n::tr(lang, "준비됨", "Ready")
                                        } else {
                                            on_device_readiness_hint(stt_readiness, lang)
                                        };
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(if stt_readiness.is_ready() {
                                                    p.subtle
                                                } else {
                                                    p.warn
                                                })
                                                .child(match lang {
                                                    Lang::Ko => format!(
                                                        "온디바이스 전사: {active_stt_label} · {status_suffix}"
                                                    ),
                                                    Lang::En => format!(
                                                        "On-device STT: {active_stt_label} · {status_suffix}"
                                                    ),
                                                }),
                                        )
                                    })
                                    .when(self.recording && self.active_recording_started_at_ms > 0, |d| {
                                        let started = format_datetime(
                                            self.active_recording_started_at_ms,
                                            local_tz_offset_minutes(self.active_recording_started_at_ms),
                                        );
                                        d.child(div().text_xs().text_color(p.subtle).child(match lang {
                                            Lang::Ko => format!("시작 시각: {started}"),
                                            Lang::En => format!("Started: {started}"),
                                        }))
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(10.))
                                            .when(self.recording && !self.paused, |d| {
                                                d.child(
                                                    div()
                                                        .w(px(10.))
                                                        .h(px(10.))
                                                        .rounded(px(999.))
                                                        .bg(p.recording),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .text_3xl()
                                                    .text_color(if self.paused {
                                                        p.warn
                                                    } else if self.recording {
                                                        p.recording
                                                    } else {
                                                        p.text
                                                    })
                                                    .child(format_clock_ms(
                                                        self.metrics.recorded_ms,
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .px(px(20.))
                                            .py(px(12.))
                                            .rounded(px(999.))
                                            .bg(if self.recording {
                                                p.recording
                                            } else {
                                                p.accent
                                            })
                                            .text_sm()
                                            .text_color(if self.recording {
                                                p.on_recording
                                            } else {
                                                p.on_accent
                                            })
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.toggle_recording(cx);
                                                }),
                                            )
                                            .child(assets::icon(
                                                if self.recording {
                                                    "icons/circle-stop.svg"
                                                } else {
                                                    "icons/mic.svg"
                                                },
                                                16.,
                                                if self.recording {
                                                    p.on_recording
                                                } else {
                                                    p.on_accent
                                                },
                                            ))
                                            .child(if self.recording {
                                                tr(Key::ActionStop)
                                            } else {
                                                tr(Key::ActionStart)
                                            }),
                                    )
                                    .when(self.recording, |d| {
                                        d.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .px(px(14.))
                                                .py(px(10.))
                                                .rounded(px(999.))
                                                .border_1()
                                                .border_color(p.border)
                                                .bg(p.bg)
                                                .text_sm()
                                                .text_color(p.text)
                                                .cursor_pointer()
                                                .on_mouse_down(
                                                    gpui::MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.toggle_pause(cx);
                                                    }),
                                                )
                                                .child(assets::icon(
                                                    if self.paused {
                                                        "icons/play.svg"
                                                    } else {
                                                        "icons/pause.svg"
                                                    },
                                                    14.,
                                                    p.text,
                                                ))
                                                .child(if self.paused {
                                                    tr(Key::ActionResume)
                                                } else {
                                                    tr(Key::ActionPause)
                                                }),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child({
                                        let clip_note = if clipped {
                                            i18n::tr(lang, " · 클리핑 주의", " · Clipping warning")
                                        } else {
                                            ""
                                        };
                                        match lang {
                                            Lang::Ko => format!("입력 레벨: {db:.1} dBFS{clip_note}"),
                                            Lang::En => {
                                                format!("Input level: {db:.1} dBFS{clip_note}")
                                            }
                                        }
                                    })
                                    .child(match lang { Lang::Ko => format!("전사 {} · 밀림 {} · {rt_text}",
                                        format_clock_ms(self.metrics.transcribed_ms),
                                        format_clock_ms(self.metrics.backlog_ms()),
                                    ), Lang::En => format!("Transcribed {} · Backlog {} · {rt_text}",
                                        format_clock_ms(self.metrics.transcribed_ms),
                                        format_clock_ms(self.metrics.backlog_ms()),
                                    ) }),
                            )
                            .child(
                                div().w_full().h(px(8.)).rounded(px(4.)).bg(p.bg).overflow_hidden().child(
                                    div()
                                        .h(px(8.))
                                        .w(gpui::relative(pct.max(0.01)))
                                        .rounded(px(4.))
                                        .bg(if clipped {
                                            p.danger
                                        } else if self.recording {
                                            p.ok
                                        } else {
                                            p.border
                                        }),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .bg(p.elevated)
                                    .text_xs()
                                    .text_color(p.text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.import_audio_via_dialog(cx);
                                        }),
                                    )
                                    .child(assets::icon("icons/folder-open.svg", 13., p.muted))
                                    .child(i18n::tr(lang, "파일 가져오기 (⌘O)", "Import File (⌘O)")),
                            )
                            .when(!self.live_segments.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .px(px(12.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .bg(p.elevated)
                                        .text_xs()
                                        .text_color(p.text)
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.copy_live_transcript(cx);
                                            }),
                                        )
                                        .child(assets::icon("icons/copy.svg", 13., p.muted))
                                        .child(tr(Key::ActionCopyAll)),
                                )
                            })
                            .child(div().text_xs().text_color(p.muted).child({
                                let ret = retention_label(self.audio_retention, lang);
                                let summary = if self.llm_disabled {
                                    tr(Key::LlmDisabled)
                                } else {
                                    i18n::tr(lang, "활성", "Active")
                                };
                                match lang {
                                    Lang::Ko => format!("원본 보관: {ret} · 요약: {summary}"),
                                    Lang::En => format!("Retention: {ret} · Summary: {summary}"),
                                }
                            })),
                    ),
            );

        // 마이크 선택 및 Gain 카드 (Live에서 바로 변경 가능)
        if uses_mic {
            let mut mic_card = div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(16.))
                .rounded(px(12.))
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(assets::icon("icons/audio-lines.svg", 15., p.accent))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(p.text)
                                        .child(match lang { Lang::Ko => format!("마이크 선택 · 현재: {device_name}"), Lang::En => format!("Select Mic · Current: {device_name}") }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(p.elevated)
                                .text_xs()
                                .text_color(p.text)
                                .cursor_pointer()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| this.refresh_input_devices(cx)),
                                )
                                .child(assets::icon("icons/refresh-cw.svg", 12., p.muted))
                                .child(i18n::tr(lang, "장치 새로고침", "Refresh Devices")),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(i18n::tr(lang, "아래 목록에서 녹음에 사용할 마이크를 직접 선택하세요. 선택한 장치는 다음 실행에도 유지됩니다.", "Select a microphone below for recording. Your choice persists across launches.")),
                );

            if self.input_devices.is_empty() {
                mic_card = mic_card.child(div().text_xs().text_color(p.warn).child(i18n::tr(
                    lang,
                    "감지된 마이크 입력 장치가 없습니다. 연결 후 새로고침을 누르세요.",
                    "No microphone input devices detected. Connect one and refresh.",
                )));
            } else {
                for dev in &self.input_devices {
                    let uid = dev.uid.clone();
                    let active = self.selected_device_uid.as_deref() == Some(uid.as_str());
                    mic_card = mic_card.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .bg(if active { p.accent_soft } else { p.elevated })
                            .cursor_pointer()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.select_input_device(uid.clone(), cx);
                                }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(assets::icon(
                                        if active {
                                            "icons/check.svg"
                                        } else {
                                            "icons/mic.svg"
                                        },
                                        14.,
                                        if active { p.on_accent_soft } else { p.muted },
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if active {
                                                p.on_accent_soft
                                            } else {
                                                p.text
                                            })
                                            .child(format!(
                                                "{}{}",
                                                dev.name,
                                                if dev.is_default {
                                                    i18n::tr(lang, " [기본]", " [Default]")
                                                } else {
                                                    ""
                                                }
                                            )),
                                    ),
                            )
                            .child(div().text_xs().text_color(p.muted).child(format!(
                                "{} Hz · {}ch",
                                dev.sample_rate, dev.input_channels
                            ))),
                    );
                }
            }

            mic_card = mic_card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pt(px(4.))
                    .child(div().text_xs().text_color(p.text).child(match lang {
                        Lang::Ko => format!("입력 증폭: {:+.1} dB", self.gain_db),
                        Lang::En => format!("Input Gain: {:+.1} dB", self.gain_db),
                    }))
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .bg(p.elevated)
                            .text_xs()
                            .text_color(p.text)
                            .cursor_pointer()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.adjust_gain(-3.0, cx)),
                            )
                            .child("-3 dB"),
                    )
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .bg(p.elevated)
                            .text_xs()
                            .text_color(p.text)
                            .cursor_pointer()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.adjust_gain(3.0, cx)),
                            )
                            .child("+3 dB"),
                    )
                    .child(div().text_xs().text_color(p.muted).child(tap_status)),
            );
            root = root.child(mic_card);
        }

        // Omi BLE 모드일 때 Android DeviceScreen과 동등한 연결·배터리·스캔·대기 녹음 카드 표시
        if self.capture_mode == CaptureMode::OmiBle {
            let ble_auth = bluetooth_auth_state();
            let ble_snap = self.ble_central.as_ref().map(|c| c.snapshot());
            let scanning = ble_snap.as_ref().is_some_and(|s| s.scanning);
            let mut omi_card = ui::components::inset_group(p)
                .p(px(16.))
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(assets::icon("icons/bluetooth.svg", 15., p.accent))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(p.text)
                                        .child(i18n::tr(lang, "Omi 웨어러블 (BLE)", "Omi Wearable (BLE)")),
                                ),
                        )
                        .child(ui::components::soft_button(
                            if scanning {
                                i18n::tr(lang, "스캔 중지", "Stop Scan")
                            } else {
                                i18n::tr(lang, "기기 스캔", "Scan Devices")
                            },
                            Some("icons/bluetooth.svg"),
                            false,
                            p,
                            cx.listener(|this, _, _, cx| {
                                let central = this.ensure_ble_central();
                                if central.snapshot().scanning {
                                    central.stop_scan();
                                    this.ble.disconnect();
                                    this.status_toast = Some(i18n::tr(this.lang, "Omi BLE 스캔 중지", "Stopped Omi BLE scan").into());
                                } else {
                                    central.start_scan();
                                    this.ble.start_scan();
                                    this.status_toast = Some(i18n::tr(this.lang, "주변 Omi 기기를 찾는 중…", "Scanning for nearby Omi devices…").into());
                                }
                                cx.notify();
                            }),
                        )),
                )
                .child(div().text_xs().text_color(p.muted).child({
                    let conn_status: String = if let Some(name) =
                        ble_snap.as_ref().and_then(|s| s.connected_name.as_deref())
                    {
                        match lang {
                            Lang::Ko => format!("연결됨 ({name})"),
                            Lang::En => format!("Connected ({name})"),
                        }
                    } else if scanning {
                        i18n::tr(lang, "스캔 중…", "Scanning…").into()
                    } else {
                        i18n::tr(lang, "미연결", "Disconnected").into()
                    };
                    let backlog = self.ble.pending_recordings;
                    let auth_label = ble_auth_label(ble_auth, lang);
                    match lang {
                        Lang::Ko => {
                            format!("상태: {conn_status} · 블루투스 권한: {auth_label} · 밀린 녹음: {backlog}초")
                        }
                        Lang::En => {
                            format!("Status: {conn_status} · Bluetooth auth: {auth_label} · Backlog: {backlog}s")
                        }
                    }
                }));
            if let Some(snap) = ble_snap {
                if let Some(name) = &snap.connected_name {
                    let battery_text = snap
                        .battery_pct
                        .map(|b| format!("{b}%"))
                        .unwrap_or_else(|| i18n::tr(lang, "확인 중", "Checking").into());
                    let packets = snap.audio_packets;
                    omi_card = omi_card.child(ui::components::setting_row(
                        match lang {
                            Lang::Ko => format!("연결된 기기: {name}"),
                            Lang::En => format!("Connected device: {name}"),
                        },
                        match lang {
                            Lang::Ko => {
                                format!("배터리: {battery_text} · 수신 오디오 패킷: {packets}")
                            }
                            Lang::En => {
                                format!("Battery: {battery_text} · Audio packets: {packets}")
                            }
                        },
                        ui::components::soft_button(
                            i18n::tr(lang, "연결 해제", "Disconnect"),
                            Some("icons/x.svg"),
                            true,
                            p,
                            cx.listener(|this, _, _, cx| {
                                if let Some(c) = &this.ble_central {
                                    c.disconnect();
                                }
                                this.ble.disconnect();
                                cx.notify();
                            }),
                        ),
                        p,
                    ));
                }
                if let Some(err) = &snap.last_error {
                    omi_card =
                        omi_card.child(div().text_xs().text_color(p.danger).child(match lang {
                            Lang::Ko => format!("BLE 오류: {err}"),
                            Lang::En => format!("BLE error: {err}"),
                        }));
                }
                for dev in &snap.discovered {
                    let pid = dev.id.clone();
                    omi_card = omi_card.child(ui::components::setting_row(
                        dev.name.clone(),
                        match lang {
                            Lang::Ko => format!("신호 세기: {} dBm", dev.rssi),
                            Lang::En => format!("Signal strength: {} dBm", dev.rssi),
                        },
                        ui::components::primary_button(
                            i18n::tr(lang, "연결", "Connect"),
                            Some("icons/bluetooth.svg"),
                            p,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(c) = &this.ble_central {
                                    c.stop_scan();
                                    let ok = c.connect_peripheral(&pid);
                                    this.status_toast = Some(if ok {
                                        i18n::tr(
                                            this.lang,
                                            "Omi 기기에 연결을 요청했습니다",
                                            "Requested connection to Omi device",
                                        )
                                        .into()
                                    } else {
                                        i18n::tr(
                                            this.lang,
                                            "연결 대상 기기를 찾지 못했습니다",
                                            "Could not find target Omi device",
                                        )
                                        .into()
                                    });
                                    cx.notify();
                                }
                            }),
                        ),
                        p,
                    ));
                }
            }
            root = root.child(omi_card);
        }

        // 실시간 자막 스트림 카드 (녹음 중이거나 조각이 도착했을 때 표시)
        if self.recording || !self.live_segments.is_empty() || !self.live_partial.is_empty() {
            let live_origin_ms = if self.active_recording_started_at_ms > 0 {
                self.active_recording_started_at_ms
            } else {
                self.live_segments
                    .first()
                    .and_then(|s| s.start_at)
                    .unwrap_or(0)
            };
            let mut tr_card = ui::components::inset_group(p).p(px(16.)).gap(px(8.)).child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(assets::icon("icons/audio-lines.svg", 14., p.accent))
                            .child(div().text_sm().text_color(p.text).child(i18n::tr(
                                lang,
                                "실시간 전사",
                                "Live Transcript",
                            ))),
                    )
                    .when(live_origin_ms > 0, |d| {
                        let started = format_datetime(
                            live_origin_ms,
                            local_tz_offset_minutes(live_origin_ms),
                        );
                        d.child(div().flex_shrink_0().text_xs().text_color(p.subtle).child(
                            match lang {
                                Lang::Ko => format!("시작 {started}"),
                                Lang::En => format!("Started {started}"),
                            },
                        ))
                    }),
            );
            if self.live_segments.is_empty() && self.live_partial.is_empty() {
                tr_card = tr_card.child(div().text_xs().text_color(p.muted).child(i18n::tr(
                    lang,
                    "말소리를 듣는 중입니다… 잠시 후 여기에 전사문이 표시됩니다.",
                    "Listening for speech… Transcript segments will appear here shortly.",
                )));
            } else {
                for seg in &self.live_segments {
                    let seg_abs_ms = seg.start_at.or_else(|| {
                        (live_origin_ms > 0).then(|| {
                            live_origin_ms
                                .saturating_add((seg.start.max(0.0) * 1_000.0).round() as i64)
                        })
                    });
                    let ts_text = match seg_abs_ms {
                        Some(abs_ms) if live_origin_ms > 0 => format_segment_timestamp(
                            abs_ms,
                            abs_ms.saturating_sub(live_origin_ms),
                            local_tz_offset_minutes(abs_ms),
                        ),
                        Some(abs_ms) => format_time_hms(abs_ms, local_tz_offset_minutes(abs_ms)),
                        None => {
                            format_relative_offset((seg.start.max(0.0) * 1_000.0).round() as i64)
                        }
                    };
                    tr_card = tr_card.child(
                        div()
                            .flex()
                            .items_start()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(p.elevated)
                                    .text_xs()
                                    .text_color(p.subtle)
                                    .child(ts_text),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .text_color(p.text)
                                    .child(seg.text.clone()),
                            ),
                    );
                }
                if !self.live_partial.is_empty() {
                    tr_card = tr_card.child(
                        div()
                            .text_sm()
                            .text_color(p.muted)
                            .child(self.live_partial.clone()),
                    );
                }
            }
            root = root.child(tr_card);
        }

        root.into_any_element()
    }

    fn render_history(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let lang = self.lang;
        let tr = |k: Key| t(self.lang, k);
        let select_mode = self.history_select_mode;
        let visible_ids: Vec<String> = self.conversations.iter().map(|c| c.id.clone()).collect();
        let selected_count = self.history_selected_ids.len();
        let all_visible_selected = !visible_ids.is_empty()
            && visible_ids
                .iter()
                .all(|id| self.history_selected_ids.contains(id));

        let mut list_toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .w_full()
            .gap(px(4.))
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(if select_mode {
                        p.accent_soft
                    } else {
                        p.elevated
                    })
                    .text_xs()
                    .text_color(if select_mode {
                        p.on_accent_soft
                    } else {
                        p.text
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.history_select_mode = !this.history_select_mode;
                            if !this.history_select_mode {
                                this.history_selected_ids.clear();
                                this.history_confirm_bulk_delete = false;
                            }
                            cx.notify();
                        }),
                    )
                    .child(if select_mode {
                        i18n::tr(lang, "선택 완료", "Done")
                    } else {
                        i18n::tr(lang, "선택", "Select")
                    }),
            );
        if select_mode {
            let visible_for_all = visible_ids.clone();
            let mut right_actions = div().flex().items_center().gap(px(4.)).child(
                div()
                    .flex_shrink_0()
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(p.elevated)
                    .text_xs()
                    .text_color(p.text)
                    .cursor_pointer()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.history_selected_ids = prefs::toggle_select_all_history(
                                &this.history_selected_ids,
                                &visible_for_all,
                            );
                            this.history_confirm_bulk_delete = false;
                            cx.notify();
                        }),
                    )
                    .child(if all_visible_selected {
                        i18n::tr(lang, "선택 해제", "Clear All")
                    } else {
                        i18n::tr(lang, "전체 선택", "Select All")
                    }),
            );
            if selected_count > 0 {
                if self.history_confirm_bulk_delete {
                    right_actions = right_actions
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(p.danger)
                                .text_xs()
                                .text_color(p.on_recording)
                                .cursor_pointer()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.delete_selected_history_bulk(cx);
                                    }),
                                )
                                .child(i18n::tr(lang, "삭제 확인", "Confirm")),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(p.elevated)
                                .text_xs()
                                .text_color(p.text)
                                .cursor_pointer()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.history_confirm_bulk_delete = false;
                                        cx.notify();
                                    }),
                                )
                                .child(i18n::tr(lang, "취소", "Cancel")),
                        );
                } else {
                    right_actions = right_actions.child(
                        div()
                            .flex_shrink_0()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(p.elevated)
                            .text_xs()
                            .text_color(p.danger)
                            .cursor_pointer()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.history_confirm_bulk_delete = true;
                                    cx.notify();
                                }),
                            )
                            .child(match lang {
                                Lang::Ko => format!("삭제 ({selected_count})"),
                                Lang::En => format!("Delete ({selected_count})"),
                            }),
                    );
                }
            }
            list_toolbar = list_toolbar.child(right_actions);
        }

        let list_body = if self.conversations.is_empty() {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .w_full()
                .min_w_0()
                .rounded(px(14.))
                .bg(p.surface)
                .justify_center()
                .text_center()
                .child(ui::components::empty_state(
                    "icons/history.svg",
                    tr(Key::EmptyHistory),
                    if self.history_query.is_empty() {
                        i18n::tr(
                            lang,
                            "실시간에서 녹음을 시작하세요.",
                            "Start recording in Live.",
                        )
                    } else {
                        i18n::tr(
                            lang,
                            "다른 검색어로 다시 찾아보세요.",
                            "Try another search term.",
                        )
                    },
                    p,
                ))
                .into_any_element()
        } else {
            let mut list_scroll = div()
                .id("history-list-scroll")
                .flex()
                .flex_col()
                .gap(px(6.))
                .flex_1()
                .w_full()
                .min_h_0()
                .overflow_y_scroll();
            for conv in &self.conversations {
                let id = conv.id.clone();
                let title = if conv.title.trim().is_empty() {
                    i18n::tr(lang, "(제목 없음)", "(Untitled)").into()
                } else {
                    conv.title.clone()
                };
                let selected = self
                    .selected_conversation
                    .as_ref()
                    .is_some_and(|c| c.id == conv.id);
                let checked = self.history_selected_ids.contains(&conv.id);
                let excerpt = if !self.history_query.is_empty() {
                    None
                } else {
                    prefs::history_list_preview(&conv.summary, &conv.preview)
                };
                let search_snippet = if !self.history_query.is_empty() {
                    self.history_search_snippets.get(&conv.id).cloned()
                } else {
                    None
                };
                let title_spans = if !self.history_query.is_empty() {
                    let t_ranges = weft_core::search::find_matches(&title, &self.history_query);
                    search_nav::build_highlight_spans(&title, &t_ranges, 0, None)
                } else {
                    Vec::new()
                };
                list_scroll = list_scroll.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .p(px(10.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if (select_mode && checked) || (!select_mode && selected) {
                            p.accent
                        } else {
                            p.border
                        })
                        .bg(if (select_mode && checked) || (!select_mode && selected) {
                            p.accent_soft
                        } else {
                            p.surface
                        })
                        .cursor_pointer()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if this.history_select_mode {
                                    prefs::toggle_history_selection(
                                        &mut this.history_selected_ids,
                                        &id,
                                    );
                                    this.history_confirm_bulk_delete = false;
                                    cx.notify();
                                } else {
                                    this.open_conversation_from_history(&id, cx);
                                }
                            }),
                        )
                        .when(select_mode, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .w(px(16.))
                                    .h(px(16.))
                                    .mt(px(2.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(if checked { p.accent } else { p.border })
                                    .bg(if checked { p.accent } else { p.bg })
                                    .when(checked, |cb| {
                                        cb.child(assets::icon("icons/check.svg", 11., p.on_accent))
                                    }),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(p.text)
                                        .child(render_highlighted_text(title, title_spans, p)),
                                )
                                .when_some(search_snippet, |d, snip| {
                                    let spans = search_nav::build_highlight_spans(
                                        &snip.text,
                                        &snip.matches,
                                        0,
                                        None,
                                    );
                                    d.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(p.muted)
                                            .child(render_highlighted_text(snip.text, spans, p)),
                                    )
                                })
                                .when_some(excerpt, |d, text| {
                                    d.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(p.muted)
                                            .child(text),
                                    )
                                })
                                .child(div().text_xs().text_color(p.subtle).child(format!(
                                    "{} · {}",
                                    format_list_datetime(
                                        conv.created_at,
                                        local_tz_offset_minutes(conv.created_at),
                                    ),
                                    format_duration_ms(conv.duration_ms),
                                ))),
                        ),
                );
            }
            list_scroll.into_any_element()
        };
        let list = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .w(px(300.))
            .flex_shrink_0()
            .min_h_0()
            .when(!self.conversations.is_empty(), |d| d.child(list_toolbar))
            .child(list_body);

        let detail = if let Some(conv) = &self.selected_conversation {
            self.render_conversation_detail(
                conv,
                p,
                "history-detail-scroll",
                &self.history_detail_scroll,
                None,
                cx,
            )
        } else {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .w_full()
                .min_w_0()
                .rounded(px(14.))
                .bg(p.surface)
                .justify_center()
                .child(ui::components::empty_state(
                    "icons/file-text.svg",
                    i18n::tr(lang, "목록에서 대화를 선택하세요", "Select a conversation from the list"),
                    i18n::tr(lang, "왼쪽 목록에서 대화를 누르면 요약·마커·전사문·원음 재생을 확인할 수 있습니다.", "Choose a conversation on the left to view its summary, markers, transcript, and audio playback."),
                    p,
                ))
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .flex_1()
            .min_h_0()
            .h_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(assets::icon("icons/history.svg", 20., p.accent))
                            .child(
                                div()
                                    .text_xl()
                                    .text_color(p.text)
                                    .child(tr(Key::NavHistory)),
                            ),
                    )
                    .child(
                        ui::components::segmented_track(p)
                            .child(ui::components::segmented_item(
                                tr(Key::HistoryList),
                                Some("icons/file-text.svg"),
                                true,
                                p,
                                cx.listener(|_, _, _, _| {}),
                            ))
                            .child(ui::components::segmented_item(
                                tr(Key::HistoryCalendar),
                                Some("icons/calendar.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    this.page = Page::Calendar;
                                    this.refresh_calendar_data();
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(div().flex_1().min_w_0().child(self.search_input.clone()))
                    .child(
                        div()
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.text)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.refresh_data(cx);
                                    cx.notify();
                                }),
                            )
                            .child(i18n::tr(lang, "검색", "Search")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .gap(px(14.))
                    .child(list)
                    .child(detail),
            )
            .into_any_element()
    }

    fn render_conversation_detail(
        &self,
        conv: &Conversation,
        p: Palette,
        scroll_id: &'static str,
        scroll_handle: &ScrollHandle,
        header_prefix: Option<gpui::AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let lang = self.lang;
        let conv_id = conv.id.clone();
        let conv_id_sp = conv.id.clone();
        let is_editing_conv = self.editing_conversation_id.as_deref() == Some(conv.id.as_str());
        let search_index = search_nav::build_conversation_search_index(
            conv,
            &self.selected_markers,
            &self.show_raw_segments,
            !is_editing_conv,
            &self.conv_search_query,
        );
        let active_global = if search_index.total == 0 {
            0
        } else {
            self.conv_search_active_match.min(search_index.total - 1)
        };
        let active_target = search_index
            .active_occurrence(active_global)
            .map(|o| o.target.clone());
        let counter_text = search_nav::format_match_counter(active_global, search_index.total);
        let search_query_non_empty = !search_index.query.is_empty();
        // 구간마다 SQLite/파일 시스템을 반복 조회하지 않도록 선택된 대화의 원음 메타를 한 번만 읽는다.
        let retained_audio = self
            .selected_audio
            .as_ref()
            .filter(|a| a.conversation_id == conv.id)
            .map(|a| (a.path.clone(), a.duration_s, a.sync.clone()));
        let is_playing_this = self.playing_conversation_id.as_deref() == Some(conv.id.as_str());
        let active_seg_idx = self
            .playing_segment
            .as_ref()
            .filter(|(cid, _)| cid == &conv.id)
            .map(|(_, idx)| *idx);

        let mut outer = div()
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .rounded(px(14.))
            .bg(p.surface);
        if let Some(prefix) = header_prefix {
            outer = outer.child(div().px(px(18.)).pt(px(12.)).child(prefix));
        }
        if self.conv_search_open {
            let search_bar = div()
                .flex()
                .items_center()
                .w_full()
                .min_w_0()
                .gap(px(6.))
                .px(px(18.))
                .py(px(10.))
                .border_b_1()
                .border_color(p.border)
                .bg(p.elevated)
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    let composing = this.conv_search_input.read(cx).buffer.marked.is_some();
                    if composing {
                        return;
                    }
                    match event.keystroke.key.as_str() {
                        "enter" if !event.keystroke.modifiers.platform => {
                            this.step_conv_search_match(!event.keystroke.modifiers.shift, cx);
                        }
                        "escape" => {
                            this.close_conv_search(window, cx);
                        }
                        _ => {}
                    }
                }))
                .child(assets::icon("icons/search.svg", 14., p.muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.conv_search_input.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .bg(p.surface)
                        .text_xs()
                        .text_color(if search_query_non_empty && search_index.total == 0 {
                            p.danger
                        } else {
                            p.muted
                        })
                        .child(if search_query_non_empty && search_index.total == 0 {
                            match lang {
                                Lang::Ko => format!("{counter_text} · 결과 없음"),
                                Lang::En => format!("{counter_text} · No matches"),
                            }
                        } else {
                            counter_text
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(3.))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(p.surface)
                        .text_xs()
                        .text_color(if search_index.total > 0 {
                            p.text
                        } else {
                            p.subtle
                        })
                        .cursor_pointer()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.step_conv_search_match(false, cx);
                            }),
                        )
                        .child(assets::icon("icons/arrow-up.svg", 12., p.muted))
                        .child(i18n::tr(lang, "이전", "Prev")),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(3.))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(p.surface)
                        .text_xs()
                        .text_color(if search_index.total > 0 {
                            p.text
                        } else {
                            p.subtle
                        })
                        .cursor_pointer()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.step_conv_search_match(true, cx);
                            }),
                        )
                        .child(assets::icon("icons/arrow-down.svg", 12., p.muted))
                        .child(i18n::tr(lang, "다음", "Next")),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .w(px(24.))
                        .h(px(24.))
                        .rounded(px(6.))
                        .bg(p.surface)
                        .cursor_pointer()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.close_conv_search(window, cx);
                            }),
                        )
                        .child(assets::icon("icons/x.svg", 13., p.muted)),
                );
            outer = outer.child(search_bar);
        }

        let mut panel = div()
            .id(scroll_id)
            .track_scroll(scroll_handle)
            .flex()
            .flex_col()
            .gap(px(10.))
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(18.));
        let mut child_idx = 0usize;
        let mut scroll_target_child: Option<usize> = None;
        if active_target.as_ref() == Some(&search_nav::MatchTarget::Title) {
            scroll_target_child = Some(child_idx);
        }
        panel = panel.child({
            let title_empty = conv.title.trim().is_empty();
            let title_str = if title_empty {
                i18n::tr(lang, "(제목 없음)", "(Untitled)").to_owned()
            } else {
                conv.title.clone()
            };
            let title_spans = if title_empty {
                Vec::new()
            } else {
                search_nav::build_highlight_spans(
                    &title_str,
                    &search_index.title_ranges,
                    0,
                    search_index.active_local_for(active_global, &search_nav::MatchTarget::Title),
                )
            };
            let mut title_group = div()
                .flex()
                .flex_wrap()
                .items_center()
                .flex_1()
                .min_w_0()
                .gap(px(8.))
                .child(
                    div()
                        .text_lg()
                        .text_color(p.text)
                        .child(render_highlighted_text(title_str, title_spans, p)),
                );
            if title_empty && !is_editing_conv {
                title_group = title_group.child(
                    ui::components::primary_button(
                        i18n::tr(lang, "제목 입력", "Enter Title"),
                        Some("icons/pencil.svg"),
                        p,
                        cx.listener(|this, _, window, cx| {
                            this.open_conversation_editor(true, window, cx);
                        }),
                    )
                    .flex_shrink_0(),
                );
                if self.llm_disabled {
                    title_group = title_group.child(
                        div()
                            .flex_shrink_0()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(999.))
                            .bg(p.elevated)
                            .text_xs()
                            .text_color(p.muted)
                            .child(i18n::tr(lang, "자동 요약 꺼짐", "Auto-summary off")),
                    );
                }
            }
            let search_toggle = div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(4.))
                .px(px(8.))
                .py(px(5.))
                .rounded(px(6.))
                .bg(if self.conv_search_open {
                    p.accent_soft
                } else {
                    p.elevated
                })
                .text_xs()
                .text_color(if self.conv_search_open {
                    p.on_accent_soft
                } else {
                    p.muted
                })
                .cursor_pointer()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.toggle_conv_search(window, cx);
                    }),
                )
                .child(assets::icon(
                    "icons/search.svg",
                    13.,
                    if self.conv_search_open {
                        p.on_accent_soft
                    } else {
                        p.muted
                    },
                ))
                .child(i18n::tr(lang, "찾기", "Find"));
            div()
                .flex()
                .items_start()
                .justify_between()
                .w_full()
                .min_w_0()
                .gap(px(8.))
                .child(title_group)
                .child(search_toggle)
        });
        child_idx += 1;
        if is_editing_conv {
            child_idx += 1;
        } else if !conv.summary.trim().is_empty() {
            if active_target.as_ref() == Some(&search_nav::MatchTarget::Summary) {
                scroll_target_child = Some(child_idx);
            }
            child_idx += 1;
        }
        // 날짜 범위, 툴바, 오디오 재생 바, 마커 입력, 화자 이름 변경 행(고정 5개)
        child_idx += 5;
        let show_summary_box = !is_editing_conv && !conv.summary.trim().is_empty();
        let summary_spans = if show_summary_box {
            search_nav::build_highlight_spans(
                &conv.summary,
                &search_index.summary_ranges,
                0,
                search_index.active_local_for(active_global, &search_nav::MatchTarget::Summary),
            )
        } else {
            Vec::new()
        };
        panel = panel
            .when(
                self.editing_conversation_id.as_deref() == Some(conv.id.as_str()),
                    |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.))
                                .p(px(12.))
                                .rounded(px(10.))
                                .bg(p.elevated)
                                .border_1()
                                .border_color(p.accent)
                                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                                    let composing = this
                                        .conv_edit_title_input
                                        .read(cx)
                                        .buffer
                                        .marked
                                        .is_some()
                                        || this
                                            .conv_edit_summary_input
                                            .read(cx)
                                            .buffer
                                            .marked
                                            .is_some();
                                    if composing {
                                        return;
                                    }
                                    match event.keystroke.key.as_str() {
                                        "enter"
                                            if !event.keystroke.modifiers.shift
                                                && !event.keystroke.modifiers.platform =>
                                        {
                                            this.save_conversation_edit(cx);
                                        }
                                        "escape" => {
                                            this.cancel_conversation_edit(cx);
                                        }
                                        _ => {}
                                    }
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.muted)
                                        .child(i18n::tr(lang, "제목", "Title")),
                                )
                                .child(self.conv_edit_title_input.clone())
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.muted)
                                        .child(i18n::tr(lang, "요약 (선택)", "Summary (optional)")),
                                )
                                .child(self.conv_edit_summary_input.clone())
                                .when_some(self.conv_edit_error.clone(), |err_div, err| {
                                    err_div.child(div().text_xs().text_color(p.danger).child(err))
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(div().text_xs().text_color(p.subtle).child(
                                            i18n::tr(
                                                lang,
                                                "Enter로 저장 · Esc로 취소",
                                                "Press Enter to save · Esc to cancel",
                                            ),
                                        ))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(ui::components::soft_button(
                                                    i18n::tr(lang, "취소", "Cancel"),
                                                    None,
                                                    false,
                                                    p,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.cancel_conversation_edit(cx);
                                                    }),
                                                ))
                                                .child(ui::components::primary_button(
                                                    i18n::tr(lang, "저장", "Save"),
                                                    Some("icons/check.svg"),
                                                    p,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.save_conversation_edit(cx);
                                                    }),
                                                )),
                                        ),
                                ),
                        )
                    },
                )
                .when(show_summary_box, |d| {
                    d.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .px(px(12.))
                            .py(px(10.))
                            .rounded(px(8.))
                            .bg(p.elevated)
                            .text_sm()
                            .text_color(p.text)
                            .child(render_highlighted_text(
                                conv.summary.clone(),
                                summary_spans,
                                p,
                            )),
                    )
                })
                .child({
                    let dur_ms = weft_core::model::duration_ms(&conv.segments);
                    let end_ms = conv
                        .segments
                        .last()
                        .and_then(|s| s.end_at)
                        .unwrap_or_else(|| conv.created_at.saturating_add(dur_ms));
                    let range_text = format_recording_range(
                        conv.created_at,
                        end_ms,
                        local_tz_offset_minutes(conv.created_at),
                        local_tz_offset_minutes(end_ms),
                    );
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_xs()
                        .text_color(p.muted)
                        .child(assets::icon("icons/history.svg", 12., p.subtle))
                        .child(format!(
                            "{range_text} · {}",
                            format_duration_ms(end_ms.saturating_sub(conv.created_at).max(dur_ms))
                        ))
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(p.elevated)
                                .text_xs()
                                .text_color(p.text)
                                .cursor_pointer()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.open_conversation_editor(true, window, cx);
                                    }),
                                )
                                .child(assets::icon("icons/pencil.svg", 12., p.muted))
                                .child(i18n::tr(lang, "제목·요약 편집 (⌘E)", "Edit Title & Summary (⌘E)")),
                        )
                        .child({
                            let cid_rp = conv.id.clone();
                            let confirming_rp =
                                self.confirm_reprocess_id.as_deref() == Some(cid_rp.as_str());
                            if confirming_rp {
                                let cid_yes = cid_rp.clone();
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .px(px(10.))
                                            .py(px(4.))
                                            .rounded(px(6.))
                                            .bg(p.accent)
                                            .text_xs()
                                            .text_color(p.on_accent)
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    if let Some(engine) = &this.engine {
                                                        let _ = engine.reprocess(&cid_yes);
                                                        this.confirm_reprocess_id = None;
                                                        this.status_toast = Some(
                                                            i18n::tr(
                                                                this.lang,
                                                                "다시 요약을 대기열에 추가했습니다",
                                                                "Queued conversation for re-summarization",
                                                            )
                                                            .into(),
                                                        );
                                                        this.refresh_data(cx);
                                                        cx.notify();
                                                    }
                                                }),
                                            )
                                            .child(i18n::tr(lang, "재요약 확인", "Confirm")),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded(px(6.))
                                            .bg(p.elevated)
                                            .text_xs()
                                            .text_color(p.text)
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.confirm_reprocess_id = None;
                                                    cx.notify();
                                                }),
                                            )
                                            .child(i18n::tr(lang, "취소", "Cancel")),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(p.elevated)
                                    .text_xs()
                                    .text_color(p.text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.confirm_reprocess_id = Some(cid_rp.clone());
                                            cx.notify();
                                        }),
                                    )
                                    .child(assets::icon("icons/refresh-cw.svg", 12., p.muted))
                                    .child(i18n::tr(lang, "다시 요약", "Re-summarize"))
                                    .into_any_element()
                            }
                        })
                        .child(
                            div()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(if retained_audio.is_some() {
                                    p.elevated
                                } else {
                                    p.accent
                                })
                                .text_xs()
                                .text_color(if retained_audio.is_some() {
                                    p.text
                                } else {
                                    p.on_accent
                                })
                                .cursor_pointer()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.copy_selected_transcript(CopyPreset::MeetingFull, cx);
                                    }),
                                )
                                .child(i18n::tr(lang, "회의록용 복사", "Copy Meeting Notes")),
                        )
                        .child(
                            div()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(p.elevated)
                                .text_xs()
                                .text_color(p.text)
                                .cursor_pointer()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.copy_selected_transcript(
                                            CopyPreset::TranscriptOnly,
                                            cx,
                                        );
                                    }),
                                )
                                .child(i18n::tr(lang, "본문만 복사", "Copy Body Only")),
                        )
                        .when(conv.segments.len() >= 2, |d| {
                            let cid = conv.id.clone();
                            let mid_at = conv.segments[conv.segments.len() / 2]
                                .start_at
                                .unwrap_or(conv.created_at);
                            d.child(
                                div()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(p.elevated)
                                    .text_xs()
                                    .text_color(p.text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(engine) = &this.engine
                                                && let Ok(Some(new_id)) =
                                                    engine.split_conversation(&cid, mid_at)
                                            {
                                                this.refresh_data(cx);
                                                this.status_toast =
                                                    Some(match this.lang { Lang::Ko => format!("대화를 분할했습니다 ({new_id})"), Lang::En => format!("Split conversation ({new_id})") });
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(i18n::tr(lang, "중간 분할", "Split Here")),
                            )
                        })
                        .child({
                            let cid = conv.id.clone();
                            let confirming_merge =
                                self.confirm_merge_speakers.as_deref() == Some(cid.as_str());
                            if confirming_merge {
                                let cid_yes = cid.clone();
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .px(px(10.))
                                            .py(px(4.))
                                            .rounded(px(6.))
                                            .bg(p.warn)
                                            .text_xs()
                                            .text_color(p.on_accent)
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    if let Some(engine) = &this.engine {
                                                        let mut total = 0usize;
                                                        for sp in 1..10 {
                                                            total += engine
                                                                .merge_speakers(&cid_yes, sp, 0)
                                                                .unwrap_or(0);
                                                        }
                                                        this.confirm_merge_speakers = None;
                                                        this.select_conversation(&cid_yes, cx);
                                                        this.status_toast = Some(match this.lang {
                                                            Lang::Ko => format!("화자 병합 완료 ({total}개 조각)"),
                                                            Lang::En => format!("Merged speakers ({total} segment(s))"),
                                                        });
                                                        cx.notify();
                                                    }
                                                }),
                                            )
                                            .child(i18n::tr(lang, "병합 확인", "Confirm Merge")),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded(px(6.))
                                            .bg(p.elevated)
                                            .text_xs()
                                            .text_color(p.text)
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.confirm_merge_speakers = None;
                                                    cx.notify();
                                                }),
                                            )
                                            .child(i18n::tr(lang, "취소", "Cancel")),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(p.elevated)
                                    .text_xs()
                                    .text_color(p.text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.confirm_merge_speakers = Some(cid.clone());
                                            cx.notify();
                                        }),
                                    )
                                    .child(i18n::tr(lang, "화자 병합", "Merge Speakers"))
                                    .into_any_element()
                            }
                        })
                        .child({
                            let cid = conv.id.clone();
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child({
                                    let cid_pin = cid.clone();
                                    let pinned = self
                                        .engine
                                        .as_ref()
                                        .and_then(|e| e.is_conversation_pinned(&cid_pin).ok())
                                        .unwrap_or(false);
                                    div()
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .bg(if pinned { p.accent_soft } else { p.elevated })
                                        .text_xs()
                                        .text_color(if pinned { p.on_accent_soft } else { p.text })
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(engine) = &this.engine {
                                                    let next = !pinned;
                                                    let _ = engine
                                                        .set_conversation_pinned(&cid_pin, next);
                                                    this.status_toast = Some(
                                                        if next {
                                                            i18n::tr(this.lang, "오디오 보호 고정(Pin) 설정됨", "Pinned to protect raw audio")
                                                        } else {
                                                            i18n::tr(this.lang, "오디오 보호 고정 해제됨", "Unpinned conversation")
                                                        }
                                                        .into(),
                                                    );
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .child(if pinned {
                                            i18n::tr(lang, "고정됨(Pin)", "Pinned")
                                        } else {
                                            i18n::tr(lang, "고정(Pin)", "Pin")
                                        })
                                })
                                .child(
                                    div()
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .bg(p.elevated)
                                        .text_xs()
                                        .text_color(p.danger)
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(engine) = &this.engine {
                                                    if this.playing_conversation_id.as_deref()
                                                        == Some(cid.as_str())
                                                    {
                                                        this.audio_player.stop();
                                                        this.playing_conversation_id = None;
                                                        this.playing_segment = None;
                                                    }
                                                    let _ = engine.delete_conversation(&cid);
                                                    if this.cal_selected_conversation_id.as_deref()
                                                        == Some(cid.as_str())
                                                    {
                                                        this.cal_selected_conversation_id = None;
                                                    }
                                                    this.selected_conversation = None;
                                                    this.selected_audio = None;
                                                    this.selected_markers.clear();
                                                    this.refresh_data(cx);
                                                    this.status_toast =
                                                        Some(i18n::tr(this.lang, "대화를 삭제했습니다", "Deleted conversation").into());
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .child(i18n::tr(lang, "대화 삭제", "Delete Conversation")),
                                )
                        }),
                )
                .child({
                    // 툴바 바로 아래 전용 오디오 재생 바(원음 유무와 관계없이 항상 표시해 혼동을 없앤다).
                    if let Some((audio_path, duration_s, _)) = retained_audio.clone() {
                        let cid_play = conv.id.clone();
                        let cid_del = conv.id.clone();
                        let path_del = audio_path.clone();
                        let dur_text = duration_s
                            .map(|d| format_clock_ms((d.max(0.0) * 1_000.0) as u64))
                            .unwrap_or_else(|| {
                                let fallback_ms = conv
                                    .segments
                                    .last()
                                    .map(|s| (s.end.max(0.0) * 1_000.0) as u64)
                                    .unwrap_or(0);
                                format_clock_ms(fallback_ms)
                            });
                        let status_text = if let Some(sidx) = active_seg_idx {
                            let seg_opt = conv.segments.get(sidx);
                            let ts = seg_opt
                                .map(|seg| {
                                    format_clock_ms(
                                        (segment_seek_seconds(
                                            seg,
                                            conv,
                                            retained_audio.as_ref().and_then(|(_, _, s)| s.as_ref()),
                                        ) * 1_000.0) as u64,
                                    )
                                })
                                .unwrap_or_default();
                            match lang { Lang::Ko => format!("구간 재생 중 · {ts} / {dur_text}"), Lang::En => format!("Playing segment · {ts} / {dur_text}") }
                        } else if is_playing_this {
                            match lang { Lang::Ko => format!("전체 재생 중 · {dur_text}"), Lang::En => format!("Playing audio · {dur_text}") }
                        } else {
                            match lang { Lang::Ko => format!("원본 오디오 · {dur_text} (아래 ▶ MM:SS로 구간 재생)"), Lang::En => format!("Raw audio · {dur_text} (click ▶ MM:SS below to seek)") }
                        };
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .w_full()
                            .min_w_0()
                            .gap(px(10.))
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .bg(p.elevated)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap(px(5.))
                                            .px(px(10.))
                                            .py(px(4.))
                                            .rounded(px(6.))
                                            .bg(if is_playing_this {
                                                p.danger
                                            } else {
                                                p.accent
                                            })
                                            .text_xs()
                                            .text_color(if is_playing_this {
                                                p.on_recording
                                            } else {
                                                p.on_accent
                                            })
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    if is_playing_this {
                                                        this.audio_player.stop();
                                                        this.playing_conversation_id = None;
                                                        this.playing_segment = None;
                                                    } else if let Err(err) =
                                                        this.audio_player.play(&audio_path)
                                                    {
                                                        this.status_toast =
                                                            Some(match this.lang { Lang::Ko => format!("재생 실패: {err}"), Lang::En => format!("Playback failed: {err}") });
                                                    } else {
                                                        this.playing_conversation_id =
                                                            Some(cid_play.clone());
                                                        this.playing_segment = None;
                                                    }
                                                    cx.notify();
                                                }),
                                            )
                                            .child(assets::icon(
                                                if is_playing_this {
                                                    "icons/square.svg"
                                                } else {
                                                    "icons/play.svg"
                                                },
                                                12.,
                                                if is_playing_this {
                                                    p.on_recording
                                                } else {
                                                    p.on_accent
                                                },
                                            ))
                                            .child(if is_playing_this {
                                                i18n::tr(lang, "재생 중지", "Stop Playback")
                                            } else {
                                                i18n::tr(lang, "오디오 재생", "Play Audio")
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(if is_playing_this {
                                                p.text
                                            } else {
                                                p.muted
                                            })
                                            .child(status_text),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(p.surface)
                                    .text_xs()
                                    .text_color(p.muted)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.audio_player.stop();
                                            this.playing_conversation_id = None;
                                            this.playing_segment = None;
                                            if let Some(engine) = &this.engine {
                                                let _ = engine.delete_retained_audio(&cid_del);
                                            } else {
                                                let _ = crate::platform::retention::delete_audio_immediately(&path_del);
                                            }
                                            this.refresh_selected_audio();
                                            this.status_toast =
                                                Some(i18n::tr(this.lang, "원본 오디오를 삭제했습니다", "Deleted raw audio").into());
                                            cx.notify();
                                        }),
                                    )
                                    .child(i18n::tr(lang, "원음 삭제", "Delete Audio")),
                            )
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .w_full()
                            .min_w_0()
                            .gap(px(10.))
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .bg(p.elevated)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .flex_1()
                                    .min_w_0()
                                    .child(assets::icon("icons/info.svg", 13., p.muted))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(p.muted)
                                            .child(i18n::tr(lang, "원본 오디오 없음 — 녹음 당시 '즉시 삭제' 정책 적용, 만료 또는 삭제됨. 새 녹음은 현재 보관 설정을 따릅니다.", "No raw audio — deleted by policy, expired, or removed. New recordings follow your current retention setting.")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(p.surface)
                                    .text_xs()
                                    .text_color(p.accent)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.page = Page::Settings;
                                            this.settings_tab = SettingsTab::Processing;
                                            cx.notify();
                                        }),
                                    )
                                    .child(i18n::tr(lang, "보관 설정", "Retention Settings")),
                            )
                    }
                })
                .child(
                    div()
                        .flex()
                        .w_full()
                        .min_w_0()
                        .gap(px(6.))
                        .child(div().flex_1().min_w_0().child(self.marker_input.clone()))
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(p.elevated)
                                .text_xs()
                                .text_color(p.text)
                                .cursor_pointer()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        let note =
                                            this.marker_input.read(cx).value().trim().to_owned();
                                        if let Some(engine) = &this.engine
                                            && !note.is_empty()
                                        {
                                            let marker_at = if this.recording
                                                && this.active_recording_conv_id.as_deref()
                                                    == Some(conv_id.as_str())
                                            {
                                                now_ms()
                                            } else {
                                                this.selected_conversation
                                                    .as_ref()
                                                    .filter(|c| c.id == conv_id)
                                                    .map(|c| {
                                                        c.segments
                                                            .last()
                                                            .and_then(|s| s.end_at)
                                                            .unwrap_or_else(|| {
                                                                c.created_at.saturating_add(
                                                                    weft_core::model::duration_ms(
                                                                        &c.segments,
                                                                    ),
                                                                )
                                                            })
                                                    })
                                                    .unwrap_or_else(now_ms)
                                            };
                                            let _ = engine.add_marker(
                                                &conv_id,
                                                marker_at,
                                                MarkerKind::Bookmark,
                                                &note,
                                            );
                                            this.marker_input.update(cx, |i, cx| i.clear(cx));
                                            this.selected_markers =
                                                engine.markers_for(&conv_id).unwrap_or_default();
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child(i18n::tr(lang, "마커 추가", "Add Marker")),
                        ),
                )
                .child({
                    let mut speaker_ids: Vec<i64> = Vec::new();
                    for seg in &conv.segments {
                        if !speaker_ids.contains(&seg.speaker_id) {
                            speaker_ids.push(seg.speaker_id);
                        }
                    }
                    if speaker_ids.is_empty() {
                        speaker_ids.push(0);
                    }
                    let target_sp = if speaker_ids.contains(&self.rename_speaker_id) {
                        self.rename_speaker_id
                    } else {
                        speaker_ids[0]
                    };
                    let target_label = weft_core::diarization::display_speaker_name(
                        &conv.speaker_names,
                        target_sp,
                        lang == Lang::Ko,
                    );
                    let mut chips = div().flex().flex_wrap().items_center().gap(px(4.));
                    for sp in speaker_ids {
                        let sp_label = weft_core::diarization::display_speaker_name(
                            &conv.speaker_names,
                            sp,
                            lang == Lang::Ko,
                        );
                        let active = sp == target_sp;
                        chips = chips.child(
                            div()
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(999.))
                                .bg(if active { p.accent_soft } else { p.elevated })
                                .text_xs()
                                .text_color(if active { p.on_accent_soft } else { p.muted })
                                .cursor_pointer()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.rename_speaker_id = sp;
                                        cx.notify();
                                    }),
                                )
                                .child(sp_label),
                        );
                    }
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .min_w_0()
                        .gap(px(6.))
                        .child(chips)
                        .child(
                            div()
                                .flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(6.))
                                .child(div().flex_1().min_w_0().child(self.speaker_input.clone()))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(10.))
                                        .py(px(6.))
                                        .rounded(px(6.))
                                        .bg(p.elevated)
                                        .text_xs()
                                        .text_color(p.text)
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                let name = this
                                                    .speaker_input
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_owned();
                                                if let Some(engine) = &this.engine
                                                    && !name.is_empty()
                                                {
                                                    let _ = engine.rename_speaker(
                                                        &conv_id_sp,
                                                        target_sp,
                                                        &name,
                                                    );
                                                    this.speaker_input
                                                        .update(cx, |i, cx| i.clear(cx));
                                                    this.select_conversation(&conv_id_sp, cx);
                                                }
                                            }),
                                        )
                                        .child(match lang {
                                            Lang::Ko => format!("{target_label} 이름 변경"),
                                            Lang::En => format!("Rename {target_label}"),
                                        }),
                                ),
                        )
                });
        let undo_for_this = self
            .last_correction_undo
            .as_ref()
            .filter(|u| u.conversation_id == conv.id);
        if !self.selected_correction_suggestions.is_empty() || undo_for_this.is_some() {
            let mut card = div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(6.))
                .p(px(10.))
                .rounded(px(8.))
                .bg(p.elevated);
            card = card.child(div().text_xs().text_color(p.muted).child(i18n::tr(
                lang,
                "전사 교정 제안",
                "Correction Suggestions",
            )));
            if let Some(undo) = undo_for_this {
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().text_xs().text_color(p.text).child(
                            match lang {
                                Lang::Ko => {
                                    format!("방금 적용됨: {} → {}", undo.from, undo.to)
                                }
                                Lang::En => format!("Applied: {} → {}", undo.from, undo.to),
                            },
                        ))
                        .child(
                            ui::components::soft_button(
                                i18n::tr(lang, "되돌리기", "Undo"),
                                Some("icons/refresh-cw.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    this.undo_last_correction(cx);
                                }),
                            )
                            .flex_shrink_0(),
                        ),
                );
            }
            for sug in &self.selected_correction_suggestions {
                let cid_acc = conv.id.clone();
                let cid_dis = conv.id.clone();
                let from_acc = sug.from.clone();
                let to_acc = sug.to.clone();
                let from_dis = sug.from.clone();
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(p.text)
                                .child(format!("{} → {}", sug.from, sug.to)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(p.accent)
                                        .text_xs()
                                        .text_color(p.on_accent)
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.accept_correction_with_undo(
                                                    &cid_acc, &from_acc, &to_acc, cx,
                                                );
                                            }),
                                        )
                                        .child(i18n::tr(lang, "수락", "Accept")),
                                )
                                .child(
                                    div()
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(p.surface)
                                        .text_xs()
                                        .text_color(p.muted)
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(engine) = &this.engine {
                                                    let _ = engine.dismiss_correction_suggestion(
                                                        &cid_dis, &from_dis,
                                                    );
                                                    this.select_conversation(&cid_dis, cx);
                                                }
                                            }),
                                        )
                                        .child(i18n::tr(lang, "무시", "Dismiss")),
                                ),
                        ),
                );
            }
            panel = panel.child(card);
            child_idx += 1;
        }
        for (mi, m) in self.selected_markers.iter().enumerate() {
            let mid = m.id;
            let cid = conv.id.clone();
            let marker_prefix = format!("[{}] ", m.kind.as_str());
            let marker_text = format!("{marker_prefix}{}", m.note);
            let marker_spans = search_index
                .marker_ranges
                .get(mi)
                .map(|ranges| {
                    search_nav::build_highlight_spans(
                        &marker_text,
                        ranges,
                        marker_prefix.len(),
                        search_index
                            .active_local_for(active_global, &search_nav::MatchTarget::Marker(mi)),
                    )
                })
                .unwrap_or_default();
            if active_target.as_ref() == Some(&search_nav::MatchTarget::Marker(mi)) {
                scroll_target_child = Some(child_idx);
            }
            panel = panel.child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(p.warn)
                    .child(render_highlighted_text(marker_text, marker_spans, p))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(p.danger)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(engine) = &this.engine {
                                        let _ = engine.delete_marker(mid);
                                        this.selected_markers =
                                            engine.markers_for(&cid).unwrap_or_default();
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(i18n::tr(lang, "삭제", "Delete")),
                    ),
            );
            child_idx += 1;
        }
        for (idx, seg) in conv.segments.iter().enumerate() {
            let cid = conv.id.clone();
            let is_editing = self
                .editing_segment
                .as_ref()
                .is_some_and(|(ecid, eidx)| ecid == &cid && *eidx == idx);
            let speaker = weft_core::diarization::display_speaker_name(
                &conv.speaker_names,
                seg.speaker_id,
                self.lang == Lang::Ko,
            );
            if is_editing {
                let cid_save = cid.clone();
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .p(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.accent)
                        .child(div().text_xs().text_color(p.muted).child(speaker))
                        .child(self.segment_edit_input.clone())
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .bg(p.accent)
                                        .text_xs()
                                        .text_color(p.on_accent)
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                let edited = this
                                                    .segment_edit_input
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_owned();
                                                if let Some(engine) = &this.engine
                                                    && !edited.is_empty()
                                                {
                                                    let _ = engine
                                                        .edit_segment_text(&cid_save, idx, &edited);
                                                    this.editing_segment = None;
                                                    this.select_conversation(&cid_save, cx);
                                                    this.status_toast = Some(
                                                        i18n::tr(
                                                            this.lang,
                                                            "구간 텍스트를 수정했습니다",
                                                            "Updated segment text",
                                                        )
                                                        .into(),
                                                    );
                                                }
                                            }),
                                        )
                                        .child(i18n::tr(lang, "저장", "Save")),
                                )
                                .child(
                                    div()
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(p.border)
                                        .text_xs()
                                        .text_color(p.text)
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.editing_segment = None;
                                                cx.notify();
                                            }),
                                        )
                                        .child(i18n::tr(lang, "취소", "Cancel")),
                                ),
                        ),
                );
            } else {
                let initial_text = seg.text.clone();
                let mem_text = seg.text.clone();
                let cid_edit = cid.clone();
                let cid_mem = cid.clone();
                let cid_toggle = cid.clone();
                let showing_raw =
                    self.show_raw_segments.contains(&(cid.clone(), idx)) && seg.raw_text.is_some();
                let displayed_text = if showing_raw {
                    seg.raw_text.as_deref().unwrap_or(&seg.text)
                } else {
                    &seg.text
                };
                let sync_ref = retained_audio.as_ref().and_then(|(_, _, s)| s.as_ref());
                let seg_display = segment_display_seconds(seg, conv, sync_ref);
                let seg_start = segment_seek_seconds(seg, conv, sync_ref);
                let audio_dur = retained_audio.as_ref().and_then(|(_, d, _)| *d);
                let past_audio = audio_dur.is_some_and(|dur| seg_display > dur + 0.5);
                let seg_audio = retained_audio
                    .as_ref()
                    .filter(|_| !past_audio)
                    .map(|(path, _, _)| path.clone());
                let is_seg_playing = is_playing_this && active_seg_idx == Some(idx);
                let seg_rel_ms = (seg_display.max(0.0) * 1_000.0).round() as i64;
                let seg_abs_ms = seg
                    .start_at
                    .unwrap_or_else(|| conv.created_at.saturating_add(seg_rel_ms));
                let ts_label = format_segment_timestamp(
                    seg_abs_ms,
                    seg_rel_ms,
                    local_tz_offset_minutes(seg_abs_ms),
                );
                panel = panel.child(
                        div()
                            .flex()
                            .justify_between()
                            .items_start()
                            .w_full()
                            .min_w_0()
                            .gap(px(12.))
                            .py(px(6.))
                            .border_b_1()
                            .border_color(p.bg)
                            .text_sm()
                            .text_color(p.text)
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(px(8.))
                                    .flex_1()
                                    .min_w_0()
                                    .when_some(seg_audio, |d, audio_path| {
                                        let cid_jump = cid.clone();
                                        let ts_toast = ts_label.clone();
                                        d.child(
                                            div()
                                                .flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap(px(4.))
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded(px(4.))
                                                .bg(if is_seg_playing {
                                                    p.accent
                                                } else {
                                                    p.accent_soft
                                                })
                                                .text_xs()
                                                .text_color(if is_seg_playing {
                                                    p.on_accent
                                                } else {
                                                    p.on_accent_soft
                                                })
                                                .cursor_pointer()
                                                .on_mouse_down(
                                                    gpui::MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if is_seg_playing {
                                                            this.audio_player.stop();
                                                            this.playing_conversation_id = None;
                                                            this.playing_segment = None;
                                                        } else {
                                                            match this
                                                                .audio_player
                                                                .play_from(&audio_path, seg_start)
                                                            {
                                                                Ok(()) => {
                                                                    this.playing_conversation_id =
                                                                        Some(cid_jump.clone());
                                                                    this.playing_segment =
                                                                        Some((cid_jump.clone(), idx));
                                                                    this.status_toast = Some(match this.lang { Lang::Ko => format!("{ts_toast}부터 오디오 재생"
                                                                    ), Lang::En => format!("Playing audio from {ts_toast}"
                                                                    ) });
                                                                }
                                                                Err(err) => {
                                                                    this.status_toast = Some(match this.lang { Lang::Ko => format!("구간 재생 실패: {err}"
                                                                    ), Lang::En => format!("Segment playback failed: {err}"
                                                                    ) });
                                                                }
                                                            }
                                                        }
                                                        cx.notify();
                                                    }),
                                                )
                                                .child(assets::icon(
                                                    if is_seg_playing {
                                                        "icons/square.svg"
                                                    } else {
                                                        "icons/play.svg"
                                                    },
                                                    10.,
                                                    if is_seg_playing {
                                                        p.on_accent
                                                    } else {
                                                        p.on_accent_soft
                                                    },
                                                ))
                                                .child(ts_label.clone()),
                                        )
                                    })
                                    .when(retained_audio.is_none() || past_audio, |d| {
                                        d.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded(px(4.))
                                                .bg(p.elevated)
                                                .text_xs()
                                                .text_color(p.muted)
                                                .child(if past_audio {
                                                    match lang {
                                                        Lang::Ko => format!("{ts_label} (범위 밖)"),
                                                        Lang::En => format!("{ts_label} (past audio)"),
                                                    }
                                                } else {
                                                    ts_label.clone()
                                                }),
                                        )
                                    })
                                    .child({
                                        let seg_prefix = if showing_raw {
                                            match lang {
                                                Lang::Ko => format!("{speaker} (원문): "),
                                                Lang::En => format!("{speaker} (original): "),
                                            }
                                        } else {
                                            format!("{speaker}: ")
                                        };
                                        let seg_full = format!("{seg_prefix}{displayed_text}");
                                        let seg_target = search_nav::MatchTarget::Segment {
                                            index: idx,
                                            showing_raw,
                                        };
                                        let seg_spans = search_index
                                            .segment_ranges
                                            .get(idx)
                                            .map(|ranges| {
                                                search_nav::build_highlight_spans(
                                                    &seg_full,
                                                    ranges,
                                                    seg_prefix.len(),
                                                    search_index
                                                        .active_local_for(active_global, &seg_target),
                                                )
                                            })
                                            .unwrap_or_default();
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(render_highlighted_text(
                                                seg_full,
                                                seg_spans,
                                                p,
                                            ))
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .flex_shrink_0()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.accent)
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.segment_edit_input.update(
                                                        cx,
                                                        |inp, cx| {
                                                            inp.set_value(initial_text.clone(), cx);
                                                        },
                                                    );
                                                    this.editing_segment =
                                                        Some((cid_edit.clone(), idx));
                                                    cx.notify();
                                                }),
                                            )
                                            .child(i18n::tr(lang, "편집", "Edit")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.muted)
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    let content = mem_text.trim().to_owned();
                                                    if let Some(engine) = &this.engine
                                                        && !content.is_empty()
                                                    {
                                                        let mem = Memory {
                                                            id: new_id(),
                                                            content,
                                                            category: "fact".into(),
                                                            created_at: now_ms(),
                                                            source_conversation_id: Some(
                                                                cid_mem.clone(),
                                                            ),
                                                        };
                                                        let _ = engine
                                                            .with_store(|s| s.save_memory(&mem));
                                                        this.refresh_data(cx);
                                                        this.status_toast = Some(
                                                            i18n::tr(
                                                                this.lang,
                                                                "이 발화를 메모리에 추가했습니다",
                                                                "Added segment to Memories",
                                                            )
                                                            .into(),
                                                        );
                                                        cx.notify();
                                                    }
                                                }),
                                            )
                                            .child(i18n::tr(lang, "메모리", "Remember")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.muted)
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener({
                                                    let cid = cid.clone();
                                                    move |this, _, _, cx| {
                                                        if let Some(engine) = &this.engine {
                                                            let _ = engine.edit_segment_text(
                                                                &cid,
                                                                idx,
                                                                "[REDACTED]",
                                                            );
                                                            this.select_conversation(&cid, cx);
                                                        }
                                                    }
                                                }),
                                            )
                                            .child(i18n::tr(lang, "가리기", "Hide")),
                                    )
                                    .when(seg.raw_text.is_some(), |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(p.muted)
                                                .cursor_pointer()
                                                .on_mouse_down(
                                                    gpui::MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        let key = (cid_toggle.clone(), idx);
                                                        if !this.show_raw_segments.remove(&key) {
                                                            this.show_raw_segments.insert(key);
                                                        }
                                                        cx.notify();
                                                    }),
                                                )
                                                .child(if showing_raw {
                                                    i18n::tr(lang, "교정본 보기", "Show Edited")
                                                } else {
                                                    i18n::tr(lang, "원문 보기", "Show Original")
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.accent)
                                                .cursor_pointer()
                                                .on_mouse_down(
                                                    gpui::MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if let Some(engine) = &this.engine {
                                                            let _ = engine
                                                                .restore_segment_raw_text(
                                                                    &cid, idx,
                                                                );
                                                            this.show_raw_segments
                                                                .remove(&(cid.clone(), idx));
                                                            this.select_conversation(&cid, cx);
                                                        }
                                                    }),
                                                )
                                                .child(i18n::tr(lang, "원문 복원", "Restore Original")),
                                        )
                                    }),
                            ),
                    );
            }
            if matches!(
                active_target.as_ref(),
                Some(search_nav::MatchTarget::Segment { index, .. }) if *index == idx
            ) {
                scroll_target_child = Some(child_idx);
            }
            child_idx += 1;
        }
        if self.conv_search_last_scrolled_token.get() != self.conv_search_scroll_token
            && let Some(target_ix) = scroll_target_child
        {
            scroll_handle.scroll_to_item(target_ix);
            self.conv_search_last_scrolled_token
                .set(self.conv_search_scroll_token);
        }
        outer.child(panel).into_any_element()
    }

    fn render_calendar(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let lang = self.lang;
        let tr = |k: Key| t(self.lang, k);
        let year = self.cal_year;
        let month = self.cal_month;
        let selected_day = self.cal_selected_day;
        let selected_iso = format!("{year:04}-{month:02}-{selected_day:02}");
        let today_ms = now_ms();
        let (today_y, today_m, today_d) =
            civil_from_unix_ms(today_ms, local_tz_offset_minutes(today_ms));

        let (grid_start, grid_end, _mid_tz) = self.calendar_grid_range_ms();
        let all_events = filter_events(
            &self.cal_events,
            &self.visible_calendar_ids,
            grid_start,
            grid_end,
        );
        let cells = month_grid_42_cells(year, month);
        let weekdays = [
            i18n::tr(lang, "일", "Sun"),
            i18n::tr(lang, "월", "Mon"),
            i18n::tr(lang, "화", "Tue"),
            i18n::tr(lang, "수", "Wed"),
            i18n::tr(lang, "목", "Thu"),
            i18n::tr(lang, "금", "Fri"),
            i18n::tr(lang, "토", "Sat"),
        ];

        let mut month_grid = div().flex().flex_col().gap(px(6.));
        let mut wd_row = div().flex().gap(px(6.));
        for wd in weekdays {
            wd_row = wd_row.child(
                div()
                    .flex_1()
                    .text_center()
                    .text_xs()
                    .text_color(p.subtle)
                    .child(wd),
            );
        }
        month_grid = month_grid.child(wd_row);

        for week in cells.chunks(7) {
            let mut row = div().flex().gap(px(6.));
            for cell in week.iter().copied() {
                let cell_tz = local_tz_offset_minutes(
                    crate::platform::calendar::days_from_civil(cell.year, cell.month, cell.day)
                        * 86_400_000
                        + 12 * 3_600_000,
                );
                let (cell_start, cell_end) =
                    cell_day_range_ms(cell.year, cell.month, cell.day, cell_tz);
                let rec_count = self
                    .cal_conversations
                    .iter()
                    .filter(|c| {
                        conv_overlaps_day(c.created_at, c.duration_ms, cell_start, cell_end)
                    })
                    .count();
                let ev_count = all_events
                    .iter()
                    .filter(|ev| event_overlaps_day(ev, cell.year, cell.month, cell.day, cell_tz))
                    .count();
                let is_selected = cell.in_month && cell.day == selected_day;
                let is_today = (cell.year, cell.month, cell.day) == (today_y, today_m, today_d);
                let day_label = format_cell_day_label(cell);
                let cell_bg = if is_selected {
                    p.accent_soft
                } else if cell.in_month {
                    p.surface
                } else {
                    p.bg
                };
                let numeral_color = if is_selected {
                    p.on_accent_soft
                } else if !cell.in_month {
                    p.subtle
                } else {
                    p.text
                };
                let cell_el = div()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .flex_1()
                    .min_h(px(68.))
                    .p(px(6.))
                    .rounded(px(10.))
                    .bg(cell_bg)
                    .border_2()
                    .border_color(if is_today {
                        p.today_ring
                    } else if is_selected {
                        p.accent
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            let month_changed = apply_calendar_date_click(
                                &mut this.cal_year,
                                &mut this.cal_month,
                                &mut this.cal_selected_day,
                                &mut this.cal_selected_conversation_id,
                                cell.year,
                                cell.month,
                                cell.day,
                            );
                            if month_changed {
                                this.refresh_calendar_data();
                            }
                            cx.notify();
                        }),
                    )
                    .child(div().text_xs().text_color(numeral_color).child(day_label))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .when(rec_count > 0, |d| {
                                d.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(999.))
                                        .bg(if cell.in_month || is_selected {
                                            p.accent
                                        } else {
                                            p.cal_badge_muted
                                        })
                                        .text_xs()
                                        .text_color(if cell.in_month || is_selected {
                                            p.on_accent
                                        } else {
                                            p.muted
                                        })
                                        .child(format!("{rec_count}")),
                                )
                            })
                            .when(ev_count > 0, |d| {
                                d.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(999.))
                                        .bg(if cell.in_month || is_selected {
                                            p.ok
                                        } else {
                                            p.cal_badge_muted
                                        })
                                        .text_xs()
                                        .text_color(if cell.in_month || is_selected {
                                            p.on_ok
                                        } else {
                                            p.muted
                                        })
                                        .child(format!("{ev_count}")),
                                )
                            }),
                    );
                row = row.child(cell_el);
            }
            month_grid = month_grid.child(row);
        }

        let sel_tz = local_tz_offset_minutes(
            crate::platform::calendar::days_from_civil(year, month, selected_day) * 86_400_000
                + 12 * 3_600_000,
        );
        let (sel_start, sel_end) = cell_day_range_ms(year, month, selected_day, sel_tz);
        let day_convs: Vec<_> = self
            .cal_conversations
            .iter()
            .filter(|c| conv_overlaps_day(c.created_at, c.duration_ms, sel_start, sel_end))
            .cloned()
            .collect();
        let day_events: Vec<_> = all_events
            .iter()
            .filter(|ev| event_overlaps_day(ev, year, month, selected_day, sel_tz))
            .cloned()
            .collect();

        let mut agenda = ui::components::inset_group(p)
            .id("calendar-agenda-scroll")
            .w(px(340.))
            .flex_shrink_0()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(16.))
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_sm().text_color(p.text).child(selected_iso))
                    .child(div().text_xs().text_color(p.muted).child(match lang {
                        Lang::Ko => format!(
                            "녹음 {}건 · 선택된 로컬 일정 {}건",
                            day_convs.len(),
                            day_events.len()
                        ),
                        Lang::En => format!(
                            "Recordings: {} · Local events: {}",
                            day_convs.len(),
                            day_events.len()
                        ),
                    })),
            );
        if day_convs.is_empty() && day_events.is_empty() {
            agenda = agenda.child(ui::components::empty_state(
                "icons/calendar.svg",
                i18n::tr(
                    lang,
                    "선택한 날짜에 기록이 없습니다",
                    "No records for the selected date",
                ),
                i18n::tr(
                    lang,
                    "녹음을 남기거나 설정 → 로컬 캘린더에서 표시할 캘린더를 켜세요.",
                    "Record a session or enable calendars in Settings → Local Calendars.",
                ),
                p,
            ));
        } else {
            for ev in day_events {
                let cal_rgb = self
                    .local_calendars
                    .iter()
                    .find(|c| c.id == ev.calendar_id)
                    .map(|c| c.color_rgb)
                    .unwrap_or(0x2EC48A);
                let ev_time = if ev.all_day {
                    i18n::tr(lang, "종일", "All day").to_owned()
                } else {
                    let end_ms = ev.end_at.max(ev.start_at);
                    let dur_ms = end_ms.saturating_sub(ev.start_at);
                    let (sy, sm, sd) =
                        civil_from_unix_ms(ev.start_at, local_tz_offset_minutes(ev.start_at));
                    let (ey, em, ed) = civil_from_unix_ms(end_ms, local_tz_offset_minutes(end_ms));
                    let s = format_time_hms(ev.start_at, local_tz_offset_minutes(ev.start_at));
                    let e = format_time_hms(end_ms, local_tz_offset_minutes(end_ms));
                    let span_text = if (sy, sm, sd) == (ey, em, ed) {
                        format!("{}–{}", &s[..5], &e[..5])
                    } else {
                        format!("{sm}/{sd} {}–{em}/{ed} {}", &s[..5], &e[..5])
                    };
                    if dur_ms > 0 {
                        format!("{span_text} · {}", format_duration_ms(dur_ms))
                    } else {
                        span_text
                    }
                };
                agenda = agenda.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(p.elevated)
                        .child(
                            div()
                                .w(px(9.))
                                .h(px(9.))
                                .rounded(px(999.))
                                .bg(gpui::rgb(cal_rgb))
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.))
                                .child(div().text_xs().text_color(p.text).child(
                                    if ev.title.trim().is_empty() {
                                        i18n::tr(lang, "제목 없는 일정", "Untitled event")
                                            .to_owned()
                                    } else {
                                        ev.title
                                    },
                                ))
                                .child(div().text_xs().text_color(p.subtle).child(ev_time)),
                        ),
                );
            }
            for c in day_convs {
                let cid = c.id.clone();
                let title = if c.title.trim().is_empty() {
                    i18n::tr(lang, "(제목 없음)", "(Untitled)").into()
                } else {
                    c.title
                };
                let end_ms = c.created_at.saturating_add(c.duration_ms.max(0));
                let (sy, sm, sd) =
                    civil_from_unix_ms(c.created_at, local_tz_offset_minutes(c.created_at));
                let (ey, em, ed) = civil_from_unix_ms(end_ms, local_tz_offset_minutes(end_ms));
                let start_hm = format_time_hms(c.created_at, local_tz_offset_minutes(c.created_at));
                let end_hm = format_time_hms(end_ms, local_tz_offset_minutes(end_ms));
                let span_text = if (sy, sm, sd) == (ey, em, ed) {
                    format!("{}–{}", &start_hm[..5], &end_hm[..5])
                } else {
                    format!("{sm}/{sd} {}–{em}/{ed} {}", &start_hm[..5], &end_hm[..5])
                };
                let meta = format!("{span_text} · {}", format_duration_ms(c.duration_ms));
                agenda = agenda.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(p.accent_soft)
                        .cursor_pointer()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.open_conversation_in_calendar(&cid, cx);
                            }),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_xs()
                                .text_color(p.on_accent_soft)
                                .child(title),
                        )
                        .child(div().text_xs().text_color(p.on_accent_soft).child(meta)),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .flex_1()
            .min_h_0()
            .h_full()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(assets::icon("icons/calendar.svg", 20., p.accent))
                            .child(
                                div()
                                    .text_xl()
                                    .text_color(p.text)
                                    .child(tr(Key::HistoryCalendar)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(ui::components::soft_button(
                                i18n::tr(lang, "캘린더 필터", "Filter"),
                                Some("icons/sliders-horizontal.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    this.page = Page::Settings;
                                    this.settings_tab = SettingsTab::Calendar;
                                    cx.notify();
                                }),
                            ))
                            .child(ui::components::soft_button(
                                i18n::tr(lang, "새로고침", "Refresh"),
                                Some("icons/refresh-cw.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    this.calendar_auth = query_calendar_auth_state();
                                    this.local_calendars = list_local_calendars();
                                    this.refresh_calendar_data();
                                    this.status_toast =
                                        Some(i18n::tr(this.lang, "로컬 캘린더를 새로고침했습니다", "Refreshed local calendars").into());
                                    cx.notify();
                                }),
                            ))
                            .child(
                                ui::components::segmented_track(p)
                                    .child(ui::components::segmented_item(
                                        tr(Key::HistoryList),
                                        Some("icons/file-text.svg"),
                                        false,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            this.page = Page::History;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(ui::components::segmented_item(
                                        tr(Key::HistoryCalendar),
                                        Some("icons/calendar.svg"),
                                        true,
                                        p,
                                        cx.listener(|_, _, _, _| {}),
                                    )),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(ui::components::soft_button(
                                i18n::tr(lang, "이전 달", "Previous Month"),
                                None,
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    this.shift_calendar_month(-1, cx);
                                }),
                            ))
                            .child(
                                div()
                                    .px(px(10.))
                                    .text_sm()
                                    .text_color(p.text)
                                    .child(match lang { Lang::Ko => format!("{year}년 {month}월"), Lang::En => format!("{} {year}", en_month_name(month)) }),
                            )
                            .child(ui::components::soft_button(
                                i18n::tr(lang, "다음 달", "Next Month"),
                                None,
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    this.shift_calendar_month(1, cx);
                                }),
                            ))
                            .child(ui::components::soft_button(
                                i18n::tr(lang, "오늘", "Today"),
                                None,
                                false,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    let month_changed = apply_calendar_date_click(
                                        &mut this.cal_year,
                                        &mut this.cal_month,
                                        &mut this.cal_selected_day,
                                        &mut this.cal_selected_conversation_id,
                                        today_y,
                                        today_m,
                                        today_d,
                                    );
                                    if month_changed {
                                        this.refresh_calendar_data();
                                    }
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(16.))
                    .child(
                        div()
                            .id("calendar-grid-scroll")
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .p(px(10.))
                                    .rounded(px(14.))
                                    .bg(p.sidebar)
                                    .child(month_grid),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(i18n::tr(
                                        lang,
                                        "보라 배지: 녹음 건수 · 초록 배지: 로컬 일정 · 앰버 테두리: 오늘",
                                        "Purple badge: recordings · Green badge: local events · Amber ring: today",
                                    ))
                                    .child(match lang {
                                        Lang::Ko => format!(
                                            "(표시 중인 캘린더 {}개)",
                                            self.visible_calendar_ids.len()
                                        ),
                                        Lang::En => format!(
                                            "(Calendars shown: {})",
                                            self.visible_calendar_ids.len()
                                        ),
                                    }),
                            ),
                    )
                    .child({
                        let inline_conv = self.cal_selected_conversation_id.as_deref().and_then(
                            |cid| self.selected_conversation.as_ref().filter(|c| c.id == cid),
                        );
                        if let Some(conv) = inline_conv {
                            let back_bar = div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .w_full()
                                .min_w_0()
                                .pb(px(6.))
                                .border_b_1()
                                .border_color(p.border)
                                .child(
                                    ui::components::soft_button(
                                        i18n::tr(
                                            lang,
                                            "← 날짜 일정으로",
                                            "← Back to Date Agenda",
                                        ),
                                        None,
                                        false,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            this.cal_selected_conversation_id = None;
                                            cx.notify();
                                        }),
                                    )
                                    .flex_shrink_0(),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.subtle)
                                        .child(format!("{year:04}-{month:02}-{selected_day:02}")),
                                )
                                .into_any_element();
                            self.render_conversation_detail(
                                conv,
                                p,
                                "calendar-detail-scroll",
                                &self.calendar_detail_scroll,
                                Some(back_bar),
                                cx,
                            )
                        } else {
                            agenda.into_any_element()
                        }
                    }),
            )
            .into_any_element()
    }

    fn render_settings(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let lang = self.lang;
        type SettingsGroup<'a> = (
            &'static str,
            &'a [(SettingsTab, &'static str, &'static str)],
        );
        let processing_items = [
            (
                SettingsTab::Processing,
                i18n::tr(lang, "처리 구성", "Processing"),
                "icons/sliders-horizontal.svg",
            ),
            (
                SettingsTab::Models,
                i18n::tr(lang, "온디바이스 모델", "On-Device Models"),
                "icons/box.svg",
            ),
            (
                SettingsTab::CloudModels,
                i18n::tr(lang, "클라우드 모델", "Cloud Models"),
                "icons/cloud.svg",
            ),
            (
                SettingsTab::Acp,
                i18n::tr(lang, "로컬 ACP 에이전트", "Local ACP Agents"),
                "icons/plug.svg",
            ),
            (
                SettingsTab::Servers,
                i18n::tr(lang, "자체 서버", "Self-Hosted Servers"),
                "icons/server.svg",
            ),
            (
                SettingsTab::Queue,
                i18n::tr(lang, "대기열", "Queue"),
                "icons/hourglass.svg",
            ),
            (
                SettingsTab::Speakers,
                i18n::tr(lang, "화자 이름 사전", "Speaker Directory"),
                "icons/users.svg",
            ),
        ];
        let audio_items = [
            (
                SettingsTab::Audio,
                i18n::tr(lang, "오디오 · 기기", "Audio · Devices"),
                "icons/audio-lines.svg",
            ),
            (
                SettingsTab::Calendar,
                i18n::tr(lang, "로컬 캘린더", "Local Calendars"),
                "icons/calendar.svg",
            ),
        ];
        let editing_items = [
            (
                SettingsTab::Replacements,
                i18n::tr(lang, "용어 · 치환", "Terms · Replacements"),
                "icons/pencil.svg",
            ),
            (
                SettingsTab::Vault,
                i18n::tr(lang, "Markdown 노트", "Markdown Notes"),
                "icons/file-text.svg",
            ),
            (
                SettingsTab::Mcp,
                i18n::tr(lang, "MCP 서버", "MCP Server"),
                "icons/plug.svg",
            ),
        ];
        let data_items = [
            (
                SettingsTab::General,
                i18n::tr(lang, "일반", "General"),
                "icons/settings.svg",
            ),
            (
                SettingsTab::Permissions,
                i18n::tr(lang, "권한 관리", "Permissions"),
                "icons/shield-check.svg",
            ),
            (
                SettingsTab::Backup,
                i18n::tr(lang, "백업", "Backup"),
                "icons/download.svg",
            ),
            (
                SettingsTab::Stats,
                i18n::tr(lang, "통계", "Stats"),
                "icons/history.svg",
            ),
        ];
        let groups: [SettingsGroup<'_>; 4] = [
            (
                i18n::tr(lang, "처리 · AI", "Processing · AI"),
                &processing_items,
            ),
            (
                i18n::tr(lang, "오디오 · 기기", "Audio · Devices"),
                &audio_items,
            ),
            (
                i18n::tr(lang, "편집 · 자동화", "Editing · Automation"),
                &editing_items,
            ),
            (i18n::tr(lang, "데이터 · 앱", "Data · App"), &data_items),
        ];
        let mut nav_pane = div()
            .id("settings-nav-scroll")
            .flex()
            .flex_col()
            .gap(px(2.))
            .w(px(200.))
            .min_h_0()
            .overflow_y_scroll()
            .flex_shrink_0();
        for (group_title, items) in groups {
            nav_pane = nav_pane.child(ui::components::section_label(group_title, p));
            for &(tab, label, icon_path) in items {
                let active = self.settings_tab == tab;
                nav_pane = nav_pane.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(8.))
                        .bg(if active { p.accent_soft } else { p.bg })
                        .text_sm()
                        .text_color(if active { p.on_accent_soft } else { p.text })
                        .cursor_pointer()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.settings_tab = tab;
                                this.refresh_data(cx);
                                if tab == SettingsTab::Permissions {
                                    this.refresh_permissions(false, cx);
                                }
                                cx.notify();
                            }),
                        )
                        .child(assets::icon(
                            icon_path,
                            14.,
                            if active { p.accent } else { p.muted },
                        ))
                        .child(label),
                );
            }
        }
        let tab_title = groups
            .iter()
            .flat_map(|(_, items)| items.iter())
            .find(|(t, _, _)| *t == self.settings_tab)
            .map(|(_, label, _)| *label)
            .unwrap_or(i18n::tr(lang, "설정", "Settings"));
        let tab_desc = settings_tab_description(self.settings_tab, lang);

        let content = match self.settings_tab {
            SettingsTab::General => {
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.))
                    .child(ui::components::section_label(i18n::tr(lang, "앱 표시 언어", "Display Language"), p))
                    .child(
                        ui::components::inset_group(p).child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .p(px(16.))
                                .child({
                                    let mut track = ui::components::segmented_track(p).self_start();
                                    for (code, label) in [
                                        ("", i18n::tr(lang, "시스템 기본 (OS)", "System Default (OS)")),
                                        ("en", "English"),
                                        ("ko", i18n::tr(lang, "한국어", "Korean")),
                                    ] {
                                        let active = self.app_language == code;
                                        let code_owned = code.to_owned();
                                        track = track.child(ui::components::segmented_item(
                                            label,
                                            None,
                                            active,
                                            p,
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(engine) = &this.engine
                                                    && let Ok(mut s) = engine.settings()
                                                {
                                                    s.app_language = code_owned.clone();
                                                    let _ = engine.save_settings(&s);
                                                }
                                                this.app_language = code_owned.clone();
                                                this.lang = Lang::from_setting(&code_owned);
                                                this.refresh_localized_ui(cx);
                                                let new_label = match code_owned.as_str() {
                                                    "en" => "English",
                                                    "ko" => i18n::tr(this.lang, "한국어", "Korean"),
                                                    _ => i18n::tr(
                                                        this.lang,
                                                        "시스템 기본 (OS)",
                                                        "System Default (OS)",
                                                    ),
                                                };
                                                this.status_toast = Some(match this.lang {
                                                    Lang::Ko => format!("표시 언어 변경: {new_label}"),
                                                    Lang::En => format!("Display language: {new_label}"),
                                                });
                                                cx.notify();
                                            }),
                                        ));
                                    }
                                    track
                                })
                                .child(div().text_xs().text_color(p.subtle).child(
                                    i18n::tr(lang, "시스템 기본은 OS 언어를 따르며 비한국어는 English를 씁니다.", "System Default follows your OS language and falls back to English."),
                                )),
                        ),
                    )
                    .child(ui::components::section_label(
                        i18n::tr(lang, "원본 오디오 보관", "Raw Audio Retention"),
                        p,
                    ))
                    .child(ui::components::inset_group(p).child(ui::components::setting_row(
                        retention_label(self.audio_retention, lang),
                        i18n::tr(
                            lang,
                            "원본 오디오 보관 정책은 '처리 구성' 탭에서 전사·요약 정책과 함께 관리합니다.",
                            "Raw audio retention is managed alongside STT/LLM policies under Processing.",
                        ),
                        ui::components::soft_button(
                            i18n::tr(lang, "처리 구성으로 이동", "Open Processing"),
                            Some("icons/sliders-horizontal.svg"),
                            false,
                            p,
                            cx.listener(|this, _, _, cx| {
                                this.settings_tab = SettingsTab::Processing;
                                cx.notify();
                            }),
                        ),
                        p,
                    )))
                    .child(ui::components::hairline(p))
                    .child(ui::components::section_label(
                        i18n::tr(lang, "데스크톱 동작 · 위젯", "Desktop Behavior · Widgets"),
                        p,
                    ))
                    .child(
                        ui::components::inset_group(p)
                            .child(ui::components::setting_row(
                                i18n::tr(lang, "글로벌 단축키 (기본 꺼짐)", "Global Shortcuts (Off by default)"),
                                i18n::tr(
                                    lang,
                                    "앱이 포커스되어 있을 때는 ⇧⌘R/P/M/C가 항상 동작합니다. 전역 단축키 리스너는 손쉬운 사용 권한이 필요한 후속 도우미로 연결 예정이며, 현재는 기본값(꺼짐) 선택 상태를 저장합니다.",
                                    "In-app shortcuts (⇧⌘R/P/M/C) always work while focused. System-wide global listeners require a future Accessibility helper; this toggle currently stores your preference (off by default).",
                                ),
                                ui::components::toggle_switch(
                                    self.global_shortcuts_enabled,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.global_shortcuts_enabled;
                                        if let Some(engine) = &this.engine {
                                            let _ = engine.with_store(|s| {
                                                s.put("macos_global_shortcuts_enabled", &next)
                                            });
                                        }
                                        this.global_shortcuts_enabled = next;
                                        this.status_toast = Some(
                                            if next {
                                                i18n::tr(
                                                    this.lang,
                                                    "글로벌 단축키 설정을 켰습니다(전역 리스너는 추후 연결)",
                                                    "Global shortcuts preference enabled (listener pending)",
                                                )
                                            } else {
                                                i18n::tr(
                                                    this.lang,
                                                    "글로벌 단축키 설정을 껐습니다",
                                                    "Global shortcuts preference disabled",
                                                )
                                            }
                                            .into(),
                                        );
                                        cx.notify();
                                    }),
                                ),
                                p,
                            ))
                            .child(ui::components::hairline(p))
                            .child(ui::components::setting_row(
                                i18n::tr(
                                    lang,
                                    "화상회의 마이크 감지 배너 (기본 꺼짐)",
                                    "Video Call Mic Detection Banner (Off by default)",
                                ),
                                i18n::tr(
                                    lang,
                                    "켜도 자동으로 녹음하지 않고 알림 배너만 띄우는 정책입니다. 실시간 마이크 점유 감지는 후속 CoreAudio 모니터로 연결 예정이며, 현재는 선택 상태를 저장합니다.",
                                    "Never auto-records; only shows a reminder banner when enabled. Live mic-occupancy monitoring requires a future CoreAudio monitor; this toggle currently stores your preference.",
                                ),
                                ui::components::toggle_switch(
                                    self.meeting_detection_banner_enabled,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.meeting_detection_banner_enabled;
                                        if let Some(engine) = &this.engine {
                                            let _ = engine.with_store(|s| {
                                                s.put(
                                                    "macos_meeting_detection_banner_enabled",
                                                    &next,
                                                )
                                            });
                                        }
                                        this.meeting_detection_banner_enabled = next;
                                        this.status_toast = Some(
                                            if next {
                                                i18n::tr(
                                                    this.lang,
                                                    "화상회의 감지 배너 설정을 켰습니다(자동 녹음 안 함)",
                                                    "Video call banner preference enabled (never auto-records)",
                                                )
                                            } else {
                                                i18n::tr(
                                                    this.lang,
                                                    "화상회의 감지 배너 설정을 껐습니다",
                                                    "Video call banner preference disabled",
                                                )
                                            }
                                            .into(),
                                        );
                                        cx.notify();
                                    }),
                                ),
                                p,
                            ))
                            .child(ui::components::hairline(p))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .px(px(18.))
                                    .py(px(14.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(p.text)
                                                    .child(i18n::tr(
                                                        lang,
                                                        "위젯 기본 입력 소스",
                                                        "Widget Default Input Source",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.muted)
                                                    .child(i18n::tr(
                                                        lang,
                                                        "메뉴 막대와 바탕화면 위젯에서 사용할 기본 입력 소스입니다. 메뉴 막대 '입력 소스' 서브메뉴나 위젯 칩에서도 바로 바꿀 수 있습니다.",
                                                        "Default input source for the menu bar and desktop widget. You can also switch directly from the menu bar submenu or widget chips.",
                                                    )),
                                            ),
                                    )
                                    .child({
                                        let active_widget_src = self.effective_widget_input_source();
                                        let mut track = ui::components::segmented_track(p).self_start();
                                        for mode in MENU_CAPTURE_MODES {
                                            let active = active_widget_src == mode;
                                            let label = source_menu_label(lang, mode);
                                            track = track.child(ui::components::segmented_item(
                                                label,
                                                None,
                                                active,
                                                p,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.set_widget_input_source(mode, cx);
                                                    let name = source_menu_label(this.lang, mode);
                                                    this.status_toast = Some(if this.recording {
                                                        match this.lang {
                                                            Lang::Ko => format!(
                                                                "위젯 기본 입력 소스 저장: {name} (다음 녹음부터 적용)"
                                                            ),
                                                            Lang::En => format!(
                                                                "Widget default source saved: {name} (applies to next recording)"
                                                            ),
                                                        }
                                                    } else {
                                                        match this.lang {
                                                            Lang::Ko => format!(
                                                                "위젯 기본 입력 소스 변경: {name}"
                                                            ),
                                                            Lang::En => format!(
                                                                "Widget default source: {name}"
                                                            ),
                                                        }
                                                    });
                                                    cx.notify();
                                                }),
                                            ));
                                        }
                                        track
                                    }),
                            )
                            .child(ui::components::hairline(p))
                            .child(ui::components::setting_row(
                                i18n::tr(lang, "메뉴 막대 · 데스크톱 위젯", "Menu Bar · Desktop Widget"),
                                i18n::tr(
                                    lang,
                                    "메뉴 막대 위젯은 바로 동작합니다. 바탕화면 위젯은 Apple 개발자 서명 팀으로 빌드할 때 활성화됩니다.",
                                    "The menu bar widget is active now. Desktop WidgetKit activates when built with an Apple developer signing team.",
                                ),
                                div()
                                    .flex_shrink_0()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(999.))
                                    .bg(p.elevated)
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(i18n::tr(lang, "메뉴 막대 활성", "Menu bar active")),
                                p,
                            )),
                    )
            }
            SettingsTab::Processing => self.render_processing_tab(p, cx),
            SettingsTab::CloudModels => self.render_cloud_models_tab(p, cx),
            SettingsTab::Acp => self.render_acp_tab(p, cx),
            SettingsTab::Servers => self.render_servers_tab(p, cx),
            SettingsTab::Permissions => self.render_permissions_tab(p, cx),
            SettingsTab::Audio => {
                let ids = omi_gatt_ids();
                let ble_auth = bluetooth_auth_state();
                let ble_snap = self.ble_central.as_ref().map(|c| c.snapshot());
                let is_scanning = ble_snap.as_ref().is_some_and(|s| s.scanning);
                let tap_active = self.tap_handle.as_ref().map(|t| {
                    (
                        t.tap_id(),
                        t.aggregate_id(),
                        t.frames_captured.load(Ordering::Relaxed),
                    )
                });
                let mut col = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.))
                    .child(ui::components::section_label(i18n::tr(lang, "마이크 입력 장치", "Microphone Input Device"), p));

                let mut mic_group = ui::components::inset_group(p);
                for (i, dev) in self.input_devices.iter().enumerate() {
                    let uid = dev.uid.clone();
                    let active = self.selected_device_uid.as_deref() == Some(uid.as_str());
                    if i > 0 {
                        mic_group = mic_group.child(ui::components::hairline(p));
                    }
                    mic_group = mic_group.child(ui::components::setting_row(
                        format!(
                            "{}{}",
                            dev.name,
                            if dev.is_default { i18n::tr(lang, " [기본]", " [Default]") } else { "" }
                        ),
                        format!("{} Hz · {}ch", dev.sample_rate, dev.input_channels),
                        if active {
                            ui::components::soft_button(
                                i18n::tr(lang, "선택됨", "Selected"),
                                Some("icons/check.svg"),
                                false,
                                p,
                                cx.listener(|_, _, _, _| {}),
                            )
                            .into_any_element()
                        } else {
                            ui::components::soft_button(
                                i18n::tr(lang, "선택", "Select"),
                                None,
                                false,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    this.select_input_device(uid.clone(), cx);
                                }),
                            )
                            .into_any_element()
                        },
                        p,
                    ));
                }
                col = col
                    .child(mic_group)
                    .child(ui::components::section_label(
                        i18n::tr(lang, "시스템 오디오 캡처 · 진단", "System Audio Capture · Diagnostics"),
                        p,
                    ))
                    .child(ui::components::inset_group(p).child(ui::components::setting_row(
                        i18n::tr(lang, "시스템 소리 캡처 시험", "System Audio Capture Test"),
                        if let Some((tid, aid, frames)) = tap_active {
                            match lang { Lang::Ko => format!("실행 중 · tap={tid}, agg={aid}, 수집 {frames} 샘플 (화면 녹화 권한 불필요)"), Lang::En => format!("Running · tap={tid}, agg={aid}, {frames} samples captured (no Screen Recording permission needed)") }
                        } else if let Some(err) = &self.tap_error {
                            match lang { Lang::Ko => format!("오류: {err}"), Lang::En => format!("Error: {err}") }
                        } else if process_tap_supported() {
                            i18n::tr(lang, "회의 앱(Zoom/Meet/Teams) 상대방 소리를 녹음하기 전에 정상 수집되는지 점검할 때 사용합니다. 평소에는 '실시간 → 시스템 소리'로 바로 녹음하세요.", "Use this to verify remote audio capture before recording calls (Zoom/Meet/Teams). Normally record directly from Live → System Audio.").into()
                        } else {
                            i18n::tr(lang, "macOS 14.4 이상이 필요합니다.", "Requires macOS 14.4 or later.").into()
                        },
                        if tap_active.is_some() {
                            ui::components::soft_button(
                                i18n::tr(lang, "점검 중지", "Stop Test"),
                                Some("icons/square.svg"),
                                true,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    let _ = this.tap_handle.take();
                                    this.status_toast =
                                        Some(i18n::tr(this.lang, "시스템 오디오 점검을 중지했습니다", "Stopped system audio test").into());
                                    cx.notify();
                                }),
                            )
                            .into_any_element()
                        } else {
                            ui::components::soft_button(
                                i18n::tr(lang, "점검 시작", "Start Test"),
                                Some("icons/monitor.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    let eng_opt = this.engine.clone();
                                    match ProcessTapCaptureHandle::start_global_mono(move |pcm| {
                                        if let Some(e) = &eng_opt {
                                            e.mic_pcm(&weft_core::audio::pcm_to_bytes(pcm));
                                        }
                                    }) {
                                        Ok(handle) => {
                                            let tid = handle.tap_id();
                                            let aid = handle.aggregate_id();
                                            this.tap_error = None;
                                            this.tap_handle = Some(handle);
                                            this.status_toast = Some(match this.lang { Lang::Ko => format!("Process Tap 점검 시작 (tap={tid}, agg={aid})"
                                            ), Lang::En => format!("Started Process Tap test (tap={tid}, agg={aid})"
                                            ) });
                                        }
                                        Err(err) => {
                                            this.tap_error = Some(err.clone());
                                            this.status_toast =
                                                Some(match this.lang { Lang::Ko => format!("Process Tap 실패: {err}"), Lang::En => format!("Process Tap failed: {err}") });
                                        }
                                    }
                                    cx.notify();
                                }),
                            )
                            .into_any_element()
                        },
                        p,
                    )))
                    .child(ui::components::section_label(
                        i18n::tr(lang, "Omi 웨어러블 (Bluetooth LE)", "Omi Wearable (Bluetooth LE)"),
                        p,
                    ));

                let mut ble_group =
                    ui::components::inset_group(p).child(ui::components::setting_row(
                        i18n::tr(lang, "주변 Omi 기기 검색 및 연결", "Scan and Connect Nearby Omi Devices"),
                        match lang {
                            Lang::Ko => format!(
                                "Omi 웨어러블을 Mac에 직접 붙여 오디오와 밀린 녹음을 받습니다. (블루투스 권한: {})",
                                ble_auth_label(ble_auth, lang)
                            ),
                            Lang::En => format!(
                                "Pair an Omi wearable directly with your Mac to stream audio and sync backlog. (Bluetooth permission: {})",
                                ble_auth_label(ble_auth, lang)
                            ),
                        },
                        ui::components::primary_button(
                            if is_scanning { i18n::tr(lang, "검색 중지", "Stop Scan") } else { i18n::tr(lang, "기기 검색", "Scan Devices") },
                            Some("icons/bluetooth.svg"),
                            p,
                            cx.listener(|this, _, _, cx| {
                                let central = this.ensure_ble_central();
                                if central.snapshot().scanning {
                                    central.stop_scan();
                                    this.ble.disconnect();
                                    this.status_toast = Some(i18n::tr(this.lang, "Omi BLE 검색을 중지했습니다", "Stopped Omi BLE scan").into());
                                } else {
                                    central.start_scan();
                                    this.ble.start_scan();
                                    this.status_toast = Some(i18n::tr(this.lang, "주변 Omi 기기를 검색 중…", "Scanning for nearby Omi devices…").into());
                                }
                                cx.notify();
                            }),
                        ),
                        p,
                    ));
                if let Some(ref snap) = ble_snap {
                    if let Some(name) = &snap.connected_name {
                        ble_group = ble_group.child(ui::components::hairline(p)).child(
                            ui::components::setting_row(
                                match lang { Lang::Ko => format!("연결됨: {name}"), Lang::En => format!("Connected: {name}") },
                                match lang { Lang::Ko => format!("배터리: {} · 패킷: {} · 밀린 녹음: {}초",
                                    snap.battery_pct
                                        .map(|b| format!("{b}%"))
                                        .unwrap_or_else(|| "-".into()),
                                    snap.audio_packets,
                                    self.ble.pending_recordings
                                ), Lang::En => format!("Battery: {} · Packets: {} · Backlog: {}s",
                                    snap.battery_pct
                                        .map(|b| format!("{b}%"))
                                        .unwrap_or_else(|| "-".into()),
                                    snap.audio_packets,
                                    self.ble.pending_recordings
                                ) },
                                ui::components::soft_button(
                                    i18n::tr(lang, "연결 해제", "Disconnect"),
                                    Some("icons/x.svg"),
                                    true,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(c) = &this.ble_central {
                                            c.disconnect();
                                        }
                                        this.ble.disconnect();
                                        cx.notify();
                                    }),
                                ),
                                p,
                            ),
                        );
                    }
                    if let Some(err) = &snap.last_error {
                        ble_group = ble_group.child(
                            div()
                                .px(px(18.))
                                .py(px(8.))
                                .text_xs()
                                .text_color(p.danger)
                                .child(match lang { Lang::Ko => format!("BLE 오류: {err}"), Lang::En => format!("BLE error: {err}") }),
                        );
                    }
                    for dev in &snap.discovered {
                        let pid = dev.id.clone();
                        ble_group = ble_group.child(ui::components::hairline(p)).child(
                            ui::components::setting_row(
                                dev.name.clone(),
                                match lang { Lang::Ko => format!("신호 세기: {} dBm", dev.rssi), Lang::En => format!("Signal strength: {} dBm", dev.rssi) },
                                ui::components::primary_button(
                                    i18n::tr(lang, "연결", "Connect"),
                                    Some("icons/bluetooth.svg"),
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(c) = &this.ble_central {
                                            c.stop_scan();
                                            let ok = c.connect_peripheral(&pid);
                                            this.status_toast = Some(if ok {
                                                i18n::tr(this.lang, "Omi 기기에 연결을 요청했습니다", "Requested connection to Omi device").into()
                                            } else {
                                                i18n::tr(this.lang, "연결 대상 기기를 찾지 못했습니다", "Could not find target Omi device").into()
                                            });
                                            cx.notify();
                                        }
                                    }),
                                ),
                                p,
                            ),
                        );
                    }
                }
                let diag_expanded = self.show_omi_diagnostics;
                let omi_connected = ble_snap
                    .as_ref()
                    .is_some_and(|s| s.connected_id.is_some());
                let cur_mic_gain = ble_snap.as_ref().and_then(|s| s.mic_gain);
                let cur_led_dim = ble_snap.as_ref().and_then(|s| s.led_dim);
                let cur_has_storage = ble_snap.as_ref().is_some_and(|s| s.has_storage);
                let cur_storage_raw = ble_snap
                    .as_ref()
                    .and_then(|s| s.storage_control_raw.clone());
                let cur_codec = ble_snap.as_ref().and_then(|s| s.codec_id);
                let storage_info = cur_storage_raw
                    .as_deref()
                    .and_then(|raw| weft_core::device::DeviceStorage::parse(raw, cur_codec));
                let is_sd_syncing = matches!(self.sd_sync_state, SdSyncUiState::Syncing(_));
                let omi_controls_group = ui::components::inset_group(p)
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "물리 버튼 · 1회 누르기", "Button · Single Tap"),
                        i18n::tr(
                            lang,
                            "Omi 버튼을 한 번 눌렀을 때 실행할 동작입니다.",
                            "Action triggered when pressing the Omi button once.",
                        ),
                        {
                            let mut track = ui::components::segmented_track(p).flex_wrap();
                            for action in prefs::ALL_BUTTON_ACTIONS {
                                track = track.child(ui::components::segmented_item(
                                    button_action_label(action, lang),
                                    None,
                                    self.button_single_tap == action,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        this.save_button_action(false, action, cx);
                                    }),
                                ));
                            }
                            track
                        },
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "물리 버튼 · 2회 누르기", "Button · Double Tap"),
                        i18n::tr(
                            lang,
                            "Omi 버튼을 빠르게 두 번 눌렀을 때 실행할 동작입니다.",
                            "Action triggered when double-tapping the Omi button.",
                        ),
                        {
                            let mut track = ui::components::segmented_track(p).flex_wrap();
                            for action in prefs::ALL_BUTTON_ACTIONS {
                                track = track.child(ui::components::segmented_item(
                                    button_action_label(action, lang),
                                    None,
                                    self.button_double_tap == action,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        this.save_button_action(true, action, cx);
                                    }),
                                ));
                            }
                            track
                        },
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "버튼 기본값 복원", "Reset Button Actions"),
                        if prefs::has_default_button_actions(
                            self.button_single_tap,
                            self.button_double_tap,
                        ) {
                            i18n::tr(lang, "현재 기본값(1회: 질문하기 · 2회: 대화 저장)이 적용돼 있습니다.", "Currently using defaults (Single: Ask · Double: Save).")
                        } else {
                            i18n::tr(lang, "1회 누르기=질문하기, 2회 누르기=대화 저장으로 되돌립니다.", "Restore Single=Ask and Double=Save Conversation.")
                        },
                        ui::components::soft_button(
                            i18n::tr(lang, "기본값 복원", "Reset"),
                            Some("icons/refresh-cw.svg"),
                            false,
                            p,
                            cx.listener(|this, _, _, cx| {
                                this.save_button_action(
                                    false,
                                    prefs::DEFAULT_SINGLE_TAP_ACTION,
                                    cx,
                                );
                                this.save_button_action(
                                    true,
                                    prefs::DEFAULT_DOUBLE_TAP_ACTION,
                                    cx,
                                );
                            }),
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "Omi 마이크 게인 (0–8)", "Omi Mic Gain (0–8)"),
                        if !omi_connected {
                            i18n::tr(
                                lang,
                                "Omi 기기를 연결하면 게인을 읽고 조정할 수 있습니다.",
                                "Connect an Omi device to read and adjust mic gain.",
                            )
                            .into()
                        } else if let Some(raw) = cur_mic_gain {
                            if raw > 8 {
                                match lang {
                                    Lang::Ko => {
                                        format!("현재 기기 응답값: {raw} (조정 범위 0–8)")
                                    }
                                    Lang::En => {
                                        format!("Current device value: {raw} (write range 0–8)")
                                    }
                                }
                            } else {
                                match lang {
                                    Lang::Ko => format!("현재 값: {raw} / 8 (조용함 2 · 보통 4 · 높음 6)"),
                                    Lang::En => format!("Current: {raw} / 8 (Quiet 2 · Normal 4 · High 6)"),
                                }
                            }
                        } else {
                            i18n::tr(
                                lang,
                                "기기에서 아직 읽지 못했습니다. 새로고침을 눌러 보세요.",
                                "Not read from device yet. Try Refresh.",
                            )
                            .into()
                        },
                        if omi_connected {
                            let val = cur_mic_gain.unwrap_or(4);
                            let mut ctrl = div().flex().flex_wrap().items_center().gap(px(4.));
                            ctrl = ctrl
                                .child(ui::components::soft_button(
                                    "-",
                                    None,
                                    false,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let next = clamp_omi_mic_gain(val.saturating_sub(1));
                                        if let Some(c) = &this.ble_central
                                            && c.write_mic_gain(next)
                                        {
                                            this.status_toast = Some(match this.lang {
                                                Lang::Ko => format!("Omi 마이크 게인: {next}"),
                                                Lang::En => format!("Omi mic gain: {next}"),
                                            });
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child(ui::components::soft_button(
                                    "+",
                                    None,
                                    false,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let next = clamp_omi_mic_gain(val.saturating_add(1));
                                        if let Some(c) = &this.ble_central
                                            && c.write_mic_gain(next)
                                        {
                                            this.status_toast = Some(match this.lang {
                                                Lang::Ko => format!("Omi 마이크 게인: {next}"),
                                                Lang::En => format!("Omi mic gain: {next}"),
                                            });
                                            cx.notify();
                                        }
                                    }),
                                ));
                            for (level, label) in [
                                (2u8, i18n::tr(lang, "조용함(2)", "Quiet(2)")),
                                (4u8, i18n::tr(lang, "보통(4)", "Normal(4)")),
                                (6u8, i18n::tr(lang, "높음(6)", "High(6)")),
                            ] {
                                ctrl = ctrl.child(ui::components::segmented_item(
                                    label,
                                    None,
                                    cur_mic_gain == Some(level),
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(c) = &this.ble_central
                                            && c.write_mic_gain(level)
                                        {
                                            this.status_toast = Some(match this.lang {
                                                Lang::Ko => format!("Omi 마이크 게인: {level}"),
                                                Lang::En => format!("Omi mic gain: {level}"),
                                            });
                                            cx.notify();
                                        }
                                    }),
                                ));
                            }
                            ctrl.into_any_element()
                        } else {
                            div()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(p.elevated)
                                .text_xs()
                                .text_color(p.subtle)
                                .child(i18n::tr(lang, "미연결", "Disconnected"))
                                .into_any_element()
                        },
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "Omi LED 밝기 (0–100%)", "Omi LED Brightness (0–100%)"),
                        if !omi_connected {
                            i18n::tr(
                                lang,
                                "Omi 기기를 연결하면 LED 밝기를 조정할 수 있습니다.",
                                "Connect an Omi device to adjust LED brightness.",
                            )
                            .into()
                        } else if let Some(val) = cur_led_dim {
                            match lang {
                                Lang::Ko => format!("현재 밝기: {val}%"),
                                Lang::En => format!("Current brightness: {val}%"),
                            }
                        } else {
                            i18n::tr(
                                lang,
                                "기기에서 아직 읽지 못했습니다. 새로고침을 눌러 보세요.",
                                "Not read from device yet. Try Refresh.",
                            )
                            .into()
                        },
                        if omi_connected {
                            let val = cur_led_dim.unwrap_or(50);
                            let mut ctrl = div().flex().flex_wrap().items_center().gap(px(4.));
                            ctrl = ctrl
                                .child(ui::components::soft_button(
                                    "-10%",
                                    None,
                                    false,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let next = clamp_omi_led_dim(val.saturating_sub(10));
                                        if let Some(c) = &this.ble_central
                                            && c.write_led_dim(next)
                                        {
                                            this.status_toast = Some(match this.lang {
                                                Lang::Ko => format!("Omi LED 밝기: {next}%"),
                                                Lang::En => format!("Omi LED brightness: {next}%"),
                                            });
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child(ui::components::soft_button(
                                    "+10%",
                                    None,
                                    false,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let next = clamp_omi_led_dim(val.saturating_add(10));
                                        if let Some(c) = &this.ble_central
                                            && c.write_led_dim(next)
                                        {
                                            this.status_toast = Some(match this.lang {
                                                Lang::Ko => format!("Omi LED 밝기: {next}%"),
                                                Lang::En => format!("Omi LED brightness: {next}%"),
                                            });
                                            cx.notify();
                                        }
                                    }),
                                ));
                            for pct in [0u8, 25, 50, 100] {
                                ctrl = ctrl.child(ui::components::segmented_item(
                                    format!("{pct}%"),
                                    None,
                                    cur_led_dim == Some(pct),
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(c) = &this.ble_central
                                            && c.write_led_dim(pct)
                                        {
                                            this.status_toast = Some(match this.lang {
                                                Lang::Ko => format!("Omi LED 밝기: {pct}%"),
                                                Lang::En => format!("Omi LED brightness: {pct}%"),
                                            });
                                            cx.notify();
                                        }
                                    }),
                                ));
                            }
                            ctrl.into_any_element()
                        } else {
                            div()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(p.elevated)
                                .text_xs()
                                .text_color(p.subtle)
                                .child(i18n::tr(lang, "미연결", "Disconnected"))
                                .into_any_element()
                        },
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "SD 카드 밀린 녹음 동기화", "SD Card Backlog Sync"),
                        if !omi_connected {
                            i18n::tr(
                                lang,
                                "Omi 기기를 연결하면 SD 카드 상태를 확인하고 가져올 수 있습니다.",
                                "Connect an Omi device to check and import SD card recordings.",
                            )
                            .into()
                        } else if let SdSyncUiState::Syncing(pct) = self.sd_sync_state {
                            let pct_u8 = (pct.clamp(0.0, 1.0) * 100.0).round() as u8;
                            match lang {
                                Lang::Ko => format!("동기화 진행 중… {pct_u8}%"),
                                Lang::En => format!("Syncing… {pct_u8}%"),
                            }
                        } else if let SdSyncUiState::Failed(err) = &self.sd_sync_state {
                            match lang {
                                Lang::Ko => format!("동기화 오류: {err}"),
                                Lang::En => format!("Sync error: {err}"),
                            }
                        } else if !cur_has_storage {
                            i18n::tr(
                                lang,
                                "이 기기에서 SD 저장소 특성을 찾지 못했습니다.",
                                "No SD storage characteristic detected on this device.",
                            )
                            .into()
                        } else if let Some(info) = storage_info {
                            match lang {
                                Lang::Ko => format!(
                                    "밀린 녹음: {}초 · 사용: {} KB · 시계 유효: {}",
                                    info.pending_seconds,
                                    info.used_bytes / 1024,
                                    info.clock_valid
                                        .map(|v| if v { "예" } else { "아니오" })
                                        .unwrap_or("-"),
                                ),
                                Lang::En => format!(
                                    "Pending: {}s · Used: {} KB · Clock valid: {}",
                                    info.pending_seconds,
                                    info.used_bytes / 1024,
                                    info.clock_valid
                                        .map(|v| if v { "Yes" } else { "No" })
                                        .unwrap_or("-"),
                                ),
                            }
                        } else {
                            i18n::tr(
                                lang,
                                "상태 확인 버튼으로 SD 카드 잔여 녹음을 읽어 오세요.",
                                "Click Check to read pending SD card recordings.",
                            )
                            .into()
                        },
                        if omi_connected && cur_has_storage {
                            let mut ctrl = div().flex().flex_wrap().items_center().gap(px(6.));
                            ctrl = ctrl.child(ui::components::soft_button(
                                i18n::tr(lang, "상태 확인", "Check"),
                                Some("icons/refresh-cw.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(c) = &this.ble_central {
                                        let _ = c.refresh_device_settings();
                                        this.status_toast = Some(
                                            i18n::tr(
                                                this.lang,
                                                "Omi 기기·SD 상태를 다시 읽는 중…",
                                                "Refreshing Omi device & SD status…",
                                            )
                                            .into(),
                                        );
                                        cx.notify();
                                    }
                                }),
                            ));
                            if is_sd_syncing {
                                ctrl = ctrl.child(ui::components::soft_button(
                                    i18n::tr(lang, "동기화 취소", "Cancel Sync"),
                                    Some("icons/square.svg"),
                                    true,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        this.sd_syncing_flag.store(false, Ordering::SeqCst);
                                        if let Some(engine) = &this.engine {
                                            engine.sd_cancel();
                                        }
                                        if let Some(c) = &this.ble_central {
                                            let _ = c.set_storage_notify(false);
                                        }
                                        this.sd_sync_state = SdSyncUiState::Idle;
                                        cx.notify();
                                    }),
                                ));
                            } else if let Some(pending) = self.sd_pending {
                                ctrl = ctrl.child(ui::components::primary_button(
                                    i18n::tr(lang, "동기화 시작", "Start Sync"),
                                    Some("icons/download.svg"),
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let Some(engine) = this.engine.clone() else {
                                            return;
                                        };
                                        let Some(c) = &this.ble_central else {
                                            return;
                                        };
                                        if !c.set_storage_notify(true) {
                                            this.sd_sync_state = SdSyncUiState::Failed(
                                                i18n::tr(
                                                    this.lang,
                                                    "저장소 알림 구독 실패",
                                                    "Failed to subscribe to storage notifications",
                                                )
                                                .into(),
                                            );
                                            cx.notify();
                                            return;
                                        }
                                        match engine.sd_start(pending) {
                                            Ok(()) => {
                                                this.sd_syncing_flag.store(true, Ordering::SeqCst);
                                                this.sd_sync_state = SdSyncUiState::Syncing(0.0);
                                            }
                                            Err(err) => {
                                                let _ = c.set_storage_notify(false);
                                                this.sd_sync_state = SdSyncUiState::Failed(
                                                    engine_error_message(&err, this.lang),
                                                );
                                            }
                                        }
                                        cx.notify();
                                    }),
                                ));
                            }
                            if !is_sd_syncing {
                                if self.sd_confirm_clear {
                                    let is_ring = self.sd_pending.is_some_and(|p| p.ring);
                                    ctrl = ctrl
                                        .child(ui::components::soft_button(
                                            i18n::tr(lang, "비우기 확인", "Confirm Clear"),
                                            Some("icons/trash.svg"),
                                            true,
                                            p,
                                            cx.listener(move |this, _, _, cx| {
                                                let cmd =
                                                    weft_core::sdcard::Pending::clear_command(
                                                        is_ring,
                                                    );
                                                let ok = this
                                                    .ble_central
                                                    .as_ref()
                                                    .is_some_and(|c| c.send_storage_command(&cmd));
                                                if let Some(engine) = &this.engine {
                                                    engine.sd_cancel();
                                                    engine.sd_cleared(ok);
                                                }
                                                if let Some(c) = &this.ble_central {
                                                    let _ = c.refresh_storage_control();
                                                }
                                                this.sd_confirm_clear = false;
                                                this.status_toast = Some(if ok {
                                                    i18n::tr(
                                                        this.lang,
                                                        "Omi SD 카드 비우기 명령을 보냈습니다",
                                                        "Sent SD card clear command",
                                                    )
                                                    .into()
                                                } else {
                                                    i18n::tr(
                                                        this.lang,
                                                        "SD 카드 비우기 명령 전송 실패",
                                                        "Failed to send SD card clear command",
                                                    )
                                                    .into()
                                                });
                                                cx.notify();
                                            }),
                                        ))
                                        .child(ui::components::soft_button(
                                            i18n::tr(lang, "취소", "Cancel"),
                                            None,
                                            false,
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                this.sd_confirm_clear = false;
                                                cx.notify();
                                            }),
                                        ));
                                } else {
                                    ctrl = ctrl.child(ui::components::soft_button(
                                        i18n::tr(lang, "기기 비우기", "Clear Device"),
                                        Some("icons/trash.svg"),
                                        true,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            this.sd_confirm_clear = true;
                                            cx.notify();
                                        }),
                                    ));
                                }
                            }
                            ctrl.into_any_element()
                        } else {
                            div()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(p.elevated)
                                .text_xs()
                                .text_color(p.subtle)
                                .child(if omi_connected {
                                    i18n::tr(lang, "미지원", "Unavailable")
                                } else {
                                    i18n::tr(lang, "미연결", "Disconnected")
                                })
                                .into_any_element()
                        },
                        p,
                    ));
                col.child(ble_group)
                    .child(ui::components::section_label(
                        i18n::tr(
                            lang,
                            "Omi 버튼 · 게인 · LED · SD 동기화",
                            "Omi Buttons · Gain · LED · SD Sync",
                        ),
                        p,
                    ))
                    .child(omi_controls_group)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(div().text_xs().text_color(p.subtle).flex_1().min_w_0().child(
                                i18n::tr(
                                    lang,
                                    "원본 오디오 보관 기간은 '처리 구성'에서 전 수집원 공통으로 설정합니다.",
                                    "Raw audio retention is configured globally under Processing.",
                                ),
                            ))
                            .child(
                                ui::components::soft_button(
                                    if diag_expanded {
                                        i18n::tr(lang, "진단 정보 숨기기", "Hide Diagnostics")
                                    } else {
                                        i18n::tr(lang, "진단 정보 보기", "Show Diagnostics")
                                    },
                                    None,
                                    false,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        this.show_omi_diagnostics = !this.show_omi_diagnostics;
                                        if let Some(engine) = &this.engine {
                                            let _ = engine.with_store(|s| {
                                                s.put(
                                                    prefs::KEY_SHOW_OMI_DIAGNOSTICS,
                                                    &this.show_omi_diagnostics,
                                                )
                                            });
                                        }
                                        cx.notify();
                                    }),
                                ),
                            ),
                    )
                    .when(diag_expanded, |d| {
                        d.child(div().text_xs().text_color(p.subtle).child(match lang {
                            Lang::Ko => format!("진단용 Omi 서비스 UUID: {}", ids.omi_service),
                            Lang::En => format!("Diagnostic Omi service UUID: {}", ids.omi_service),
                        }))
                    })
            }
            SettingsTab::Models => self.render_models_tab(p, cx),
            SettingsTab::Calendar => {
                let auth_label = match self.calendar_auth {
                    CalendarAuthState::Authorized => i18n::tr(lang, "허용됨 (읽기 전용)", "Authorized (read-only)"),
                    CalendarAuthState::Denied => i18n::tr(lang, "거부됨 — 시스템 설정에서 허용 필요", "Denied — allow in System Settings"),
                    CalendarAuthState::NotDetermined => i18n::tr(lang, "아직 요청하지 않음", "Not determined"),
                };
                let auth_color = match self.calendar_auth {
                    CalendarAuthState::Authorized => p.ok,
                    CalendarAuthState::Denied => p.danger,
                    CalendarAuthState::NotDetermined => p.warn,
                };
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(ui::components::inset_group(p).child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .w_full()
                            .min_w_0()
                            .gap(px(16.))
                            .px(px(18.))
                            .py(px(14.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(div().w(px(8.)).h(px(8.)).flex_shrink_0().rounded(px(999.)).bg(auth_color))
                                            .child(div().text_sm().text_color(p.text).child(match lang {
                                                Lang::Ko => format!("EventKit 권한 · {auth_label}"),
                                                Lang::En => format!("EventKit permission · {auth_label}"),
                                            })),
                                    )
                                    .child(div().text_xs().text_color(p.muted).child(
                                        i18n::tr(lang, "선택한 캘린더 일정은 이 기기 안에서만 타임라인에 표시되며 외부로 전송되지 않습니다.", "Selected calendar events are shown only on this device and are never uploaded."),
                                    )),
                            )
                            .child(ui::components::primary_button(
                                i18n::tr(lang, "권한 요청 / 새로고침", "Request Access / Refresh"),
                                Some("icons/refresh-cw.svg"),
                                p,
                                cx.listener(|this, _, _, cx| {
                                    request_calendar_access();
                                    this.calendar_auth = query_calendar_auth_state();
                                    this.local_calendars = list_local_calendars();
                                    let n = now_ms();
                                    this.local_events = query_events_safe(
                                        this.calendar_auth,
                                        n - 365 * 86_400_000,
                                        n + 365 * 86_400_000,
                                    );
                                    this.status_toast =
                                        Some(i18n::tr(this.lang, "캘린더 권한과 목록을 다시 확인했습니다", "Refreshed calendar permission and list").into());
                                    cx.notify();
                                }),
                            )),
                    ));

                if self.local_calendars.is_empty() {
                    col = col.child(ui::components::inset_group(p).child(
                        ui::components::empty_state(
                            "icons/calendar.svg",
                            i18n::tr(lang, "표시할 로컬 캘린더가 없습니다", "No local calendars available"),
                            i18n::tr(lang, "권한을 허용한 뒤 새로고침을 누르면 iCloud·Google·로컬 캘린더가 계정별로 표시됩니다.", "Grant access and refresh to list iCloud, Google, and local calendars by account."),
                            p,
                        ),
                    ));
                } else {
                    let grouped = group_calendars_by_source(
                        &self.local_calendars,
                        i18n::tr(lang, "기타 캘린더", "Other Calendars"),
                    );
                    for (source, cals) in grouped {
                        let (selected_count, total_count) =
                            account_selection_counts(&cals, &self.visible_calendar_ids);
                        let all_selected = total_count > 0 && selected_count == total_count;
                        let group_toggle_cals: Vec<LocalCalendar> =
                            cals.iter().map(|c| (*c).clone()).collect();
                        let mut group_card = ui::components::inset_group(p);
                        for (i, cal) in cals.into_iter().enumerate() {
                            let cid = cal.id.clone();
                            let active = self.visible_calendar_ids.contains(&cid);
                            let dot_rgb = cal.color_rgb;
                            if i > 0 {
                                group_card = group_card.child(ui::components::hairline(p));
                            }
                            group_card = group_card.child(ui::components::setting_row(
                                cal.title.clone(),
                                if active {
                                    i18n::tr(lang, "타임라인·캘린더 뷰에 표시 중", "Shown in timeline and calendar views")
                                } else {
                                    i18n::tr(lang, "숨김", "Hidden")
                                },
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .w(px(10.))
                                            .h(px(10.))
                                            .rounded(px(999.))
                                            .bg(gpui::rgb(dot_rgb)),
                                    )
                                    .child(ui::components::toggle_switch(
                                        active,
                                        p,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(engine) = &this.engine
                                                && let Ok(mut s) = engine.settings()
                                            {
                                                if let Some(pos) = s
                                                    .visible_calendar_ids
                                                    .iter()
                                                    .position(|x| x == &cid)
                                                {
                                                    s.visible_calendar_ids.remove(pos);
                                                } else {
                                                    s.visible_calendar_ids.push(cid.clone());
                                                }
                                                let _ = engine.save_settings(&s);
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )),
                                p,
                            ));
                        }
                        let group_header = div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.))
                            .px(px(4.))
                            .pt(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().text_xs().text_color(p.subtle).child(source))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(px(999.))
                                            .bg(p.elevated)
                                            .text_xs()
                                            .text_color(p.muted)
                                            .child(format!("{selected_count}/{total_count}")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(10.))
                                    .py(px(3.))
                                    .rounded(px(6.))
                                    .bg(if all_selected {
                                        p.accent_soft
                                    } else {
                                        p.elevated
                                    })
                                    .text_xs()
                                    .text_color(if all_selected {
                                        p.on_accent_soft
                                    } else {
                                        p.text
                                    })
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(engine) = &this.engine
                                                && let Ok(mut s) = engine.settings()
                                            {
                                                let refs: Vec<&LocalCalendar> =
                                                    group_toggle_cals.iter().collect();
                                                s.visible_calendar_ids = toggle_account_calendars(
                                                    &s.visible_calendar_ids,
                                                    &refs,
                                                );
                                                let _ = engine.save_settings(&s);
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(if all_selected {
                                        i18n::tr(lang, "전체 해제", "Deselect All")
                                    } else {
                                        i18n::tr(lang, "전체 선택", "Select All")
                                    }),
                            );
                        col = col.child(group_header).child(group_card);
                    }
                }
                col.child(ui::components::inset_group(p).child(
                    ui::components::setting_row(
                        i18n::tr(lang, "요약 시 겹치는 일정 제목을 참고 맥락으로 전달 (선택)", "Include overlapping event titles in summary context (optional)"),
                        i18n::tr(lang, "켜두면 녹음 시각과 겹치는 선택된 캘린더 일정 제목을 요약 참고 자료로 사용합니다. 기기 내 완결(DeviceOnly) 모드에서는 외부로 보내지 않습니다.", "When enabled, titles of overlapping events from selected calendars are used as summary context. Never sent externally in Device Only mode."),
                        ui::components::toggle_switch(
                            self.use_calendar_context,
                            p,
                            cx.listener(|this, _, _, cx| {
                                if let Some(engine) = &this.engine
                                    && let Ok(mut s) = engine.settings()
                                {
                                    s.use_calendar_context_for_summary =
                                        !s.use_calendar_context_for_summary;
                                    let next = s.use_calendar_context_for_summary;
                                    let _ = engine.save_settings(&s);
                                    this.use_calendar_context = next;
                                    this.sync_calendar_context_to_store();
                                    this.status_toast = Some(if next {
                                        i18n::tr(this.lang, "요약 캘린더 맥락 참고 켜짐", "Calendar context for summaries enabled").into()
                                    } else {
                                        i18n::tr(this.lang, "요약 캘린더 맥락 참고 꺼짐", "Calendar context for summaries disabled").into()
                                    });
                                    cx.notify();
                                }
                            }),
                        ),
                        p,
                    ),
                ))
            }
            SettingsTab::Replacements => {
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_sm().text_color(p.text).child(match lang { Lang::Ko => format!("용어 {}개 · 치환 규칙 {}개",
                        self.terms.len(),
                        self.replacements.len()
                    ), Lang::En => format!("{} term(s) · {} replacement rule(s)",
                        self.terms.len(),
                        self.replacements.len()
                    ) }))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(div().flex_1().min_w_0().child(self.term_input.clone()))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(p.elevated)
                                    .text_xs()
                                    .text_color(p.text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let term =
                                                this.term_input.read(cx).value().trim().to_owned();
                                            if let Some(engine) = &this.engine
                                                && !term.is_empty()
                                                && let Ok(mut s) = engine.settings()
                                            {
                                                s.terms.push(term);
                                                let _ = engine.save_settings(&s);
                                                this.term_input.update(cx, |i, cx| i.clear(cx));
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(i18n::tr(lang, "용어 추가", "Add Term")),
                            ),
                    );
                for term in &self.terms {
                    let term_del = term.clone();
                    col = col.child(
                        div()
                            .flex()
                            .justify_between()
                            .text_xs()
                            .text_color(p.text)
                            .child(format!("• {term}"))
                            .child(
                                div()
                                    .text_color(p.danger)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(engine) = &this.engine
                                                && let Ok(mut s) = engine.settings()
                                            {
                                                s.terms.retain(|x| x != &term_del);
                                                let _ = engine.save_settings(&s);
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(i18n::tr(lang, "삭제", "Delete")),
                            ),
                    );
                }
                col = col
                    .child(div().text_sm().text_color(p.text).child(i18n::tr(lang, "전사 치환 규칙", "Transcript Replacement Rules")))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(div().flex_1().min_w_0().child(self.repl_from_input.clone()))
                            .child(div().flex_1().min_w_0().child(self.repl_to_input.clone()))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(p.elevated)
                                    .text_xs()
                                    .text_color(p.text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let from = this
                                                .repl_from_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_owned();
                                            let to = this
                                                .repl_to_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_owned();
                                            if let Some(engine) = &this.engine
                                                && !from.is_empty()
                                                && let Ok(mut s) = engine.settings()
                                            {
                                                s.replacements.push(ReplacementRule {
                                                    from,
                                                    to,
                                                    ignore_case: true,
                                                });
                                                let _ = engine.save_settings(&s);
                                                this.repl_from_input
                                                    .update(cx, |i, cx| i.clear(cx));
                                                this.repl_to_input.update(cx, |i, cx| i.clear(cx));
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(i18n::tr(lang, "규칙 추가", "Add Rule")),
                            ),
                    );
                for rule in &self.replacements {
                    let from_del = rule.from.clone();
                    col = col.child(
                        div()
                            .flex()
                            .justify_between()
                            .text_xs()
                            .text_color(p.text)
                            .child(format!("{} → {}", rule.from, rule.to))
                            .child(
                                div()
                                    .text_color(p.danger)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(engine) = &this.engine
                                                && let Ok(mut s) = engine.settings()
                                            {
                                                s.replacements.retain(|r| r.from != from_del);
                                                let _ = engine.save_settings(&s);
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(i18n::tr(lang, "삭제", "Delete")),
                            ),
                    );
                }
                if let Some(conv) = &self.selected_conversation {
                    let cid = conv.id.clone();
                    col = col.child(
                        div().self_start().child(ui::components::soft_button(
                            i18n::tr(lang, "선택된 대화에 치환 규칙 적용", "Apply Rules to Selected Conversation"),
                            Some("icons/refresh-cw.svg"),
                            false,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(engine) = &this.engine {
                                    match engine.apply_replacements_to_conversation(&cid) {
                                        Ok(n) => {
                                            this.select_conversation(&cid, cx);
                                            this.status_toast = Some(match this.lang { Lang::Ko => format!("선택 대화에 치환 적용 완료 ({n}개 구간 변경)"
                                            ), Lang::En => format!("Applied replacements to selected conversation ({n} segment(s) updated)"
                                            ) });
                                        }
                                        Err(err) => {
                                            this.status_toast =
                                                Some(match this.lang { Lang::Ko => format!("치환 적용 실패: {err}"), Lang::En => format!("Failed to apply replacements: {err}") });
                                        }
                                    }
                                    cx.notify();
                                }
                            }),
                        )),
                    );
                }
                col
            }
            SettingsTab::Queue => {
                let qp = self
                    .engine
                    .as_ref()
                    .and_then(|e| e.queue_progress().ok())
                    .unwrap_or_default();
                let pct = qp
                    .progress
                    .map(|v| (v.clamp(0.0, 1.0) * 100.0).round() as u32);
                let eta_text = queue_eta_summary(&qp, lang);
                let mut col = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.))
                    .child(
                        ui::components::inset_group(p)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(16.))
                                    .px(px(18.))
                                    .py(px(14.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(p.text)
                                                    .child(match pct {
                                                        Some(pc) => match lang {
                                                            Lang::Ko => format!("처리 진행률 {pc}%"),
                                                            Lang::En => format!("Progress {pc}%"),
                                                        },
                                                        None => match lang {
                                                            Lang::Ko => format!(
                                                                "대기 {}건 · 진행 {}건 · 보류 {}건",
                                                                qp.queued, qp.active, qp.held
                                                            ),
                                                            Lang::En => format!(
                                                                "Queued {} · Active {} · Held {}",
                                                                qp.queued, qp.active, qp.held
                                                            ),
                                                        },
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(if qp.held > 0 { p.warn } else { p.muted })
                                                    .child(match lang {
                                                        Lang::Ko => format!(
                                                            "전사 {} · 요약 {} · 노트 {} · {eta_text}",
                                                            qp.transcribe.active + qp.transcribe.queued + qp.transcribe.held,
                                                            qp.summarize.active + qp.summarize.queued + qp.summarize.held,
                                                            qp.note.active + qp.note.queued + qp.note.held
                                                        ),
                                                        Lang::En => format!(
                                                            "Transcribe {} · Summary {} · Notes {} · {eta_text}",
                                                            qp.transcribe.active + qp.transcribe.queued + qp.transcribe.held,
                                                            qp.summarize.active + qp.summarize.queued + qp.summarize.held,
                                                            qp.note.active + qp.note.queued + qp.note.held
                                                        ),
                                                    }),
                                            ),
                                    )
                                    .child(ui::components::soft_button(
                                        i18n::tr(lang, "전체 재시도", "Retry All"),
                                        Some("icons/refresh-cw.svg"),
                                        false,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(engine) = &this.engine {
                                                let _ = engine.retry_jobs();
                                                this.refresh_data(cx);
                                                this.status_toast =
                                                    Some(i18n::tr(this.lang, "보류·대기 작업을 다시 시작했습니다", "Retried held and queued jobs").into());
                                                cx.notify();
                                            }
                                        }),
                                    )),
                            )
                            .when_some(qp.progress, |card, v| {
                                card.child(
                                    div()
                                        .w_full()
                                        .h(px(6.))
                                        .rounded(px(999.))
                                        .bg(p.elevated)
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(gpui::relative(v.clamp(0.02, 1.0)))
                                                .rounded(px(999.))
                                                .bg(p.accent),
                                        ),
                                )
                            }),
                    );
                if self.jobs.is_empty() {
                    col = col.child(ui::components::inset_group(p).child(
                        ui::components::empty_state(
                            "icons/circle-check.svg",
                            i18n::tr(lang, "대기 중인 작업이 없습니다", "No pending jobs"),
                            i18n::tr(lang, "전사·요약·Markdown 노트 작성이 모두 완료됐습니다.", "All transcription, summary, and Markdown note jobs are complete."),
                            p,
                        ),
                    ));
                } else {
                    let mut list_card = ui::components::inset_group(p);
                    for (idx, job) in self.jobs.iter().take(30).enumerate() {
                        if idx > 0 {
                            list_card = list_card.child(ui::components::hairline(p));
                        }
                        let kind_label = match job.kind.as_str() {
                            "transcribe" => i18n::tr(lang, "녹음 전사", "Transcription"),
                            "summarize" => i18n::tr(lang, "대화 요약", "Summary"),
                            "note" => i18n::tr(lang, "Markdown 노트", "Markdown Notes"),
                            other => other,
                        };
                        let state_label = if job.held {
                            i18n::tr(lang, "▲ 보류됨", "▲ Held")
                        } else {
                            i18n::tr(lang, "대기 중", "Queued")
                        };
                        let target_label = self
                            .conversations
                            .iter()
                            .find(|c| c.id == job.target)
                            .map(|c| {
                                if c.title.trim().is_empty() {
                                    i18n::tr(lang, "(제목 없음)", "(Untitled)").to_owned()
                                } else {
                                    c.title.clone()
                                }
                            })
                            .unwrap_or_else(|| job.target.clone());
                        let desc = match &job.last_error {
                            Some(err) if !err.trim().is_empty() => {
                                match lang { Lang::Ko => format!("{state_label} · {err} (시도 {}회)", job.attempts), Lang::En => format!("{state_label} · {err} (attempt {})", job.attempts) }
                            }
                            _ => match lang { Lang::Ko => format!("{state_label} · 시도 {}회", job.attempts), Lang::En => format!("{state_label} · attempt {}", job.attempts) },
                        };
                        list_card = list_card.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .w_full()
                                .min_w_0()
                                .gap(px(16.))
                                .px(px(18.))
                                .py(px(14.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(p.text)
                                                .child(format!("{kind_label} · {target_label}")),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(if job.held { p.warn } else { p.muted })
                                                .child(desc),
                                        ),
                                )
                                .child(ui::components::soft_button(
                                    i18n::tr(lang, "재시도", "Retry"),
                                    Some("icons/refresh-cw.svg"),
                                    false,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(engine) = &this.engine {
                                            let _ = engine.retry_jobs();
                                            this.refresh_data(cx);
                                            cx.notify();
                                        }
                                    }),
                                )),
                        );
                    }
                    col = col.child(list_card);
                }
                col
            }
            SettingsTab::Vault => {
                use weft_core::path_rule::{PathRuleKind, preview};
                let note_draft = self.note_rule_input.read(cx).value().trim().to_owned();
                let note_preview = preview(PathRuleKind::Conversation, &note_draft, i18n::tr(lang, "주간 회의", "Weekly Sync"));
                let daily_draft = self.daily_rule_input.read(cx).value().trim().to_owned();
                let daily_preview = preview(PathRuleKind::Daily, &daily_draft, "");
                let note_jobs: Vec<_> = self.jobs.iter().filter(|j| j.kind == "note").collect();
                let failed_note_jobs = note_jobs.iter().filter(|j| j.last_error.is_some()).count();
                let conflict_jobs = note_jobs
                    .iter()
                    .filter(|j| j.last_error.as_deref() == Some("note was edited outside the app"))
                    .count();

                let mut col = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "Obsidian Markdown 폴더", "Obsidian Markdown Folder"),
                        if self.vault_folder.is_empty() {
                            i18n::tr(lang, "폴더를 고르면 대화와 날짜별 요약을 Markdown(.md) 사본으로 자동 저장합니다.", "Choose a folder to automatically export conversations and daily notes as Markdown (.md).")
                                .to_owned()
                        } else {
                            self.vault_folder.clone()
                        },
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(if self.vault_folder.is_empty() {
                                ui::components::primary_button(
                                    i18n::tr(lang, "폴더 선택…", "Choose Folder…"),
                                    Some("icons/folder-open.svg"),
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(folder) = choose_folder(i18n::tr(
                                            this.lang,
                                            "Markdown 노트 폴더를 선택하세요",
                                            "Select a Markdown notes folder",
                                        )) && let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            s.vault_folder = folder.display().to_string();
                                            let _ = engine.save_settings(&s);
                                            this.refresh_data(cx);
                                            cx.notify();
                                        }
                                    }),
                                )
                                .into_any_element()
                            } else {
                                ui::components::soft_button(
                                    i18n::tr(lang, "폴더 변경…", "Change Folder…"),
                                    Some("icons/folder-open.svg"),
                                    false,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(folder) = choose_folder(i18n::tr(
                                            this.lang,
                                            "Markdown 노트 폴더를 선택하세요",
                                            "Select a Markdown notes folder",
                                        )) && let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            s.vault_folder = folder.display().to_string();
                                            let _ = engine.save_settings(&s);
                                            this.refresh_data(cx);
                                            cx.notify();
                                        }
                                    }),
                                )
                                .into_any_element()
                            })
                            .when(!self.vault_folder.is_empty(), |d| {
                                d.child(ui::components::soft_button(
                                    i18n::tr(lang, "끄기", "Disable"),
                                    Some("icons/x.svg"),
                                    true,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            s.vault_folder.clear();
                                            let _ = engine.save_settings(&s);
                                            this.refresh_data(cx);
                                            cx.notify();
                                        }
                                    }),
                                ))
                            }),
                        p,
                    ));

                if !self.vault_folder.is_empty() {
                    col = col
                        .child(ui::components::hairline(p))
                        .child(ui::components::setting_row(
                            if failed_note_jobs > 0 {
                                match lang { Lang::Ko => format!("노트 동기화 주의 · 실패 {failed_note_jobs}건 (충돌 {conflict_jobs}건)"), Lang::En => format!("Note sync attention · {failed_note_jobs} failed ({conflict_jobs} conflict(s))") }
                            } else if !note_jobs.is_empty() {
                                match lang { Lang::Ko => format!("노트 작성 중 · 대기 {}건", note_jobs.len()), Lang::En => format!("Writing notes · {} queued", note_jobs.len()) }
                            } else {
                                i18n::tr(lang, "노트 동기화 정상", "Note sync healthy").into()
                            },
                            i18n::tr(lang, "외부에서 직접 수정한 노트는 덮어쓰지 않고 보호합니다.", "Notes edited externally are protected and never overwritten automatically."),
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.))
                                .when(failed_note_jobs > 0, |d| {
                                    d.child(ui::components::soft_button(
                                        i18n::tr(lang, "재시도", "Retry"),
                                        Some("icons/refresh-cw.svg"),
                                        false,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(engine) = &this.engine {
                                                let _ = engine.retry_jobs();
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    ))
                                })
                                .when(conflict_jobs > 0, |d| {
                                    d.child(ui::components::soft_button(
                                        i18n::tr(lang, "경고 건너뛰기", "Dismiss Warning"),
                                        None,
                                        false,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(engine) = &this.engine {
                                                let n = engine
                                                    .resolve_vault_conflicts_skip()
                                                    .unwrap_or(0);
                                                this.refresh_data(cx);
                                                this.status_toast = Some(match this.lang { Lang::Ko => format!("파일을 건드리지 않고 충돌 경고 {n}건을 정리했습니다"
                                                ), Lang::En => format!("Dismissed {n} conflict warning(s) without modifying files"
                                                ) });
                                                cx.notify();
                                            }
                                        }),
                                    ))
                                    .child(ui::components::soft_button(
                                        i18n::tr(lang, "덮어쓰기", "Overwrite"),
                                        None,
                                        true,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(engine) = &this.engine {
                                                let n = engine
                                                    .resolve_vault_conflicts_overwrite()
                                                    .unwrap_or(0);
                                                this.refresh_data(cx);
                                                this.status_toast = Some(match this.lang { Lang::Ko => format!("충돌 노트 {n}건 덮어쓰기 작업을 대기열에 넣었습니다"
                                                ), Lang::En => format!("Queued overwrite for {n} conflicting note(s)"
                                                ) });
                                                cx.notify();
                                            }
                                        }),
                                    ))
                                }),
                            p,
                        ))
                        .child(ui::components::hairline(p))
                        .child(ui::components::setting_row(
                            i18n::tr(lang, "날짜 노트", "Daily Notes"),
                            i18n::tr(lang, "하루의 대화 링크·메모리·태스크를 날짜별 노트 하나에 모아 씁니다.", "Collects each day's conversation links, memories, and tasks into a single daily note."),
                            ui::components::toggle_switch(
                                self.daily_notes,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(engine) = &this.engine
                                        && let Ok(mut s) = engine.settings()
                                    {
                                        s.daily_notes = !s.daily_notes;
                                        let _ = engine.save_settings(&s);
                                        this.refresh_data(cx);
                                        cx.notify();
                                    }
                                }),
                            ),
                            p,
                        ))
                        .child(ui::components::section_label(i18n::tr(lang, "대화 노트 경로 규칙", "Conversation Note Path Rule"), p))
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .child(div().flex_1().min_w_0().child(self.note_rule_input.clone()))
                                .child(ui::components::soft_button(
                                    i18n::tr(lang, "저장", "Save"),
                                    None,
                                    false,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        let rule = this
                                            .note_rule_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        if let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            let def = PathRuleKind::Conversation.default_rule();
                                            s.note_path_rule =
                                                if rule == def { String::new() } else { rule };
                                            let _ = engine.save_settings(&s);
                                            this.refresh_data(cx);
                                            this.status_toast =
                                                Some(i18n::tr(this.lang, "대화 노트 경로 규칙을 저장했습니다", "Saved conversation note path rule").into());
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child(ui::components::soft_button(
                                    i18n::tr(lang, "기본값", "Default"),
                                    None,
                                    false,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        let def = PathRuleKind::Conversation.default_rule();
                                        this.note_rule_input
                                            .update(cx, |i, cx| i.set_value(def.into(), cx));
                                        if let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            s.note_path_rule.clear();
                                            let _ = engine.save_settings(&s);
                                            this.refresh_data(cx);
                                            cx.notify();
                                        }
                                    }),
                                )),
                        )
                        .child(div().text_xs().text_color(if note_preview.is_ok() {
                            p.subtle
                        } else {
                            p.danger
                        }).child(match note_preview {
                            Ok(ex) => match lang { Lang::Ko => format!("예시 경로: {ex}.md"), Lang::En => format!("Example path: {ex}.md") },
                            Err(err) => path_rule_error_message(&err, lang),
                        }))
                        .when(self.daily_notes, |d| {
                            d.child(ui::components::section_label(i18n::tr(lang, "날짜 노트 경로 규칙", "Daily Note Path Rule"), p))
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(6.))
                                        .child(div().flex_1().min_w_0().child(self.daily_rule_input.clone()))
                                        .child(ui::components::soft_button(
                                            i18n::tr(lang, "저장", "Save"),
                                            None,
                                            false,
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                let rule = this
                                                    .daily_rule_input
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_owned();
                                                if let Some(engine) = &this.engine
                                                    && let Ok(mut s) = engine.settings()
                                                {
                                                    let def = PathRuleKind::Daily.default_rule();
                                                    s.daily_path_rule = if rule == def {
                                                        String::new()
                                                    } else {
                                                        rule
                                                    };
                                                    let _ = engine.save_settings(&s);
                                                    this.refresh_data(cx);
                                                    this.status_toast = Some(
                                                        i18n::tr(this.lang, "날짜 노트 경로 규칙을 저장했습니다", "Saved daily note path rule").into(),
                                                    );
                                                    cx.notify();
                                                }
                                            }),
                                        ))
                                        .child(ui::components::soft_button(
                                            i18n::tr(lang, "기본값", "Default"),
                                            None,
                                            false,
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                let def = PathRuleKind::Daily.default_rule();
                                                this.daily_rule_input.update(cx, |i, cx| {
                                                    i.set_value(def.into(), cx);
                                                });
                                                if let Some(engine) = &this.engine
                                                    && let Ok(mut s) = engine.settings()
                                                {
                                                    s.daily_path_rule.clear();
                                                    let _ = engine.save_settings(&s);
                                                    this.refresh_data(cx);
                                                    cx.notify();
                                                }
                                            }),
                                        )),
                                )
                                .child(div().text_xs().text_color(if daily_preview.is_ok() {
                                    p.subtle
                                } else {
                                    p.danger
                                }).child(match daily_preview {
                                    Ok(ex) => match lang { Lang::Ko => format!("예시 경로: {ex}.md"), Lang::En => format!("Example path: {ex}.md") },
                                    Err(err) => path_rule_error_message(&err, lang),
                                }))
                        })
                        .child(ui::components::hairline(p))
                        .child(ui::components::setting_row(
                            i18n::tr(lang, "전체 다시 내보내기", "Re-export All Notes"),
                            i18n::tr(lang, "지운 노트까지 빠진 것을 다시 씁니다. 직접 고친 노트는 보호합니다.", "Rewrites any missing or deleted notes while protecting manually edited files."),
                            ui::components::soft_button(
                                i18n::tr(lang, "전체 내보내기", "Export All"),
                                Some("icons/download.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(engine) = &this.engine {
                                        let _ = engine.export_notes();
                                        this.refresh_data(cx);
                                        this.status_toast =
                                            Some(i18n::tr(this.lang, "모든 노트를 대기열에 넣어 작성 중입니다", "Queued all notes for export").into());
                                        cx.notify();
                                    }
                                }),
                            ),
                            p,
                        ));
                }
                col
            }
            SettingsTab::Backup => ui::components::inset_group(p)
                .child(ui::components::setting_row(
                    i18n::tr(lang, "JSON 백업 내보내기", "Export JSON Backup"),
                    i18n::tr(lang, "대화·마커·메모리·태스크·채팅·설정을 JSON v1 파일로 저장합니다. API 키·서버 토큰·화자 음성 임베딩·원음 파일은 제외됩니다.", "Saves conversations, markers, memories, tasks, chats, and settings as JSON v1. Excludes API keys, server tokens, speaker embeddings, and raw audio."),
                    ui::components::primary_button(
                        i18n::tr(lang, "내보내기…", "Export…"),
                        Some("icons/download.svg"),
                        p,
                        cx.listener(|this, _, _, cx| this.export_backup_via_dialog(cx)),
                    ),
                    p,
                ))
                .child(ui::components::hairline(p))
                .child(ui::components::setting_row(
                    i18n::tr(lang, "JSON 백업 가져오기 (병합)", "Import JSON Backup (Merge)"),
                    i18n::tr(lang, "기존 기록을 지우지 않고 백업 파일의 항목을 추가하거나 최신 내용으로 병합합니다.", "Adds items from a backup file or merges newer versions without deleting existing records."),
                    ui::components::soft_button(
                        i18n::tr(lang, "가져오기…", "Import…"),
                        Some("icons/folder-open.svg"),
                        false,
                        p,
                        cx.listener(|this, _, _, cx| this.import_backup_via_dialog(cx)),
                    ),
                    p,
                )),
            SettingsTab::Stats => {
                let total_ms: i64 = self.conversations.iter().map(|c| c.duration_ms.max(0)).sum();
                let audio_count = std::fs::read_dir(state::app_data_dir().join("recordings"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| {
                        let name = e.file_name();
                        let s = name.to_string_lossy();
                        !s.starts_with('.')
                            && (s.ends_with(".wav")
                                || s.ends_with(".opus")
                                || s.ends_with(".m4a"))
                    })
                    .count();
                ui::components::inset_group(p)
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "대화 기록", "Conversations"),
                        i18n::tr(lang, "로컬 SQLite에 저장된 대화 건수와 누적 길이", "Total conversations and cumulative duration in local SQLite"),
                        div().text_sm().text_color(p.text).child(match lang { Lang::Ko => format!("{}건 · {}",
                            self.conversations.len(),
                            format_clock_ms(total_ms as u64)
                        ), Lang::En => format!("{} item(s) · {}",
                            self.conversations.len(),
                            format_clock_ms(total_ms as u64)
                        ) }),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "보관 중인 원본 오디오", "Retained Raw Audio"),
                        i18n::tr(lang, "기록 상세에서 재생·구간 시크 가능한 파일 수", "Files available for playback and segment seeking"),
                        div()
                            .text_sm()
                            .text_color(p.text)
                            .child(match lang { Lang::Ko => format!("{audio_count}개"), Lang::En => format!("{audio_count} file(s)") }),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "메모리 · 태스크 · 채팅", "Memories · Tasks · Chats"),
                        i18n::tr(lang, "요약에서 추출하거나 직접 추가한 항목", "Items extracted from summaries or added manually"),
                        div().text_sm().text_color(p.text).child(match lang { Lang::Ko => format!("메모리 {} · 태스크 {} · 질문 {}",
                            self.memories.len(),
                            self.tasks.len(),
                            self.chat_messages.len()
                        ), Lang::En => format!("Memories {} · Tasks {} · Questions {}",
                            self.memories.len(),
                            self.tasks.len(),
                            self.chat_messages.len()
                        ) }),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "화자 이름 사전 · 용어 규칙", "Speaker Directory · Term Rules"),
                        i18n::tr(lang, "기기 내 저장된 화자 이름과 전사 교정 규칙", "Locally saved speaker names and transcription rules"),
                        div().text_sm().text_color(p.text).child(match lang { Lang::Ko => format!("화자 {} · 용어 {} · 치환 {}",
                            self.speaker_profiles.len(),
                            self.terms.len(),
                            self.replacements.len()
                        ), Lang::En => format!("Speakers {} · Terms {} · Replacements {}",
                            self.speaker_profiles.len(),
                            self.terms.len(),
                            self.replacements.len()
                        ) }),
                        p,
                    ))
            }
            SettingsTab::Speakers => {
                let mut col = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .min_w_0()
                            .gap(px(4.))
                            .p(px(14.))
                            .rounded(px(10.))
                            .bg(p.elevated)
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.text)
                                    .child(i18n::tr(lang, "화자 프로필은 어떻게 쓰나요?", "How do speaker profiles work?")),
                            )
                            .child(div().text_xs().text_color(p.muted).w_full().min_w_0().child(
                                i18n::tr(lang, "회의에서 분리된 '화자 1' 같은 익명 화자에 실제 이름을 붙이고 로컬 음성 특징(임베딩)을 이 기기 안에만 보관하는 기능입니다. 백업·클라우드·MCP에는 절대 포함되지 않습니다. 자동 음성 임베딩 추출은 추후 지원 예정이며, 지금은 수동 등록·이름 변경·삭제가 가능합니다.", "Assign real names to anonymous labels like 'Speaker 1' and keep local voice embeddings strictly on this device. Never included in backups, cloud sync, or MCP. Automatic embedding extraction is planned; manual registration, renaming, and deletion are available now."),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().child(self.speaker_profile_name_input.clone()))
                            .child(ui::components::primary_button(
                                i18n::tr(lang, "프로필 추가", "Add Profile"),
                                Some("icons/plus.svg"),
                                p,
                                cx.listener(|this, _, _, cx| {
                                    let name = this
                                        .speaker_profile_name_input
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .to_owned();
                                    if let Some(engine) = &this.engine
                                        && !name.is_empty()
                                    {
                                        let prof = SpeakerProfile {
                                            id: format!("spk-{}", &new_id()[..8]),
                                            name,
                                            embedding: Vec::new(),
                                            sample_count: 0,
                                            updated_at: now_ms(),
                                        };
                                        let _ = engine.save_speaker_profile(&prof);
                                        this.speaker_profile_name_input
                                            .update(cx, |i, cx| i.clear(cx));
                                        this.refresh_data(cx);
                                        this.status_toast =
                                            Some(i18n::tr(this.lang, "로컬 화자 프로필을 등록했습니다", "Registered local speaker profile").into());
                                        cx.notify();
                                    }
                                }),
                            )),
                    );

                if self.speaker_profiles.is_empty() {
                    col = col.child(ui::components::inset_group(p).child(
                        ui::components::empty_state(
                            "icons/users.svg",
                            i18n::tr(lang, "등록된 화자 프로필이 없습니다", "No speaker profiles yet"),
                            i18n::tr(lang, "위 입력란에 자주 대화하는 사람의 이름을 등록하거나, 대화 상세 화면에서 화자 이름을 직접 바꿀 수 있습니다.", "Add frequent speakers above, or rename speakers directly from a conversation detail view."),
                            p,
                        ),
                    ));
                } else {
                    let mut card = ui::components::inset_group(p);
                    for (i, sp) in self.speaker_profiles.iter().enumerate() {
                        let sp_id = sp.id.clone();
                        let sp_clone = sp.clone();
                        if i > 0 {
                            card = card.child(ui::components::hairline(p));
                        }
                        card = card.child(ui::components::setting_row(
                            if sp.name.is_empty() {
                                sp.id.clone()
                            } else {
                                sp.name.clone()
                            },
                            format!(
                                "{} · ID: {}",
                                if sp.embedding.is_empty() {
                                    i18n::tr(lang, "음성 미등록 (이름만 저장됨)", "No voice sample (name only)").to_owned()
                                } else {
                                    match lang { Lang::Ko => format!("음성 임베딩 샘플 {}개", sp.sample_count), Lang::En => format!("{} voice embedding sample(s)", sp.sample_count) }
                                },
                                sp.id
                            ),
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(ui::components::soft_button(
                                    i18n::tr(lang, "입력값으로 이름 변경", "Rename to Input"),
                                    Some("icons/pencil.svg"),
                                    false,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let new_name = this
                                            .speaker_profile_name_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        if let Some(engine) = &this.engine
                                            && !new_name.is_empty()
                                        {
                                            let mut updated = sp_clone.clone();
                                            updated.name = new_name;
                                            updated.updated_at = now_ms();
                                            let _ = engine.save_speaker_profile(&updated);
                                            this.speaker_profile_name_input
                                                .update(cx, |inp, cx| inp.clear(cx));
                                            this.refresh_data(cx);
                                            this.status_toast =
                                                Some(i18n::tr(this.lang, "화자 프로필 이름을 변경했습니다", "Renamed speaker profile").into());
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child(ui::components::soft_button(
                                    i18n::tr(lang, "삭제", "Delete"),
                                    Some("icons/trash.svg"),
                                    true,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(engine) = &this.engine {
                                            let _ = engine.delete_speaker_profile(&sp_id);
                                            this.refresh_data(cx);
                                            this.status_toast =
                                                Some(i18n::tr(this.lang, "화자 프로필을 삭제했습니다", "Deleted speaker profile").into());
                                            cx.notify();
                                        }
                                    }),
                                )),
                            p,
                        ));
                    }
                    col = col.child(card).child(ui::components::soft_button(
                        i18n::tr(lang, "전체 삭제", "Delete All"),
                        Some("icons/trash.svg"),
                        true,
                        p,
                        cx.listener(|this, _, _, cx| {
                            if let Some(engine) = &this.engine {
                                let _ = engine.delete_all_speaker_profiles();
                                this.refresh_data(cx);
                                this.status_toast =
                                    Some(i18n::tr(this.lang, "모든 로컬 화자 프로필을 삭제했습니다", "Deleted all local speaker profiles").into());
                                cx.notify();
                            }
                        }),
                    ));
                }
                col
            }
            SettingsTab::Mcp => {
                let status = self.mcp.status().ok();
                let running_url = status.as_ref().and_then(|s| s.url());
                let is_running = running_url.is_some();
                let has_token = status.as_ref().is_some_and(|s| s.has_token);
                let blocked_by_policy =
                    self.egress_policy == EgressPolicy::DeviceOnly && !self.allow_loopback_mcp;

                let mut col = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.))
                    .child(
                        ui::components::inset_group(p)
                            .child(ui::components::setting_row(
                                i18n::tr(lang, "읽기 전용 로컬 MCP 서버", "Read-Only Local MCP Server"),
                                if let Some(url) = &running_url {
                                    match lang { Lang::Ko => format!("실행 중 · {url}"), Lang::En => format!("Running · {url}") }
                                } else if blocked_by_policy {
                                    i18n::tr(lang, "기기 내 완결(DeviceOnly) 모드에서 차단됨. 아래 허용 스위치를 켜야 열 수 있습니다.", "Blocked in Device Only mode. Enable the loopback exception toggle below to start.")
                                        .to_owned()
                                } else {
                                    match lang { Lang::Ko => format!("꺼짐 · 켜면 loopback(127.0.0.1:{})에만 읽기 전용 MCP를 엽니다.",
                                        weft_core::mcp::PORT
                                    ), Lang::En => format!("Off · When started, exposes read-only MCP only on loopback (127.0.0.1:{}).",
                                        weft_core::mcp::PORT
                                    ) }
                                },
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when_some(running_url.clone(), |d, url| {
                                        d.child(ui::components::soft_button(
                                            i18n::tr(lang, "주소 복사", "Copy URL"),
                                            Some("icons/copy.svg"),
                                            false,
                                            p,
                                            cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    url.clone(),
                                                ));
                                                this.status_toast =
                                                    Some(i18n::tr(this.lang, "MCP 서버 주소를 복사했습니다", "Copied MCP server URL").into());
                                                cx.notify();
                                            }),
                                        ))
                                    })
                                    .child(if is_running {
                                        ui::components::soft_button(
                                            i18n::tr(lang, "중지", "Stop"),
                                            Some("icons/square.svg"),
                                            true,
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                this.mcp.stop();
                                                this.status_toast =
                                                    Some(i18n::tr(this.lang, "로컬 MCP 서버를 중지했습니다", "Stopped local MCP server").into());
                                                cx.notify();
                                            }),
                                        )
                                        .into_any_element()
                                    } else {
                                        ui::components::primary_button(
                                            i18n::tr(lang, "시작", "Start"),
                                            Some("icons/play.svg"),
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                if this.egress_policy == EgressPolicy::DeviceOnly
                                                    && !this.allow_loopback_mcp
                                                {
                                                    this.status_toast = Some(
                                                        i18n::tr(this.lang, "DeviceOnly 모드에서는 먼저 로컬 loopback MCP 허용을 켜세요", "Enable local loopback MCP access first while in Device Only mode")
                                                            .into(),
                                                    );
                                                    cx.notify();
                                                    return;
                                                }
                                                let addr = std::net::SocketAddr::from((
                                                    [127, 0, 0, 1],
                                                    weft_core::mcp::PORT,
                                                ));
                                                match this.mcp.start(addr) {
                                                    Ok(bound) => {
                                                        this.status_toast = Some(match this.lang { Lang::Ko => format!("로컬 MCP 서버 시작됨: http://{bound}/mcp"
                                                        ), Lang::En => format!("Local MCP server started: http://{bound}/mcp"
                                                        ) });
                                                    }
                                                    Err(err) => {
                                                        this.status_toast =
                                                            Some(match this.lang { Lang::Ko => format!("MCP 시작 실패: {err}"), Lang::En => format!("Failed to start MCP server: {err}") });
                                                    }
                                                }
                                                cx.notify();
                                            }),
                                        )
                                        .into_any_element()
                                    }),
                                p,
                            ))
                            .child(ui::components::hairline(p))
                            .child(ui::components::setting_row(
                                i18n::tr(lang, "접속 토큰 (Bearer)", "Access Token (Bearer)"),
                                if has_token {
                                    i18n::tr(lang, "발급됨 (해시만 Keychain에 저장됨)", "Issued (only hash stored in Keychain)")
                                } else {
                                    i18n::tr(lang, "미발급 — 클라이언트가 연결하려면 토큰이 필요합니다.", "Not issued — clients require a token to connect.")
                                },
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(ui::components::soft_button(
                                        if has_token { i18n::tr(lang, "재발급", "Rotate Token") } else { i18n::tr(lang, "토큰 발급", "Issue Token") },
                                        Some("icons/plus.svg"),
                                        false,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            match this.mcp.issue_token() {
                                                Ok(tok) => {
                                                    this.mcp_last_token = Some(tok);
                                                    this.status_toast = Some(
                                                        i18n::tr(this.lang, "새 MCP 토큰을 발급했습니다. 지금 복사해 두세요.", "Issued a new MCP token. Copy it now.")
                                                            .into(),
                                                    );
                                                }
                                                Err(err) => {
                                                    this.status_toast = Some(
                                                        mcp_token_error_message(&err, this.lang),
                                                    );
                                                }
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .when(has_token, |d| {
                                        d.child(ui::components::soft_button(
                                            i18n::tr(lang, "폐기", "Revoke"),
                                            Some("icons/trash.svg"),
                                            true,
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                let _ = this.mcp.revoke_token();
                                                this.mcp_last_token = None;
                                                this.status_toast =
                                                    Some(i18n::tr(this.lang, "MCP 토큰을 폐기했습니다", "Revoked MCP token").into());
                                                cx.notify();
                                            }),
                                        ))
                                    }),
                                p,
                            ))
                            .child(ui::components::hairline(p))
                            .child(ui::components::setting_row(
                                i18n::tr(lang, "기기 내 완결(DeviceOnly) 모드에서 로컬 loopback MCP 허용", "Allow local loopback MCP in Device Only mode"),
                                i18n::tr(lang, "외부 인터넷으로 나가지 않는 127.0.0.1 MCP 수신만 예외적으로 허용합니다.", "Allows only 127.0.0.1 loopback MCP access that never leaves this device."),
                                ui::components::toggle_switch(
                                    self.allow_loopback_mcp,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.allow_loopback_mcp;
                                        if let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            s.allow_loopback_mcp_in_device_only = next;
                                            let _ = engine.save_settings(&s);
                                        }
                                        this.allow_loopback_mcp = next;
                                        if !next && this.egress_policy == EgressPolicy::DeviceOnly {
                                            this.mcp.stop();
                                        }
                                        cx.notify();
                                    }),
                                ),
                                p,
                            )),
                    );
                if let Some(tok) = self.mcp_last_token.clone() {
                    col = col.child(ui::components::inset_group(p).child(
                        ui::components::setting_row(
                            i18n::tr(lang, "발급된 토큰 (한 번만 표시)", "Issued Token (Shown Once)"),
                            i18n::tr(lang, "화면을 떠나거나 지우면 다시 볼 수 없습니다. 지금 복사해 클라이언트에 넣으세요.", "You will not be able to see it again after leaving or closing this notice. Copy it into your client now."),
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(ui::components::primary_button(
                                    i18n::tr(lang, "토큰 복사", "Copy Token"),
                                    Some("icons/copy.svg"),
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            tok.clone(),
                                        ));
                                        this.status_toast =
                                            Some(i18n::tr(this.lang, "MCP 토큰을 복사했습니다", "Copied MCP token").into());
                                        cx.notify();
                                    }),
                                ))
                                .child(ui::components::soft_button(
                                    i18n::tr(lang, "닫기", "Close"),
                                    Some("icons/x.svg"),
                                    false,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        this.mcp_last_token = None;
                                        cx.notify();
                                    }),
                                )),
                            p,
                        ),
                    ));
                }
                col
            }
        };

        div()
            .flex()
            .gap(px(24.))
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .h_full()
            .child(nav_pane)
            .child(
                div()
                    .id("settings-detail-scroll")
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb(px(64.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .w_full()
                            .min_w_0()
                            .child(div().text_xl().text_color(p.text).child(tab_title))
                            .child(div().text_xs().text_color(p.muted).child(tab_desc)),
                    )
                    .child(
                        if matches!(
                            self.settings_tab,
                            SettingsTab::General
                                | SettingsTab::Processing
                                | SettingsTab::Audio
                                | SettingsTab::Models
                                | SettingsTab::CloudModels
                                | SettingsTab::Acp
                                | SettingsTab::Servers
                                | SettingsTab::Speakers
                                | SettingsTab::Calendar
                                | SettingsTab::Queue
                                | SettingsTab::Backup
                                | SettingsTab::Stats
                                | SettingsTab::Permissions
                                | SettingsTab::Mcp
                        ) {
                            div()
                                .flex()
                                .flex_col()
                                .w_full()
                                .min_w_0()
                                .gap(px(14.))
                                .child(content)
                                .into_any_element()
                        } else {
                            ui::components::inset_group(p)
                                .p(px(18.))
                                .gap(px(10.))
                                .child(content)
                                .into_any_element()
                        },
                    ),
            )
            .into_any_element()
    }

    fn render_processing_tab(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let lang = self.lang;
        let tr = |k: Key| t(self.lang, k);
        let policy_desc = match self.egress_policy {
            EgressPolicy::Standard => i18n::tr(
                lang,
                "온디바이스·자체 서버·클라우드를 모두 허용합니다.",
                "Allows on-device, self-hosted server, and cloud processing.",
            ),
            EgressPolicy::PrivateOnly => i18n::tr(
                lang,
                "클라우드를 차단하고 로컬 확인된 자체 서버만 허용합니다.",
                "Blocks cloud services and allows only verified local/private servers.",
            ),
            EgressPolicy::DeviceOnly => i18n::tr(
                lang,
                "모든 원격 서버·클라우드 전송을 차단하고 기기 안에서만 처리합니다.",
                "Blocks all remote servers and cloud uploads; processes strictly on-device.",
            ),
        };
        let policy_card = ui::components::inset_group(p).child(ui::components::setting_row(
            i18n::tr(lang, "외부 전송 정책", "Egress Policy"),
            policy_desc,
            {
                let mut track = ui::components::segmented_track(p);
                for (pol, label) in [
                    (EgressPolicy::Standard, tr(Key::PolicyStandard)),
                    (EgressPolicy::PrivateOnly, tr(Key::PolicyPrivateOnly)),
                    (EgressPolicy::DeviceOnly, tr(Key::PolicyDeviceOnly)),
                ] {
                    track = track.child(ui::components::segmented_item(
                        label,
                        None,
                        self.egress_policy == pol,
                        p,
                        cx.listener(move |this, _, _, cx| {
                            this.set_policy(pol, cx);
                        }),
                    ));
                }
                track
            },
            p,
        ));

        let pipeline_card = ui::components::inset_group(p)
            .child(ui::components::setting_row(
                i18n::tr(lang, "음성 전사 (STT)", "Speech-to-Text (STT)"),
                i18n::tr(
                    lang,
                    "말소리를 텍스트로 변환할 기본 1순위 경로를 선택합니다.",
                    "Choose the primary path for converting speech to text.",
                ),
                {
                    let mut track = ui::components::segmented_track(p);
                    for (b, label) in [
                        (Backend::OnDevice, i18n::tr(lang, "온디바이스", "On-Device")),
                        (Backend::Server, i18n::tr(lang, "자체 서버", "Self-Hosted")),
                        (Backend::Cloud, i18n::tr(lang, "클라우드", "Cloud")),
                    ] {
                        track = track.child(ui::components::segmented_item(
                            label,
                            None,
                            self.stt_backend == b,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(engine) = &this.engine
                                    && let Ok(mut s) = engine.settings()
                                {
                                    s.stt = b;
                                    let _ = engine.save_settings(&s);
                                    this.stt_backend = b;
                                    this.status_toast = Some(match this.lang {
                                        Lang::Ko => format!("STT 1순위: {label}"),
                                        Lang::En => format!("Primary STT: {label}"),
                                    });
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                    track
                },
                p,
            ))
            .when(self.stt_backend == Backend::OnDevice, |d| {
                let stt_readiness = self.on_device_stt_readiness();
                d.child(ui::components::hairline(p))
                    .child(ui::components::setting_row_stacked(
                        i18n::tr(lang, "활성 온디바이스 전사 모델", "Active On-Device STT Model"),
                        on_device_stt_processing_desc(
                            &self.on_device_stt_model,
                            stt_readiness,
                            lang,
                        ),
                        {
                            let mut track = ui::components::segmented_track(p).flex_wrap();
                            for id in prefs::ON_DEVICE_STT_MODELS {
                                let selected =
                                    prefs::is_on_device_stt_selected(&self.on_device_stt_model, id);
                                track = track.child(ui::components::segmented_item(
                                    prefs::on_device_stt_model_short_label(id),
                                    None,
                                    selected,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        this.save_on_device_stt_model(id, cx);
                                    }),
                                ));
                            }
                            track
                        },
                        p,
                    ))
            })
            .child(ui::components::hairline(p))
            .child(ui::components::setting_row(
                i18n::tr(lang, "대화 자동 요약", "Automatic Summaries"),
                if self.llm_disabled {
                    i18n::tr(
                        lang,
                        "꺼짐 — 전사문만 저장하고 요약/LLM 호출을 하지 않습니다.",
                        "Off — saves transcripts only without calling an LLM.",
                    )
                } else {
                    i18n::tr(
                        lang,
                        "켜짐 — 녹음이 끝나면 아래 LLM 엔진으로 제목·요약을 만듭니다.",
                        "On — generates titles and summaries using the LLM below after recording.",
                    )
                },
                ui::components::toggle_switch(
                    !self.llm_disabled,
                    p,
                    cx.listener(|this, _, _, cx| {
                        this.set_llm_disabled(!this.llm_disabled, cx);
                    }),
                ),
                p,
            ))
            .child(ui::components::hairline(p))
            .child(ui::components::setting_row(
                i18n::tr(lang, "요약 생성 (LLM)", "Summarization (LLM)"),
                i18n::tr(
                    lang,
                    "제목·요약·메모리·태스크 추출에 사용할 기본 1순위 엔진입니다. (로컬 ACP는 '표준' 정책 전용)",
                    "Primary engine used for titles, summaries, memories, and tasks. (Local ACP requires Standard policy)",
                ),
                {
                    let mut track = ui::components::segmented_track(p).flex_wrap();
                    for (b, label) in [
                        (Backend::OnDevice, i18n::tr(lang, "온디바이스", "On-Device")),
                        (Backend::Server, i18n::tr(lang, "자체 서버", "Self-Hosted")),
                        (Backend::Cloud, i18n::tr(lang, "클라우드", "Cloud")),
                        (Backend::Acp, i18n::tr(lang, "로컬 ACP", "Local ACP")),
                        (Backend::Disabled, i18n::tr(lang, "사용 안 함", "Disabled")),
                    ] {
                        let acp_locked =
                            b == Backend::Acp && !prefs::can_select_acp_llm(self.egress_policy);
                        let item = ui::components::segmented_item(
                            label,
                            None,
                            self.llm_backend == b,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                if b == Backend::Acp
                                    && !prefs::can_select_acp_llm(this.egress_policy)
                                {
                                    this.status_toast = Some(
                                        i18n::tr(
                                            this.lang,
                                            "로컬 ACP는 외부 업체로 텍스트를 전송하므로 '표준' 정책에서만 선택할 수 있습니다.",
                                            "Local ACP sends text to an external vendor and can only be selected under the Standard policy.",
                                        )
                                        .into(),
                                    );
                                    cx.notify();
                                    return;
                                }
                                if let Some(engine) = &this.engine
                                    && let Ok(mut s) = engine.settings()
                                {
                                    s.llm = b;
                                    let _ = engine.save_settings(&s);
                                    this.llm_backend = b;
                                    this.llm_disabled = b == Backend::Disabled;
                                    this.status_toast = Some(match this.lang {
                                        Lang::Ko => format!("LLM 1순위: {label}"),
                                        Lang::En => format!("Primary LLM: {label}"),
                                    });
                                    cx.notify();
                                }
                            }),
                        );
                        track = track.child(if acp_locked { item.opacity(0.55) } else { item });
                    }
                    track
                },
                p,
            ))
            .when(self.llm_backend == Backend::OnDevice, |d| {
                let llm_readiness = self.on_device_llm_readiness();
                d.child(ui::components::hairline(p))
                    .child(ui::components::setting_row_stacked(
                        i18n::tr(lang, "활성 온디바이스 요약 모델", "Active On-Device LLM Model"),
                        match llm_readiness {
                            state::OnDeviceReadiness::Ready => i18n::tr(
                                lang,
                                "선택한 추론 모델과 llama-server 런타임이 준비됐습니다.",
                                "Selected LLM model and llama-server runtime are ready.",
                            ),
                            state::OnDeviceReadiness::ModelMissing => i18n::tr(
                                lang,
                                "모델 파일이 없습니다. '온디바이스 모델' 탭에서 내려받으세요.",
                                "Model file is missing. Download it in On-Device Models.",
                            ),
                            state::OnDeviceReadiness::RuntimeMissing => i18n::tr(
                                lang,
                                "llama.cpp 런타임이 없습니다. '온디바이스 모델' 탭에서 설치하세요.",
                                "llama.cpp runtime is missing. Install it in On-Device Models.",
                            ),
                            state::OnDeviceReadiness::Unsupported => i18n::tr(
                                lang,
                                "Gemma 4, Qwen 또는 Hy-MT 모델을 선택하세요.",
                                "Select a Gemma 4, Qwen, or Hy-MT model.",
                            ),
                        },
                        {
                            let mut track = ui::components::segmented_track(p).flex_wrap();
                            for id in prefs::ON_DEVICE_LLM_OPTIONS {
                                let selected =
                                    prefs::is_on_device_llm_selected(&self.on_device_llm_model, id);
                                let label = if id.is_empty() {
                                    i18n::tr(lang, "미선택", "None")
                                } else {
                                    prefs::on_device_llm_model_short_label(id)
                                };
                                track = track.child(ui::components::segmented_item(
                                    label,
                                    None,
                                    selected,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        this.save_on_device_llm_model(id, cx);
                                    }),
                                ));
                            }
                            track
                        },
                        p,
                    ))
            })
            .child(ui::components::hairline(p))
            .child(ui::components::setting_row(
                i18n::tr(lang, "전사 언어", "Transcription Language"),
                i18n::tr(
                    lang,
                    "자동 감지가 부정확할 때 특정 언어를 고정해 오판을 줄입니다.",
                    "Pin a language when auto-detection misidentifies speech.",
                ),
                {
                    let mut track = ui::components::segmented_track(p).flex_wrap();
                    for code in ["", "ko", "en", "ja", "zh"] {
                        let label = speech_language_label(code, lang);
                        let active = self.speech_language == code;
                        let code_owned = code.to_owned();
                        track = track.child(ui::components::segmented_item(
                            label,
                            None,
                            active,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(engine) = &this.engine
                                    && let Ok(mut s) = engine.settings()
                                {
                                    s.speech_language = code_owned.clone();
                                    let _ = engine.save_settings(&s);
                                    this.speech_language = code_owned.clone();
                                    this.status_toast = Some(if code_owned.is_empty() {
                                        i18n::tr(
                                            this.lang,
                                            "전사 언어: 자동 감지",
                                            "Speech language: Auto Detect",
                                        )
                                        .into()
                                    } else {
                                        match this.lang {
                                            Lang::Ko => format!("전사 언어 고정: {label}"),
                                            Lang::En => format!("Speech language pinned: {label}"),
                                        }
                                    });
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                    track
                },
                p,
            ));

        let acp_ready = self.acp_status.as_ref().is_some_and(|s| s.ready);
        let gaps = processing_backend_gaps(
            self.stt_backend,
            self.llm_backend,
            self.egress_policy,
            self.servers.iter().any(|s| s.is_active()),
            acp_ready,
            self.cloud_stt,
            self.cloud_llm,
            &self.custom_llm_url,
            &self.cloud_secret_status,
            self.on_device_stt_readiness(),
            self.on_device_llm_readiness(),
        );

        let nav_card = ui::components::inset_group(p).child(ui::components::setting_row(
            i18n::tr(lang, "백엔드 세부 설정", "Backend Details"),
            i18n::tr(
                lang,
                "개별 모델 다운로드·API 키·로컬 ACP 에이전트·자체 서버 주소는 각 전용 탭에서 관리합니다.",
                "Manage model downloads, API keys, local ACP agents, and self-hosted servers in their dedicated tabs.",
            ),
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .child(ui::components::soft_button(
                    i18n::tr(lang, "온디바이스 모델", "On-Device Models"),
                    Some("icons/box.svg"),
                    false,
                    p,
                    cx.listener(|this, _, _, cx| {
                        this.settings_tab = SettingsTab::Models;
                        this.refresh_data(cx);
                        cx.notify();
                    }),
                ))
                .child(ui::components::soft_button(
                    i18n::tr(lang, "클라우드 모델", "Cloud Models"),
                    Some("icons/cloud.svg"),
                    false,
                    p,
                    cx.listener(|this, _, _, cx| {
                        this.settings_tab = SettingsTab::CloudModels;
                        this.refresh_data(cx);
                        cx.notify();
                    }),
                ))
                .child(ui::components::soft_button(
                    i18n::tr(lang, "로컬 ACP 에이전트", "Local ACP Agents"),
                    Some("icons/plug.svg"),
                    false,
                    p,
                    cx.listener(|this, _, _, cx| {
                        this.settings_tab = SettingsTab::Acp;
                        this.refresh_data(cx);
                        cx.notify();
                    }),
                ))
                .child(ui::components::soft_button(
                    i18n::tr(lang, "자체 서버", "Self-Hosted Servers"),
                    Some("icons/server.svg"),
                    false,
                    p,
                    cx.listener(|this, _, _, cx| {
                        this.settings_tab = SettingsTab::Servers;
                        this.refresh_data(cx);
                        cx.notify();
                    }),
                )),
            p,
        ));

        let retention_card = ui::components::inset_group(p).child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(16.))
                .child({
                    let mut track = ui::components::segmented_track(p).self_start().flex_wrap();
                    for (ret, label) in [
                        (
                            weft_core::settings::AudioRetention::DeleteAfterTranscribe,
                            i18n::tr(lang, "즉시 삭제", "Delete Immediately"),
                        ),
                        (
                            weft_core::settings::AudioRetention::Keep1Day,
                            i18n::tr(lang, "1일", "1 day"),
                        ),
                        (
                            weft_core::settings::AudioRetention::Keep7Days,
                            i18n::tr(lang, "7일 (기본·권장)", "7 days (default)"),
                        ),
                        (
                            weft_core::settings::AudioRetention::Keep30Days,
                            i18n::tr(lang, "30일", "30 days"),
                        ),
                        (
                            weft_core::settings::AudioRetention::KeepUntilDeleted,
                            i18n::tr(lang, "직접 삭제", "Keep Until Deleted"),
                        ),
                    ] {
                        let active = self.audio_retention == ret;
                        track = track.child(ui::components::segmented_item(
                            label,
                            None,
                            active,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(engine) = &this.engine
                                    && let Ok(mut s) = engine.settings()
                                {
                                    s.audio_retention = ret;
                                    let _ = engine.save_settings(&s);
                                    this.audio_retention = ret;
                                    this.status_toast = Some(match this.lang {
                                        Lang::Ko => format!("오디오 보관 정책: {label}"),
                                        Lang::En => format!("Audio retention policy: {label}"),
                                    });
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                    track
                })
                .child(div().text_xs().text_color(p.subtle).child(i18n::tr(
                    lang,
                    "모든 수집원에 공통 적용됩니다. 고정(Pin)한 대화는 만료 삭제에서 제외됩니다.",
                    "Applies to all recording sources. Pinned conversations never expire.",
                ))),
        );

        let mut col = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(14.))
            .child(ui::components::section_label(
                i18n::tr(lang, "보안 · 전송 정책", "Security · Egress Policy"),
                p,
            ))
            .child(policy_card)
            .child(ui::components::section_label(
                i18n::tr(lang, "전사 · 요약 경로", "STT · LLM Routing"),
                p,
            ))
            .child(pipeline_card);

        if !gaps.is_empty() {
            let mut gap_card = ui::components::inset_group(p);
            for (idx, gap) in gaps.iter().enumerate() {
                if idx > 0 {
                    gap_card = gap_card.child(ui::components::hairline(p));
                }
                let target_tab = gap.target_tab;
                let (title, desc, btn_label) = gap.labels(lang);
                gap_card = gap_card.child(ui::components::setting_row(
                    title,
                    desc,
                    ui::components::soft_button(
                        btn_label,
                        None,
                        false,
                        p,
                        cx.listener(move |this, _, _, cx| {
                            this.settings_tab = target_tab;
                            this.refresh_data(cx);
                            cx.notify();
                        }),
                    ),
                    p,
                ));
            }
            col = col
                .child(ui::components::section_label(
                    i18n::tr(lang, "설정이 필요한 경로", "Setup Required"),
                    p,
                ))
                .child(gap_card);
        }

        let fallback_card = self.render_fallbacks_card(p, cx);
        let has_cloud_fallback =
            prefs::fallbacks_include_cloud(&self.stt_fallbacks, &self.llm_fallbacks);
        let has_acp_fallback = prefs::fallbacks_include_acp(&self.llm_fallbacks);

        col.child(ui::components::section_label(
            i18n::tr(lang, "단계별 Fallback 순서", "Fallback Order"),
            p,
        ))
        .when(has_cloud_fallback || has_acp_fallback, |d| {
            d.child(
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(10.))
                    .bg(p.accent_soft)
                    .text_xs()
                    .text_color(p.on_accent_soft)
                    .child(if self.egress_policy == EgressPolicy::Standard {
                        if has_acp_fallback && !has_cloud_fallback {
                            i18n::tr(
                                lang,
                                "주의: LLM Fallback에 로컬 ACP가 포함돼 있어 1순위 실패 시 요약·질문 텍스트가 외부 업체로 전송될 수 있습니다. ('표준' 정책 전용)",
                                "Warning: Local ACP is in your LLM fallback order. If the primary backend fails, text may be sent to an external vendor. (Standard policy only)",
                            )
                        } else if has_acp_fallback && has_cloud_fallback {
                            i18n::tr(
                                lang,
                                "주의: Fallback에 클라우드·로컬 ACP가 포함돼 있어 1순위 실패 시 음성·텍스트가 외부 업체로 전송되고 비용이 발생할 수 있습니다.",
                                "Warning: Cloud and/or Local ACP are in your fallback order. If the primary backend fails, audio/text may be sent externally and incur charges.",
                            )
                        } else {
                            i18n::tr(
                                lang,
                                "주의: Fallback에 클라우드가 포함돼 있어 1순위 실패 시 음성·텍스트가 외부 API로 전송되고 비용이 발생할 수 있습니다.",
                                "Warning: Cloud is in your fallback order. If the primary backend fails, audio/text may be sent externally and incur API charges.",
                            )
                        }
                    } else {
                        i18n::tr(
                            lang,
                            "현재 보안 정책이 클라우드·로컬 ACP 외부 전송을 차단하므로, Fallback에 포함된 해당 단계는 건너뜁니다.",
                            "Your current egress policy blocks cloud and Local ACP transfers, so those fallback steps will be skipped.",
                        )
                    }),
            )
        })
        .child(fallback_card)
        .child(nav_card)
            .child(ui::components::section_label(
                i18n::tr(
                    lang,
                    "원본 오디오 보관 기간 (모든 수집원 공통)",
                    "Raw Audio Retention (All Sources)",
                ),
                p,
            ))
            .child(retention_card)
    }

    fn render_fallbacks_card(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let lang = self.lang;
        let render_row = |is_llm: bool,
                          primary: Backend,
                          list: &[Backend],
                          title: &'static str,
                          desc: &'static str,
                          cx: &mut Context<Self>| {
            let candidates = if is_llm {
                prefs::llm_fallback_candidates(primary, list)
            } else {
                prefs::fallback_candidates(primary, list)
            };
            let mut inner = div().flex().flex_col().w_full().min_w_0().gap(px(8.));
            if list.is_empty() {
                inner = inner.child(div().text_xs().text_color(p.subtle).child(i18n::tr(
                    lang,
                    "추가된 Fallback 단계가 없습니다.",
                    "No fallback steps configured.",
                )));
            } else {
                for (idx, &backend) in list.iter().enumerate() {
                    let up_list = prefs::move_fallback(list, idx, -1);
                    let down_list = prefs::move_fallback(list, idx, 1);
                    let rem_list = prefs::remove_fallback(list, idx);
                    let mut row =
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.))
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(p.elevated)
                            .child(
                                div().flex_1().min_w_0().text_xs().text_color(p.text).child(
                                    format!("{}. {}", idx + 1, backend_label(backend, lang)),
                                ),
                            );
                    let mut btns = div().flex().flex_shrink_0().items_center().gap(px(4.));
                    if let Some(moved) = up_list {
                        btns = btns.child(ui::components::soft_button(
                            "↑",
                            None,
                            false,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                this.save_fallbacks(is_llm, moved.clone(), cx);
                            }),
                        ));
                    }
                    if let Some(moved) = down_list {
                        btns = btns.child(ui::components::soft_button(
                            "↓",
                            None,
                            false,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                this.save_fallbacks(is_llm, moved.clone(), cx);
                            }),
                        ));
                    }
                    btns = btns.child(ui::components::soft_button(
                        i18n::tr(lang, "삭제", "Remove"),
                        Some("icons/trash.svg"),
                        true,
                        p,
                        cx.listener(move |this, _, _, cx| {
                            this.save_fallbacks(is_llm, rem_list.clone(), cx);
                        }),
                    ));
                    row = row.child(btns);
                    inner = inner.child(row);
                }
            }
            if !candidates.is_empty() {
                let mut add_bar = div().flex().flex_wrap().items_center().gap(px(6.)).child(
                    div().text_xs().text_color(p.muted).child(i18n::tr(
                        lang,
                        "단계 추가:",
                        "Add step:",
                    )),
                );
                for cand in candidates {
                    let next = prefs::add_fallback(primary, list, cand);
                    let acp_locked = is_llm
                        && cand == Backend::Acp
                        && !prefs::can_select_acp_llm(self.egress_policy);
                    let btn = ui::components::soft_button(
                        if acp_locked {
                            match lang {
                                Lang::Ko => format!(
                                    "+ {} (표준 전용)",
                                    backend_label(cand, lang)
                                ),
                                Lang::En => format!(
                                    "+ {} (Standard only)",
                                    backend_label(cand, lang)
                                ),
                            }
                        } else {
                            format!("+ {}", backend_label(cand, lang))
                        },
                        None,
                        false,
                        p,
                        cx.listener(move |this, _, _, cx| {
                            if acp_locked {
                                this.status_toast = Some(
                                    i18n::tr(
                                        this.lang,
                                        "로컬 ACP Fallback은 '표준' 정책에서만 추가할 수 있습니다.",
                                        "Local ACP fallback can only be added under the Standard policy.",
                                    )
                                    .into(),
                                );
                                cx.notify();
                                return;
                            }
                            this.save_fallbacks(is_llm, next.clone(), cx);
                        }),
                    );
                    add_bar = add_bar.child(if acp_locked { btn.opacity(0.6) } else { btn });
                }
                inner = inner.child(add_bar);
            }
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(8.))
                .px(px(18.))
                .py(px(14.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_sm().text_color(p.text).child(title))
                        .child(div().text_xs().text_color(p.muted).child(desc)),
                )
                .child(inner)
        };
        let stt_row = render_row(
            false,
            self.stt_backend,
            &self.stt_fallbacks,
            i18n::tr(lang, "STT Fallback 순서", "STT Fallback Order"),
            i18n::tr(
                lang,
                "1순위 전사가 실패할 때 아래 순서대로 대체 엔진을 시도합니다.",
                "Tried in order if the primary STT backend fails.",
            ),
            cx,
        );
        let llm_row = render_row(
            true,
            self.llm_backend,
            &self.llm_fallbacks,
            i18n::tr(lang, "LLM Fallback 순서", "LLM Fallback Order"),
            i18n::tr(
                lang,
                "1순위 요약이 실패할 때 아래 순서대로 대체 엔진을 시도합니다.",
                "Tried in order if the primary LLM backend fails.",
            ),
            cx,
        );
        ui::components::inset_group(p)
            .child(stt_row)
            .child(ui::components::hairline(p))
            .child(llm_row)
    }

    fn render_api_key_controls(
        &self,
        label: &'static str,
        key: SecretKey,
        input: &Entity<TextInput>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let lang = self.lang;
        let configured = self
            .cloud_secret_status
            .get(key.as_str())
            .copied()
            .unwrap_or(false);
        let confirming = self.cloud_key_confirm_delete == Some(key);
        let input_for_save = input.clone();
        let mut row = div()
            .flex()
            .items_center()
            .w_full()
            .min_w_0()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().child(input.clone()))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        ui::components::soft_button(
                            i18n::tr(lang, "키 저장", "Save Key"),
                            None,
                            false,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                this.save_cloud_secret(key, &input_for_save, cx);
                            }),
                        )
                        .min_w(px(FIELD_ACTION_MIN_W))
                        .justify_center(),
                    ),
            );
        if configured {
            if confirming {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(ui::components::soft_button(
                            i18n::tr(lang, "삭제 확인", "Confirm Delete"),
                            Some("icons/trash.svg"),
                            true,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                this.delete_cloud_secret(key, cx);
                            }),
                        ))
                        .child(ui::components::soft_button(
                            i18n::tr(lang, "취소", "Cancel"),
                            None,
                            false,
                            p,
                            cx.listener(|this, _, _, cx| {
                                this.cloud_key_confirm_delete = None;
                                cx.notify();
                            }),
                        )),
                );
            } else {
                row = row.child(div().flex_shrink_0().child(ui::components::soft_button(
                    i18n::tr(lang, "키 삭제", "Delete Key"),
                    Some("icons/trash.svg"),
                    true,
                    p,
                    cx.listener(move |this, _, _, cx| {
                        this.cloud_key_confirm_delete = Some(key);
                        cx.notify();
                    }),
                )));
            }
        }
        labeled_field(label, row, p).into_any_element()
    }

    fn render_cloud_llm_model_controls(
        &self,
        provider: CloudLlm,
        model_input: &Entity<TextInput>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let lang = self.lang;
        let loading = self.cloud_models_loading == Some(provider);
        let busy_any = self.cloud_models_loading.is_some();
        let fetched = self.cloud_fetched_models.get(provider.as_str());
        let fetch_err = self.cloud_models_errors.get(provider.as_str());
        let current_saved = self
            .cloud_llm_models
            .get(provider.as_str())
            .cloned()
            .or_else(|| (provider == CloudLlm::Custom).then(|| self.custom_llm_model.clone()))
            .unwrap_or_default();
        let input_for_save = model_input.clone();

        let mut block = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(8.))
            .child(labeled_field(
                i18n::tr(lang, "모델", "Model"),
                div()
                    .flex()
                    .items_center()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(model_input.clone()))
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                ui::components::soft_button(
                                    i18n::tr(lang, "모델 저장", "Save Model"),
                                    None,
                                    false,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let val = input_for_save.read(cx).value().to_owned();
                                        this.save_cloud_llm_model(provider, &val, cx);
                                    }),
                                )
                                .min_w(px(FIELD_ACTION_MIN_W))
                                .justify_center(),
                            )
                            .child(ui::components::soft_button(
                                if loading {
                                    i18n::tr(lang, "불러오는 중…", "Loading…")
                                } else {
                                    i18n::tr(lang, "모델 불러오기", "Load Models")
                                },
                                Some("icons/refresh-cw.svg"),
                                false,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    if !busy_any {
                                        this.start_fetch_cloud_llm_models(provider, cx);
                                    }
                                }),
                            )),
                    ),
                p,
            ));

        if let Some(err) = fetch_err {
            block = block.child(div().text_xs().text_color(p.danger).child(match lang {
                Lang::Ko => format!("모델 조회 실패(직접 입력 가능): {err}"),
                Lang::En => format!("Model list failed (manual entry available): {err}"),
            }));
        }

        if let Some(models) = fetched {
            if models.is_empty() {
                block = block.child(div().text_xs().text_color(p.muted).child(i18n::tr(
                    lang,
                    "반환된 모델이 없습니다. 모델명을 직접 입력해 저장하세요.",
                    "No models returned. Enter a model name manually and save.",
                )));
            } else {
                let mut chips = div().flex().flex_wrap().gap(px(6.)).w_full().min_w_0();
                for model_id in models.iter().take(24) {
                    let selected = current_saved == *model_id;
                    let m_owned = model_id.clone();
                    let input_pick = model_input.clone();
                    chips = chips.child(
                        div()
                            .px(px(9.))
                            .py(px(4.))
                            .rounded(px(999.))
                            .bg(if selected { p.accent_soft } else { p.elevated })
                            .text_xs()
                            .text_color(if selected { p.on_accent_soft } else { p.text })
                            .cursor_pointer()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    let chosen = m_owned.clone();
                                    input_pick.update(cx, |i, cx| {
                                        i.set_value(chosen.clone(), cx);
                                    });
                                    this.save_cloud_llm_model(provider, &chosen, cx);
                                }),
                            )
                            .child(model_id.clone()),
                    );
                }
                block = block.child(chips);
                if models.len() > 24 {
                    let extra = models.len() - 24;
                    block = block.child(div().text_xs().text_color(p.subtle).child(match lang {
                        Lang::Ko => format!(
                            "외 {extra}개 모델은 위 입력란에 직접 입력해 선택할 수 있습니다."
                        ),
                        Lang::En => {
                            format!("{extra} more model(s) can be entered manually above.")
                        }
                    }));
                }
            }
        }
        block.into_any_element()
    }

    fn render_acp_tab(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let lang = self.lang;
        let policy_allowed = prefs::can_select_acp_llm(self.egress_policy);
        let active_is_acp = self.llm_backend == Backend::Acp;
        let is_custom = self.acp_agent_id == weft_core::backend::acp::CUSTOM_AGENT_ID;
        let status = self.acp_status.as_ref();
        let ready = status.is_some_and(|s| s.ready);
        let test_enabled =
            prefs::can_test_acp_llm(self.egress_policy, self.acp_test_running, ready);
        let disabled_reason =
            acp_test_disabled_reason(self.egress_policy, &self.acp_agent_id, status, lang);
        let test_button_label = if self.acp_test_running {
            i18n::tr(lang, "테스트 중…", "Testing…")
        } else {
            i18n::tr(lang, "연결 테스트", "Test Connection")
        };

        let notice_banner = div()
            .px(px(14.))
            .py(px(10.))
            .rounded(px(10.))
            .bg(p.accent_soft)
            .text_xs()
            .text_color(p.on_accent_soft)
            .child(i18n::tr(
                lang,
                "외부 전송 고지: 로컬 ACP 에이전트가 요약·질문 텍스트를 해당 업체로 전송합니다. 도구·파일·터미널 권한은 모두 차단된 상태로 실행되며, '표준' 정책에서만 허용됩니다.",
                "External transfer notice: Local ACP agents send summary and chat text to their respective vendor. Tools, files, and terminal access are fully disabled, and execution is allowed only under the Standard policy.",
            ));

        let mut presets_card = ui::components::inset_group(p);
        for (idx, preset_id) in prefs::ACP_PRESET_IDS.iter().enumerate() {
            if idx > 0 {
                presets_card = presets_card.child(ui::components::hairline(p));
            }
            let selected = self.acp_agent_id == *preset_id;
            let pid = *preset_id;
            presets_card = presets_card.child(ui::components::setting_row(
                acp_preset_label(pid, lang),
                acp_preset_detail(pid, lang),
                if selected {
                    status_chip(i18n::tr(lang, "선택됨", "Selected"), p.on_accent, p.accent)
                        .into_any_element()
                } else {
                    ui::components::soft_button(
                        i18n::tr(lang, "선택", "Select"),
                        None,
                        false,
                        p,
                        cx.listener(move |this, _, _, cx| {
                            this.select_acp_agent(pid, cx);
                        }),
                    )
                    .into_any_element()
                },
                p,
            ));
        }

        let diag_card = {
            let (chip_label, chip_fg, chip_bg) = match status {
                Some(s) if s.ready => (i18n::tr(lang, "준비됨", "Ready"), p.on_ok, p.ok),
                Some(_) => (
                    i18n::tr(lang, "설치·설정 필요", "Action Needed"),
                    p.text,
                    p.elevated,
                ),
                None => (
                    i18n::tr(lang, "에이전트 미선택", "Not Selected"),
                    p.muted,
                    p.elevated,
                ),
            };
            let detail_text = match status {
                Some(s) if s.ready => acp_notice_message(s, lang).to_owned(),
                Some(s) => acp_missing_message(s, lang),
                None => i18n::tr(
                    lang,
                    "위 목록에서 사용할 로컬 ACP 에이전트를 선택하세요.",
                    "Select a local ACP agent from the list above.",
                )
                .to_owned(),
            };
            let install_cmd = status.and_then(|s| s.install_command.clone());

            let mut card = ui::components::inset_group(p).child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .min_w_0()
                    .gap(px(16.))
                    .px(px(18.))
                    .py(px(14.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().text_sm().text_color(p.text).child(i18n::tr(
                                        lang,
                                        "설치 · 로그인 진단",
                                        "Install & Login Check",
                                    )))
                                    .child(status_chip(chip_label, chip_fg, chip_bg)),
                            )
                            .child(div().text_xs().text_color(p.muted).child(detail_text)),
                    )
                    .child(div().flex_shrink_0().child(ui::components::soft_button(
                        i18n::tr(lang, "다시 진단", "Re-check"),
                        Some("icons/refresh-cw.svg"),
                        false,
                        p,
                        cx.listener(|this, _, _, cx| {
                            this.refresh_acp_status();
                            this.status_toast = Some(
                                i18n::tr(
                                    this.lang,
                                    "로컬 ACP 상태를 다시 확인했습니다.",
                                    "Rechecked local ACP status.",
                                )
                                .into(),
                            );
                            cx.notify();
                        }),
                    ))),
            );
            if let Some(cmd) = install_cmd {
                let cmd_copy = cmd.clone();
                card = card.child(ui::components::hairline(p)).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .min_w_0()
                        .gap(px(12.))
                        .px(px(18.))
                        .py(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(p.elevated)
                                .text_xs()
                                .text_color(p.text)
                                .child(cmd),
                        )
                        .child(div().flex_shrink_0().child(ui::components::soft_button(
                            i18n::tr(lang, "명령 복사", "Copy Command"),
                            Some("icons/copy.svg"),
                            false,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(cmd_copy.clone()));
                                this.status_toast = Some(
                                    i18n::tr(
                                        this.lang,
                                        "설치/로그인 명령을 복사했습니다.",
                                        "Copied install/login command.",
                                    )
                                    .into(),
                                );
                                cx.notify();
                            }),
                        ))),
                );
            }
            card
        };

        let mut test_card = ui::components::inset_group(p).child(ui::components::setting_row(
            i18n::tr(lang, "로컬 ACP 연결 테스트", "Local ACP Connection Test"),
            if self.acp_agent_id.trim().is_empty() {
                i18n::tr(lang, "선택된 에이전트 없음", "No agent selected").to_owned()
            } else {
                let label = acp_preset_label(&self.acp_agent_id, lang);
                match lang {
                    Lang::Ko => format!("선택된 에이전트: {label}"),
                    Lang::En => format!("Selected agent: {label}"),
                }
            },
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .when(!active_is_acp || !policy_allowed, |d| {
                    d.child(ui::components::soft_button(
                        i18n::tr(lang, "처리 구성", "Processing"),
                        Some("icons/sliders-horizontal.svg"),
                        false,
                        p,
                        cx.listener(|this, _, _, cx| {
                            this.settings_tab = SettingsTab::Processing;
                            cx.notify();
                        }),
                    ))
                })
                .child(if test_enabled {
                    ui::components::primary_button(
                        test_button_label,
                        Some("icons/plug.svg"),
                        p,
                        cx.listener(|this, _, _, cx| {
                            this.start_test_acp_llm(cx);
                        }),
                    )
                } else {
                    ui::components::disabled_button(test_button_label, Some("icons/plug.svg"), p)
                }),
            p,
        ));
        if let Some(reason) = disabled_reason {
            test_card = test_card.child(ui::components::hairline(p)).child(
                div()
                    .px(px(18.))
                    .py(px(10.))
                    .text_xs()
                    .text_color(p.warn)
                    .child(reason),
            );
        } else if !active_is_acp {
            test_card = test_card.child(ui::components::hairline(p)).child(
                div().px(px(18.)).py(px(10.)).text_xs().text_color(p.muted).child(
                    i18n::tr(
                        lang,
                        "1순위 LLM 설정을 바꾸지 않고 위에서 선택한 로컬 ACP 에이전트를 시험합니다. 실제 요약 경로에 쓰려면 '처리 구성'에서 요약 생성(LLM)을 '로컬 ACP'로 선택하세요.",
                        "Connection test probes the selected local ACP agent without changing your primary LLM. To use it for summaries, set Summarization (LLM) to Local ACP under Processing.",
                    ),
                ),
            );
        }
        if let Some(res) = &self.acp_test_result {
            let fg = if res.ok { p.ok } else { p.danger };
            let text = if res.ok {
                match lang {
                    Lang::Ko => format!(
                        "연결 성공 · {} ({}) · {} ms",
                        res.route_label, res.model_label, res.elapsed_ms
                    ),
                    Lang::En => format!(
                        "Connected · {} ({}) · {} ms",
                        res.route_label, res.model_label, res.elapsed_ms
                    ),
                }
            } else {
                let err = res.error.as_deref().unwrap_or("");
                match lang {
                    Lang::Ko => format!(
                        "연결 실패 · {} ({} ms): {err}",
                        res.route_label, res.elapsed_ms
                    ),
                    Lang::En => format!(
                        "Failed · {} ({} ms): {err}",
                        res.route_label, res.elapsed_ms
                    ),
                }
            };
            test_card = test_card.child(ui::components::hairline(p)).child(
                div()
                    .px(px(18.))
                    .py(px(12.))
                    .text_xs()
                    .text_color(fg)
                    .child(text),
            );
        }

        let mut col = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(14.))
            .child(notice_banner)
            .child(ui::components::section_label(
                i18n::tr(lang, "에이전트 프리셋", "Agent Presets"),
                p,
            ))
            .child(presets_card);

        if is_custom {
            let custom_card = ui::components::inset_group(p).child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(10.))
                    .px(px(18.))
                    .py(px(14.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_sm().text_color(p.text).child(i18n::tr(
                                lang,
                                "사용자 지정 ACP 커맨드",
                                "Custom ACP Command",
                            )))
                            .child(div().text_xs().text_color(p.muted).child(i18n::tr(
                                lang,
                                "셸(sh -c)을 거치지 않고 실행 파일에 인자 배열을 직접 전달합니다. 공백 포함 인자는 따옴표로 감싸세요.",
                                "Executes the binary directly with an argv list (no sh -c shell). Wrap arguments containing spaces in quotes.",
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .w_full()
                            .min_w_0()
                            .on_key_down(cx.listener(
                                |this, event: &gpui::KeyDownEvent, _, cx| {
                                    let composing = this
                                        .acp_custom_command_input
                                        .read(cx)
                                        .buffer
                                        .marked
                                        .is_some()
                                        || this
                                            .acp_custom_args_input
                                            .read(cx)
                                            .buffer
                                            .marked
                                            .is_some();
                                    if is_plain_enter_submit(event, composing) {
                                        this.save_acp_custom_command(cx);
                                    }
                                },
                            ))
                            .child(self.acp_custom_command_input.clone())
                            .child(self.acp_custom_args_input.clone()),
                    )
                    .when_some(self.acp_custom_error.clone(), |d, err| {
                        d.child(div().text_xs().text_color(p.danger).child(err))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(div().text_xs().text_color(p.subtle).child(i18n::tr(
                                lang,
                                "오류·로그에는 인자 원문을 절대 기록하지 않습니다.",
                                "Raw argument values are never written to errors or logs.",
                            )))
                            .child(ui::components::primary_button(
                                i18n::tr(lang, "저장 및 진단", "Save & Check"),
                                Some("icons/check.svg"),
                                p,
                                cx.listener(|this, _, _, cx| {
                                    this.save_acp_custom_command(cx);
                                }),
                            )),
                    ),
            );
            col = col
                .child(ui::components::section_label(
                    i18n::tr(lang, "사용자 지정 실행 설정", "Custom Executable"),
                    p,
                ))
                .child(custom_card);
        }

        col.child(ui::components::section_label(
            i18n::tr(
                lang,
                "상태 진단 및 연결 테스트",
                "Diagnostics & Connection Test",
            ),
            p,
        ))
        .child(diag_card)
        .child(test_card)
    }

    fn render_cloud_models_tab(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let lang = self.lang;
        let (route_label, model_label) = self.cloud_test_route_and_model();
        let active_is_cloud = self.llm_backend == Backend::Cloud;
        let llm_configured = cloud_llm_test_ready(
            self.cloud_llm,
            &self.custom_llm_url,
            &self.custom_llm_model,
            &self.cloud_secret_status,
        );
        let test_enabled =
            can_test_cloud_llm(self.egress_policy, self.cloud_test_running, llm_configured);
        let disabled_reason =
            cloud_test_disabled_reason(self.egress_policy, self.cloud_llm, llm_configured, lang);
        let test_button_label = if self.cloud_test_running {
            i18n::tr(lang, "테스트 중…", "Testing…")
        } else {
            i18n::tr(lang, "연결 테스트", "Test Connection")
        };

        // 1) 연결 테스트 카드
        let mut test_card = ui::components::inset_group(p).child(ui::components::setting_row(
            i18n::tr(lang, "클라우드 연결 테스트", "Cloud Connection Test"),
            match lang {
                Lang::Ko => format!("선택된 LLM 제공자: {route_label} · {model_label}"),
                Lang::En => format!("Selected LLM provider: {route_label} · {model_label}"),
            },
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .when(
                    !active_is_cloud || self.egress_policy != EgressPolicy::Standard,
                    |d| {
                        d.child(ui::components::soft_button(
                            i18n::tr(lang, "처리 구성", "Processing"),
                            Some("icons/sliders-horizontal.svg"),
                            false,
                            p,
                            cx.listener(|this, _, _, cx| {
                                this.settings_tab = SettingsTab::Processing;
                                cx.notify();
                            }),
                        ))
                    },
                )
                .child(if test_enabled {
                    ui::components::primary_button(
                        test_button_label,
                        Some("icons/plug.svg"),
                        p,
                        cx.listener(|this, _, _, cx| {
                            this.start_test_llm(cx);
                        }),
                    )
                } else {
                    ui::components::disabled_button(test_button_label, Some("icons/plug.svg"), p)
                }),
            p,
        ));
        if let Some(reason) = disabled_reason {
            test_card = test_card.child(ui::components::hairline(p)).child(
                div()
                    .px(px(18.))
                    .py(px(10.))
                    .text_xs()
                    .text_color(p.warn)
                    .child(reason),
            );
        } else if !active_is_cloud {
            test_card = test_card
                .child(ui::components::hairline(p))
                .child(div().px(px(18.)).py(px(10.)).text_xs().text_color(p.muted).child(
                    i18n::tr(
                        lang,
                        "1순위 LLM 설정을 바꾸지 않고 위에서 선택한 LLM 제공자에 직접 연결 테스트를 보냅니다. 실제 요약 경로에 쓰려면 '처리 구성'에서 LLM 1순위를 클라우드로 선택하세요.",
                        "Connection test probes the selected LLM provider directly without changing your primary LLM. To use it for summaries, set primary LLM to Cloud under Processing.",
                    ),
                ));
        }
        if let Some(res) = &self.cloud_test_result {
            let fg = if res.ok { p.ok } else { p.danger };
            let text = if res.ok {
                match lang {
                    Lang::Ko => format!(
                        "연결 성공 · {} ({}) · {} ms",
                        res.route_label, res.model_label, res.elapsed_ms
                    ),
                    Lang::En => format!(
                        "Connected · {} ({}) · {} ms",
                        res.route_label, res.model_label, res.elapsed_ms
                    ),
                }
            } else {
                let err = res.error.as_deref().unwrap_or("");
                match lang {
                    Lang::Ko => format!(
                        "연결 실패 · {} ({} ms): {err}",
                        res.route_label, res.elapsed_ms
                    ),
                    Lang::En => format!(
                        "Failed · {} ({} ms): {err}",
                        res.route_label, res.elapsed_ms
                    ),
                }
            };
            test_card = test_card.child(ui::components::hairline(p)).child(
                div()
                    .px(px(18.))
                    .py(px(12.))
                    .text_xs()
                    .text_color(fg)
                    .child(text),
            );
        }

        // 2) 클라우드 전사 (STT)
        let stt_selector = ui::components::setting_row(
            i18n::tr(lang, "활성 전사 제공자", "Active STT Provider"),
            i18n::tr(
                lang,
                "클라우드 STT 경로에서 사용할 제공자를 고릅니다.",
                "Select which provider is used when STT is set to Cloud.",
            ),
            {
                let mut track = ui::components::segmented_track(p);
                for (cs, label) in [
                    (CloudStt::Gemini, "Gemini"),
                    (CloudStt::Deepgram, "Deepgram"),
                ] {
                    track = track.child(ui::components::segmented_item(
                        label,
                        None,
                        self.cloud_stt == cs,
                        p,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(engine) = &this.engine
                                && let Ok(mut s) = engine.settings()
                            {
                                s.cloud_stt = cs;
                                let _ = engine.save_settings(&s);
                                this.cloud_stt = cs;
                                this.status_toast = Some(match this.lang {
                                    Lang::Ko => format!("클라우드 STT: {label}"),
                                    Lang::En => format!("Cloud STT: {label}"),
                                });
                                cx.notify();
                            }
                        }),
                    ));
                }
                track
            },
            p,
        );

        let stt_card = ui::components::inset_group(p)
            .child(stt_selector)
            .child(ui::components::hairline(p))
            .child(self.render_stt_provider_section(
                CloudStt::Gemini,
                SecretKey::Gemini,
                &self.cloud_stt_gemini_model_input,
                &self.key_gemini_input,
                Some(i18n::tr(
                    lang,
                    "Gemini API 키는 아래 클라우드 요약(Gemini)과 공용으로 사용됩니다.",
                    "The Gemini API key is shared with Cloud LLM (Gemini) below.",
                )),
                p,
                cx,
            ))
            .child(ui::components::hairline(p))
            .child(self.render_stt_provider_section(
                CloudStt::Deepgram,
                SecretKey::Deepgram,
                &self.cloud_stt_deepgram_model_input,
                &self.key_deepgram_input,
                None,
                p,
                cx,
            ));

        // 3) 클라우드 요약 (LLM)
        let llm_selector = ui::components::inset_group(p).child(ui::components::setting_row(
            i18n::tr(lang, "활성 요약 제공자", "Active LLM Provider"),
            i18n::tr(
                lang,
                "제공자를 전환해도 각 제공자별 선택 모델은 그대로 보존됩니다.",
                "Each provider keeps its own saved model when you switch.",
            ),
            {
                let mut track = ui::components::segmented_track(p);
                for (cl, label) in [
                    (CloudLlm::Gemini, "Gemini"),
                    (CloudLlm::OpenAi, "OpenAI"),
                    (CloudLlm::Anthropic, "Anthropic"),
                    (CloudLlm::Custom, "Custom"),
                ] {
                    track = track.child(ui::components::segmented_item(
                        label,
                        None,
                        self.cloud_llm == cl,
                        p,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(engine) = &this.engine
                                && let Ok(mut s) = engine.settings()
                            {
                                s.cloud_llm = cl;
                                let _ = engine.save_settings(&s);
                                this.cloud_llm = cl;
                                this.status_toast = Some(match this.lang {
                                    Lang::Ko => format!("클라우드 LLM: {label}"),
                                    Lang::En => format!("Cloud LLM: {label}"),
                                });
                                cx.notify();
                            }
                        }),
                    ));
                }
                track
            },
            p,
        ));

        let openai_card = self.render_llm_provider_card(
            CloudLlm::OpenAi,
            SecretKey::OpenAi,
            Some(&self.key_openai_input),
            &self.cloud_llm_openai_model_input,
            None,
            p,
            cx,
        );
        let gemini_llm_card = self.render_llm_provider_card(
            CloudLlm::Gemini,
            SecretKey::Gemini,
            None,
            &self.cloud_llm_gemini_model_input,
            Some(i18n::tr(
                lang,
                "Gemini API 키는 위의 클라우드 전사(Gemini) 항목에서 관리하며 함께 공유됩니다.",
                "Managed in the Cloud STT (Gemini) section above and shared here.",
            )),
            p,
            cx,
        );
        let anthropic_card = self.render_llm_provider_card(
            CloudLlm::Anthropic,
            SecretKey::Anthropic,
            Some(&self.key_anthropic_input),
            &self.cloud_llm_anthropic_model_input,
            None,
            p,
            cx,
        );
        let custom_card = self.render_custom_llm_card(p, cx);

        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(14.))
            .child(test_card)
            .child(ui::components::section_label(
                i18n::tr(lang, "클라우드 전사 (STT)", "Cloud Speech-to-Text (STT)"),
                p,
            ))
            .child(stt_card)
            .child(ui::components::section_label(
                i18n::tr(lang, "클라우드 요약 (LLM)", "Cloud Summarization (LLM)"),
                p,
            ))
            .child(llm_selector)
            .child(openai_card)
            .child(gemini_llm_card)
            .child(anthropic_card)
            .child(custom_card)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_stt_provider_section(
        &self,
        provider: CloudStt,
        key: SecretKey,
        model_input: &Entity<TextInput>,
        key_input: &Entity<TextInput>,
        note: Option<&'static str>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let lang = self.lang;
        let active = self.cloud_stt == provider;
        let configured = self
            .cloud_secret_status
            .get(key.as_str())
            .copied()
            .unwrap_or(false);
        let model_for_save = model_input.clone();

        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(10.))
            .p(px(18.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.text)
                                    .child(cloud_stt_label(provider)),
                            )
                            .when(active, |d| {
                                d.child(status_chip(
                                    i18n::tr(lang, "활성", "Active"),
                                    p.on_accent_soft,
                                    p.accent_soft,
                                ))
                            }),
                    )
                    .child(secret_status_chip(configured, lang, p)),
            )
            .when_some(note, |d, text| {
                d.child(div().text_xs().text_color(p.subtle).child(text))
            })
            .child(labeled_field(
                i18n::tr(lang, "모델", "Model"),
                div()
                    .flex()
                    .items_center()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(model_input.clone()))
                    .child(
                        div().flex_shrink_0().child(
                            ui::components::soft_button(
                                i18n::tr(lang, "모델 저장", "Save Model"),
                                None,
                                false,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    let val = model_for_save.read(cx).value().to_owned();
                                    this.save_cloud_stt_model(provider, &val, cx);
                                }),
                            )
                            .min_w(px(FIELD_ACTION_MIN_W))
                            .justify_center(),
                        ),
                    ),
                p,
            ))
            .child(self.render_api_key_controls(
                i18n::tr(lang, "API 키", "API Key"),
                key,
                key_input,
                p,
                cx,
            ))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_llm_provider_card(
        &self,
        provider: CloudLlm,
        key: SecretKey,
        key_input: Option<&Entity<TextInput>>,
        model_input: &Entity<TextInput>,
        note: Option<&'static str>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let lang = self.lang;
        let active = self.cloud_llm == provider;
        let configured = self
            .cloud_secret_status
            .get(key.as_str())
            .copied()
            .unwrap_or(false);

        let mut body = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(10.))
            .p(px(18.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.text)
                                    .child(cloud_llm_label(provider)),
                            )
                            .when(active, |d| {
                                d.child(status_chip(
                                    i18n::tr(lang, "활성", "Active"),
                                    p.on_accent_soft,
                                    p.accent_soft,
                                ))
                            }),
                    )
                    .child(secret_status_chip(configured, lang, p)),
            );

        if let Some(text) = note {
            body = body.child(div().text_xs().text_color(p.subtle).child(text));
        }
        if let Some(input) = key_input {
            body = body.child(self.render_api_key_controls(
                i18n::tr(lang, "API 키", "API Key"),
                key,
                input,
                p,
                cx,
            ));
        }
        body = body.child(self.render_cloud_llm_model_controls(provider, model_input, p, cx));
        ui::components::inset_group(p)
            .child(body)
            .into_any_element()
    }

    fn render_custom_llm_card(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let lang = self.lang;
        let is_custom = prefs::should_show_custom_llm_fields(self.cloud_llm);
        let configured = self
            .cloud_secret_status
            .get(SecretKey::CustomLlm.as_str())
            .copied()
            .unwrap_or(false);

        if !is_custom {
            return ui::components::inset_group(p)
                .child(ui::components::setting_row(
                    i18n::tr(
                        lang,
                        "Custom (OpenAI 호환)",
                        "Custom (OpenAI-Compatible)",
                    ),
                    i18n::tr(
                        lang,
                        "Custom 제공자를 선택하면 엔드포인트 URL·프리셋·커스텀 HTTP 헤더 설정이 표시됩니다.",
                        "Select Custom to configure an endpoint URL, presets, and custom HTTP headers.",
                    ),
                    ui::components::soft_button(
                        i18n::tr(lang, "Custom 선택", "Select Custom"),
                        None,
                        false,
                        p,
                        cx.listener(|this, _, _, cx| {
                            if let Some(engine) = &this.engine
                                && let Ok(mut s) = engine.settings()
                            {
                                s.cloud_llm = CloudLlm::Custom;
                                let _ = engine.save_settings(&s);
                                this.cloud_llm = CloudLlm::Custom;
                                cx.notify();
                            }
                        }),
                    ),
                    p,
                ))
                .into_any_element();
        }

        let mut header_list = div().flex().flex_col().w_full().min_w_0().gap(px(6.));
        if self.custom_llm_headers.is_empty() {
            header_list = header_list.child(div().text_xs().text_color(p.subtle).child(i18n::tr(
                lang,
                "등록된 커스텀 헤더가 없습니다.",
                "No custom headers configured.",
            )));
        } else {
            for (idx, hdr) in self.custom_llm_headers.iter().enumerate() {
                let preview = prefs::display_custom_header_value(&hdr.value);
                header_list = header_list.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(p.elevated)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(p.text)
                                .child(format!("{}: {preview}", hdr.name)),
                        )
                        .child(div().flex_shrink_0().child(ui::components::soft_button(
                            i18n::tr(lang, "삭제", "Delete"),
                            Some("icons/trash.svg"),
                            true,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                let next =
                                    prefs::remove_custom_header(&this.custom_llm_headers, idx);
                                if let Some(engine) = &this.engine
                                    && let Ok(mut s) = engine.settings()
                                {
                                    s.custom_llm_headers = next.clone();
                                    let _ = engine.save_settings(&s);
                                    this.custom_llm_headers = next;
                                    this.custom_header_error = None;
                                    this.status_toast = Some(
                                        i18n::tr(
                                            this.lang,
                                            "커스텀 헤더를 삭제했습니다",
                                            "Removed custom header",
                                        )
                                        .into(),
                                    );
                                    cx.notify();
                                }
                            }),
                        ))),
                );
            }
        }

        let mut card = ui::components::inset_group(p).child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(10.))
                .p(px(18.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().text_sm().text_color(p.text).child(i18n::tr(
                                    lang,
                                    "Custom (OpenAI 호환)",
                                    "Custom (OpenAI-Compatible)",
                                )))
                                .child(status_chip(
                                    i18n::tr(lang, "활성", "Active"),
                                    p.on_accent_soft,
                                    p.accent_soft,
                                )),
                        )
                        .child(secret_status_chip(configured, lang, p)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(div().text_xs().text_color(p.muted).child(i18n::tr(
                            lang,
                            "프리셋:",
                            "Presets:",
                        )))
                        .children(
                            [
                                (prefs::CustomLlmPreset::OpenCodeGo, "OpenCode Go"),
                                (prefs::CustomLlmPreset::OpenRouter, "OpenRouter"),
                                (prefs::CustomLlmPreset::Ollama, "Ollama"),
                            ]
                            .into_iter()
                            .map(|(preset, label)| {
                                ui::components::soft_button(
                                    label,
                                    None,
                                    false,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            prefs::apply_custom_llm_preset(&mut s, preset);
                                            let url = s.custom_llm_url.clone();
                                            let headers = s.custom_llm_headers.clone();
                                            let _ = engine.save_settings(&s);
                                            this.custom_llm_url = url.clone();
                                            this.custom_llm_headers = headers;
                                            this.custom_header_error = None;
                                            this.custom_llm_url_input
                                                .update(cx, |i, cx| i.set_value(url, cx));
                                            this.status_toast = Some(match this.lang {
                                                Lang::Ko => format!("{label} 프리셋을 적용했습니다"),
                                                Lang::En => format!("Applied {label} preset"),
                                            });
                                            cx.notify();
                                        }
                                    }),
                                )
                            }),
                        ),
                )
                .child(labeled_field(
                    i18n::tr(lang, "엔드포인트 URL", "Endpoint URL"),
                    div()
                        .flex()
                        .items_center()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(self.custom_llm_url_input.clone()),
                        )
                        .child(
                            div().flex_shrink_0().child(
                                ui::components::soft_button(
                                    i18n::tr(lang, "URL 저장", "Save URL"),
                                    None,
                                    false,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        let url = this
                                            .custom_llm_url_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        if let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            s.custom_llm_url = url.clone();
                                            let _ = engine.save_settings(&s);
                                            this.custom_llm_url = url;
                                            this.status_toast = Some(
                                                i18n::tr(
                                                    this.lang,
                                                    "Custom 엔드포인트 URL을 저장했습니다",
                                                    "Saved Custom endpoint URL",
                                                )
                                                .into(),
                                            );
                                            cx.notify();
                                        }
                                    }),
                                )
                                .min_w(px(FIELD_ACTION_MIN_W))
                                .justify_center(),
                            ),
                        ),
                    p,
                ))
                .child(div().text_xs().text_color(p.subtle).child(i18n::tr(
                    lang,
                    "모델 목록을 조회하기 전에 엔드포인트 URL을 먼저 저장하세요.",
                    "Save the endpoint URL before loading available models.",
                )))
                .child(self.render_cloud_llm_model_controls(
                    CloudLlm::Custom,
                    &self.custom_llm_model_input,
                    p,
                    cx,
                ))
                .child(ui::components::hairline(p))
                .child(self.render_api_key_controls(
                    i18n::tr(
                        lang,
                        "선택 API 키 (로컬 Ollama 등은 비워 둘 수 있습니다)",
                        "Optional API key (leave empty for local servers like Ollama)",
                    ),
                    SecretKey::CustomLlm,
                    &self.key_custom_llm_input,
                    p,
                    cx,
                ))
                .child(ui::components::hairline(p))
                .child(div().text_sm().text_color(p.text).child(i18n::tr(
                    lang,
                    "커스텀 HTTP 헤더",
                    "Custom HTTP Headers",
                )))
                .child(div().text_xs().text_color(p.subtle).child(i18n::tr(
                    lang,
                    "값에 {{session_id}}를 넣으면 요약(conv-*)·질문(chat-*)·테스트(test-*)별로 안정적인 고유 ID로 자동 치환됩니다. 입력 값과 저장된 임의 값은 화면에 마스킹되며 공개 OpenCode Go 템플릿만 그대로 표시됩니다. Authorization·Host·Content-Length·Transfer-Encoding 및 개행은 허용되지 않습니다.",
                    "Use {{session_id}} in a header value to substitute stable per-conversation (conv-*), chat (chat-*), or test (test-*) IDs. Typed values and arbitrary saved values are masked; only the public OpenCode Go template is shown as-is. Authorization, Host, Content-Length, Transfer-Encoding, and newlines are rejected.",
                )))
                .child(header_list)
                .child(
                    div()
                        .flex()
                        .items_end()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.))
                        .child(
                            div().flex_1().min_w_0().child(labeled_field(
                                i18n::tr(lang, "헤더 이름", "Header Name"),
                                self.custom_header_name_input.clone(),
                                p,
                            )),
                        )
                        .child(
                            div().flex_1().min_w_0().child(labeled_field(
                                i18n::tr(lang, "헤더 값", "Header Value"),
                                self.custom_header_value_input.clone(),
                                p,
                            )),
                        )
                        .child(
                            div().flex_shrink_0().child(
                                ui::components::soft_button(
                                    i18n::tr(lang, "헤더 추가", "Add Header"),
                                    Some("icons/plus.svg"),
                                    false,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        let name = this
                                            .custom_header_name_input
                                            .read(cx)
                                            .value()
                                            .to_owned();
                                        let value = this
                                            .custom_header_value_input
                                            .read(cx)
                                            .value()
                                            .to_owned();
                                        match prefs::upsert_custom_header(
                                            &this.custom_llm_headers,
                                            &name,
                                            &value,
                                        ) {
                                            Ok(next) => {
                                                if let Some(engine) = &this.engine
                                                    && let Ok(mut s) = engine.settings()
                                                {
                                                    s.custom_llm_headers = next.clone();
                                                    let _ = engine.save_settings(&s);
                                                    this.custom_llm_headers = next;
                                                    this.custom_header_error = None;
                                                    this.custom_header_name_input
                                                        .update(cx, |i, cx| i.clear(cx));
                                                    this.custom_header_value_input
                                                        .update(cx, |i, cx| i.clear(cx));
                                                    this.status_toast = Some(
                                                        i18n::tr(
                                                            this.lang,
                                                            "커스텀 헤더를 저장했습니다",
                                                            "Saved custom header",
                                                        )
                                                        .into(),
                                                    );
                                                }
                                            }
                                            Err(err) => {
                                                this.custom_header_error = Some(
                                                    this.custom_header_error_text(err).to_owned(),
                                                );
                                            }
                                        }
                                        cx.notify();
                                    }),
                                )
                                .min_w(px(FIELD_ACTION_MIN_W))
                                .justify_center(),
                            ),
                        ),
                ),
        );

        if let Some(err) = &self.custom_header_error {
            card = card.child(
                div()
                    .px(px(18.))
                    .pb(px(14.))
                    .text_xs()
                    .text_color(p.danger)
                    .child(err.clone()),
            );
        }
        card.into_any_element()
    }

    fn render_servers_tab(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let lang = self.lang;
        let add_card = ui::components::inset_group(p).flex_shrink_0().child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(10.))
                .px(px(18.))
                .py(px(14.))
                .child(labeled_field(
                    i18n::tr(lang, "서버 이름", "Server Name"),
                    self.server_name_input.clone(),
                    p,
                ))
                .child(labeled_field(
                    i18n::tr(lang, "서버 URL", "Server URL"),
                    self.server_url_input.clone(),
                    p,
                ))
                .child(labeled_field(
                    i18n::tr(lang, "토큰", "Token"),
                    self.server_token_input.clone(),
                    p,
                ))
                .child(
                    div().flex().justify_end().pt(px(2.)).child(
                        ui::components::primary_button(
                            i18n::tr(lang, "서버 추가", "Add Server"),
                            Some("icons/plus.svg"),
                            p,
                            cx.listener(|this, _, _, cx| {
                                let name =
                                    this.server_name_input.read(cx).value().trim().to_owned();
                                let raw_url = this.server_url_input.read(cx).value().to_owned();
                                let tok =
                                    this.server_token_input.read(cx).value().trim().to_owned();
                                let url = match prefs::validate_server_url(&raw_url) {
                                    Ok(u) => u,
                                    Err(err) => {
                                        this.status_toast =
                                            Some(this.server_edit_error_text(err).to_owned());
                                        cx.notify();
                                        return;
                                    }
                                };
                                let id = format!("srv-{}", &new_id()[..8]);
                                if !tok.is_empty()
                                    && let Err(err) =
                                        this.secret_store_set(&server_token_key(&id), &tok)
                                {
                                    let scrubbed = prefs::sanitize_secret_error(&err, &[&tok]);
                                    this.status_toast = Some(match this.lang {
                                        Lang::Ko => {
                                            format!("토큰 Keychain 저장 실패: {scrubbed}")
                                        }
                                        Lang::En => {
                                            format!("Token Keychain save failed: {scrubbed}")
                                        }
                                    });
                                    cx.notify();
                                    return;
                                }
                                if let Some(engine) = &this.engine
                                    && let Ok(mut s) = engine.settings()
                                {
                                    s.servers.push(ServerProfile {
                                        id,
                                        name,
                                        url,
                                        enabled: true,
                                    });
                                    let _ = engine.save_settings(&s);
                                }
                                this.server_name_input.update(cx, |i, cx| i.clear(cx));
                                this.server_url_input.update(cx, |i, cx| i.clear(cx));
                                this.server_token_input.update(cx, |i, cx| i.clear(cx));
                                this.refresh_data(cx);
                                this.status_toast = Some(
                                    i18n::tr(
                                        this.lang,
                                        "서버를 추가했습니다 (토큰 Keychain 저장)",
                                        "Added server (token saved to Keychain)",
                                    )
                                    .into(),
                                );
                                cx.notify();
                            }),
                        )
                        .min_w(px(FIELD_ACTION_MIN_W))
                        .justify_center(),
                    ),
                ),
        );

        let mut col = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(14.))
            .child(ui::components::section_label(
                i18n::tr(lang, "자체 서버 추가", "Add Self-Hosted Server"),
                p,
            ))
            .child(add_card)
            .child(ui::components::section_label(
                match lang {
                    Lang::Ko => format!("등록된 서버 ({}대)", self.servers.len()),
                    Lang::En => format!("Registered Servers ({})", self.servers.len()),
                },
                p,
            ));

        if self.servers.is_empty() {
            col = col.child(
                ui::components::inset_group(p).child(ui::components::empty_state(
                    "icons/server.svg",
                    i18n::tr(
                        lang,
                        "등록된 자체 서버가 없습니다",
                        "No self-hosted servers yet",
                    ),
                    i18n::tr(
                        lang,
                        "위 양식에서 weft-server 주소와 토큰을 추가하면 우선순위대로 연결합니다.",
                        "Add a weft-server URL and token above to connect in priority order.",
                    ),
                    p,
                )),
            );
            return col;
        }

        let primary_active_id = self
            .servers
            .iter()
            .find(|s| s.is_active())
            .map(|s| s.id.clone());
        let total = self.servers.len();

        for (idx, srv) in self.servers.iter().enumerate() {
            let sid = srv.id.clone();
            let display = if srv.name.is_empty() {
                srv.id.clone()
            } else {
                srv.name.clone()
            };
            let has_token = self
                .server_token_status
                .get(&srv.id)
                .copied()
                .unwrap_or(false);
            let is_primary = primary_active_id.as_deref() == Some(srv.id.as_str());
            let is_editing = self.server_editing_id.as_deref() == Some(srv.id.as_str());
            let is_testing = self.server_testing_ids.contains(&srv.id);
            let confirming_delete = self.server_confirm_delete.as_deref() == Some(srv.id.as_str());
            let confirming_tok_delete =
                self.server_token_confirm_delete.as_deref() == Some(srv.id.as_str());

            let (state_label, state_fg, state_bg) = if !srv.enabled {
                (i18n::tr(lang, "비활성", "Disabled"), p.muted, p.elevated)
            } else if is_primary {
                (
                    i18n::tr(lang, "1순위 활성", "Primary Active"),
                    p.on_ok,
                    p.ok,
                )
            } else {
                (
                    i18n::tr(lang, "활성", "Active"),
                    p.on_accent_soft,
                    p.accent_soft,
                )
            };

            let sid_up = sid.clone();
            let sid_down = sid.clone();
            let sid_edit = sid.clone();
            let edit_name_init = srv.name.clone();
            let edit_url_init = srv.url.clone();
            let sid_test = sid.clone();
            let sid_del = sid.clone();
            let sid_del_confirm = sid.clone();
            let sid_toggle = sid.clone();
            let sid_save = sid.clone();
            let sid_tok_save = sid.clone();
            let sid_tok_del = sid.clone();
            let sid_tok_del_confirm = sid.clone();
            let current_enabled = srv.enabled;

            let mut actions = div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.));
            if total > 1 {
                actions = actions
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.))
                            .h(px(28.))
                            .rounded(px(8.))
                            .bg(p.elevated)
                            .when(idx > 0, |d| {
                                d.cursor_pointer().on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(pos) =
                                            this.servers.iter().position(|s| s.id == sid_up)
                                            && let Some(next) =
                                                prefs::move_server_profile(&this.servers, pos, -1)
                                            && let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            s.servers = next.clone();
                                            let _ = engine.save_settings(&s);
                                            this.servers = next;
                                            cx.notify();
                                        }
                                    }),
                                )
                            })
                            .child(assets::icon(
                                "icons/arrow-up.svg",
                                13.,
                                if idx > 0 { p.text } else { p.subtle },
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.))
                            .h(px(28.))
                            .rounded(px(8.))
                            .bg(p.elevated)
                            .when(idx + 1 < total, |d| {
                                d.cursor_pointer().on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(pos) =
                                            this.servers.iter().position(|s| s.id == sid_down)
                                            && let Some(next) =
                                                prefs::move_server_profile(&this.servers, pos, 1)
                                            && let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            s.servers = next.clone();
                                            let _ = engine.save_settings(&s);
                                            this.servers = next;
                                            cx.notify();
                                        }
                                    }),
                                )
                            })
                            .child(assets::icon(
                                "icons/arrow-down.svg",
                                13.,
                                if idx + 1 < total { p.text } else { p.subtle },
                            )),
                    );
            }
            actions = actions
                .child(ui::components::soft_button(
                    if is_editing {
                        i18n::tr(lang, "닫기", "Close")
                    } else {
                        i18n::tr(lang, "편집", "Edit")
                    },
                    Some("icons/pencil.svg"),
                    false,
                    p,
                    cx.listener(move |this, _, _, cx| {
                        if this.server_editing_id.as_deref() == Some(sid_edit.as_str()) {
                            this.server_editing_id = None;
                            this.server_edit_error = None;
                            this.server_token_confirm_delete = None;
                        } else {
                            this.server_editing_id = Some(sid_edit.clone());
                            this.server_edit_error = None;
                            this.server_token_confirm_delete = None;
                            this.server_edit_name_input
                                .update(cx, |i, cx| i.set_value(edit_name_init.clone(), cx));
                            this.server_edit_url_input
                                .update(cx, |i, cx| i.set_value(edit_url_init.clone(), cx));
                            this.server_edit_token_input.update(cx, |i, cx| i.clear(cx));
                        }
                        cx.notify();
                    }),
                ))
                .child(ui::components::soft_button(
                    if is_testing {
                        i18n::tr(lang, "시험 중…", "Testing…")
                    } else {
                        i18n::tr(lang, "연결 시험", "Test")
                    },
                    None,
                    false,
                    p,
                    cx.listener(move |this, _, _, cx| {
                        this.start_test_server_profile(sid_test.clone(), cx);
                    }),
                ));
            if confirming_delete {
                actions = actions
                    .child(ui::components::soft_button(
                        i18n::tr(lang, "삭제 확인", "Confirm"),
                        Some("icons/trash.svg"),
                        true,
                        p,
                        cx.listener(move |this, _, _, cx| {
                            let _ = this.secret_store_set(&server_token_key(&sid_del_confirm), "");
                            if let Some(engine) = &this.engine
                                && let Ok(mut s) = engine.settings()
                            {
                                s.servers =
                                    prefs::remove_server_profile(&s.servers, &sid_del_confirm);
                                let _ = engine.save_settings(&s);
                            }
                            if this.server_editing_id.as_deref() == Some(sid_del_confirm.as_str()) {
                                this.server_editing_id = None;
                            }
                            this.server_confirm_delete = None;
                            this.server_test_results.remove(&sid_del_confirm);
                            this.refresh_data(cx);
                            cx.notify();
                        }),
                    ))
                    .child(ui::components::soft_button(
                        i18n::tr(lang, "취소", "Cancel"),
                        None,
                        false,
                        p,
                        cx.listener(|this, _, _, cx| {
                            this.server_confirm_delete = None;
                            cx.notify();
                        }),
                    ));
            } else {
                actions = actions.child(ui::components::soft_button(
                    i18n::tr(lang, "삭제", "Delete"),
                    Some("icons/trash.svg"),
                    true,
                    p,
                    cx.listener(move |this, _, _, cx| {
                        this.server_confirm_delete = Some(sid_del.clone());
                        cx.notify();
                    }),
                ));
            }

            let mut card = ui::components::inset_group(p).child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .min_w_0()
                    .gap(px(12.))
                    .px(px(18.))
                    .py(px(14.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(p.text)
                                            .child(format!("#{} {display}", idx + 1)),
                                    )
                                    .child(status_chip(state_label, state_fg, state_bg))
                                    .child(token_status_chip(has_token, lang, p)),
                            )
                            .child(div().text_xs().text_color(p.muted).child(srv.url.clone())),
                    )
                    .child(actions),
            );

            if let Some(res) = self.server_test_results.get(&srv.id) {
                let fg = if res.ok { p.ok } else { p.danger };
                let text = if res.ok {
                    match lang {
                        Lang::Ko => format!("연결 OK · {} · {} ms", res.summary, res.elapsed_ms),
                        Lang::En => {
                            format!("Connection OK · {} · {} ms", res.summary, res.elapsed_ms)
                        }
                    }
                } else {
                    match lang {
                        Lang::Ko => format!("시험 실패 ({} ms): {}", res.elapsed_ms, res.summary),
                        Lang::En => {
                            format!("Test failed ({} ms): {}", res.elapsed_ms, res.summary)
                        }
                    }
                };
                card = card.child(ui::components::hairline(p)).child(
                    div()
                        .px(px(18.))
                        .py(px(10.))
                        .text_xs()
                        .text_color(fg)
                        .child(text),
                );
            }

            if is_editing {
                card = card
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        i18n::tr(lang, "서버 활성화", "Server Enabled"),
                        i18n::tr(
                            lang,
                            "끄면 우선순위 목록에 남지만 자동 연결에서 제외됩니다.",
                            "When off, the server stays listed but is skipped during routing.",
                        ),
                        ui::components::toggle_switch(
                            current_enabled,
                            p,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(next) =
                                    prefs::toggle_server_enabled(&this.servers, &sid_toggle)
                                    && let Some(engine) = &this.engine
                                    && let Ok(mut s) = engine.settings()
                                {
                                    s.servers = next.clone();
                                    let _ = engine.save_settings(&s);
                                    this.servers = next;
                                    cx.notify();
                                }
                            }),
                        ),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.))
                            .p(px(18.))
                            .child(labeled_field(
                                i18n::tr(lang, "서버 이름", "Server Name"),
                                self.server_edit_name_input.clone(),
                                p,
                            ))
                            .child(labeled_field(
                                i18n::tr(lang, "서버 URL", "Server URL"),
                                self.server_edit_url_input.clone(),
                                p,
                            ))
                            .when_some(self.server_edit_error.clone(), |d, err| {
                                d.child(div().text_xs().text_color(p.danger).child(err))
                            })
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap(px(6.))
                                    .child(ui::components::soft_button(
                                        i18n::tr(lang, "취소", "Cancel"),
                                        None,
                                        false,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            this.server_editing_id = None;
                                            this.server_edit_error = None;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(ui::components::primary_button(
                                        i18n::tr(lang, "변경 저장", "Save Changes"),
                                        Some("icons/check.svg"),
                                        p,
                                        cx.listener(move |this, _, _, cx| {
                                            let next_name = this
                                                .server_edit_name_input
                                                .read(cx)
                                                .value()
                                                .to_owned();
                                            let next_url = this
                                                .server_edit_url_input
                                                .read(cx)
                                                .value()
                                                .to_owned();
                                            match prefs::update_server_profile(
                                                &this.servers,
                                                &sid_save,
                                                &next_name,
                                                &next_url,
                                                current_enabled,
                                            ) {
                                                Ok(next) => {
                                                    if let Some(engine) = &this.engine
                                                        && let Ok(mut s) = engine.settings()
                                                    {
                                                        s.servers = next.clone();
                                                        let _ = engine.save_settings(&s);
                                                        this.servers = next;
                                                        this.server_edit_error = None;
                                                        this.server_editing_id = None;
                                                        this.status_toast = Some(
                                                            i18n::tr(
                                                                this.lang,
                                                                "서버 정보를 저장했습니다",
                                                                "Saved server profile",
                                                            )
                                                            .into(),
                                                        );
                                                    }
                                                }
                                                Err(err) => {
                                                    this.server_edit_error = Some(
                                                        this.server_edit_error_text(err).to_owned(),
                                                    );
                                                }
                                            }
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .child(ui::components::hairline(p))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.))
                            .p(px(18.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().text_xs().text_color(p.muted).child(i18n::tr(
                                        lang,
                                        "Keychain 서버 토큰",
                                        "Keychain Server Token",
                                    )))
                                    .child(token_status_chip(has_token, lang, p)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(self.server_edit_token_input.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                ui::components::soft_button(
                                                    i18n::tr(lang, "토큰 저장", "Save Token"),
                                                    None,
                                                    false,
                                                    p,
                                                    cx.listener(move |this, _, _, cx| {
                                                        let tok = this
                                                            .server_edit_token_input
                                                            .read(cx)
                                                            .value()
                                                            .trim()
                                                            .to_owned();
                                                        if tok.is_empty() {
                                                            this.status_toast = Some(
                                                                i18n::tr(
                                                                    this.lang,
                                                                    "빈 토큰은 저장하지 않습니다.",
                                                                    "Empty tokens are not saved.",
                                                                )
                                                                .into(),
                                                            );
                                                            cx.notify();
                                                            return;
                                                        }
                                                        match this.secret_store_set(
                                                            &server_token_key(&sid_tok_save),
                                                            &tok,
                                                        ) {
                                                            Ok(()) => {
                                                                this.server_edit_token_input
                                                                    .update(cx, |i, cx| {
                                                                        i.clear(cx)
                                                                    });
                                                                this.server_token_status.insert(
                                                                    sid_tok_save.clone(),
                                                                    true,
                                                                );
                                                                this.server_token_confirm_delete =
                                                                    None;
                                                                this.status_toast = Some(
                                                                    i18n::tr(
                                                                        this.lang,
                                                                        "서버 토큰을 저장했습니다 (Keychain)",
                                                                        "Saved server token (Keychain)",
                                                                    )
                                                                    .into(),
                                                                );
                                                            }
                                                            Err(err) => {
                                                                let scrubbed =
                                                                    prefs::sanitize_secret_error(
                                                                        &err,
                                                                        &[&tok],
                                                                    );
                                                                this.status_toast =
                                                                    Some(match this.lang {
                                                                        Lang::Ko => format!(
                                                                            "토큰 저장 실패: {scrubbed}"
                                                                        ),
                                                                        Lang::En => format!(
                                                                            "Token save failed: {scrubbed}"
                                                                        ),
                                                                    });
                                                            }
                                                        }
                                                        cx.notify();
                                                    }),
                                                )
                                                .min_w(px(FIELD_ACTION_MIN_W))
                                                .justify_center(),
                                            )
                                            .when(has_token && !confirming_tok_delete, |d| {
                                                d.child(ui::components::soft_button(
                                                    i18n::tr(lang, "토큰 삭제", "Delete Token"),
                                                    Some("icons/trash.svg"),
                                                    true,
                                                    p,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.server_token_confirm_delete =
                                                            Some(sid_tok_del.clone());
                                                        cx.notify();
                                                    }),
                                                ))
                                            })
                                            .when(has_token && confirming_tok_delete, |d| {
                                                d.child(ui::components::soft_button(
                                                    i18n::tr(lang, "삭제 확인", "Confirm"),
                                                    Some("icons/trash.svg"),
                                                    true,
                                                    p,
                                                    cx.listener(move |this, _, _, cx| {
                                                        let _ = this.secret_store_set(
                                                            &server_token_key(&sid_tok_del_confirm),
                                                            "",
                                                        );
                                                        this.server_token_status.insert(
                                                            sid_tok_del_confirm.clone(),
                                                            false,
                                                        );
                                                        this.server_token_confirm_delete = None;
                                                        this.status_toast = Some(
                                                            i18n::tr(
                                                                this.lang,
                                                                "서버 토큰을 삭제했습니다",
                                                                "Deleted server token",
                                                            )
                                                            .into(),
                                                        );
                                                        cx.notify();
                                                    }),
                                                ))
                                                .child(ui::components::soft_button(
                                                    i18n::tr(lang, "취소", "Cancel"),
                                                    None,
                                                    false,
                                                    p,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.server_token_confirm_delete = None;
                                                        cx.notify();
                                                    }),
                                                ))
                                            }),
                                    ),
                            ),
                    );
            }

            col = col.child(card);
        }

        col
    }
}

impl Drop for WeftView {
    fn drop(&mut self) {
        shared_llama_supervisor().shutdown();
    }
}

impl Render for WeftView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(window.appearance());
        let tr = |k: Key| t(self.lang, k);

        let expanded = self.sidebar_open;
        let primary_nav = [
            (Page::Live, Key::NavLive, "⌘1"),
            (Page::History, Key::NavHistory, "⌘2"),
            (Page::Memories, Key::NavMemories, "⌘3"),
            (Page::Tasks, Key::NavTasks, "⌘4"),
            (Page::Chat, Key::NavChat, "⌘5"),
            (Page::Settings, Key::NavSettings, "⌘,"),
        ];
        let secondary_nav = [(Page::About, Key::NavAbout, "")];

        let brand_badge = div()
            .flex()
            .items_center()
            .justify_center()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(8.))
            .bg(p.accent)
            .flex_shrink_0()
            .child(assets::icon("icons/weft-mark.svg", 17., p.on_accent));

        let toggle_btn = div()
            .flex()
            .items_center()
            .justify_center()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .cursor_pointer()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.toggle_sidebar(cx);
                }),
            )
            .child(assets::icon(
                if expanded {
                    "icons/panel-left-close.svg"
                } else {
                    "icons/panel-left-open.svg"
                },
                16.,
                p.muted,
            ));

        let mut sidebar = div()
            .flex()
            .flex_col()
            .w(if expanded { px(224.) } else { px(64.) })
            .flex_shrink_0()
            .h_full()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.border)
            .child(if expanded {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(14.))
                    .py(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .child(brand_badge)
                            .child(div().text_base().text_color(p.text).child(tr(Key::AppName))),
                    )
                    .child(toggle_btn)
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .py(px(12.))
                    .child(brand_badge)
                    .child(toggle_btn)
                    .into_any_element()
            })
            .child(ui::components::hairline(p));

        let mut nav_container = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(if expanded { px(10.) } else { px(8.) })
            .gap(px(3.));

        let render_nav_row =
            |page: Page, key: Key, shortcut: &'static str, cx: &mut Context<Self>| {
                let active =
                    self.page == page || (page == Page::History && self.page == Page::Calendar);
                if expanded {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(9.))
                        .bg(if active { p.accent_soft } else { p.sidebar })
                        .cursor_pointer()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.page = page;
                                this.about_copied = false;
                                this.refresh_data(cx);
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(assets::icon(
                                    nav_icon(page),
                                    16.,
                                    if active { p.on_accent_soft } else { p.muted },
                                ))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(if active { p.on_accent_soft } else { p.text })
                                        .child(tr(key)),
                                ),
                        )
                        .when(!shortcut.is_empty(), |d| {
                            d.child(div().text_xs().text_color(p.subtle).child(shortcut))
                        })
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w_full()
                        .h(px(40.))
                        .rounded(px(10.))
                        .bg(if active { p.accent_soft } else { p.sidebar })
                        .cursor_pointer()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.page = page;
                                this.about_copied = false;
                                this.refresh_data(cx);
                                cx.notify();
                            }),
                        )
                        .child(assets::icon(
                            nav_icon(page),
                            17.,
                            if active { p.on_accent_soft } else { p.muted },
                        ))
                        .into_any_element()
                }
            };

        for (page, key, shortcut) in primary_nav {
            nav_container = nav_container.child(render_nav_row(page, key, shortcut, cx));
        }
        nav_container = nav_container.child(div().py(px(6.)).child(ui::components::hairline(p)));
        for (page, key, shortcut) in secondary_nav {
            nav_container = nav_container.child(render_nav_row(page, key, shortcut, cx));
        }

        // Weft는 계정이 없으므로 하단 사용자/프로필 영역을 두지 않는다.
        sidebar = sidebar.child(nav_container);

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(20.))
            .py(px(12.))
            .border_b_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(div().text_sm().text_color(p.muted).child(
                if self.page == Page::Live || self.recording {
                    tr(source_label_key(self.capture_mode))
                } else {
                    match self.page {
                        Page::Live => tr(Key::NavLive),
                        Page::History => tr(Key::NavHistory),
                        Page::Calendar => tr(Key::NavHistory),
                        Page::Memories => tr(Key::NavMemories),
                        Page::Tasks => tr(Key::NavTasks),
                        Page::Chat => tr(Key::NavChat),
                        Page::Settings => tr(Key::NavSettings),
                        Page::About => tr(Key::NavAbout),
                    }
                },
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(999.))
                            .bg(match self.egress_policy {
                                EgressPolicy::Standard => p.accent_soft,
                                EgressPolicy::PrivateOnly | EgressPolicy::DeviceOnly => p.elevated,
                            })
                            .text_xs()
                            .text_color(match self.egress_policy {
                                EgressPolicy::Standard => p.on_accent_soft,
                                EgressPolicy::PrivateOnly => p.warn,
                                EgressPolicy::DeviceOnly => p.ok,
                            })
                            .child(self.policy_label()),
                    )
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(999.))
                            .bg(if self.recording && !self.paused {
                                p.recording
                            } else {
                                p.elevated
                            })
                            .text_xs()
                            .text_color(if self.paused {
                                p.warn
                            } else if self.recording {
                                p.on_recording
                            } else {
                                p.muted
                            })
                            .child(if self.paused {
                                tr(Key::StatusPaused)
                            } else if self.recording {
                                tr(Key::StatusRecording)
                            } else {
                                tr(Key::StatusIdle)
                            }),
                    ),
            );

        let body = match self.page {
            Page::About => {
                let text = self.build_info.format_copyable();
                let entity = cx.entity().clone();
                render_about(
                    &self.build_info,
                    self.lang,
                    p,
                    self.about_copied,
                    move |cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        entity.update(cx, |this, cx| {
                            this.about_copied = true;
                            cx.notify();
                        });
                    },
                )
            }
            Page::Live => self.render_live(p, cx),
            Page::History => self.render_history(p, cx),
            Page::Calendar => self.render_calendar(p, cx),
            Page::Memories => self.render_memories(p, cx),
            Page::Tasks => self.render_tasks(p, cx),
            Page::Chat => self.render_chat(p, cx),
            Page::Settings => self.render_settings(p, cx),
        };

        let mut root = div()
            .id("weft-root")
            .track_focus(&self.root_focus)
            .flex()
            .w_full()
            .h_full()
            .bg(p.bg)
            .text_color(p.text)
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| {
                this.set_zoom_level(this.zoom_level + 0.1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| {
                this.set_zoom_level(this.zoom_level - 0.1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, window, cx| {
                this.set_zoom_level(1.0, window, cx);
            }))
            .on_action(cx.listener(|this, _: &About, _, cx| {
                this.page = Page::About;
                this.about_copied = false;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.page = Page::Settings;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                match search_nav::resolve_find_target(
                    this.page == Page::History,
                    this.selected_conversation.is_some(),
                    this.page == Page::Calendar,
                    this.cal_selected_conversation_id.is_some(),
                ) {
                    search_nav::FindTarget::ConversationSearch => {
                        if !this.conv_search_open {
                            this.open_and_focus_conv_search(window, cx);
                        } else if this
                            .conv_search_input
                            .read(cx)
                            .focus_handle(cx)
                            .is_focused(window)
                        {
                            this.close_conv_search(window, cx);
                        } else {
                            let fh = this.conv_search_input.read(cx).focus_handle(cx);
                            fh.focus(window, cx);
                            cx.notify();
                        }
                    }
                    search_nav::FindTarget::HistoryListSearch => {
                        this.page = Page::History;
                        let fh = this.search_input.read(cx).focus_handle(cx);
                        fh.focus(window, cx);
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &FindInConversation, window, cx| {
                if search_nav::resolve_find_target(
                    this.page == Page::History,
                    this.selected_conversation.is_some(),
                    this.page == Page::Calendar,
                    this.cal_selected_conversation_id.is_some(),
                ) == search_nav::FindTarget::ConversationSearch
                {
                    this.toggle_conv_search(window, cx);
                } else {
                    this.page = Page::History;
                    let fh = this.search_input.read(cx).focus_handle(cx);
                    fh.focus(window, cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &EditConversation, window, cx| {
                if this.page == Page::Calendar && this.cal_selected_conversation_id.is_some() {
                    this.open_conversation_editor(true, window, cx);
                } else if this.selected_conversation.is_some() {
                    this.page = Page::History;
                    this.open_conversation_editor(true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ImportFile, _, cx| {
                this.import_audio_via_dialog(cx);
            }))
            .on_action(cx.listener(|this, _: &ExportBackup, _, cx| {
                this.export_backup_via_dialog(cx);
            }))
            .on_action(cx.listener(|this, _: &ImportBackup, _, cx| {
                this.import_backup_via_dialog(cx);
            }))
            .on_action(cx.listener(|this, _: &ViewLive, _, cx| {
                this.page = Page::Live;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewHistory, _, cx| {
                this.page = Page::History;
                this.refresh_data(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewCalendar, _, cx| {
                this.page = Page::Calendar;
                this.refresh_calendar_data();
                this.refresh_data(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewMemories, _, cx| {
                this.page = Page::Memories;
                this.refresh_data(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewTasks, _, cx| {
                this.page = Page::Tasks;
                this.refresh_data(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewChat, _, cx| {
                this.page = Page::Chat;
                this.refresh_data(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.toggle_sidebar(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleScreenShareHide, _, cx| {
                this.hide_screen_share = !this.hide_screen_share;
                set_screen_share_hidden(this.hide_screen_share);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleRecording, _, cx| {
                this.toggle_recording(cx);
            }))
            .on_action(cx.listener(|this, _: &PauseResume, _, cx| {
                this.toggle_pause(cx);
            }))
            .on_action(cx.listener(|this, _: &AddBookmark, _, cx| {
                if let (Some(engine), Some(conv)) = (&this.engine, &this.selected_conversation) {
                    let _ = engine.add_marker(
                        &conv.id,
                        now_ms(),
                        MarkerKind::Bookmark,
                        i18n::tr(this.lang, "북마크", "Bookmark"),
                    );
                    this.selected_markers = engine.markers_for(&conv.id).unwrap_or_default();
                    this.status_toast =
                        Some(i18n::tr(this.lang, "북마크를 추가했습니다", "Added bookmark").into());
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SourceMicOnly, _, cx| {
                this.set_capture_mode(CaptureMode::MicOnly, cx);
            }))
            .on_action(cx.listener(|this, _: &SourceSystemOnly, _, cx| {
                this.set_capture_mode(CaptureMode::SystemOnly, cx);
            }))
            .on_action(cx.listener(|this, _: &SourceMicAndSystem, _, cx| {
                this.set_capture_mode(CaptureMode::MicAndSystem, cx);
            }))
            .on_action(cx.listener(|this, _: &SourceOmiBle, _, cx| {
                this.set_capture_mode(CaptureMode::OmiBle, cx);
            }))
            .on_action(cx.listener(|this, _: &PolicyStandard, _, cx| {
                this.set_policy(EgressPolicy::Standard, cx);
            }))
            .on_action(cx.listener(|this, _: &PolicyPrivateOnly, _, cx| {
                this.set_policy(EgressPolicy::PrivateOnly, cx);
            }))
            .on_action(cx.listener(|this, _: &PolicyDeviceOnly, _, cx| {
                this.set_policy(EgressPolicy::DeviceOnly, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyTranscript, _, cx| {
                this.copy_selected_transcript(CopyPreset::MeetingFull, cx);
            }))
            .on_action(cx.listener(|this, _: &Quit, _, cx| {
                if this.recording {
                    this.quit_confirm_open = true;
                    cx.notify();
                } else {
                    cx.quit();
                }
            }))
            .on_action(cx.listener(|this, _: &ShowShortcuts, _, cx| {
                this.page = Page::Settings;
                this.settings_tab = SettingsTab::General;
                this.status_toast = Some(
                    i18n::tr(
                        this.lang,
                        "단축키: ⌘1–5 이동 · ⇧⌘R 녹음 · ⇧⌘P 일시 중지 · ⇧⌘M 북마크 · ⇧⌘C 복사 · Ctrl+Z 사이드바",
                        "Shortcuts: ⌘1–5 Navigate · ⇧⌘R Record · ⇧⌘P Pause · ⇧⌘M Bookmark · ⇧⌘C Copy · Ctrl+Z Sidebar",
                    )
                    .into(),
                );
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowPrivacy, _, cx| {
                this.page = Page::Settings;
                this.settings_tab = SettingsTab::Processing;
                this.status_toast = Some(
                    i18n::tr(
                        this.lang,
                        "데이터는 로컬 SQLite에 저장되며 외부 전송은 '보안 · 전송 정책'에서 제어합니다.",
                        "Data is stored in local SQLite; control outbound transfers under Security · Egress Policy.",
                    )
                    .into(),
                );
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowLicenses, _, cx| {
                this.page = Page::About;
                cx.notify();
            }));

        // 접힘 상태에서도 64px 아이콘 레일을 항상 유지한다(LedgerMind 패턴).
        root = root.child(sidebar);
        let mut main = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .child(header)
            .child(
                if matches!(self.page, Page::History | Page::Calendar | Page::Settings) {
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .w_full()
                        .min_w_0()
                        .min_h_0()
                        .p(px(24.))
                        .child(body)
                        .into_any_element()
                } else {
                    div()
                        .id("main-scroll")
                        .flex_1()
                        .w_full()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(24.))
                        .pb(px(64.))
                        .child(body)
                        .into_any_element()
                },
            );
        if let Some(toast) = &self.status_toast {
            main = main.child(
                div()
                    .absolute()
                    .bottom(px(16.))
                    .left(px(0.))
                    .right(px(0.))
                    .flex()
                    .justify_center()
                    .px(px(20.))
                    .child(
                        div()
                            .max_w(px(520.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(16.))
                            .py(px(8.))
                            .rounded(px(999.))
                            .bg(p.accent_soft)
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.on_accent_soft)
                            .cursor_pointer()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.status_toast = None;
                                    this.toast_last_text = None;
                                    this.toast_set_at = None;
                                    cx.notify();
                                }),
                            )
                            .child(div().flex_1().min_w_0().child(toast.clone()))
                            .child(div().flex_shrink_0().child(assets::icon(
                                "icons/x.svg",
                                12.,
                                p.on_accent_soft,
                            ))),
                    ),
            );
        }
        root = root.child(main);

        if self.quit_confirm_open {
            root = root.child(
                div()
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .w_full()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::rgba(0x00000066))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .p(px(20.))
                            .rounded(px(12.))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border)
                            .child(
                                div()
                                    .text_lg()
                                    .text_color(p.text)
                                    .child(tr(Key::QuitConfirmTitle)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(tr(Key::QuitConfirmBody)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .px(px(12.))
                                            .py(px(6.))
                                            .rounded(px(6.))
                                            .bg(p.accent)
                                            .text_sm()
                                            .text_color(p.on_accent)
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    if let Some(handle) = this.mic_handle.take() {
                                                        handle.stop();
                                                    }
                                                    let _ = this.tap_handle.take();
                                                    if let Some(central) = &this.ble_central {
                                                        central.set_audio_callback(|_| {});
                                                    }
                                                    if let Some(engine) = &this.engine {
                                                        engine.stop();
                                                    }
                                                    this.recording = false;
                                                    this.quit_confirm_open = false;
                                                    this.sync_widget_snapshot();
                                                    cx.quit();
                                                }),
                                            )
                                            .child(tr(Key::QuitConfirmSave)),
                                    )
                                    .child(
                                        div()
                                            .px(px(12.))
                                            .py(px(6.))
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(p.border)
                                            .text_sm()
                                            .text_color(p.text)
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.quit_confirm_open = false;
                                                    cx.notify();
                                                }),
                                            )
                                            .child(tr(Key::QuitConfirmCancel)),
                                    ),
                            ),
                    ),
            );
        }

        root
    }
}

/// Catppuccin AA 4.5:1 대비 토큰으로 매칭 구간을 강조한 텍스트 요소를 만든다.
fn render_highlighted_text(
    text: String,
    spans: Vec<(std::ops::Range<usize>, bool)>,
    p: Palette,
) -> gpui::AnyElement {
    if spans.is_empty() {
        return text.into_any_element();
    }
    let highlights = spans.into_iter().map(|(range, active)| {
        let style = if active {
            HighlightStyle {
                background_color: Some(p.search_active_bg.into()),
                color: Some(p.on_search_active.into()),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..HighlightStyle::default()
            }
        } else {
            HighlightStyle {
                background_color: Some(p.search_match_bg.into()),
                color: Some(p.on_search_match.into()),
                ..HighlightStyle::default()
            }
        };
        (range, style)
    });
    StyledText::new(text)
        .with_highlights(highlights)
        .into_any_element()
}

fn main() {
    let app = gpui_platform::application().with_assets(assets::EmbeddedAssets);
    app.on_reopen(|cx| cx.activate(true));
    app.on_open_urls(|urls| {
        for url in urls {
            if let Some(cmd) = parse_weft_url(&url) {
                enqueue_url_command(cmd);
            }
        }
    });
    app.run(|cx: &mut App| {
        menus::bind_keys(cx);
        menus::install_menus(cx, Lang::from_system());
        cx.on_app_quit(|_| async {
            shared_llama_supervisor().shutdown();
        })
        .detach();
        cx.on_action(|_: &HideApp, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &CloseWindow, cx| {
            if let Some(w) = cx.active_window() {
                let _ = w.update(cx, |_, window, _| window.remove_window());
            }
        });
        cx.on_action(|_: &Minimize, cx| {
            if let Some(w) = cx.active_window() {
                let _ = w.update(cx, |_, window, _| window.minimize_window());
            }
        });
        cx.on_action(|_: &ZoomWindow, cx| {
            if let Some(w) = cx.active_window() {
                let _ = w.update(cx, |_, window, _| window.zoom_window());
            }
        });
        cx.on_action(|_: &BringAllToFront, cx| {
            cx.activate(true);
            for w in cx.windows() {
                let _ = w.update(cx, |_, window, _| window.activate_window());
            }
        });
        cx.on_action(|_: &ToggleFullscreen, cx| {
            if let Some(w) = cx.active_window() {
                let _ = w.update(cx, |_, window, _| window.toggle_fullscreen());
            }
        });
        cx.on_action(|_: &OpenMainWindow, cx| {
            cx.activate(true);
            if let Some(w) = cx.windows().first() {
                let _ = w.update(cx, |_, window, _| window.activate_window());
            }
        });

        let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(840.), px(560.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Weft".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                app_owns_titlebar_drag: false,
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(WeftView::new);
                let zoom = view.read(cx).zoom_level;
                window.set_rem_size(px(16.0 * zoom));
                let fh = view.read(cx).root_focus.clone();
                window.focus(&fh, cx);
                cx.activate(true);
                view
            },
        )
        .detach();
    });
}

fn ble_auth_label(state: crate::platform::ble::BleAuthState, lang: Lang) -> &'static str {
    use crate::platform::ble::BleAuthState;
    match state {
        BleAuthState::NotDetermined => i18n::tr(lang, "미요청", "Not requested"),
        BleAuthState::AllowedAlways => i18n::tr(lang, "허용됨", "Allowed"),
        BleAuthState::Denied => i18n::tr(lang, "거부됨", "Denied"),
        BleAuthState::Restricted => i18n::tr(lang, "제한됨", "Restricted"),
    }
}

fn path_rule_error_message(err: &weft_core::path_rule::PathRuleError, lang: Lang) -> String {
    use weft_core::path_rule::PathRuleError;
    match err {
        PathRuleError::Absolute => i18n::tr(
            lang,
            "상대 경로만 사용할 수 있습니다.",
            "Path must be relative to the folder.",
        )
        .into(),
        PathRuleError::EmptyPart => i18n::tr(
            lang,
            "경로에 빈 구간(//)이 있습니다.",
            "Path contains an empty segment.",
        )
        .into(),
        PathRuleError::BadPart { part } => match lang {
            Lang::Ko => format!("\"{part}\" 부분은 점(.)이나 공백으로 시작·끝날 수 없습니다."),
            Lang::En => format!("\"{part}\" cannot start or end with a dot or space."),
        },
        PathRuleError::UnknownToken { token } => match lang {
            Lang::Ko => format!("알 수 없는 토큰입니다: {token}"),
            Lang::En => format!("Unknown token: {token}"),
        },
        PathRuleError::ForbiddenCharacter { character } => match lang {
            Lang::Ko => format!("파일명에 쓸 수 없는 문자입니다: {character}"),
            Lang::En => format!("Character cannot be used in a file name: {character}"),
        },
        PathRuleError::TooLong { part } => match lang {
            Lang::Ko => format!("\"{part}\" 부분이 너무 깁니다."),
            Lang::En => format!("\"{part}\" is too long for a file name."),
        },
        PathRuleError::MissingDate { token } => match lang {
            Lang::Ko => format!("날짜 노트 규칙에는 {token} 토큰이 필요합니다."),
            Lang::En => format!("Daily note rule requires {token}."),
        },
        PathRuleError::NotForDaily { token } => match lang {
            Lang::Ko => format!("날짜 노트에서는 {token} 토큰을 쓸 수 없습니다."),
            Lang::En => format!("{token} cannot be used for daily notes."),
        },
    }
}

const FIELD_ACTION_MIN_W: f32 = 96.;

fn labeled_field(label: &'static str, control: impl IntoElement, p: Palette) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(px(4.))
        .child(div().text_xs().text_color(p.muted).child(label))
        .child(control)
}

fn cloud_llm_configured(
    provider: CloudLlm,
    custom_llm_url: &str,
    secrets: &BTreeMap<&'static str, bool>,
) -> bool {
    match provider {
        CloudLlm::Custom => !custom_llm_url.trim().is_empty(),
        CloudLlm::Gemini => secrets
            .get(SecretKey::Gemini.as_str())
            .copied()
            .unwrap_or(false),
        CloudLlm::OpenAi => secrets
            .get(SecretKey::OpenAi.as_str())
            .copied()
            .unwrap_or(false),
        CloudLlm::Anthropic => secrets
            .get(SecretKey::Anthropic.as_str())
            .copied()
            .unwrap_or(false),
    }
}

fn acp_preset_label(id: &str, lang: Lang) -> &'static str {
    match id {
        "claude-haiku" => "Claude Code (Haiku)",
        "claude-sonnet" => "Claude Code (Sonnet)",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        "opencode" => "OpenCode (ACP)",
        weft_core::backend::acp::CUSTOM_AGENT_ID => {
            i18n::tr(lang, "사용자 지정 ACP 커맨드", "Custom ACP Command")
        }
        _ => i18n::tr(lang, "미선택", "Not Selected"),
    }
}

fn acp_preset_detail(id: &str, lang: Lang) -> &'static str {
    match id {
        "claude-haiku" => i18n::tr(
            lang,
            "claude CLI + claude-agent-acp 어댑터 (빠른 요약·질문)",
            "claude CLI + claude-agent-acp adapter (fast summaries and chat)",
        ),
        "claude-sonnet" => i18n::tr(
            lang,
            "claude CLI + claude-agent-acp 어댑터 (균형 품질)",
            "claude CLI + claude-agent-acp adapter (balanced quality)",
        ),
        "codex" => i18n::tr(
            lang,
            "codex CLI + codex-acp 어댑터 (격리된 CODEX_HOME 로그인 사용)",
            "codex CLI + codex-acp adapter (isolated CODEX_HOME login)",
        ),
        "antigravity" => i18n::tr(
            lang,
            "agy CLI 직접 ACP 연결 (도구·텔레메트리 비활성)",
            "Direct agy CLI ACP connection (tools and telemetry disabled)",
        ),
        "opencode" => i18n::tr(
            lang,
            "opencode acp 서브커맨드 직접 연결",
            "Direct opencode acp subcommand connection",
        ),
        weft_core::backend::acp::CUSTOM_AGENT_ID => i18n::tr(
            lang,
            "직접 입력한 실행 파일과 인자 배열을 셸 없이 실행합니다.",
            "Runs your configured binary and argv list directly without a shell.",
        ),
        _ => "",
    }
}

fn diagnose_acp_status(
    agent_id: &str,
    custom_command: &str,
    custom_args: &[String],
    dir: &std::path::Path,
) -> Option<weft_core::backend::acp::AcpAgentStatus> {
    let trimmed = agent_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed == weft_core::backend::acp::CUSTOM_AGENT_ID {
        return Some(weft_core::backend::acp::custom_status(
            &weft_core::backend::acp::CustomCommand {
                program: custom_command.trim().to_owned(),
                args: custom_args.to_vec(),
            },
        ));
    }
    weft_core::backend::acp::find(trimmed).map(|agent| agent.status(dir))
}

fn acp_args_error_text(err: prefs::AcpArgsError, lang: Lang) -> &'static str {
    match err {
        prefs::AcpArgsError::UnclosedQuote => i18n::tr(
            lang,
            "따옴표가 닫히지 않았습니다. 쌍따옴표 또는 홑따옴표를 확인하세요.",
            "Unclosed quote in arguments. Check single and double quotes.",
        ),
        prefs::AcpArgsError::TrailingEscape => i18n::tr(
            lang,
            "인자 끝의 역슬래시(\\) 이스케이프가 완료되지 않았습니다.",
            "Incomplete trailing backslash (\\) escape in arguments.",
        ),
        prefs::AcpArgsError::ControlCharacter => i18n::tr(
            lang,
            "인자에 제어 문자나 줄바꿈을 넣을 수 없습니다.",
            "Arguments cannot contain control characters or newlines.",
        ),
    }
}

fn acp_custom_command_error_text(err: &str, lang: Lang) -> &'static str {
    use weft_core::backend::acp::validate_custom_command;
    if validate_custom_command("", &[]).is_err_and(|e| e == err) {
        i18n::tr(
            lang,
            "실행 파일 경로를 입력하세요.",
            "Enter an executable path.",
        )
    } else if validate_custom_command("a\nb", &[]).is_err_and(|e| e == err) {
        i18n::tr(
            lang,
            "실행 파일 경로에 제어 문자나 줄바꿈을 넣을 수 없습니다.",
            "Executable path cannot contain control characters or newlines.",
        )
    } else if validate_custom_command("ok", &["\n".into()]).is_err_and(|e| e == err) {
        i18n::tr(
            lang,
            "인자에 제어 문자나 줄바꿈을 넣을 수 없습니다.",
            "Arguments cannot contain control characters or newlines.",
        )
    } else {
        i18n::tr(
            lang,
            "사용자 지정 ACP 커맨드 검증에 실패했습니다.",
            "Custom ACP command validation failed.",
        )
    }
}

fn acp_missing_message(status: &weft_core::backend::acp::AcpAgentStatus, lang: Lang) -> String {
    let Some(raw) = status.missing.as_deref() else {
        return String::new();
    };
    match lang {
        Lang::Ko => raw.to_owned(),
        Lang::En => {
            if let Some(cmd) = status.install_command.as_deref() {
                if status.id == "opencode" {
                    format!("Install and sign in to opencode CLI: {cmd}")
                } else {
                    format!("Run in Terminal: {cmd}")
                }
            } else if status.id == weft_core::backend::acp::CUSTOM_AGENT_ID {
                let not_found_msg = weft_core::backend::acp::custom_status(
                    &weft_core::backend::acp::CustomCommand {
                        program: "/nonexistent/weft-acp-probe".into(),
                        args: Vec::new(),
                    },
                )
                .missing;
                if not_found_msg.as_deref() == Some(raw) {
                    "Custom ACP executable could not be found.".into()
                } else {
                    acp_custom_command_error_text(raw, Lang::En).into()
                }
            } else {
                let cli = match status.id.as_str() {
                    "claude-haiku" | "claude-sonnet" => "claude",
                    "codex" => "codex",
                    "antigravity" => "agy",
                    "opencode" => "opencode",
                    _ => "ACP",
                };
                format!("Install and sign in to {cli} CLI.")
            }
        }
    }
}

fn acp_notice_message(
    status: &weft_core::backend::acp::AcpAgentStatus,
    lang: Lang,
) -> &'static str {
    if status.id == "antigravity" {
        i18n::tr(
            lang,
            "준비됨. 요약·질문 텍스트를 Google로 보냅니다. 데이터 사용을 끄지 않으면 사람이 검토할 수 있습니다.",
            "Ready. Sends summary and chat text to Google. Data may be reviewed by humans if data sharing is enabled.",
        )
    } else if status.id == weft_core::backend::acp::CUSTOM_AGENT_ID {
        i18n::tr(
            lang,
            "준비됨. 사용자 지정 로컬 ACP 에이전트가 요약·질문 텍스트를 외부 업체로 전송할 수 있습니다.",
            "Ready. Your custom local ACP agent may send summary and chat text to an external vendor.",
        )
    } else {
        i18n::tr(
            lang,
            "준비됨. 요약·질문 텍스트를 해당 업체로 보냅니다.",
            "Ready. Sends summary and chat text to the selected vendor.",
        )
    }
}

fn acp_test_disabled_reason(
    policy: EgressPolicy,
    agent_id: &str,
    status: Option<&weft_core::backend::acp::AcpAgentStatus>,
    lang: Lang,
) -> Option<&'static str> {
    match policy {
        EgressPolicy::DeviceOnly => Some(i18n::tr(
            lang,
            "현재 '기기 내 완결' 정책이 켜져 있어 로컬 ACP 연결 테스트가 차단되었습니다. 시험하려면 '처리 구성'에서 '표준' 정책으로 바꾸세요.",
            "Device Only policy is active, so local ACP connection testing is blocked. Switch to Standard policy under Processing to test.",
        )),
        EgressPolicy::PrivateOnly => Some(i18n::tr(
            lang,
            "현재 '사설망·로컬 전용' 정책이 켜져 있어 로컬 ACP 연결 테스트가 차단되었습니다. 로컬 ACP는 '표준' 정책에서만 실행됩니다.",
            "Private / Local Only policy is active, so local ACP connection testing is blocked. Local ACP runs only under the Standard policy.",
        )),
        EgressPolicy::Standard => {
            if agent_id.trim().is_empty() || status.is_none() {
                Some(i18n::tr(
                    lang,
                    "연결 테스트를 실행하려면 먼저 로컬 ACP 에이전트를 선택하세요.",
                    "Select a local ACP agent before running a connection test.",
                ))
            } else if status.is_some_and(|s| !s.ready) {
                Some(i18n::tr(
                    lang,
                    "선택한 에이전트의 설치·로그인 또는 실행 파일 경로 확인이 완료되지 않았습니다.",
                    "The selected agent is not ready yet. Complete install/login or fix the executable path first.",
                ))
            } else {
                None
            }
        }
    }
}

fn cloud_llm_test_ready(
    provider: CloudLlm,
    custom_llm_url: &str,
    custom_llm_model: &str,
    secrets: &BTreeMap<&'static str, bool>,
) -> bool {
    if provider == CloudLlm::Custom {
        !custom_llm_url.trim().is_empty() && !custom_llm_model.trim().is_empty()
    } else {
        cloud_llm_configured(provider, custom_llm_url, secrets)
    }
}

fn can_test_cloud_llm(policy: EgressPolicy, running: bool, configured: bool) -> bool {
    policy == EgressPolicy::Standard && !running && configured
}

fn cloud_test_disabled_reason(
    policy: EgressPolicy,
    provider: CloudLlm,
    configured: bool,
    lang: Lang,
) -> Option<&'static str> {
    match policy {
        EgressPolicy::DeviceOnly => Some(i18n::tr(
            lang,
            "현재 '기기 내 완결' 정책이 켜져 있어 연결 테스트가 비활성화되었습니다. 외부 클라우드 요청을 시험하려면 '처리 구성'에서 전송 정책을 변경하세요.",
            "Device Only policy is active, so connection testing is disabled. Change the egress policy under Processing to test an outbound cloud provider.",
        )),
        EgressPolicy::PrivateOnly => Some(i18n::tr(
            lang,
            "현재 '사설망·로컬 전용' 정책이 켜져 있어 클라우드 연결 테스트가 차단되었습니다. 외부 클라우드 요청을 시험하려면 '처리 구성'에서 전송 정책을 '표준'으로 변경하세요.",
            "Private / Local Only policy is active, so cloud connection testing is blocked. Switch the egress policy to Standard under Processing to test a cloud provider.",
        )),
        EgressPolicy::Standard if !configured => {
            if provider == CloudLlm::Custom {
                Some(i18n::tr(
                    lang,
                    "Custom 엔드포인트 URL 또는 모델 이름이 비어 있어 연결 테스트가 비활성화되었습니다. 아래에서 URL과 모델 이름을 입력해 저장하세요.",
                    "Custom endpoint URL or model name is empty, so connection testing is disabled. Enter and save both URL and model name below.",
                ))
            } else {
                Some(i18n::tr(
                    lang,
                    "선택된 LLM 제공자의 API 키가 설정되지 않아 연결 테스트가 비활성화되었습니다. 아래에서 API 키를 저장하세요.",
                    "No API key is configured for the selected LLM provider, so connection testing is disabled. Save an API key below.",
                ))
            }
        }
        EgressPolicy::Standard => None,
    }
}

fn sd_error_message(err: &weft_core::sdcard::SdError, lang: Lang) -> String {
    use weft_core::sdcard::SdError;
    match err {
        SdError::Stalled => i18n::tr(
            lang,
            "기기 응답이 지연되어 전송이 중단되었습니다. 기기를 가까이 두고 다시 시도하세요.",
            "Transfer stalled waiting for the device. Keep it nearby and try again.",
        )
        .into(),
        SdError::Incomplete { received, expected } => match lang {
            Lang::Ko => {
                format!("데이터가 일부 누락되었습니다 ({received}/{expected}바이트). 다시 동기화하세요.")
            }
            Lang::En => {
                format!("Transfer incomplete ({received}/{expected} bytes). Please sync again.")
            }
        },
        SdError::Empty => i18n::tr(
            lang,
            "가져올 SD 카드 녹음이 비어 있습니다.",
            "The SD card recording is empty.",
        )
        .into(),
        SdError::Device(code) => match lang {
            Lang::Ko => format!("기기에서 저장소 오류를 반환했습니다 (코드 {code})."),
            Lang::En => format!("The device returned a storage error (code {code})."),
        },
        SdError::Disk => i18n::tr(
            lang,
            "로컬 저장 공간에 녹음 파일을 기록하지 못했습니다. 디스크 여유 공간과 권한을 확인하세요.",
            "Failed to save the recording locally. Check disk space and permissions.",
        )
        .into(),
    }
}

fn engine_error_message(err: &weft_core::engine::EngineError, lang: Lang) -> String {
    use weft_core::engine::EngineError;
    match err {
        EngineError::Busy => i18n::tr(
            lang,
            "다른 작업이 이미 진행 중입니다. 잠시 후 다시 시도하세요.",
            "Another session is already running. Please try again shortly.",
        )
        .into(),
        EngineError::UnsupportedCodec => i18n::tr(
            lang,
            "지원하지 않는 기기 오디오 코덱입니다.",
            "Unsupported device audio codec.",
        )
        .into(),
        EngineError::NothingPending => i18n::tr(
            lang,
            "가져올 SD 카드 녹음이 없습니다.",
            "No pending SD card recordings to transfer.",
        )
        .into(),
        EngineError::Stopped => i18n::tr(
            lang,
            "처리 엔진이 중지되었습니다. 앱을 다시 시작하세요.",
            "The processing engine has stopped. Please restart the app.",
        )
        .into(),
        EngineError::Io(_) => i18n::tr(
            lang,
            "로컬 저장소에 접근하지 못했습니다. 디스크 여유 공간과 권한을 확인하세요.",
            "Could not access local storage. Check available disk space and permissions.",
        )
        .into(),
        EngineError::Store(_) => i18n::tr(
            lang,
            "로컬 기록 데이터베이스를 처리하지 못했습니다.",
            "Could not access the local recording database.",
        )
        .into(),
        EngineError::Backend(_) => i18n::tr(
            lang,
            "처리 백엔드 요청이 실패했습니다. 연결 설정을 확인하세요.",
            "The processing backend request failed. Check your connection settings.",
        )
        .into(),
    }
}

fn mcp_token_error_message(err: &weft_core::platform::PlatformError, lang: Lang) -> String {
    use weft_core::platform::PlatformError;
    match err {
        PlatformError::AccessLost(_) => i18n::tr(
            lang,
            "키체인 접근 권한이 없습니다. macOS 키체인 권한을 확인한 뒤 다시 시도하세요.",
            "Keychain access was lost. Check macOS Keychain permissions and try again.",
        )
        .into(),
        PlatformError::Failed(_) => i18n::tr(
            lang,
            "토큰을 키체인에 안전하게 저장하지 못했습니다. 다시 시도하세요.",
            "Failed to store the token securely in Keychain. Please try again.",
        )
        .into(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProcessingGap {
    kind: ProcessingGapKind,
    target_tab: SettingsTab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LiveOnDeviceBanner {
    None,
    TinyAsrModelMissing,
    CohereModelMissing,
    CohereRuntimeMissing,
    WhisperModelMissing,
    WhisperRuntimeMissing,
    SherpaModelMissing,
    SherpaRuntimeMissing,
    Unsupported,
}

fn live_on_device_banner_state(
    model_id: &str,
    readiness: state::OnDeviceReadiness,
) -> LiveOnDeviceBanner {
    if readiness == state::OnDeviceReadiness::Ready {
        return LiveOnDeviceBanner::None;
    }
    let trimmed = model_id.trim();
    if weft_core::backend::tinyasr::is_tinyasr_model(trimmed) {
        LiveOnDeviceBanner::TinyAsrModelMissing
    } else if matches!(trimmed, COHERE_STT_MODEL_ID | QWEN3_ASR_1_7B_MODEL_ID) {
        match readiness {
            state::OnDeviceReadiness::RuntimeMissing => LiveOnDeviceBanner::CohereRuntimeMissing,
            _ => LiveOnDeviceBanner::CohereModelMissing,
        }
    } else if matches!(trimmed, WHISPER_TURBO_MODEL_ID | WHISPER_SMALL_MODEL_ID) {
        match readiness {
            state::OnDeviceReadiness::RuntimeMissing => LiveOnDeviceBanner::WhisperRuntimeMissing,
            _ => LiveOnDeviceBanner::WhisperModelMissing,
        }
    } else if crate::platform::sherpa_runtime::SherpaSttKind::from_model_id(trimmed).is_some() {
        match readiness {
            state::OnDeviceReadiness::RuntimeMissing => LiveOnDeviceBanner::SherpaRuntimeMissing,
            _ => LiveOnDeviceBanner::SherpaModelMissing,
        }
    } else {
        LiveOnDeviceBanner::Unsupported
    }
}

fn on_device_readiness_hint(readiness: state::OnDeviceReadiness, lang: Lang) -> &'static str {
    match readiness {
        state::OnDeviceReadiness::Ready => i18n::tr(lang, "준비됨", "Ready"),
        state::OnDeviceReadiness::ModelMissing => i18n::tr(lang, "모델 미설치", "Model Missing"),
        state::OnDeviceReadiness::RuntimeMissing => {
            i18n::tr(lang, "런타임 미설치", "Runtime Missing")
        }
        state::OnDeviceReadiness::Unsupported => i18n::tr(lang, "모델 선택 필요", "Model Required"),
    }
}

fn on_device_llm_summary_text(
    model_id: &str,
    readiness: state::OnDeviceReadiness,
    lang: Lang,
) -> String {
    if model_id.trim().is_empty() {
        return i18n::tr(lang, "미선택", "Not Selected").to_owned();
    }
    format!(
        "{} · {}",
        prefs::on_device_llm_model_label(model_id, lang),
        on_device_readiness_hint(readiness, lang)
    )
}

fn on_device_stt_processing_desc(
    model_id: &str,
    readiness: state::OnDeviceReadiness,
    lang: Lang,
) -> &'static str {
    match readiness {
        state::OnDeviceReadiness::Ready => {
            if weft_core::backend::tinyasr::is_tinyasr_model(model_id.trim()) {
                i18n::tr(
                    lang,
                    "선택된 내장 모델이 준비되었습니다.",
                    "Selected built-in model is ready.",
                )
            } else {
                i18n::tr(
                    lang,
                    "선택한 모델과 런타임이 준비됐습니다.",
                    "Selected model and runtime are ready.",
                )
            }
        }
        state::OnDeviceReadiness::ModelMissing => i18n::tr(
            lang,
            "모델 파일이 없습니다. '온디바이스 모델' 탭에서 내려받으세요.",
            "Model file is missing. Download it in On-Device Models.",
        ),
        state::OnDeviceReadiness::RuntimeMissing => i18n::tr(
            lang,
            "추론 런타임이 없습니다. '온디바이스 모델' 탭에서 설치하세요.",
            "Inference runtime is missing. Install it in On-Device Models.",
        ),
        state::OnDeviceReadiness::Unsupported => i18n::tr(
            lang,
            "지원되는 온디바이스 전사 모델을 선택하세요.",
            "Select a supported on-device STT model.",
        ),
    }
}

fn offline_model_installed_desc(
    model_id: &str,
    llama_present: bool,
    sherpa_present: bool,
    lang: Lang,
) -> &'static str {
    let runtime = find_offline_model(model_id).map(|m| m.runtime);
    if runtime == Some(OfflineRuntimeKind::LlamaServer) && !llama_present {
        i18n::tr(
            lang,
            "모델 설치 완료. 아래에서 llama.cpp 런타임을 설치하면 바로 실행됩니다.",
            "Model installed. Install llama.cpp runtime below to run.",
        )
    } else if runtime == Some(OfflineRuntimeKind::SherpaOnnx) && !sherpa_present {
        i18n::tr(
            lang,
            "모델 설치 완료. 아래에서 sherpa-onnx v2.0.4 런타임을 설치하면 바로 실행됩니다.",
            "Model installed. Install sherpa-onnx v2.0.4 runtime below to run.",
        )
    } else {
        i18n::tr(
            lang,
            "설치됨 (공용 저장소) · weft-server와 공유할 수 있습니다.",
            "Installed (shared store) · Ready to share with weft-server.",
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcessingGapKind {
    OnDeviceSttModelMissing,
    OnDeviceSttRuntimeMissing,
    OnDeviceLlmModelMissing,
    OnDeviceLlmRuntimeMissing,
    ServerMissing,
    CloudSttKeyMissing,
    CloudLlmKeyMissing,
    CustomLlmUrlMissing,
    AcpNotReady,
    PolicyBlocksAcp,
    DeviceOnlyBlocksRemote,
}

impl ProcessingGap {
    fn labels(self, lang: Lang) -> (&'static str, &'static str, &'static str) {
        match self.kind {
            ProcessingGapKind::OnDeviceSttModelMissing => (
                i18n::tr(
                    lang,
                    "온디바이스 STT 모델 미설치",
                    "On-device STT model missing",
                ),
                i18n::tr(
                    lang,
                    "선택한 온디바이스 전사 모델을 내려받으세요.",
                    "Download the selected on-device transcription model.",
                ),
                i18n::tr(lang, "온디바이스 모델", "On-Device Models"),
            ),
            ProcessingGapKind::OnDeviceSttRuntimeMissing => (
                i18n::tr(
                    lang,
                    "온디바이스 STT 런타임 미설치",
                    "On-device STT runtime missing",
                ),
                i18n::tr(
                    lang,
                    "선택한 전사 모델에 필요한 로컬 런타임(llama.cpp 또는 whisper-cli)을 설치하세요.",
                    "Install the local runtime (llama.cpp or whisper-cli) required by the selected STT model.",
                ),
                i18n::tr(lang, "온디바이스 모델", "On-Device Models"),
            ),
            ProcessingGapKind::OnDeviceLlmModelMissing => (
                i18n::tr(
                    lang,
                    "온디바이스 LLM 모델 미설치",
                    "On-device LLM model missing",
                ),
                i18n::tr(
                    lang,
                    "요약·질문에 사용할 Gemma 4 모델을 선택하고 내려받으세요.",
                    "Select and download a Gemma 4 model for summaries and chat.",
                ),
                i18n::tr(lang, "온디바이스 모델", "On-Device Models"),
            ),
            ProcessingGapKind::OnDeviceLlmRuntimeMissing => (
                i18n::tr(lang, "llama.cpp 런타임 미설치", "llama.cpp runtime missing"),
                i18n::tr(
                    lang,
                    "Gemma 4 온디바이스 LLM을 실행하려면 llama.cpp b13678 런타임을 설치하세요.",
                    "Install the llama.cpp b13678 runtime to run Gemma 4 on-device.",
                ),
                i18n::tr(lang, "온디바이스 모델", "On-Device Models"),
            ),
            ProcessingGapKind::ServerMissing => (
                i18n::tr(lang, "활성 자체 서버 없음", "No active self-hosted server"),
                i18n::tr(
                    lang,
                    "자체 서버 경로를 쓰려면 활성화된 서버 프로파일을 등록하세요.",
                    "Add and enable a server profile to use self-hosted routing.",
                ),
                i18n::tr(lang, "자체 서버", "Self-Hosted Servers"),
            ),
            ProcessingGapKind::CloudSttKeyMissing => (
                i18n::tr(
                    lang,
                    "클라우드 STT API 키 미설정",
                    "Cloud STT API key missing",
                ),
                i18n::tr(
                    lang,
                    "선택한 클라우드 전사 제공자의 API 키를 Keychain에 저장하세요.",
                    "Save the selected cloud STT provider's API key in Keychain.",
                ),
                i18n::tr(lang, "클라우드 모델", "Cloud Models"),
            ),
            ProcessingGapKind::CloudLlmKeyMissing => (
                i18n::tr(
                    lang,
                    "클라우드 LLM API 키 미설정",
                    "Cloud LLM API key missing",
                ),
                i18n::tr(
                    lang,
                    "선택한 클라우드 요약 제공자의 API 키를 Keychain에 저장하세요.",
                    "Save the selected cloud LLM provider's API key in Keychain.",
                ),
                i18n::tr(lang, "클라우드 모델", "Cloud Models"),
            ),
            ProcessingGapKind::CustomLlmUrlMissing => (
                i18n::tr(lang, "Custom LLM 주소 미설정", "Custom LLM URL missing"),
                i18n::tr(
                    lang,
                    "Custom OpenAI 호환 엔드포인트 URL을 입력·저장하세요.",
                    "Enter and save a Custom OpenAI-compatible endpoint URL.",
                ),
                i18n::tr(lang, "클라우드 모델", "Cloud Models"),
            ),
            ProcessingGapKind::AcpNotReady => (
                i18n::tr(
                    lang,
                    "로컬 ACP 에이전트 미준비",
                    "Local ACP agent not ready",
                ),
                i18n::tr(
                    lang,
                    "선택한 에이전트 설치·로그인 또는 사용자 지정 커맨드 경로를 확인하세요.",
                    "Check the selected agent installation/login or custom command path.",
                ),
                i18n::tr(lang, "로컬 ACP 에이전트", "Local ACP Agents"),
            ),
            ProcessingGapKind::PolicyBlocksAcp => (
                i18n::tr(
                    lang,
                    "보안 정책이 로컬 ACP를 차단함",
                    "Egress policy blocks Local ACP",
                ),
                i18n::tr(
                    lang,
                    "로컬 ACP는 '표준' 외부 전송 정책에서만 실행됩니다. 정책을 바꾸거나 다른 LLM 경로를 고르세요.",
                    "Local ACP runs only under the Standard egress policy. Change the policy or choose another LLM route.",
                ),
                i18n::tr(lang, "처리 구성", "Processing"),
            ),
            ProcessingGapKind::DeviceOnlyBlocksRemote => (
                i18n::tr(
                    lang,
                    "기기 내 완결 정책이 원격 경로를 차단함",
                    "Device-Only policy blocks remote route",
                ),
                i18n::tr(
                    lang,
                    "선택된 자체 서버·클라우드 경로는 정책을 완화하거나 온디바이스로 바꿀 때까지 실행되지 않습니다.",
                    "Selected remote routes will not run until you relax the policy or switch to on-device.",
                ),
                i18n::tr(lang, "온디바이스 모델", "On-Device Models"),
            ),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn processing_backend_gaps(
    stt: Backend,
    llm: Backend,
    policy: EgressPolicy,
    has_active_server: bool,
    acp_ready: bool,
    cloud_stt: CloudStt,
    cloud_llm: CloudLlm,
    custom_llm_url: &str,
    secrets: &BTreeMap<&'static str, bool>,
    on_device_stt_readiness: state::OnDeviceReadiness,
    on_device_llm_readiness: state::OnDeviceReadiness,
) -> Vec<ProcessingGap> {
    let mut out = Vec::new();
    let uses_remote = matches!(stt, Backend::Cloud | Backend::Server)
        || matches!(llm, Backend::Cloud | Backend::Server | Backend::Acp);
    if policy == EgressPolicy::DeviceOnly && uses_remote {
        out.push(ProcessingGap {
            kind: ProcessingGapKind::DeviceOnlyBlocksRemote,
            target_tab: SettingsTab::Models,
        });
    }
    if policy == EgressPolicy::PrivateOnly && llm == Backend::Acp {
        out.push(ProcessingGap {
            kind: ProcessingGapKind::PolicyBlocksAcp,
            target_tab: SettingsTab::Processing,
        });
    }
    if stt == Backend::OnDevice {
        match on_device_stt_readiness {
            state::OnDeviceReadiness::Ready => {}
            state::OnDeviceReadiness::RuntimeMissing => out.push(ProcessingGap {
                kind: ProcessingGapKind::OnDeviceSttRuntimeMissing,
                target_tab: SettingsTab::Models,
            }),
            state::OnDeviceReadiness::ModelMissing | state::OnDeviceReadiness::Unsupported => {
                out.push(ProcessingGap {
                    kind: ProcessingGapKind::OnDeviceSttModelMissing,
                    target_tab: SettingsTab::Models,
                });
            }
        }
    }
    if llm == Backend::OnDevice {
        match on_device_llm_readiness {
            state::OnDeviceReadiness::Ready => {}
            state::OnDeviceReadiness::RuntimeMissing => out.push(ProcessingGap {
                kind: ProcessingGapKind::OnDeviceLlmRuntimeMissing,
                target_tab: SettingsTab::Models,
            }),
            state::OnDeviceReadiness::ModelMissing | state::OnDeviceReadiness::Unsupported => {
                out.push(ProcessingGap {
                    kind: ProcessingGapKind::OnDeviceLlmModelMissing,
                    target_tab: SettingsTab::Models,
                });
            }
        }
    }
    if (stt == Backend::Server || llm == Backend::Server) && !has_active_server {
        out.push(ProcessingGap {
            kind: ProcessingGapKind::ServerMissing,
            target_tab: SettingsTab::Servers,
        });
    }
    if stt == Backend::Cloud {
        let sk = match cloud_stt {
            CloudStt::Gemini => SecretKey::Gemini,
            CloudStt::Deepgram => SecretKey::Deepgram,
        };
        if !secrets.get(sk.as_str()).copied().unwrap_or(false) {
            out.push(ProcessingGap {
                kind: ProcessingGapKind::CloudSttKeyMissing,
                target_tab: SettingsTab::CloudModels,
            });
        }
    }
    if llm == Backend::Cloud && !cloud_llm_configured(cloud_llm, custom_llm_url, secrets) {
        let kind = if cloud_llm == CloudLlm::Custom {
            ProcessingGapKind::CustomLlmUrlMissing
        } else {
            ProcessingGapKind::CloudLlmKeyMissing
        };
        out.push(ProcessingGap {
            kind,
            target_tab: SettingsTab::CloudModels,
        });
    }
    if llm == Backend::Acp && !acp_ready {
        out.push(ProcessingGap {
            kind: ProcessingGapKind::AcpNotReady,
            target_tab: SettingsTab::Acp,
        });
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectedBadgeState {
    InUse,
    ModelRequired,
    RuntimeRequired,
}

fn selected_on_device_badge_state(readiness: state::OnDeviceReadiness) -> SelectedBadgeState {
    match readiness {
        state::OnDeviceReadiness::Ready => SelectedBadgeState::InUse,
        state::OnDeviceReadiness::RuntimeMissing => SelectedBadgeState::RuntimeRequired,
        state::OnDeviceReadiness::ModelMissing | state::OnDeviceReadiness::Unsupported => {
            SelectedBadgeState::ModelRequired
        }
    }
}

fn selected_on_device_badge(
    readiness: state::OnDeviceReadiness,
    lang: Lang,
    p: Palette,
) -> gpui::Div {
    match selected_on_device_badge_state(readiness) {
        SelectedBadgeState::InUse => status_chip(
            i18n::tr(lang, "사용 중", "In Use"),
            p.on_accent_soft,
            p.accent_soft,
        ),
        SelectedBadgeState::ModelRequired => status_chip(
            i18n::tr(lang, "선택됨 (설치 필요)", "Selected (install required)"),
            p.warn,
            p.elevated,
        ),
        SelectedBadgeState::RuntimeRequired => status_chip(
            i18n::tr(lang, "선택됨 (런타임 필요)", "Selected (runtime required)"),
            p.warn,
            p.elevated,
        ),
    }
}

fn status_chip(label: impl Into<String>, fg: gpui::Rgba, bg: gpui::Rgba) -> gpui::Div {
    div()
        .flex_shrink_0()
        .px(px(8.))
        .py(px(2.))
        .rounded(px(999.))
        .bg(bg)
        .text_xs()
        .text_color(fg)
        .child(label.into())
}

fn secret_status_chip(configured: bool, lang: Lang, p: Palette) -> gpui::Div {
    if configured {
        status_chip(i18n::tr(lang, "설정됨", "Configured"), p.on_ok, p.ok)
    } else {
        status_chip(i18n::tr(lang, "미설정", "Not Set"), p.muted, p.elevated)
    }
}

fn token_status_chip(configured: bool, lang: Lang, p: Palette) -> gpui::Div {
    if configured {
        status_chip(i18n::tr(lang, "토큰 설정됨", "Token Set"), p.on_ok, p.ok)
    } else {
        status_chip(
            i18n::tr(lang, "토큰 미설정", "No Token"),
            p.muted,
            p.elevated,
        )
    }
}

fn backend_label(backend: Backend, lang: Lang) -> &'static str {
    match backend {
        Backend::OnDevice => i18n::tr(lang, "온디바이스", "On-Device"),
        Backend::Server => i18n::tr(lang, "자체 서버", "Self-Hosted"),
        Backend::Cloud => i18n::tr(lang, "클라우드", "Cloud"),
        Backend::Disabled => i18n::tr(lang, "사용 안 함", "Disabled"),
        Backend::Acp => i18n::tr(lang, "로컬 ACP", "Local ACP"),
    }
}

fn button_action_label(action: ButtonAction, lang: Lang) -> &'static str {
    match action {
        ButtonAction::None => i18n::tr(lang, "없음", "None"),
        ButtonAction::ToggleRecording => i18n::tr(lang, "녹음 토글", "Toggle Recording"),
        ButtonAction::SaveConversation => i18n::tr(lang, "대화 저장", "Save Conversation"),
        ButtonAction::Ask => i18n::tr(lang, "질문하기", "Ask"),
    }
}

fn secret_key_label(key: SecretKey) -> &'static str {
    match key {
        SecretKey::Gemini => "Gemini",
        SecretKey::Deepgram => "Deepgram",
        SecretKey::OpenAi => "OpenAI",
        SecretKey::Anthropic => "Anthropic",
        SecretKey::CustomLlm => "Custom",
        SecretKey::ServerToken => "Server",
    }
}

fn cloud_stt_label(provider: CloudStt) -> &'static str {
    match provider {
        CloudStt::Gemini => "Gemini",
        CloudStt::Deepgram => "Deepgram",
    }
}

fn cloud_llm_label(provider: CloudLlm) -> &'static str {
    match provider {
        CloudLlm::Gemini => "Gemini",
        CloudLlm::OpenAi => "OpenAI",
        CloudLlm::Anthropic => "Anthropic",
        CloudLlm::Custom => "Custom",
    }
}

fn speech_language_label(code: &str, lang: Lang) -> &'static str {
    match code.trim() {
        "ko" => i18n::tr(lang, "한국어", "Korean"),
        "en" => i18n::tr(lang, "영어", "English"),
        "ja" => i18n::tr(lang, "일본어", "Japanese"),
        "zh" => i18n::tr(lang, "중국어", "Chinese"),
        _ => i18n::tr(lang, "자동 감지", "Auto Detect"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmptyInputKind {
    Memory,
    Task,
    Chat,
}

fn validate_non_empty_input(
    raw: &str,
    kind: EmptyInputKind,
    lang: Lang,
) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if !trimmed.is_empty() {
        return Ok(trimmed.to_owned());
    }
    Err(match kind {
        EmptyInputKind::Memory => i18n::tr(
            lang,
            "저장할 메모리 내용을 입력해 주세요.",
            "Please enter memory content to save.",
        ),
        EmptyInputKind::Task => i18n::tr(
            lang,
            "할 일 제목을 입력해 주세요.",
            "Please enter a task title.",
        ),
        EmptyInputKind::Chat => i18n::tr(
            lang,
            "질문할 내용을 입력해 주세요.",
            "Please enter a question to ask.",
        ),
    })
}

fn is_plain_enter_submit(event: &gpui::KeyDownEvent, composing: bool) -> bool {
    !composing
        && event.keystroke.key.as_str() == "enter"
        && !event.keystroke.modifiers.shift
        && !event.keystroke.modifiers.platform
        && !event.keystroke.modifiers.control
        && !event.keystroke.modifiers.alt
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DataAction {
    AddMemory,
    EditMemory,
    DeleteMemory,
    AddTask,
    EditTask,
    ToggleTask,
    DeleteTask,
    OpenSourceConversation,
}

fn data_action_error_message(action: DataAction, lang: Lang) -> &'static str {
    match action {
        DataAction::AddMemory => i18n::tr(
            lang,
            "메모리를 저장하지 못했습니다. 잠시 후 다시 시도하세요.",
            "Could not save memory. Please try again shortly.",
        ),
        DataAction::EditMemory => i18n::tr(
            lang,
            "메모리를 수정하지 못했습니다. 잠시 후 다시 시도하세요.",
            "Could not update memory. Please try again shortly.",
        ),
        DataAction::DeleteMemory => i18n::tr(
            lang,
            "메모리를 삭제하지 못했습니다. 잠시 후 다시 시도하세요.",
            "Could not delete memory. Please try again shortly.",
        ),
        DataAction::AddTask => i18n::tr(
            lang,
            "태스크를 저장하지 못했습니다. 잠시 후 다시 시도하세요.",
            "Could not save task. Please try again shortly.",
        ),
        DataAction::EditTask => i18n::tr(
            lang,
            "태스크를 수정하지 못했습니다. 잠시 후 다시 시도하세요.",
            "Could not update task. Please try again shortly.",
        ),
        DataAction::ToggleTask => i18n::tr(
            lang,
            "태스크 완료 상태를 변경하지 못했습니다. 잠시 후 다시 시도하세요.",
            "Could not update task status. Please try again shortly.",
        ),
        DataAction::DeleteTask => i18n::tr(
            lang,
            "태스크를 삭제하지 못했습니다. 잠시 후 다시 시도하세요.",
            "Could not delete task. Please try again shortly.",
        ),
        DataAction::OpenSourceConversation => i18n::tr(
            lang,
            "원본 대화를 열지 못했습니다. 잠시 후 다시 시도하세요.",
            "Could not open the source conversation. Please try again shortly.",
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskDueParseError {
    InvalidFormat,
    InvalidDate,
    InvalidTime,
    OutOfRange,
}

fn task_due_parse_error_message(err: TaskDueParseError, lang: Lang) -> &'static str {
    match err {
        TaskDueParseError::InvalidFormat => i18n::tr(
            lang,
            "기한 형식은 YYYY-MM-DD 또는 YYYY-MM-DD HH:MM 입니다 (비우면 기한 없음).",
            "Use YYYY-MM-DD or YYYY-MM-DD HH:MM for the due date (leave empty for none).",
        ),
        TaskDueParseError::InvalidDate => i18n::tr(
            lang,
            "올바른 달력 날짜가 아닙니다. 연·월·일을 확인하세요.",
            "Invalid calendar date. Check the year, month, and day.",
        ),
        TaskDueParseError::InvalidTime => i18n::tr(
            lang,
            "올바른 시각이 아닙니다 (00:00–23:59).",
            "Invalid time (use 00:00–23:59).",
        ),
        TaskDueParseError::OutOfRange => i18n::tr(
            lang,
            "기한 연도는 1970년부터 9999년 사이여야 합니다.",
            "Due date year must be between 1970 and 9999.",
        ),
    }
}

fn parse_ascii_digits(s: &str, expected_len: usize) -> Option<u32> {
    if s.len() != expected_len || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok()
}

fn local_civil_to_unix_ms(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    tz_offset_for_ms: impl Fn(i64) -> i32,
) -> i64 {
    let days = days_from_civil(year, month, day);
    let wall_secs = days
        .saturating_mul(86_400)
        .saturating_add(i64::from(hour) * 3_600)
        .saturating_add(i64::from(minute) * 60);
    let approx_ms = wall_secs.saturating_mul(1_000);
    let offset_1 = i64::from(tz_offset_for_ms(approx_ms)) * 60_000;
    let adjusted = approx_ms.saturating_sub(offset_1);
    let offset_2 = i64::from(tz_offset_for_ms(adjusted)) * 60_000;
    approx_ms.saturating_sub(offset_2)
}

fn parse_task_due_date_input(
    raw: &str,
    tz_offset_for_ms: impl Fn(i64) -> i32,
) -> Result<Option<i64>, TaskDueParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let mut parts = trimmed.split_whitespace();
    let date_part = parts.next().ok_or(TaskDueParseError::InvalidFormat)?;
    let time_part = parts.next();
    if parts.next().is_some() {
        return Err(TaskDueParseError::InvalidFormat);
    }
    let date_fields: Vec<&str> = date_part.split('-').collect();
    if date_fields.len() != 3 {
        return Err(TaskDueParseError::InvalidFormat);
    }
    let year_u = parse_ascii_digits(date_fields[0], 4).ok_or(TaskDueParseError::InvalidFormat)?;
    let month = parse_ascii_digits(date_fields[1], 2).ok_or(TaskDueParseError::InvalidFormat)?;
    let day = parse_ascii_digits(date_fields[2], 2).ok_or(TaskDueParseError::InvalidFormat)?;
    if !(1970..=9999).contains(&year_u) {
        return Err(TaskDueParseError::OutOfRange);
    }
    let year = year_u as i32;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return Err(TaskDueParseError::InvalidDate);
    }
    let (hour, minute) = match time_part {
        None => (9, 0),
        Some(tp) => {
            let time_fields: Vec<&str> = tp.split(':').collect();
            if time_fields.len() != 2 {
                return Err(TaskDueParseError::InvalidFormat);
            }
            let h =
                parse_ascii_digits(time_fields[0], 2).ok_or(TaskDueParseError::InvalidFormat)?;
            let m =
                parse_ascii_digits(time_fields[1], 2).ok_or(TaskDueParseError::InvalidFormat)?;
            if h > 23 || m > 59 {
                return Err(TaskDueParseError::InvalidTime);
            }
            (h, m)
        }
    };
    Ok(Some(local_civil_to_unix_ms(
        year,
        month,
        day,
        hour,
        minute,
        tz_offset_for_ms,
    )))
}

fn format_task_due_date(ms: i64, tz_offset_minutes: i32) -> String {
    format_list_datetime(ms, tz_offset_minutes)
}

fn tomorrow_morning_ms(now_ms: i64, tz_offset_for_ms: impl Fn(i64) -> i32) -> i64 {
    let offset = tz_offset_for_ms(now_ms);
    let (y, m, d) = civil_from_unix_ms(now_ms, offset);
    let tomorrow_days = days_from_civil(y, m, d).saturating_add(1);
    let approx_tomorrow_ms = tomorrow_days
        .saturating_mul(86_400)
        .saturating_add(9 * 3_600)
        .saturating_mul(1_000);
    let (ty, tm, td) = civil_from_unix_ms(approx_tomorrow_ms, 0);
    local_civil_to_unix_ms(ty, tm, td, 9, 0, tz_offset_for_ms)
}

fn sort_tasks_for_display(tasks: &[Task]) -> (Vec<Task>, Vec<Task>) {
    let mut pending = Vec::new();
    let mut completed = Vec::new();
    for task in tasks {
        if task.is_completed {
            completed.push(task.clone());
        } else {
            pending.push(task.clone());
        }
    }
    pending.sort_by(|a, b| match (a.due_date, b.due_date) {
        (Some(da), Some(db)) => da.cmp(&db).then_with(|| b.created_at.cmp(&a.created_at)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => b.created_at.cmp(&a.created_at),
    });
    completed.sort_by_key(|a| std::cmp::Reverse(a.created_at));
    (pending, completed)
}

fn is_task_overdue(task: &Task, now_ms: i64) -> bool {
    !task.is_completed && task.due_date.is_some_and(|due| due < now_ms)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChatShortcut {
    Processing,
    Models,
    CloudModels,
    Acp,
    Servers,
}

impl ChatShortcut {
    fn settings_tab(self) -> SettingsTab {
        match self {
            Self::Processing => SettingsTab::Processing,
            Self::Models => SettingsTab::Models,
            Self::CloudModels => SettingsTab::CloudModels,
            Self::Acp => SettingsTab::Acp,
            Self::Servers => SettingsTab::Servers,
        }
    }

    fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Processing => i18n::tr(lang, "처리 구성", "Processing"),
            Self::Models => i18n::tr(lang, "온디바이스 모델", "On-Device Models"),
            Self::CloudModels => i18n::tr(lang, "클라우드 모델", "Cloud Models"),
            Self::Acp => i18n::tr(lang, "로컬 ACP 에이전트", "Local ACP Agents"),
            Self::Servers => i18n::tr(lang, "자체 서버", "Self-Hosted Servers"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChatNoticeKind {
    Disabled,
    BlockedByDeviceOnly,
    BlockedByPrivateOnly,
    CloudNotConfigured,
    AcpNotConfigured,
    ServerNotConfigured,
    OnDeviceNotConfigured,
    Retryable,
    Permanent,
    Cancelled,
    EngineUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ChatErrorNotice {
    kind: ChatNoticeKind,
    title: String,
    message: String,
    shortcuts: Vec<ChatShortcut>,
}

fn chat_notice(
    kind: ChatNoticeKind,
    title: impl Into<String>,
    message: impl Into<String>,
    shortcuts: Vec<ChatShortcut>,
) -> ChatErrorNotice {
    ChatErrorNotice {
        kind,
        title: title.into(),
        message: message.into(),
        shortcuts,
    }
}

fn chat_engine_unavailable_notice(lang: Lang) -> ChatErrorNotice {
    chat_notice(
        ChatNoticeKind::EngineUnavailable,
        i18n::tr(lang, "질문을 보낼 수 없습니다", "Unable to send question"),
        i18n::tr(
            lang,
            "로컬 처리 엔진이 준비되지 않았습니다. 앱을 다시 시작한 뒤 시도하세요.",
            "The local processing engine is not ready. Restart the app and try again.",
        ),
        Vec::new(),
    )
}

#[allow(clippy::too_many_arguments)]
fn chat_llm_blocker(
    llm_backend: Backend,
    llm_fallbacks: &[Backend],
    llm_disabled: bool,
    policy: EgressPolicy,
    has_active_server: bool,
    acp_ready: bool,
    on_device_llm_readiness: state::OnDeviceReadiness,
    cloud_llm: CloudLlm,
    custom_llm_url: &str,
    custom_llm_model: &str,
    secrets: &BTreeMap<&'static str, bool>,
    lang: Lang,
) -> Option<ChatErrorNotice> {
    if llm_disabled || llm_backend == Backend::Disabled {
        return Some(chat_notice(
            ChatNoticeKind::Disabled,
            i18n::tr(
                lang,
                "요약·질문 LLM이 꺼져 있습니다",
                "LLM for summaries and chat is disabled",
            ),
            i18n::tr(
                lang,
                "현재 '요약 생성(LLM)'이 '사용 안 함'으로 설정되어 질문에 답할 수 없습니다. '처리 구성'에서 사용할 경로를 선택하세요.",
                "LLM is currently set to Disabled, so questions cannot be answered. Select an active backend under Processing.",
            ),
            vec![ChatShortcut::Processing],
        ));
    }

    let mut order = Vec::with_capacity(1 + llm_fallbacks.len());
    order.push(llm_backend);
    order.extend(weft_core::settings::clean_fallbacks(
        llm_backend,
        llm_fallbacks,
    ));

    let allowed: Vec<Backend> = order
        .into_iter()
        .filter(|b| *b != Backend::Disabled)
        .filter(|b| match policy {
            EgressPolicy::Standard => true,
            EgressPolicy::PrivateOnly => !matches!(*b, Backend::Cloud | Backend::Acp),
            EgressPolicy::DeviceOnly => *b == Backend::OnDevice,
        })
        .collect();

    let cloud_ready = cloud_llm_test_ready(cloud_llm, custom_llm_url, custom_llm_model, secrets);
    let on_device_ready = on_device_llm_readiness.is_ready();
    let any_usable = allowed.iter().any(|b| match b {
        Backend::Cloud => cloud_ready,
        Backend::Server => has_active_server,
        Backend::Acp => acp_ready,
        Backend::OnDevice => on_device_ready,
        Backend::Disabled => false,
    });
    if any_usable {
        return None;
    }

    match (policy, llm_backend) {
        (EgressPolicy::DeviceOnly, Backend::Cloud | Backend::Server | Backend::Acp) => {
            Some(chat_notice(
                ChatNoticeKind::BlockedByDeviceOnly,
                i18n::tr(
                    lang,
                    "기기 내 완결 정책이 질문을 차단했습니다",
                    "Device-Only policy blocks chat requests",
                ),
                i18n::tr(
                    lang,
                    "현재 '기기 내 완결' 정책이 켜져 있어 클라우드·자체 서버·로컬 ACP로 질문을 보낼 수 없습니다. '처리 구성'에서 전송 정책을 확인하세요.",
                    "Device-Only policy prevents sending questions to cloud, self-hosted servers, or Local ACP. Review your egress policy under Processing.",
                ),
                vec![ChatShortcut::Processing],
            ))
        }
        (EgressPolicy::PrivateOnly, Backend::Cloud | Backend::Acp) => Some(chat_notice(
            ChatNoticeKind::BlockedByPrivateOnly,
            if llm_backend == Backend::Acp {
                i18n::tr(
                    lang,
                    "사설망·로컬 전용 정책이 로컬 ACP 질문을 차단했습니다",
                    "Private / Local Only policy blocks Local ACP chat",
                )
            } else {
                i18n::tr(
                    lang,
                    "사설망·로컬 전용 정책이 클라우드 질문을 차단했습니다",
                    "Private / Local Only policy blocks cloud chat",
                )
            },
            if llm_backend == Backend::Acp {
                i18n::tr(
                    lang,
                    "현재 '사설망·로컬 전용' 정책이 켜져 있어 로컬 ACP 에이전트로 질문을 보낼 수 없습니다. '처리 구성'에서 정책을 바꾸거나 자체 서버를 연결하세요.",
                    "Private / Local Only policy prevents sending questions to a Local ACP agent. Update the policy under Processing or configure a self-hosted server.",
                )
            } else {
                i18n::tr(
                    lang,
                    "현재 '사설망·로컬 전용' 정책이 켜져 있어 클라우드 LLM으로 질문을 보낼 수 없습니다. '처리 구성'에서 정책을 바꾸거나 자체 서버를 연결하세요.",
                    "Private / Local Only policy prevents sending questions to a cloud LLM. Update the policy under Processing or configure a self-hosted server.",
                )
            },
            vec![ChatShortcut::Processing, ChatShortcut::Servers],
        )),
        (EgressPolicy::Standard, Backend::Acp) => Some(chat_notice(
            ChatNoticeKind::AcpNotConfigured,
            i18n::tr(
                lang,
                "로컬 ACP 에이전트 설정이 필요합니다",
                "Local ACP agent setup required",
            ),
            i18n::tr(
                lang,
                "선택한 로컬 ACP 에이전트가 아직 설치·로그인되지 않았거나 실행 파일 경로가 유효하지 않습니다. '로컬 ACP 에이전트'에서 진단 결과를 확인하세요.",
                "The selected Local ACP agent is not installed/signed in or its executable path is invalid. Review diagnostics under Local ACP Agents.",
            ),
            vec![ChatShortcut::Acp, ChatShortcut::Processing],
        )),
        (_, Backend::Cloud) => Some(chat_notice(
            ChatNoticeKind::CloudNotConfigured,
            i18n::tr(
                lang,
                "클라우드 LLM 설정이 필요합니다",
                "Cloud LLM configuration required",
            ),
            if cloud_llm == CloudLlm::Custom {
                i18n::tr(
                    lang,
                    "Custom LLM 엔드포인트 URL 또는 모델 이름이 비어 있습니다. '클라우드 모델'에서 설정을 저장하세요.",
                    "Custom LLM endpoint URL or model name is missing. Save both under Cloud Models.",
                )
            } else {
                i18n::tr(
                    lang,
                    "선택한 클라우드 LLM 제공자의 API 키가 설정되지 않았습니다. '클라우드 모델'에서 API 키를 저장하세요.",
                    "No API key is saved for the selected cloud LLM provider. Save an API key under Cloud Models.",
                )
            },
            vec![ChatShortcut::CloudModels, ChatShortcut::Processing],
        )),
        (_, Backend::Server) => Some(chat_notice(
            ChatNoticeKind::ServerNotConfigured,
            i18n::tr(
                lang,
                "활성 자체 서버가 없습니다",
                "No active self-hosted server",
            ),
            i18n::tr(
                lang,
                "자체 서버 경로를 쓰려면 활성화된 서버 프로파일을 등록하세요.",
                "Add and enable a self-hosted server profile to answer questions via server.",
            ),
            vec![ChatShortcut::Servers, ChatShortcut::Processing],
        )),
        (_, Backend::OnDevice) => Some(chat_notice(
            ChatNoticeKind::OnDeviceNotConfigured,
            match on_device_llm_readiness {
                state::OnDeviceReadiness::RuntimeMissing => i18n::tr(
                    lang,
                    "llama.cpp 런타임 설치가 필요합니다",
                    "llama.cpp runtime installation required",
                ),
                state::OnDeviceReadiness::ModelMissing => i18n::tr(
                    lang,
                    "온디바이스 LLM 모델 설치가 필요합니다",
                    "On-device LLM model installation required",
                ),
                _ => i18n::tr(
                    lang,
                    "온디바이스 LLM 모델을 선택하세요",
                    "Select an on-device LLM model",
                ),
            },
            match on_device_llm_readiness {
                state::OnDeviceReadiness::RuntimeMissing => i18n::tr(
                    lang,
                    "Gemma 4 모델 파일은 준비됐지만 llama.cpp b13678 런타임이 없습니다. '온디바이스 모델' 탭에서 런타임을 설치하세요.",
                    "Gemma 4 model files are present, but llama.cpp b13678 runtime is missing. Install it under On-Device Models.",
                ),
                state::OnDeviceReadiness::ModelMissing => i18n::tr(
                    lang,
                    "선택한 Gemma 4 모델 파일이 없습니다. '온디바이스 모델' 탭에서 내려받거나 다른 경로를 선택하세요.",
                    "The selected Gemma 4 model file is missing. Download it under On-Device Models or choose another route.",
                ),
                _ => i18n::tr(
                    lang,
                    "'온디바이스 모델' 탭에서 Gemma 4 12B 또는 26B-A4B 모델을 선택·설치하세요.",
                    "Select and install Gemma 4 12B or 26B-A4B under On-Device Models.",
                ),
            },
            vec![ChatShortcut::Models, ChatShortcut::Processing],
        )),
        (_, Backend::Disabled) => None,
    }
}

fn classify_chat_backend_error(
    err: &weft_core::backend::BackendError,
    lang: Lang,
) -> ChatErrorNotice {
    use weft_core::backend::BackendError;
    match err {
        BackendError::NotConfigured(what) => match *what {
            "llm disabled" => chat_notice(
                ChatNoticeKind::Disabled,
                i18n::tr(
                    lang,
                    "요약·질문 LLM이 꺼져 있습니다",
                    "LLM for summaries and chat is disabled",
                ),
                i18n::tr(
                    lang,
                    "현재 '요약 생성(LLM)'이 꺼져 있습니다. '처리 구성'에서 백엔드를 선택하세요.",
                    "LLM is currently disabled. Select a backend under Processing.",
                ),
                vec![ChatShortcut::Processing],
            ),
            "llama-server runtime" => chat_notice(
                ChatNoticeKind::OnDeviceNotConfigured,
                i18n::tr(
                    lang,
                    "llama.cpp 런타임 설치가 필요합니다",
                    "llama.cpp runtime installation required",
                ),
                i18n::tr(
                    lang,
                    "Gemma 4 온디바이스 LLM을 실행할 llama.cpp b13678 런타임이 없습니다. '온디바이스 모델' 탭에서 설치하세요.",
                    "The llama.cpp b13678 runtime is missing for Gemma 4 on-device LLM. Install it under On-Device Models.",
                ),
                vec![ChatShortcut::Models, ChatShortcut::Processing],
            ),
            "macOS LLM model" => chat_notice(
                ChatNoticeKind::OnDeviceNotConfigured,
                i18n::tr(
                    lang,
                    "온디바이스 LLM 모델 설정이 필요합니다",
                    "On-device LLM model setup required",
                ),
                i18n::tr(
                    lang,
                    "선택한 Gemma 4 모델 파일이 없거나 지원되지 않습니다. '온디바이스 모델' 탭에서 모델을 선택·설치하세요.",
                    "The selected Gemma 4 model is missing or unsupported. Select and install it under On-Device Models.",
                ),
                vec![ChatShortcut::Models, ChatShortcut::Processing],
            ),
            "acp" | "acp agent" | "acp command" => chat_notice(
                ChatNoticeKind::AcpNotConfigured,
                i18n::tr(
                    lang,
                    "로컬 ACP 에이전트 설정이 필요합니다",
                    "Local ACP agent setup required",
                ),
                i18n::tr(
                    lang,
                    "에이전트 설치·로그인 상태 또는 사용자 지정 커맨드 경로를 '로컬 ACP 에이전트'에서 확인하세요.",
                    "Check agent installation/login or custom command path under Local ACP Agents.",
                ),
                vec![ChatShortcut::Acp, ChatShortcut::Processing],
            ),
            "key" | "model" => chat_notice(
                ChatNoticeKind::CloudNotConfigured,
                i18n::tr(
                    lang,
                    "클라우드 LLM 설정이 필요합니다",
                    "Cloud LLM configuration required",
                ),
                i18n::tr(
                    lang,
                    "API 키 또는 모델 설정이 비어 있습니다. '클라우드 모델'에서 설정을 완료하세요.",
                    "API key or model configuration is missing. Complete setup under Cloud Models.",
                ),
                vec![ChatShortcut::CloudModels, ChatShortcut::Processing],
            ),
            _ => chat_notice(
                ChatNoticeKind::CloudNotConfigured,
                i18n::tr(
                    lang,
                    "LLM 설정이 완료되지 않았습니다",
                    "LLM is not configured",
                ),
                i18n::tr(
                    lang,
                    "선택된 경로의 주소·키·모델 설정을 '처리 구성' 또는 '클라우드 모델'에서 확인하세요.",
                    "Check the selected backend address, API key, or model under Processing or Cloud Models.",
                ),
                vec![ChatShortcut::Processing, ChatShortcut::CloudModels],
            ),
        },
        BackendError::BlockedByPolicy(reason) => {
            let lower = reason.to_ascii_lowercase();
            if lower.contains("private") {
                chat_notice(
                    ChatNoticeKind::BlockedByPrivateOnly,
                    i18n::tr(
                        lang,
                        "사설망·로컬 전용 정책으로 차단되었습니다",
                        "Blocked by Private / Local Only policy",
                    ),
                    i18n::tr(
                        lang,
                        "현재 전송 정책이 외부 클라우드 질문 전송을 차단했습니다. '처리 구성'에서 정책을 확인하세요.",
                        "The current egress policy blocked outbound cloud chat requests. Review it under Processing.",
                    ),
                    vec![ChatShortcut::Processing, ChatShortcut::Servers],
                )
            } else {
                chat_notice(
                    ChatNoticeKind::BlockedByDeviceOnly,
                    i18n::tr(
                        lang,
                        "전송 정책으로 차단되었습니다",
                        "Blocked by egress policy",
                    ),
                    i18n::tr(
                        lang,
                        "현재 '기기 내 완결' 정책이 원격 질문 전송을 차단했습니다. '처리 구성'에서 전송 정책을 확인하세요.",
                        "The current Device-Only policy blocked remote chat requests. Review your egress policy under Processing.",
                    ),
                    vec![ChatShortcut::Processing],
                )
            }
        }
        BackendError::Retryable(_) => chat_notice(
            ChatNoticeKind::Retryable,
            i18n::tr(
                lang,
                "답변 생성을 잠시 완료하지 못했습니다",
                "Could not generate an answer right now",
            ),
            i18n::tr(
                lang,
                "네트워크 또는 서버 응답이 일시적으로 지연·거절되었습니다. 잠시 후 다시 질문해 보세요.",
                "A temporary network or server issue prevented answering. Please try again shortly.",
            ),
            vec![ChatShortcut::Processing],
        ),
        BackendError::Permanent(_) => chat_notice(
            ChatNoticeKind::Permanent,
            i18n::tr(
                lang,
                "질문 요청이 거절되었습니다",
                "Chat request was rejected",
            ),
            i18n::tr(
                lang,
                "API 키, 모델 이름 또는 서버 주소를 '클라우드 모델'·'처리 구성'에서 확인하세요.",
                "Verify your API key, model name, or server address under Cloud Models or Processing.",
            ),
            vec![ChatShortcut::CloudModels, ChatShortcut::Processing],
        ),
        BackendError::Cancelled => chat_notice(
            ChatNoticeKind::Cancelled,
            i18n::tr(
                lang,
                "답변 생성이 취소되었습니다",
                "Answer generation cancelled",
            ),
            i18n::tr(
                lang,
                "진행 중이던 답변 생성이 취소되었습니다. 필요하면 다시 질문하세요.",
                "Answer generation was cancelled. Ask again if needed.",
            ),
            Vec::new(),
        ),
    }
}

fn classify_chat_engine_error(err: &weft_core::engine::EngineError, lang: Lang) -> ChatErrorNotice {
    use weft_core::engine::EngineError;
    match err {
        EngineError::Backend(be) => classify_chat_backend_error(be, lang),
        other => chat_notice(
            ChatNoticeKind::EngineUnavailable,
            i18n::tr(
                lang,
                "질문을 전송하지 못했습니다",
                "Could not send question",
            ),
            engine_error_message(other, lang),
            Vec::new(),
        ),
    }
}

fn apply_chat_bridge_event(
    thinking: &mut bool,
    chat_error: &mut Option<ChatErrorNotice>,
    event: &state::ChatBridgeEvent,
    lang: Lang,
) -> Option<String> {
    match event {
        state::ChatBridgeEvent::Thinking => {
            *thinking = true;
            *chat_error = None;
            None
        }
        state::ChatBridgeEvent::Answer => {
            *thinking = false;
            *chat_error = None;
            None
        }
        state::ChatBridgeEvent::Failed(err) => {
            *thinking = false;
            let notice = classify_chat_backend_error(err, lang);
            let toast = notice.message.clone();
            *chat_error = Some(notice);
            Some(toast)
        }
    }
}

fn queue_eta_summary(qp: &weft_core::engine::QueueProgress, lang: Lang) -> String {
    if let Some(ms) = qp.eta_ms.filter(|&ms| ms > 0) {
        return match lang {
            Lang::Ko => format!("예상 남은 시간 {}", format_clock_ms(ms as u64)),
            Lang::En => format!("ETA {}", format_clock_ms(ms as u64)),
        };
    }
    if qp.active > 0 || qp.queued > 0 {
        return i18n::tr(lang, "남은 시간 계산 중", "Calculating ETA").into();
    }
    if qp.held > 0 {
        return match lang {
            Lang::Ko => format!("▲ 보류 {}건 확인 필요", qp.held),
            Lang::En => format!("▲ {} held — needs attention", qp.held),
        };
    }
    i18n::tr(lang, "모두 완료됨", "All complete").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_eta_summary_reports_held_instead_of_all_complete() {
        let mut qp = weft_core::engine::QueueProgress::default();
        assert_eq!(queue_eta_summary(&qp, Lang::Ko), "모두 완료됨");
        assert_eq!(queue_eta_summary(&qp, Lang::En), "All complete");

        qp.held = 1;
        assert_eq!(queue_eta_summary(&qp, Lang::Ko), "▲ 보류 1건 확인 필요");
        assert_eq!(
            queue_eta_summary(&qp, Lang::En),
            "▲ 1 held — needs attention"
        );

        qp.queued = 2;
        assert_eq!(queue_eta_summary(&qp, Lang::Ko), "남은 시간 계산 중");

        qp.eta_ms = Some(65_000);
        assert_eq!(queue_eta_summary(&qp, Lang::Ko), "예상 남은 시간 01:05");
    }

    #[test]
    fn processing_backend_gaps_links_to_dedicated_tabs() {
        use state::OnDeviceReadiness;

        let mut secrets = BTreeMap::new();
        let gaps = processing_backend_gaps(
            Backend::Cloud,
            Backend::Cloud,
            EgressPolicy::DeviceOnly,
            false,
            false,
            CloudStt::Deepgram,
            CloudLlm::Custom,
            "",
            &secrets,
            OnDeviceReadiness::ModelMissing,
            OnDeviceReadiness::ModelMissing,
        );
        assert_eq!(gaps.len(), 3);
        assert_eq!(gaps[0].kind, ProcessingGapKind::DeviceOnlyBlocksRemote);
        assert_eq!(gaps[1].kind, ProcessingGapKind::CloudSttKeyMissing);
        assert_eq!(gaps[1].target_tab, SettingsTab::CloudModels);
        assert_eq!(gaps[2].kind, ProcessingGapKind::CustomLlmUrlMissing);
        assert_eq!(gaps[2].target_tab, SettingsTab::CloudModels);

        secrets.insert(SecretKey::Deepgram.as_str(), true);
        let server_gaps = processing_backend_gaps(
            Backend::Server,
            Backend::OnDevice,
            EgressPolicy::Standard,
            false,
            false,
            CloudStt::Deepgram,
            CloudLlm::Gemini,
            "",
            &secrets,
            OnDeviceReadiness::Ready,
            OnDeviceReadiness::Ready,
        );
        assert_eq!(server_gaps.len(), 1);
        assert_eq!(server_gaps[0].target_tab, SettingsTab::Servers);

        let none = processing_backend_gaps(
            Backend::Cloud,
            Backend::Cloud,
            EgressPolicy::Standard,
            true,
            false,
            CloudStt::Deepgram,
            CloudLlm::Custom,
            "http://localhost:11434/v1",
            &secrets,
            OnDeviceReadiness::Ready,
            OnDeviceReadiness::Ready,
        );
        assert!(none.is_empty());

        let on_device_rt_missing = processing_backend_gaps(
            Backend::OnDevice,
            Backend::OnDevice,
            EgressPolicy::DeviceOnly,
            false,
            false,
            CloudStt::Deepgram,
            CloudLlm::Gemini,
            "",
            &secrets,
            OnDeviceReadiness::RuntimeMissing,
            OnDeviceReadiness::RuntimeMissing,
        );
        assert_eq!(on_device_rt_missing.len(), 2);
        assert_eq!(
            on_device_rt_missing[0].kind,
            ProcessingGapKind::OnDeviceSttRuntimeMissing
        );
        assert_eq!(on_device_rt_missing[0].target_tab, SettingsTab::Models);
        assert_eq!(
            on_device_rt_missing[1].kind,
            ProcessingGapKind::OnDeviceLlmRuntimeMissing
        );
        assert_eq!(on_device_rt_missing[1].target_tab, SettingsTab::Models);

        let on_device_model_missing = processing_backend_gaps(
            Backend::OnDevice,
            Backend::OnDevice,
            EgressPolicy::DeviceOnly,
            false,
            false,
            CloudStt::Deepgram,
            CloudLlm::Gemini,
            "",
            &secrets,
            OnDeviceReadiness::ModelMissing,
            OnDeviceReadiness::ModelMissing,
        );
        assert_eq!(on_device_model_missing.len(), 2);
        assert_eq!(
            on_device_model_missing[0].kind,
            ProcessingGapKind::OnDeviceSttModelMissing
        );
        assert_eq!(
            on_device_model_missing[1].kind,
            ProcessingGapKind::OnDeviceLlmModelMissing
        );

        let on_device_ready = processing_backend_gaps(
            Backend::OnDevice,
            Backend::OnDevice,
            EgressPolicy::DeviceOnly,
            false,
            false,
            CloudStt::Deepgram,
            CloudLlm::Gemini,
            "",
            &secrets,
            OnDeviceReadiness::Ready,
            OnDeviceReadiness::Ready,
        );
        assert!(on_device_ready.is_empty());

        let acp_missing = processing_backend_gaps(
            Backend::OnDevice,
            Backend::Acp,
            EgressPolicy::Standard,
            false,
            false,
            CloudStt::Deepgram,
            CloudLlm::Gemini,
            "",
            &secrets,
            OnDeviceReadiness::Ready,
            OnDeviceReadiness::Ready,
        );
        assert_eq!(acp_missing.len(), 1);
        assert_eq!(acp_missing[0].kind, ProcessingGapKind::AcpNotReady);
        assert_eq!(acp_missing[0].target_tab, SettingsTab::Acp);

        let acp_priv = processing_backend_gaps(
            Backend::OnDevice,
            Backend::Acp,
            EgressPolicy::PrivateOnly,
            false,
            true,
            CloudStt::Deepgram,
            CloudLlm::Gemini,
            "",
            &secrets,
            OnDeviceReadiness::Ready,
            OnDeviceReadiness::Ready,
        );
        assert_eq!(acp_priv.len(), 1);
        assert_eq!(acp_priv[0].kind, ProcessingGapKind::PolicyBlocksAcp);
        assert_eq!(acp_priv[0].target_tab, SettingsTab::Processing);

        let acp_ok = processing_backend_gaps(
            Backend::OnDevice,
            Backend::Acp,
            EgressPolicy::Standard,
            false,
            true,
            CloudStt::Deepgram,
            CloudLlm::Gemini,
            "",
            &secrets,
            OnDeviceReadiness::Ready,
            OnDeviceReadiness::Ready,
        );
        assert!(acp_ok.is_empty());
    }

    #[test]
    fn cloud_llm_test_guard_requires_standard_idle_and_configured() {
        for configured in [false, true] {
            for running in [false, true] {
                assert!(!can_test_cloud_llm(
                    EgressPolicy::DeviceOnly,
                    running,
                    configured
                ));
                assert!(!can_test_cloud_llm(
                    EgressPolicy::PrivateOnly,
                    running,
                    configured
                ));
            }
        }
        assert!(!can_test_cloud_llm(EgressPolicy::Standard, false, false));
        assert!(!can_test_cloud_llm(EgressPolicy::Standard, true, false));
        assert!(!can_test_cloud_llm(EgressPolicy::Standard, true, true));
        assert!(can_test_cloud_llm(EgressPolicy::Standard, false, true));

        let mut secrets = BTreeMap::new();
        assert!(!cloud_llm_configured(CloudLlm::Gemini, "", &secrets));
        assert!(!cloud_llm_configured(CloudLlm::OpenAi, "", &secrets));
        assert!(!cloud_llm_configured(CloudLlm::Anthropic, "", &secrets));
        assert!(!cloud_llm_configured(CloudLlm::Custom, "   ", &secrets));
        assert!(cloud_llm_configured(
            CloudLlm::Custom,
            "http://localhost:11434/v1",
            &secrets
        ));
        assert!(!cloud_llm_test_ready(
            CloudLlm::Custom,
            "http://localhost:11434/v1",
            "   ",
            &secrets
        ));
        assert!(cloud_llm_test_ready(
            CloudLlm::Custom,
            "http://localhost:11434/v1",
            "qwen3:8b",
            &secrets
        ));
        secrets.insert(SecretKey::OpenAi.as_str(), true);
        assert!(cloud_llm_configured(CloudLlm::OpenAi, "", &secrets));
        assert!(!cloud_llm_configured(CloudLlm::Gemini, "", &secrets));

        for lang in [Lang::Ko, Lang::En] {
            let dev =
                cloud_test_disabled_reason(EgressPolicy::DeviceOnly, CloudLlm::OpenAi, true, lang)
                    .unwrap();
            let priv_only =
                cloud_test_disabled_reason(EgressPolicy::PrivateOnly, CloudLlm::OpenAi, true, lang)
                    .unwrap();
            let no_key =
                cloud_test_disabled_reason(EgressPolicy::Standard, CloudLlm::OpenAi, false, lang)
                    .unwrap();
            let no_url =
                cloud_test_disabled_reason(EgressPolicy::Standard, CloudLlm::Custom, false, lang)
                    .unwrap();
            for msg in [dev, priv_only, no_key, no_url] {
                assert!(!msg.contains("저장 · 보안"));
                assert!(!msg.contains("Storage & Security"));
            }
            match lang {
                Lang::Ko => {
                    assert!(dev.contains("처리 구성"));
                    assert!(priv_only.contains("처리 구성"));
                    assert!(priv_only.contains("사설망·로컬 전용"));
                    assert!(no_key.contains("API 키"));
                    assert!(no_url.contains("URL"));
                }
                Lang::En => {
                    assert!(dev.contains("Processing"));
                    assert!(priv_only.contains("Processing"));
                    assert!(priv_only.contains("Private / Local Only"));
                    assert!(no_key.contains("API key"));
                    assert!(no_url.contains("URL"));
                }
            }
        }
        assert!(
            cloud_test_disabled_reason(EgressPolicy::Standard, CloudLlm::OpenAi, true, Lang::Ko)
                .is_none()
        );
    }

    #[test]
    fn speech_language_labels_are_localized_consistently() {
        assert_eq!(speech_language_label("", Lang::En), "Auto Detect");
        assert_eq!(speech_language_label("ko", Lang::En), "Korean");
        assert_eq!(speech_language_label("en", Lang::En), "English");
        assert_eq!(speech_language_label("ja", Lang::En), "Japanese");
        assert_eq!(speech_language_label("zh", Lang::En), "Chinese");
        assert_eq!(speech_language_label("", Lang::Ko), "자동 감지");
        assert_eq!(speech_language_label("ko", Lang::Ko), "한국어");
        assert_eq!(speech_language_label("en", Lang::Ko), "영어");
        assert_eq!(speech_language_label("ja", Lang::Ko), "일본어");
        assert_eq!(speech_language_label("zh", Lang::Ko), "중국어");
    }

    #[test]
    fn sd_error_messages_are_user_friendly_without_raw_debug() {
        use weft_core::sdcard::SdError;

        let cases = [
            SdError::Stalled,
            SdError::Incomplete {
                received: 120,
                expected: 256,
            },
            SdError::Empty,
            SdError::Device(9),
            SdError::Disk,
        ];
        for err in cases {
            let debug = format!("{err:?}");
            for lang in [Lang::Ko, Lang::En] {
                let msg = sd_error_message(&err, lang);
                assert!(!msg.trim().is_empty());
                assert!(!msg.contains(&debug), "raw debug leaked: {msg}");
                assert!(!msg.contains("SdError"));
                assert!(!msg.contains("Incomplete {"));
                assert!(!msg.contains("Device("));
            }
            let en = sd_error_message(&err, Lang::En);
            assert!(
                !en.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                "unexpected hangul in en message: {en}"
            );
        }
        assert!(
            sd_error_message(
                &SdError::Incomplete {
                    received: 120,
                    expected: 256
                },
                Lang::Ko
            )
            .contains("120/256")
        );
        assert!(sd_error_message(&SdError::Device(9), Lang::En).contains("code 9"));
    }

    #[test]
    fn empty_input_guard_trims_and_localizes_messages() {
        for kind in [
            EmptyInputKind::Memory,
            EmptyInputKind::Task,
            EmptyInputKind::Chat,
        ] {
            assert!(validate_non_empty_input("   \t ", kind, Lang::Ko).is_err());
            assert!(validate_non_empty_input("", kind, Lang::En).is_err());
            assert_eq!(
                validate_non_empty_input("  hello  ", kind, Lang::En),
                Ok("hello".to_owned())
            );
            let en = validate_non_empty_input("", kind, Lang::En).unwrap_err();
            assert!(!en.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)));
        }
    }

    #[test]
    fn task_due_date_parser_validates_format_leap_year_time_and_roundtrips() {
        let kst = |_: i64| 9 * 60;
        assert_eq!(parse_task_due_date_input("   ", kst), Ok(None));

        let ms_default_time = parse_task_due_date_input("2027-03-15", kst)
            .unwrap()
            .unwrap();
        assert_eq!(
            format_task_due_date(ms_default_time, 9 * 60),
            "2027-03-15 09:00"
        );

        let ms_exact = parse_task_due_date_input("2024-02-29 18:45", kst)
            .unwrap()
            .unwrap();
        assert_eq!(format_task_due_date(ms_exact, 9 * 60), "2024-02-29 18:45");

        assert_eq!(
            parse_task_due_date_input("2027-02-29", kst),
            Err(TaskDueParseError::InvalidDate)
        );
        assert_eq!(
            parse_task_due_date_input("2027-13-01", kst),
            Err(TaskDueParseError::InvalidDate)
        );
        assert_eq!(
            parse_task_due_date_input("2027-03-15 24:00", kst),
            Err(TaskDueParseError::InvalidTime)
        );
        assert_eq!(
            parse_task_due_date_input("2027/03/15", kst),
            Err(TaskDueParseError::InvalidFormat)
        );
        assert_eq!(
            parse_task_due_date_input("1969-12-31", kst),
            Err(TaskDueParseError::OutOfRange)
        );
        assert_eq!(
            parse_task_due_date_input("2027-03-15 09:00 extra", kst),
            Err(TaskDueParseError::InvalidFormat)
        );

        let tmr = tomorrow_morning_ms(ms_default_time, kst);
        assert_eq!(format_task_due_date(tmr, 9 * 60), "2027-03-16 09:00");
    }

    #[test]
    fn sort_tasks_and_overdue_match_android_order() {
        let mk = |id: &str, due: Option<i64>, created: i64, done: bool| Task {
            id: id.into(),
            title: id.into(),
            description: None,
            due_date: due,
            created_at: created,
            source_conversation_id: None,
            is_completed: done,
            notification_id: 1,
        };
        let tasks = vec![
            mk("undated-old", None, 10, false),
            mk("undated-new", None, 30, false),
            mk("late", Some(500), 20, false),
            mk("early", Some(100), 5, false),
            mk("done-old", Some(50), 1, true),
            mk("done-new", None, 40, true),
        ];
        let (pending, completed) = sort_tasks_for_display(&tasks);
        assert_eq!(
            pending.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["early", "late", "undated-new", "undated-old"]
        );
        assert_eq!(
            completed.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["done-new", "done-old"]
        );
        assert!(is_task_overdue(&pending[0], 200));
        assert!(!is_task_overdue(&pending[1], 200));
        assert!(!is_task_overdue(&completed[1], 200));
    }

    #[test]
    fn chat_llm_blocker_detects_disabled_policy_and_missing_config() {
        use state::OnDeviceReadiness;

        let secrets = BTreeMap::new();
        let disabled = chat_llm_blocker(
            Backend::Disabled,
            &[],
            true,
            EgressPolicy::Standard,
            false,
            false,
            OnDeviceReadiness::Unsupported,
            CloudLlm::OpenAi,
            "",
            "",
            &secrets,
            Lang::Ko,
        )
        .unwrap();
        assert_eq!(disabled.kind, ChatNoticeKind::Disabled);
        assert!(disabled.shortcuts.contains(&ChatShortcut::Processing));

        let dev_blocked = chat_llm_blocker(
            Backend::Cloud,
            &[],
            false,
            EgressPolicy::DeviceOnly,
            false,
            false,
            OnDeviceReadiness::Unsupported,
            CloudLlm::OpenAi,
            "",
            "",
            &secrets,
            Lang::Ko,
        )
        .unwrap();
        assert_eq!(dev_blocked.kind, ChatNoticeKind::BlockedByDeviceOnly);
        assert!(dev_blocked.shortcuts.contains(&ChatShortcut::Processing));

        let priv_blocked = chat_llm_blocker(
            Backend::Cloud,
            &[],
            false,
            EgressPolicy::PrivateOnly,
            false,
            false,
            OnDeviceReadiness::Unsupported,
            CloudLlm::OpenAi,
            "",
            "",
            &secrets,
            Lang::En,
        )
        .unwrap();
        assert_eq!(priv_blocked.kind, ChatNoticeKind::BlockedByPrivateOnly);
        assert!(priv_blocked.shortcuts.contains(&ChatShortcut::Processing));

        // PrivateOnly에서도 활성 자체 서버 Fallback이 있으면 질문 가능.
        assert!(
            chat_llm_blocker(
                Backend::Cloud,
                &[Backend::Server],
                false,
                EgressPolicy::PrivateOnly,
                true,
                false,
                OnDeviceReadiness::Unsupported,
                CloudLlm::OpenAi,
                "",
                "",
                &secrets,
                Lang::Ko,
            )
            .is_none()
        );

        let cloud_missing = chat_llm_blocker(
            Backend::Cloud,
            &[],
            false,
            EgressPolicy::Standard,
            false,
            false,
            OnDeviceReadiness::Unsupported,
            CloudLlm::OpenAi,
            "",
            "",
            &secrets,
            Lang::Ko,
        )
        .unwrap();
        assert_eq!(cloud_missing.kind, ChatNoticeKind::CloudNotConfigured);
        assert!(cloud_missing.shortcuts.contains(&ChatShortcut::CloudModels));

        let mut ok_secrets = BTreeMap::new();
        ok_secrets.insert(SecretKey::OpenAi.as_str(), true);
        assert!(
            chat_llm_blocker(
                Backend::Cloud,
                &[],
                false,
                EgressPolicy::Standard,
                false,
                false,
                OnDeviceReadiness::Unsupported,
                CloudLlm::OpenAi,
                "",
                "",
                &ok_secrets,
                Lang::Ko,
            )
            .is_none()
        );

        // ACP는 준비 상태와 Standard 정책을 모두 만족할 때만 질문 가능.
        let acp_missing = chat_llm_blocker(
            Backend::Acp,
            &[],
            false,
            EgressPolicy::Standard,
            false,
            false,
            OnDeviceReadiness::Unsupported,
            CloudLlm::OpenAi,
            "",
            "",
            &secrets,
            Lang::Ko,
        )
        .unwrap();
        assert_eq!(acp_missing.kind, ChatNoticeKind::AcpNotConfigured);
        assert_eq!(acp_missing.shortcuts[0], ChatShortcut::Acp);

        assert!(
            chat_llm_blocker(
                Backend::Acp,
                &[],
                false,
                EgressPolicy::Standard,
                false,
                true,
                OnDeviceReadiness::Unsupported,
                CloudLlm::OpenAi,
                "",
                "",
                &secrets,
                Lang::Ko,
            )
            .is_none()
        );

        let acp_priv = chat_llm_blocker(
            Backend::Acp,
            &[],
            false,
            EgressPolicy::PrivateOnly,
            false,
            true,
            OnDeviceReadiness::Unsupported,
            CloudLlm::OpenAi,
            "",
            "",
            &secrets,
            Lang::En,
        )
        .unwrap();
        assert_eq!(acp_priv.kind, ChatNoticeKind::BlockedByPrivateOnly);
        assert!(acp_priv.title.contains("ACP"));

        let acp_dev = chat_llm_blocker(
            Backend::Acp,
            &[],
            false,
            EgressPolicy::DeviceOnly,
            false,
            true,
            OnDeviceReadiness::Unsupported,
            CloudLlm::OpenAi,
            "",
            "",
            &secrets,
            Lang::En,
        )
        .unwrap();
        assert_eq!(acp_dev.kind, ChatNoticeKind::BlockedByDeviceOnly);

        // OnDevice LLM은 모델+런타임이 준비됐으면 DeviceOnly 포함 모든 정책에서 차단 없음.
        for policy in [
            EgressPolicy::Standard,
            EgressPolicy::PrivateOnly,
            EgressPolicy::DeviceOnly,
        ] {
            assert!(
                chat_llm_blocker(
                    Backend::OnDevice,
                    &[],
                    false,
                    policy,
                    false,
                    false,
                    OnDeviceReadiness::Ready,
                    CloudLlm::OpenAi,
                    "",
                    "",
                    &secrets,
                    Lang::En,
                )
                .is_none()
            );
        }

        for unready in [
            OnDeviceReadiness::ModelMissing,
            OnDeviceReadiness::RuntimeMissing,
            OnDeviceReadiness::Unsupported,
        ] {
            let notice = chat_llm_blocker(
                Backend::OnDevice,
                &[],
                false,
                EgressPolicy::DeviceOnly,
                false,
                false,
                unready,
                CloudLlm::OpenAi,
                "",
                "",
                &secrets,
                Lang::En,
            )
            .unwrap();
            assert_eq!(notice.kind, ChatNoticeKind::OnDeviceNotConfigured);
            assert_eq!(notice.shortcuts[0], ChatShortcut::Models);
            if unready == OnDeviceReadiness::RuntimeMissing {
                assert!(notice.title.contains("llama.cpp"));
            }
        }

        let rt_err = classify_chat_backend_error(
            &weft_core::backend::BackendError::NotConfigured("llama-server runtime"),
            Lang::En,
        );
        assert_eq!(rt_err.kind, ChatNoticeKind::OnDeviceNotConfigured);
        assert_eq!(rt_err.shortcuts[0], ChatShortcut::Models);
        let model_err = classify_chat_backend_error(
            &weft_core::backend::BackendError::NotConfigured("macOS LLM model"),
            Lang::Ko,
        );
        assert_eq!(model_err.kind, ChatNoticeKind::OnDeviceNotConfigured);
        assert_eq!(model_err.shortcuts[0], ChatShortcut::Models);
    }

    #[test]
    fn live_on_device_banner_state_branches_accurately() {
        use state::OnDeviceReadiness;

        assert_eq!(
            live_on_device_banner_state(
                weft_core::backend::tinyasr::MODEL_ID,
                OnDeviceReadiness::Ready
            ),
            LiveOnDeviceBanner::None
        );
        assert_eq!(
            live_on_device_banner_state(
                weft_core::backend::tinyasr::MODEL_ID,
                OnDeviceReadiness::ModelMissing
            ),
            LiveOnDeviceBanner::TinyAsrModelMissing
        );
        assert_eq!(
            live_on_device_banner_state(COHERE_STT_MODEL_ID, OnDeviceReadiness::ModelMissing),
            LiveOnDeviceBanner::CohereModelMissing
        );
        assert_eq!(
            live_on_device_banner_state(COHERE_STT_MODEL_ID, OnDeviceReadiness::RuntimeMissing),
            LiveOnDeviceBanner::CohereRuntimeMissing
        );
        assert_eq!(
            live_on_device_banner_state(WHISPER_TURBO_MODEL_ID, OnDeviceReadiness::ModelMissing),
            LiveOnDeviceBanner::WhisperModelMissing
        );
        assert_eq!(
            live_on_device_banner_state(WHISPER_TURBO_MODEL_ID, OnDeviceReadiness::RuntimeMissing),
            LiveOnDeviceBanner::WhisperRuntimeMissing
        );
        assert_eq!(
            live_on_device_banner_state(SENSEVOICE_MODEL_ID, OnDeviceReadiness::ModelMissing),
            LiveOnDeviceBanner::SherpaModelMissing
        );
        assert_eq!(
            live_on_device_banner_state(SENSEVOICE_MODEL_ID, OnDeviceReadiness::RuntimeMissing),
            LiveOnDeviceBanner::SherpaRuntimeMissing
        );
        assert_eq!(
            live_on_device_banner_state(
                crate::platform::offline_models::NEMOTRON_560MS_MODEL_ID,
                OnDeviceReadiness::RuntimeMissing
            ),
            LiveOnDeviceBanner::SherpaRuntimeMissing
        );
        assert_eq!(
            live_on_device_banner_state(QWEN3_ASR_1_7B_MODEL_ID, OnDeviceReadiness::RuntimeMissing),
            LiveOnDeviceBanner::CohereRuntimeMissing
        );
        assert_eq!(
            live_on_device_banner_state("", OnDeviceReadiness::Unsupported),
            LiveOnDeviceBanner::Unsupported
        );
        assert_eq!(
            selected_on_device_badge_state(OnDeviceReadiness::Ready),
            SelectedBadgeState::InUse
        );
        assert_eq!(
            selected_on_device_badge_state(OnDeviceReadiness::ModelMissing),
            SelectedBadgeState::ModelRequired
        );
        assert_eq!(
            selected_on_device_badge_state(OnDeviceReadiness::Unsupported),
            SelectedBadgeState::ModelRequired
        );
        assert_eq!(
            selected_on_device_badge_state(OnDeviceReadiness::RuntimeMissing),
            SelectedBadgeState::RuntimeRequired
        );
        assert_eq!(
            on_device_llm_summary_text("", OnDeviceReadiness::Unsupported, Lang::En),
            "Not Selected"
        );
        assert_eq!(
            on_device_llm_summary_text("   ", OnDeviceReadiness::Unsupported, Lang::Ko),
            "미선택"
        );
        assert!(
            on_device_llm_summary_text(
                crate::platform::offline_models::GEMMA_12B_MODEL_ID,
                OnDeviceReadiness::RuntimeMissing,
                Lang::En
            )
            .contains("Runtime Missing")
        );
        assert_eq!(
            on_device_stt_processing_desc(
                weft_core::backend::tinyasr::MODEL_ID,
                OnDeviceReadiness::Ready,
                Lang::En
            ),
            "Selected built-in model is ready."
        );
        assert_eq!(
            on_device_stt_processing_desc(
                weft_core::backend::tinyasr::MODEL_ID,
                OnDeviceReadiness::Ready,
                Lang::Ko
            ),
            "선택된 내장 모델이 준비되었습니다."
        );
        assert_eq!(
            on_device_stt_processing_desc(COHERE_STT_MODEL_ID, OnDeviceReadiness::Ready, Lang::En),
            "Selected model and runtime are ready."
        );
        assert_eq!(
            offline_model_installed_desc(COHERE_STT_MODEL_ID, false, false, Lang::En),
            "Model installed. Install llama.cpp runtime below to run."
        );
        assert_eq!(
            offline_model_installed_desc(COHERE_STT_MODEL_ID, false, false, Lang::Ko),
            "모델 설치 완료. 아래에서 llama.cpp 런타임을 설치하면 바로 실행됩니다."
        );
        assert_eq!(
            offline_model_installed_desc(
                crate::platform::offline_models::GEMMA_12B_MODEL_ID,
                false,
                false,
                Lang::En
            ),
            "Model installed. Install llama.cpp runtime below to run."
        );
        assert_eq!(
            offline_model_installed_desc(COHERE_STT_MODEL_ID, true, false, Lang::En),
            "Installed (shared store) · Ready to share with weft-server."
        );
        assert_eq!(
            offline_model_installed_desc(WHISPER_TURBO_MODEL_ID, false, false, Lang::En),
            "Installed (shared store) · Ready to share with weft-server."
        );
        assert_eq!(
            offline_model_installed_desc(SENSEVOICE_MODEL_ID, true, false, Lang::En),
            "Model installed. Install sherpa-onnx v2.0.4 runtime below to run."
        );
        assert_eq!(
            offline_model_installed_desc(SENSEVOICE_MODEL_ID, false, true, Lang::Ko),
            "설치됨 (공용 저장소) · weft-server와 공유할 수 있습니다."
        );
    }

    #[test]
    fn acp_helpers_localize_without_hangul_in_english_and_validate_custom_command() {
        let contains_hangul = |s: &str| {
            s.chars().any(|c| {
                ('\u{ac00}'..='\u{d7a3}').contains(&c) || ('\u{3130}'..='\u{318f}').contains(&c)
            })
        };
        for id in prefs::ACP_PRESET_IDS {
            assert!(!acp_preset_label(id, Lang::Ko).is_empty());
            assert!(!contains_hangul(acp_preset_label(id, Lang::En)));
            assert!(!contains_hangul(acp_preset_detail(id, Lang::En)));
        }
        let missing_status =
            weft_core::backend::acp::custom_status(&weft_core::backend::acp::CustomCommand {
                program: "/nonexistent/weft-acp-check".into(),
                args: vec!["--secret-arg".into()],
            });
        assert!(!missing_status.ready);
        let en_missing = acp_missing_message(&missing_status, Lang::En);
        assert!(!contains_hangul(&en_missing));
        assert!(!en_missing.contains("--secret-arg"));
        assert!(!contains_hangul(acp_notice_message(
            &missing_status,
            Lang::En
        )));
        assert!(
            acp_test_disabled_reason(
                EgressPolicy::Standard,
                "custom",
                Some(&missing_status),
                Lang::En
            )
            .is_some()
        );
        assert!(
            acp_test_disabled_reason(EgressPolicy::PrivateOnly, "opencode", None, Lang::En)
                .is_some()
        );
        assert!(
            acp_test_disabled_reason(EgressPolicy::DeviceOnly, "opencode", None, Lang::En)
                .is_some()
        );
        let err_notice = classify_chat_backend_error(
            &weft_core::backend::BackendError::NotConfigured("acp command"),
            Lang::En,
        );
        assert_eq!(err_notice.kind, ChatNoticeKind::AcpNotConfigured);
        assert_eq!(err_notice.shortcuts[0], ChatShortcut::Acp);
    }

    #[test]
    fn chat_bridge_event_state_and_error_classification_hide_secrets() {
        use weft_core::backend::BackendError;

        let mut thinking = false;
        let mut err = None;
        assert!(
            apply_chat_bridge_event(
                &mut thinking,
                &mut err,
                &state::ChatBridgeEvent::Thinking,
                Lang::Ko
            )
            .is_none()
        );
        assert!(thinking);
        assert!(err.is_none());

        assert!(
            apply_chat_bridge_event(
                &mut thinking,
                &mut err,
                &state::ChatBridgeEvent::Answer,
                Lang::Ko
            )
            .is_none()
        );
        assert!(!thinking);
        assert!(err.is_none());

        thinking = true;
        let secret = "sk-super-secret-value";
        let toast = apply_chat_bridge_event(
            &mut thinking,
            &mut err,
            &state::ChatBridgeEvent::Failed(BackendError::Permanent(secret.into())),
            Lang::En,
        )
        .unwrap();
        assert!(!thinking);
        assert!(!toast.contains(secret));
        assert!(!toast.contains("Permanent("));
        let notice = err.unwrap();
        assert_eq!(notice.kind, ChatNoticeKind::Permanent);
        assert!(notice.shortcuts.contains(&ChatShortcut::CloudModels));
        assert!(notice.shortcuts.contains(&ChatShortcut::Processing));
        assert!(
            !notice
                .message
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c))
        );
    }

    #[test]
    fn data_action_error_messages_are_localized_without_hangul_in_english() {
        for action in [
            DataAction::AddMemory,
            DataAction::EditMemory,
            DataAction::DeleteMemory,
            DataAction::AddTask,
            DataAction::EditTask,
            DataAction::ToggleTask,
            DataAction::DeleteTask,
            DataAction::OpenSourceConversation,
        ] {
            let ko = data_action_error_message(action, Lang::Ko);
            let en = data_action_error_message(action, Lang::En);
            assert!(!ko.trim().is_empty());
            assert!(!en.trim().is_empty());
            assert!(!en.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)));
        }
    }

    #[test]
    fn engine_and_mcp_error_messages_do_not_leak_paths_or_secrets() {
        use weft_core::engine::EngineError;
        use weft_core::platform::PlatformError;

        let secret_path = "/Users/alice/private/sk-secret-token";
        let io_err = EngineError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            secret_path,
        ));
        for err in [
            EngineError::Busy,
            EngineError::UnsupportedCodec,
            EngineError::NothingPending,
            EngineError::Stopped,
            io_err,
        ] {
            for lang in [Lang::Ko, Lang::En] {
                let msg = engine_error_message(&err, lang);
                assert!(!msg.trim().is_empty());
                assert!(!msg.contains(secret_path));
                assert!(!msg.contains("sk-secret-token"));
                assert!(!msg.contains("PermissionDenied"));
            }
        }

        for err in [
            PlatformError::AccessLost(secret_path.into()),
            PlatformError::Failed(secret_path.into()),
        ] {
            for lang in [Lang::Ko, Lang::En] {
                let msg = mcp_token_error_message(&err, lang);
                assert!(!msg.trim().is_empty());
                assert!(!msg.contains(secret_path));
                assert!(!msg.contains("sk-secret-token"));
                assert!(!msg.contains("AccessLost"));
                assert!(!msg.contains("Failed("));
            }
        }
    }

    #[test]
    fn memories_and_tasks_store_round_trip_preserves_metadata() {
        let store = weft_core::store::Store::open_in_memory().unwrap();
        let mem = Memory {
            id: "mem-1".into(),
            content: "Initial memory".into(),
            category: "fact".into(),
            created_at: 1_700_000_000_000,
            source_conversation_id: Some("conv-42".into()),
        };
        store.save_memory(&mem).unwrap();
        store.update_memory("mem-1", "Updated memory").unwrap();
        let mems = store.memories().unwrap();
        assert_eq!(mems.len(), 1);
        assert_eq!(mems[0].content, "Updated memory");
        assert_eq!(mems[0].category, "fact");
        assert_eq!(mems[0].created_at, 1_700_000_000_000);
        assert_eq!(mems[0].source_conversation_id.as_deref(), Some("conv-42"));
        store.delete_memory("mem-1").unwrap();
        assert!(store.memories().unwrap().is_empty());

        let kst = |_: i64| 9 * 60;
        let due_ms = parse_task_due_date_input("2027-04-10 14:30", kst)
            .unwrap()
            .unwrap();
        let task = Task {
            id: "task-1".into(),
            title: "Draft report".into(),
            description: Some("Keep this note".into()),
            due_date: None,
            created_at: 1_700_000_000_000,
            source_conversation_id: Some("conv-99".into()),
            is_completed: false,
            notification_id: 77,
        };
        store.save_task(&task).unwrap();
        let existing = store.task("task-1").unwrap().unwrap();
        let updated = Task {
            title: "Finalize report".into(),
            due_date: Some(due_ms),
            ..existing
        };
        store.save_task(&updated).unwrap();
        let loaded = store.task("task-1").unwrap().unwrap();
        assert_eq!(loaded.title, "Finalize report");
        assert_eq!(loaded.due_date, Some(due_ms));
        assert_eq!(loaded.description.as_deref(), Some("Keep this note"));
        assert_eq!(loaded.source_conversation_id.as_deref(), Some("conv-99"));
        assert_eq!(loaded.notification_id, 77);

        // 기한 해제 + 완료 토글 + 삭제.
        let cleared = Task {
            due_date: parse_task_due_date_input("", kst).unwrap(),
            ..loaded
        };
        store.save_task(&cleared).unwrap();
        assert_eq!(store.task("task-1").unwrap().unwrap().due_date, None);
        store.set_task_completed("task-1", true).unwrap();
        assert!(store.task("task-1").unwrap().unwrap().is_completed);
        store.delete_task("task-1").unwrap();
        assert!(store.tasks().unwrap().is_empty());
    }

    #[test]
    fn engine_ask_with_disabled_llm_routes_answer_failed_to_chat_notice() {
        use weft_core::{
            backend::{BackendError, BackendResult, LlmBackend, SttBackend},
            engine::{Engine, Platform},
            platform::{OnDevice, PlatformResult, SecretStore, VaultFolder},
        };

        struct EmptySecrets;
        impl SecretStore for EmptySecrets {
            fn get(&self, _key: &str) -> PlatformResult<Option<String>> {
                Ok(None)
            }
            fn set(&self, _key: &str, _value: &str) -> PlatformResult<()> {
                Ok(())
            }
        }
        struct EmptyVault;
        impl VaultFolder for EmptyVault {
            fn read(&self, _path: &str) -> PlatformResult<Option<Vec<u8>>> {
                Ok(None)
            }
            fn write(&self, _path: &str, _bytes: &[u8]) -> PlatformResult<()> {
                Ok(())
            }
            fn delete(&self, _path: &str) -> PlatformResult<()> {
                Ok(())
            }
        }
        struct NoOnDevice;
        impl OnDevice for NoOnDevice {
            fn stt(&self, _model: &str) -> BackendResult<Box<dyn SttBackend>> {
                Err(BackendError::NotConfigured("stt model"))
            }
            fn llm(&self, _model: &str) -> BackendResult<Box<dyn LlmBackend>> {
                Err(BackendError::NotConfigured("macOS LLM model"))
            }
        }

        let dir = std::env::temp_dir().join(format!("weft-wf06-test-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let feed = Arc::new(Mutex::new(state::EngineEventFeed::default()));
        let feed_cb = feed.clone();
        let engine = Engine::open(
            &dir,
            Platform {
                secrets: Box::new(EmptySecrets),
                vault: Box::new(EmptyVault),
                on_device: Box::new(NoOnDevice),
                listener: Box::new(move |ev| {
                    if let Ok(mut f) = feed_cb.lock() {
                        state::route_engine_event(&mut f, ev);
                    }
                }),
            },
        )
        .unwrap();
        let mut settings = engine.settings().unwrap();
        settings.llm = Backend::Disabled;
        engine.save_settings(&settings).unwrap();

        let mut thinking = true;
        let mut chat_error = None;
        engine.ask("What happened?").unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got_events = Vec::new();
        while Instant::now() < deadline {
            if let Ok(mut f) = feed.lock()
                && !f.chat_events.is_empty()
            {
                got_events = std::mem::take(&mut f.chat_events);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            matches!(got_events.as_slice(), [state::ChatBridgeEvent::Failed(_)]),
            "unexpected chat events: {got_events:?}"
        );
        let toast =
            apply_chat_bridge_event(&mut thinking, &mut chat_error, &got_events[0], Lang::En);
        assert!(!thinking);
        assert!(toast.is_some());
        let notice = chat_error.unwrap();
        assert!(notice.shortcuts.contains(&ChatShortcut::Processing));
        assert!(!notice.message.contains("NotConfigured"));

        let msgs = engine.with_store(|s| s.chat(10)).unwrap();
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].is_user);
        assert_eq!(msgs[0].text, "What happened?");

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
