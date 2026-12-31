//! Weft macOS 데스크톱 앱(GPUI 0.3.0) — 실제 OS 런타임 통합 셸.

mod assets;
mod i18n;
mod menus;
mod platform;
mod state;
mod theme;
mod transcribe;
mod ui;
mod vad_chunker;

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::FluentBuilder, px, size,
};
use weft_core::{
    audio::{AudioLevel, MAX_GAIN_DB, MIN_GAIN_DB},
    backup::{self, ImportMode},
    diarization::SpeakerProfile,
    engine::Engine,
    model::{
        Backend, ChatMessage, Conversation, ConversationSummary, DayBucket, Marker, MarkerKind,
        Memory, Source, Task, new_id,
    },
    platform::SecretStore,
    replacements::ReplacementRule,
    settings::{CloudLlm, CloudStt, EgressPolicy, SecretKey, ServerProfile},
    store::Job,
    transcript_format::{CopyOptions, CopyPreset},
};

use crate::{
    i18n::{Key, Lang, t},
    menus::{
        About, AddBookmark, BringAllToFront, CloseWindow, CopyTranscript, ExportBackup, Find,
        HideApp, HideOthers, ImportBackup, ImportFile, Minimize, OpenMainWindow, OpenSettings,
        PauseResume, PolicyDeviceOnly, PolicyPrivateOnly, PolicyStandard, Quit, ShowAll,
        ShowLicenses, ShowPrivacy, ShowShortcuts, SourceMicAndSystem, SourceMicOnly, SourceOmiBle,
        SourceSystemOnly, ToggleFullscreen, ToggleRecording, ToggleScreenShareHide, ToggleSidebar,
        ViewCalendar, ViewChat, ViewHistory, ViewLive, ViewMemories, ViewTasks, ZoomIn, ZoomOut,
        ZoomReset, ZoomWindow,
    },
    platform::{
        audio_capture::{MicCaptureHandle, list_cpal_input_devices},
        audio_import,
        audio_input::AudioInputDevice,
        audio_player::AudioPlayer,
        ble::{OmiBleAdapter, OmiCentralManager, bluetooth_auth_state, omi_gatt_ids},
        calendar::{
            CalendarAuthState, CalendarEvent, LocalCalendar, civil_from_unix_ms, filter_events,
            list_local_calendars, month_grid_cells, query_calendar_auth_state, query_events_safe,
            request_calendar_access,
        },
        keychain::KeychainSecrets,
        menubar::{MenuCommand, QueueCounts, StatusBarItem, WidgetSnapshot, parse_weft_url},
        model_download::{
            TINYASR_HELPER_PACKS, TINYASR_LANGUAGE_PACKS, download_pack_verified, pack_installed,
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
    Calendar,
    Replacements,
    Queue,
    Vault,
    Mcp,
    Backup,
    Stats,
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

fn settings_tab_description(tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::General => {
            "앱 표시 언어(기본: OS 설정, 비한국어는 English)와 모든 녹음 수집원에 공통 적용되는 원본 오디오 보관 기간을 설정합니다."
        }
        SettingsTab::Processing => {
            "음성을 글자로 바꾸고(STT) 요약(LLM)할 엔진과 외부 전송 차단 정책, 자체 서버·API 키를 고릅니다."
        }
        SettingsTab::Audio => {
            "마이크·시스템 소리 캡처(Process Tap)·Omi BLE 웨어러블 장치 연결과 진단 상태를 확인합니다."
        }
        SettingsTab::Models => {
            "인터넷 없이 기기 안에서 바로 전사할 수 있는 TinyASR 언어팩(38개)과 기능성 모델을 설치합니다."
        }
        SettingsTab::Calendar => {
            "macOS 로컬 캘린더 일정을 원래 색상과 함께 읽기 전용으로 표시하고, 선택적으로 요약 참고 맥락에 포함할지 고릅니다."
        }
        SettingsTab::Replacements => {
            "자주 틀리는 고유명사(용어 힌트)와 자동 치환 규칙을 관리해 전사 정확도를 높입니다."
        }
        SettingsTab::Queue => {
            "전사·요약·노트 저장 중 대기하거나 보류된 작업을 확인하고 다시 시도합니다."
        }
        SettingsTab::Vault => {
            "대화와 날짜별 요약을 Markdown(.md)으로 저장할 Obsidian 폴더와 경로 규칙을 Android와 동등하게 관리합니다."
        }
        SettingsTab::Mcp => {
            "로컬(127.0.0.1:7444)에서만 동작하는 읽기 전용 MCP 서버를 켜고 끄거나 토큰을 발급·폐기합니다."
        }
        SettingsTab::Backup => {
            "대화·메모리·태스크·설정을 JSON 백업 파일로 내보내거나 합쳐 가져옵니다."
        }
        SettingsTab::Stats => "현재 로컬 데이터베이스에 저장된 기록 건수를 한눈에 확인합니다.",
        SettingsTab::Speakers => {
            "현재는 이름 사전(수동 등록·변경·삭제)으로 동작합니다. 실제 음성 샘플·임베딩 자동 매칭은 DQ-2 평가 후 연결됩니다."
        }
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

fn retention_label(ret: weft_core::settings::AudioRetention) -> &'static str {
    match ret {
        weft_core::settings::AudioRetention::DeleteAfterTranscribe => "즉시 삭제",
        weft_core::settings::AudioRetention::Keep1Day => "1일",
        weft_core::settings::AudioRetention::Keep7Days => "7일",
        weft_core::settings::AudioRetention::Keep30Days => "30일",
        weft_core::settings::AudioRetention::KeepUntilDeleted => "직접 삭제",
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

fn source_id(mode: CaptureMode) -> &'static str {
    match mode {
        CaptureMode::MicOnly => "mic",
        CaptureMode::SystemOnly => "system",
        CaptureMode::MicAndSystem => "mic_and_system",
        CaptureMode::OmiBle => "omi_ble",
    }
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

struct WeftView {
    engine: Option<Arc<Engine>>,
    engine_feed: Option<Arc<Mutex<state::EngineEventFeed>>>,
    mcp: weft_core::mcp::Mcp,
    mcp_last_token: Option<String>,
    allow_loopback_mcp: bool,
    live_partial: String,
    live_segments: Vec<weft_core::model::Segment>,
    status_item: Option<StatusBarItem>,
    mic_handle: Option<MicCaptureHandle>,
    tap_handle: Option<ProcessTapCaptureHandle>,
    tap_error: Option<String>,
    ble_central: Option<OmiCentralManager>,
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
    mic_stop_flag: Arc<AtomicBool>,
    live_audio_stats: Arc<Mutex<LiveAudioStats>>,
    page: Page,
    settings_tab: SettingsTab,
    lang: Lang,
    root_focus: FocusHandle,
    zoom_level: f32,
    sidebar_open: bool,
    hide_screen_share: bool,
    recording: bool,
    paused: bool,
    capture_mode: CaptureMode,
    egress_policy: EgressPolicy,
    stt_backend: Backend,
    llm_backend: Backend,
    llm_disabled: bool,
    cloud_stt: CloudStt,
    cloud_llm: CloudLlm,
    custom_llm_url: String,
    custom_llm_model: String,
    gain_db: f32,
    input_devices: Vec<AudioInputDevice>,
    selected_device_uid: Option<String>,
    ble: OmiBleAdapter,
    metrics: LiveMetrics,
    conversations: Vec<ConversationSummary>,
    selected_conversation: Option<Conversation>,
    selected_markers: Vec<Marker>,
    editing_segment: Option<(String, usize)>,
    day_buckets: Vec<DayBucket>,
    memories: Vec<Memory>,
    tasks: Vec<Task>,
    chat_messages: Vec<ChatMessage>,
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
    calendar_auth: CalendarAuthState,
    status_toast: Option<String>,
    // 실제 GPUI EntityInputHandler 입력 위젯들
    search_input: Entity<TextInput>,
    marker_input: Entity<TextInput>,
    speaker_input: Entity<TextInput>,
    segment_edit_input: Entity<TextInput>,
    memory_input: Entity<TextInput>,
    task_input: Entity<TextInput>,
    chat_input: Entity<TextInput>,
    server_url_input: Entity<TextInput>,
    server_token_input: Entity<TextInput>,
    cloud_api_key_input: Entity<TextInput>,
    custom_llm_url_input: Entity<TextInput>,
    custom_llm_model_input: Entity<TextInput>,
    term_input: Entity<TextInput>,
    repl_from_input: Entity<TextInput>,
    repl_to_input: Entity<TextInput>,
    model_search_input: Entity<TextInput>,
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
            cloud_stt,
            cloud_llm,
            custom_llm_url,
            custom_llm_model,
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
        ) = engine
            .as_ref()
            .and_then(|e| e.settings().ok())
            .map(|s| {
                let lang = Lang::from_setting(&s.app_language);
                (
                    s.egress_policy,
                    s.app_language,
                    lang,
                    s.stt,
                    s.llm,
                    s.cloud_stt,
                    s.cloud_llm,
                    s.custom_llm_url,
                    s.custom_llm_model,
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
                )
            })
            .unwrap_or((
                EgressPolicy::Standard,
                String::new(),
                Lang::from_system(),
                Backend::OnDevice,
                Backend::Cloud,
                CloudStt::Gemini,
                CloudLlm::Gemini,
                String::new(),
                String::new(),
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
                    Some("비정상 종료된 녹음의 원본 오디오를 대화에 자동 연결했습니다".to_owned());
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
        let saved_mic = engine
            .as_ref()
            .and_then(|e| {
                e.with_store(|s| s.get::<String>("selected_mic_name"))
                    .ok()
                    .flatten()
            })
            .filter(|name| input_devices.iter().any(|d| &d.name == name));
        let selected_device_uid = saved_mic
            .or_else(|| {
                input_devices
                    .iter()
                    .find(|d| d.is_default)
                    .map(|d| d.uid.clone())
            })
            .or_else(|| input_devices.first().map(|d| d.uid.clone()));
        let calendar_auth = query_calendar_auth_state();
        let local_calendars = list_local_calendars();
        let local_events =
            query_events_safe(calendar_auth, now - 30 * 86_400_000, now + 86_400_000);
        let status_item = StatusBarItem::install();
        let (download_tx, download_rx) = mpsc::channel();

        let search_input = cx.new(|cx| TextInput::new("대화 검색… (Cmd+F)", false, cx));
        let marker_input = cx.new(|cx| TextInput::new("북마크/메모 내용…", false, cx));
        let speaker_input = cx.new(|cx| TextInput::new("화자 1 새 이름…", false, cx));
        let segment_edit_input = cx.new(|cx| TextInput::new("구간 전사 텍스트 편집…", false, cx));
        let memory_input = cx.new(|cx| TextInput::new("새 메모리 내용…", false, cx));
        let task_input = cx.new(|cx| TextInput::new("새 할 일 제목…", false, cx));
        let chat_input = cx.new(|cx| TextInput::new("기록에 관해 질문하기…", false, cx));
        let server_url_input = cx.new(|cx| TextInput::new("https://host:8443", false, cx));
        let server_token_input = cx.new(|cx| TextInput::new("서버 토큰 (Keychain 저장)", true, cx));
        let cloud_api_key_input =
            cx.new(|cx| TextInput::new("클라우드 API 키 (Keychain 저장)", true, cx));
        let custom_llm_url_input = cx.new(|cx| {
            let mut input = TextInput::new("Custom OpenAI 호환 URL", false, cx);
            if !custom_llm_url.is_empty() {
                input.set_value(custom_llm_url.clone(), cx);
            }
            input
        });
        let custom_llm_model_input = cx.new(|cx| {
            let mut input = TextInput::new("Custom 모델명", false, cx);
            if !custom_llm_model.is_empty() {
                input.set_value(custom_llm_model.clone(), cx);
            }
            input
        });
        let term_input = cx.new(|cx| TextInput::new("용어/고유명사 추가…", false, cx));
        let repl_from_input = cx.new(|cx| TextInput::new("교정 전 표현 (예: 위프트)", false, cx));
        let repl_to_input = cx.new(|cx| TextInput::new("교정 후 표현 (예: Weft)", false, cx));
        let model_search_input =
            cx.new(|cx| TextInput::new("언어 이름·코드 검색 (예: 한국어, en, ar)…", false, cx));
        let speaker_profile_name_input =
            cx.new(|cx| TextInput::new("등록할 화자 이름 (예: 홍길동)…", false, cx));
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
        let (cal_year, cal_month, cal_selected_day) = civil_from_unix_ms(now, 9 * 60);

        let allow_loopback_mcp = engine
            .as_ref()
            .and_then(|e| e.settings().ok())
            .is_some_and(|s| s.allow_loopback_mcp_in_device_only);
        let mcp = weft_core::mcp::Mcp::new(
            state::app_data_dir().join(weft_core::store::FILE_NAME),
            Arc::new(KeychainSecrets::default()),
        );
        let mut view = Self {
            engine,
            engine_feed,
            mcp,
            mcp_last_token: None,
            allow_loopback_mcp,
            live_partial: String::new(),
            live_segments: Vec::new(),
            status_item,
            mic_handle: None,
            tap_handle: None,
            tap_error: None,
            ble_central: None,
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
            mic_stop_flag: Arc::new(AtomicBool::new(false)),
            live_audio_stats: Arc::new(Mutex::new(LiveAudioStats::default())),
            page: Page::Live,
            settings_tab: SettingsTab::Processing,
            lang,
            root_focus: cx.focus_handle(),
            zoom_level: 1.0,
            sidebar_open: true,
            hide_screen_share: false,
            recording: false,
            paused: false,
            capture_mode: CaptureMode::MicOnly,
            egress_policy,
            stt_backend,
            llm_backend,
            llm_disabled,
            cloud_stt,
            cloud_llm,
            custom_llm_url,
            custom_llm_model,
            gain_db: 0.0,
            input_devices,
            selected_device_uid,
            ble: OmiBleAdapter::default(),
            metrics: LiveMetrics::default(),
            conversations: Vec::new(),
            selected_conversation: None,
            selected_markers: Vec::new(),
            editing_segment: None,
            day_buckets: Vec::new(),
            memories: Vec::new(),
            tasks: Vec::new(),
            chat_messages: Vec::new(),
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
            calendar_auth,
            status_toast: recovered_linked_toast.or_else(|| {
                (swept > 0).then(|| format!("만료된 로컬 오디오 {swept}건을 자동 삭제했습니다"))
            }),
            search_input,
            marker_input,
            speaker_input,
            segment_edit_input,
            memory_input,
            task_input,
            chat_input,
            server_url_input,
            server_token_input,
            cloud_api_key_input,
            custom_llm_url_input,
            custom_llm_model_input,
            term_input,
            repl_from_input,
            repl_to_input,
            model_search_input,
            speaker_profile_name_input,
            note_rule_input,
            daily_rule_input,
            build_info: BuildInfo::current(),
            about_copied: false,
            quit_confirm_open: false,
        };
        view.refresh_data(cx);
        view.sync_widget_snapshot();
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
            }
            match res {
                Ok(()) => {
                    self.status_toast = Some(format!("{pack_id} 설치 및 SHA-256 검증 완료"));
                }
                Err(err) => {
                    self.status_toast = Some(format!("{pack_id} 다운로드 실패: {err}"));
                }
            }
            changed = true;
        }
        if self.playing_conversation_id.is_some() && !self.audio_player.is_playing() {
            self.playing_conversation_id = None;
            self.playing_segment = None;
            changed = true;
        }
        let (feed_err, feed_changed) = self
            .engine_feed
            .as_ref()
            .and_then(|feed| feed.lock().ok())
            .map(|mut f| {
                let err = f.last_error.take();
                let chg = std::mem::take(&mut f.data_changed);
                (err, chg)
            })
            .unwrap_or((None, false));
        if let Some(err) = feed_err {
            self.status_toast = Some(err);
            changed = true;
        }
        if feed_changed {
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
        if self.tap_handle.is_some()
            || self
                .ble_central
                .as_ref()
                .is_some_and(|c| c.snapshot().scanning)
        {
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn handle_menu_command(&mut self, cmd: MenuCommand, cx: &mut Context<Self>) {
        match cmd {
            MenuCommand::ToggleRecording => {
                cx.activate(true);
                self.toggle_recording(cx);
            }
            MenuCommand::PauseResume => {
                self.toggle_pause(cx);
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

    fn refresh_data(&mut self, cx: &App) {
        let query = self.search_input.read(cx).value().trim().to_owned();
        let Some(engine) = &self.engine else {
            return;
        };
        let now = now_ms();
        let month_ago = now.saturating_sub(30 * 86_400_000);
        let _ = engine.with_store(|s| {
            if let Ok(list) = s.conversations(&query, 100, 0) {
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
            if let Ok(buckets) = s.daily_conversation_stats(month_ago, now + 86_400_000, 9 * 60) {
                self.day_buckets = buckets;
            }
            Ok(())
        });
        if let Ok(s) = engine.settings() {
            self.stt_backend = s.stt;
            self.llm_backend = s.llm;
            self.llm_disabled = s.llm == Backend::Disabled;
            self.cloud_stt = s.cloud_stt;
            self.cloud_llm = s.cloud_llm;
            self.custom_llm_url = s.custom_llm_url;
            self.custom_llm_model = s.custom_llm_model;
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
        }
        if let Ok(stats) = self.live_audio_stats.lock() {
            self.metrics.recorded_ms = stats.recorded_ms;
        }
        self.resolve_pending_audio_saves();
        self.refresh_selected_audio();
        self.sync_calendar_context_to_store();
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
            if raw_tmp.is_file() && keep_audio {
                if let Some(cid) = &known_conv_id {
                    let wav_path = rec_dir.join(format!("{cid}.wav"));
                    if write_pcm_file_as_wav(&raw_tmp, &wav_path).is_some() {
                        self.bind_retained_audio(cid, &wav_path, sync_snapshot.as_ref());
                        saved_audio = true;
                    }
                } else {
                    let pending_wav = rec_dir.join(format!(".pending-{origin_ms}.wav"));
                    if write_pcm_file_as_wav(&raw_tmp, &pending_wav).is_some() {
                        self.pending_audio_saves.push(PendingAudioSave {
                            origin_ms,
                            wav_path: pending_wav,
                            sync: sync_snapshot.unwrap_or_default(),
                        });
                        saved_audio = true;
                    }
                }
            }
            remove_recovery_files(&rec_dir);
            self.refresh_data(cx);
            self.recording = false;
            self.paused = false;
            let msg = if saved_audio {
                "녹음을 종료하고 저장했습니다 (원본 오디오 보관됨)"
            } else {
                "녹음을 종료하고 저장했습니다"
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
                            self.status_toast = Some(format!("녹음 시작 ({active_name})"));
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
                            self.status_toast = Some(format!("녹음 시작 실패: {err}"));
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
                            self.status_toast = Some("시스템 오디오 녹음을 시작했습니다".into());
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
                            self.status_toast = Some(format!("시스템 오디오 시작 실패: {err}"));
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
                            self.status_toast =
                                Some("마이크 + 시스템 오디오 녹음을 시작했습니다".into());
                        }
                        (Ok(mic), Err(tap_err)) => {
                            mic_active.store(true, Ordering::Relaxed);
                            self.mic_stop_flag.store(false, Ordering::Relaxed);
                            self.mic_handle = Some(mic);
                            self.tap_error = Some(tap_err.clone());
                            self.recording = true;
                            self.paused = false;
                            self.status_toast = Some(format!(
                                "마이크 녹음 시작(시스템 탭 실패로 마이크만 진행): {tap_err}"
                            ));
                        }
                        (Err(mic_err), Ok(tap)) => {
                            mic_active.store(false, Ordering::Relaxed);
                            self.tap_error = None;
                            self.tap_handle = Some(tap);
                            self.recording = true;
                            self.paused = false;
                            self.status_toast =
                                Some(format!("시스템 오디오 녹음 시작(마이크 실패): {mic_err}"));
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
                            self.status_toast =
                                Some(format!("녹음 시작 실패: 마이크({mic_err}) / 탭({tap_err})"));
                        }
                    }
                }
                CaptureMode::OmiBle => {
                    let central = self.ble_central.get_or_insert_with(OmiCentralManager::new);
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
                            Some("Omi BLE 스캔 후 연결되면 자동으로 녹음을 시작합니다".into());
                    } else {
                        self.status_toast = Some("Omi BLE 녹음을 시작했습니다".into());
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

    fn select_conversation(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine {
            self.selected_conversation = engine.with_store(|s| s.conversation(id)).ok().flatten();
            self.selected_markers = engine.markers_for(id).unwrap_or_default();
        }
        self.refresh_selected_audio();
        cx.notify();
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
        self.gain_db = (self.gain_db + delta_db).clamp(MIN_GAIN_DB, MAX_GAIN_DB);
        if let Some(handle) = &self.mic_handle {
            handle.set_gain_db(self.gain_db);
        }
        cx.notify();
    }

    fn import_audio_via_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(path) = choose_audio_file() else {
            return;
        };
        match audio_import::decode_to_16k_mono_pcm(&path) {
            Ok(pcm) => {
                let secs = pcm.len() / 16_000;
                self.status_toast = Some(format!("오디오 디코딩 완료 ({}초, 16 kHz mono)", secs));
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
                self.status_toast = Some(format!("파일 가져오기 실패: {err}"));
            }
        }
        cx.notify();
    }

    fn export_backup_via_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else {
            return;
        };
        let default_name = backup::file_name(now_ms());
        let Some(path) = choose_save_json(&default_name) else {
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
            Ok(()) => self.status_toast = Some(format!("백업 저장됨: {}", path.display())),
            Err(err) => self.status_toast = Some(format!("백업 실패: {err}")),
        }
        cx.notify();
    }

    fn import_backup_via_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else {
            return;
        };
        let Some(path) = choose_open_json() else {
            return;
        };
        let Ok(json) = std::fs::read_to_string(&path) else {
            self.status_toast = Some("백업 파일을 읽을 수 없습니다".into());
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
                self.status_toast = Some(format!(
                    "가져오기 완료: 추가 {}건, 갱신 {}건, 건너뜀 {}건",
                    report.inserted, report.updated, report.skipped
                ));
            }
            Err(err) => self.status_toast = Some(format!("가져오기 실패: {err}")),
        }
        cx.notify();
    }

    fn copy_selected_transcript(&mut self, preset: CopyPreset, cx: &mut Context<Self>) {
        let Some(conv) = &self.selected_conversation else {
            self.status_toast = Some("선택된 대화가 없습니다".into());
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
                    9 * 60,
                )
                .unwrap_or_default()
        } else {
            String::new()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.status_toast = Some("전체 대화를 복사했습니다".into());
        cx.notify();
    }

    fn widget_snapshot(&self) -> WidgetSnapshot {
        let held = self.jobs.iter().filter(|j| j.held).count() as u32;
        let queued = self.jobs.len().saturating_sub(held as usize) as u32;
        WidgetSnapshot::from_state(
            self.recording,
            self.paused,
            self.metrics.recorded_ms / 1_000,
            self.egress_policy,
            source_id(self.capture_mode),
            QueueCounts {
                active: 0,
                queued,
                held,
            },
        )
    }

    fn sync_widget_snapshot(&self) {
        let snap = self.widget_snapshot();
        let path = widget_state_path(&state::app_data_dir());
        let _ = write_widget_snapshot(&path, &snap);
        if let Some(item) = &self.status_item {
            item.update(
                self.recording,
                self.paused,
                self.metrics.recorded_ms / 1_000,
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
        self.selected_device_uid = Some(uid.clone());
        if let Some(engine) = &self.engine {
            let _ = engine.with_store(|s| s.put("selected_mic_name", &uid));
        }
        self.status_toast = Some(format!("입력 장치 선택됨: {uid}"));
        cx.notify();
    }

    fn refresh_input_devices(&mut self, cx: &mut Context<Self>) {
        self.input_devices = list_cpal_input_devices();
        let still_present = self
            .selected_device_uid
            .as_deref()
            .is_some_and(|u| self.input_devices.iter().any(|d| d.uid == u));
        if !still_present {
            self.selected_device_uid = self
                .input_devices
                .iter()
                .find(|d| d.is_default)
                .or_else(|| self.input_devices.first())
                .map(|d| d.uid.clone());
        }
        self.status_toast = Some(format!(
            "입력 장치 {}개를 다시 조회했습니다",
            self.input_devices.len()
        ));
        cx.notify();
    }

    fn start_pack_download(
        &mut self,
        spec: &'static crate::platform::model_download::ModelPackSpec,
        cx: &mut Context<Self>,
    ) {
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
            format!(
                "{} 다운로드 시작 (음성 전송 없이 공개 모델만 SHA-256 검증)…",
                spec.id
            )
        } else {
            format!("{} 다운로드 시작 (SHA-256 검증)…", spec.id)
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

    fn has_any_on_device_stt_model(&self) -> bool {
        let root = state::shared_models_dir();
        transcribe::tinyasr_installed(&root)
    }

    fn render_live(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tr = |k: Key| t(self.lang, k);
        let rt_text = match self.metrics.realtime_factor() {
            Some(rt) => format!("{rt:.1}× RT"),
            None => "측정 대기".into(),
        };
        let device_name = self
            .input_devices
            .iter()
            .find(|d| self.selected_device_uid.as_deref() == Some(d.uid.as_str()))
            .map(|d| d.name.clone())
            .unwrap_or_else(|| "시스템 기본 입력".into());
        let tap_status = if process_tap_supported() {
            "Process Tap 지원"
        } else {
            "macOS 14.4+ 필요"
        };
        let missing_model =
            self.stt_backend == Backend::OnDevice && !self.has_any_on_device_stt_model();
        let ko_downloading = self.downloading_pack.as_deref() == Some("tinyasr-ko");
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
                let mut track = ui::components::segmented_track(p);
                for mode in [
                    CaptureMode::MicOnly,
                    CaptureMode::SystemOnly,
                    CaptureMode::MicAndSystem,
                    CaptureMode::OmiBle,
                ] {
                    let active = self.capture_mode == mode;
                    track = track.child(ui::components::segmented_item(
                        tr(source_label_key(mode)),
                        Some(source_icon(mode)),
                        active,
                        p,
                        cx.listener(move |this, _, _, cx| {
                            this.capture_mode = mode;
                            this.sync_widget_snapshot();
                            cx.notify();
                        }),
                    ));
                }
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
                                        .child("이전 비정상 종료된 녹음을 복구했습니다"),
                                )
                                .child(div().text_xs().text_color(p.muted).child(format!(
                                    "파일: {} — 지금 바로 전사하거나 삭제할 수 있습니다.",
                                    rec_path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("recovered.wav")
                                ))),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .flex_shrink_0()
                                .child(ui::components::primary_button(
                                    "지금 전사하기",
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
                                                    Some("복구된 녹음 전사를 시작했습니다".into());
                                            }
                                            Err(err) => {
                                                this.status_toast =
                                                    Some(format!("복구 파일 전사 실패: {err}"));
                                            }
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(ui::components::soft_button(
                                    "삭제",
                                    Some("icons/trash.svg"),
                                    true,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        let _ = std::fs::remove_file(&rec_del);
                                        this.recovered_wav_path = None;
                                        this.status_toast =
                                            Some("복구 녹음 파일을 삭제했습니다".into());
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
            })
            .when(missing_model, |d| {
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
                                        .child("온디바이스 전사 모델(한국어)이 설치되지 않았습니다"),
                                )
                                .child(div().text_xs().text_color(p.muted).child(if ko_downloading {
                                    "공개 모델(ko.tzf, 36 MiB)을 SHA-256 검증하며 내려받는 중입니다…"
                                } else {
                                    "모델을 받지 않고 녹음하면 전사가 대기 상태로 남습니다. 음성 전송 없이 공개 모델만 받습니다."
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .flex_shrink_0()
                                .child(ui::components::primary_button(
                                    if ko_downloading {
                                        "받는 중…"
                                    } else {
                                        "한국어 모델 받기"
                                    },
                                    Some("icons/download.svg"),
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(ko) = TINYASR_LANGUAGE_PACKS
                                            .iter()
                                            .find(|p| p.key == "ko")
                                        {
                                            this.start_pack_download(ko, cx);
                                        }
                                    }),
                                ))
                                .child(ui::components::soft_button(
                                    "모델 관리",
                                    None,
                                    false,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        this.page = Page::Settings;
                                        this.settings_tab = SettingsTab::Models;
                                        cx.notify();
                                    }),
                                )),
                        ),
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
                                        "녹음 일시 중지됨 · 이어서 녹음하려면 재개를 누르세요"
                                    } else if self.recording {
                                        "녹음 진행 중 · 중지하면 로컬에 저장됩니다"
                                    } else {
                                        "준비됨 · 소스와 마이크를 확인하고 시작하세요"
                                    }))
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
                                    .child(format!(
                                        "입력 레벨: {db:.1} dBFS{}",
                                        if clipped { " · 클리핑 주의" } else { "" }
                                    ))
                                    .child(format!(
                                        "전사 {} · 밀림 {} · {rt_text}",
                                        format_clock_ms(self.metrics.transcribed_ms),
                                        format_clock_ms(self.metrics.backlog_ms()),
                                    )),
                            )
                            .child(
                                div().w_full().h(px(8.)).rounded(px(4.)).bg(p.bg).child(
                                    div()
                                        .h(px(8.))
                                        .w(px((680. * pct).max(4.)))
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
                                    .border_1()
                                    .border_color(p.border)
                                    .bg(p.bg)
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
                                    .child("파일 가져오기 (Cmd+O)"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(p.border)
                                    .bg(p.bg)
                                    .text_xs()
                                    .text_color(p.text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.copy_selected_transcript(
                                                CopyPreset::MeetingFull,
                                                cx,
                                            );
                                        }),
                                    )
                                    .child(assets::icon("icons/copy.svg", 13., p.muted))
                                    .child(tr(Key::ActionCopyAll)),
                            )
                            .child(div().text_xs().text_color(p.muted).child(format!(
                                "원본 보관: {} · 요약: {}",
                                retention_label(self.audio_retention),
                                if self.llm_disabled {
                                    tr(Key::LlmDisabled)
                                } else {
                                    "활성"
                                }
                            ))),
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
                                        .child(format!("마이크 선택 · 현재: {device_name}")),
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
                                .border_1()
                                .border_color(p.border)
                                .text_xs()
                                .text_color(p.text)
                                .cursor_pointer()
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| this.refresh_input_devices(cx)),
                                )
                                .child(assets::icon("icons/refresh-cw.svg", 12., p.muted))
                                .child("장치 새로고침"),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child("아래 목록에서 녹음에 사용할 마이크를 직접 선택하세요. 선택한 장치는 다음 실행에도 유지됩니다."),
                );

            if self.input_devices.is_empty() {
                mic_card = mic_card.child(
                    div()
                        .text_xs()
                        .text_color(p.warn)
                        .child("감지된 마이크 입력 장치가 없습니다. 연결 후 새로고침을 누르세요."),
                );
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
                            .border_1()
                            .border_color(if active { p.accent } else { p.border })
                            .bg(if active { p.accent_soft } else { p.bg })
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
                                        if active { p.accent } else { p.muted },
                                    ))
                                    .child(div().text_xs().text_color(p.text).child(format!(
                                        "{}{}",
                                        dev.name,
                                        if dev.is_default { " [기본]" } else { "" }
                                    ))),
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
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text)
                            .child(format!("입력 증폭(Gain): {:+.1} dB", self.gain_db)),
                    )
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(p.border)
                            .bg(p.bg)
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
                            .border_1()
                            .border_color(p.border)
                            .bg(p.bg)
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
                                        .child("Omi 웨어러블 (BLE)"),
                                ),
                        )
                        .child(ui::components::soft_button(
                            if scanning {
                                "스캔 중지"
                            } else {
                                "기기 스캔"
                            },
                            Some("icons/bluetooth.svg"),
                            false,
                            p,
                            cx.listener(|this, _, _, cx| {
                                let central =
                                    this.ble_central.get_or_insert_with(OmiCentralManager::new);
                                if central.snapshot().scanning {
                                    central.stop_scan();
                                    this.ble.disconnect();
                                    this.status_toast = Some("Omi BLE 스캔 중지".into());
                                } else {
                                    central.start_scan();
                                    this.ble.start_scan();
                                    this.status_toast = Some("주변 Omi 기기를 찾는 중…".into());
                                }
                                cx.notify();
                            }),
                        )),
                )
                .child(div().text_xs().text_color(p.muted).child(format!(
                    "상태: {} · 블루투스 권한: {:?} · 밀린 녹음: {}초",
                    if let Some(name) = ble_snap.as_ref().and_then(|s| s.connected_name.as_deref())
                    {
                        format!("연결됨 ({name})")
                    } else if scanning {
                        "스캔 중…".into()
                    } else {
                        "미연결".into()
                    },
                    ble_auth,
                    self.ble.pending_recordings
                )));
            if let Some(snap) = ble_snap {
                if let Some(name) = &snap.connected_name {
                    omi_card = omi_card.child(ui::components::setting_row(
                        format!("연결된 기기: {name}"),
                        format!(
                            "배터리: {} · 수신 오디오 패킷: {}",
                            snap.battery_pct
                                .map(|b| format!("{b}%"))
                                .unwrap_or_else(|| "확인 중".into()),
                            snap.audio_packets
                        ),
                        ui::components::soft_button(
                            "연결 해제",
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
                    omi_card = omi_card.child(
                        div()
                            .text_xs()
                            .text_color(p.danger)
                            .child(format!("BLE 오류: {err}")),
                    );
                }
                for dev in &snap.discovered {
                    let pid = dev.id.clone();
                    omi_card = omi_card.child(ui::components::setting_row(
                        dev.name.clone(),
                        format!("신호 세기: {} dBm", dev.rssi),
                        ui::components::primary_button(
                            "연결",
                            Some("icons/bluetooth.svg"),
                            p,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(c) = &this.ble_central {
                                    c.stop_scan();
                                    let ok = c.connect_peripheral(&pid);
                                    this.status_toast = Some(if ok {
                                        "Omi 기기에 연결을 요청했습니다".into()
                                    } else {
                                        "연결 대상 기기를 찾지 못했습니다".into()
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
            let mut tr_card = ui::components::inset_group(p).p(px(16.)).gap(px(8.)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(assets::icon("icons/audio-lines.svg", 14., p.accent))
                    .child(div().text_sm().text_color(p.text).child("실시간 전사")),
            );
            if self.live_segments.is_empty() && self.live_partial.is_empty() {
                tr_card = tr_card.child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child("말소리를 듣는 중입니다… 잠시 후 여기에 전사문이 표시됩니다."),
                );
            } else {
                for seg in &self.live_segments {
                    tr_card =
                        tr_card.child(div().text_sm().text_color(p.text).child(seg.text.clone()));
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
        let tr = |k: Key| t(self.lang, k);
        let mut list = div()
            .id("history-list-scroll")
            .flex()
            .flex_col()
            .gap(px(6.))
            .w(px(260.))
            .flex_shrink_0()
            .min_h_0()
            .overflow_y_scroll();
        if self.conversations.is_empty() {
            list = list.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr(Key::EmptyHistory)),
            );
        } else {
            for conv in &self.conversations {
                let id = conv.id.clone();
                let title = if conv.title.trim().is_empty() {
                    "(제목 없음)".into()
                } else {
                    conv.title.clone()
                };
                let selected = self
                    .selected_conversation
                    .as_ref()
                    .is_some_and(|c| c.id == conv.id);
                list = list.child(
                    div()
                        .p(px(10.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if selected { p.accent } else { p.border })
                        .bg(if selected { p.accent_soft } else { p.surface })
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| this.select_conversation(&id, cx)),
                        )
                        .child(div().text_sm().text_color(p.text).child(title))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child(format_clock_ms(conv.duration_ms.max(0) as u64)),
                        ),
                );
            }
        }

        let detail = if let Some(conv) = &self.selected_conversation {
            let conv_id = conv.id.clone();
            let conv_id_sp = conv.id.clone();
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
            let mut panel = div()
                .id("history-detail-scroll")
                .flex()
                .flex_col()
                .gap(px(10.))
                .flex_1()
                .w_full()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(18.))
                .rounded(px(14.))
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_lg()
                        .text_color(p.text)
                        .child(if conv.title.is_empty() {
                            "(제목 없음)".into()
                        } else {
                            conv.title.clone()
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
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
                                    cx.listener(|this, _, _, cx| {
                                        this.copy_selected_transcript(CopyPreset::MeetingFull, cx);
                                    }),
                                )
                                .child("회의록용 복사"),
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
                                        this.copy_selected_transcript(
                                            CopyPreset::TranscriptOnly,
                                            cx,
                                        );
                                    }),
                                )
                                .child("본문만 복사"),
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
                                    .border_1()
                                    .border_color(p.border)
                                    .text_xs()
                                    .text_color(p.text)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(engine) = &this.engine
                                                && let Ok(Some(new_id)) =
                                                    engine.split_conversation(&cid, mid_at)
                                            {
                                                this.refresh_data(cx);
                                                this.status_toast =
                                                    Some(format!("대화를 분할했습니다 ({new_id})"));
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child("중간 분할"),
                            )
                        })
                        .child({
                            let cid = conv.id.clone();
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
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(engine) = &this.engine {
                                            let mut total = 0usize;
                                            for sp in 1..10 {
                                                total +=
                                                    engine.merge_speakers(&cid, sp, 0).unwrap_or(0);
                                            }
                                            this.select_conversation(&cid, cx);
                                            this.status_toast =
                                                Some(format!("화자 병합 완료 ({total}개 조각)"));
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child("화자 병합")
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
                                        .border_1()
                                        .border_color(if pinned { p.accent } else { p.border })
                                        .text_xs()
                                        .text_color(if pinned { p.accent } else { p.text })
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
                                                            "오디오 보호 고정(Pin) 설정됨"
                                                        } else {
                                                            "오디오 보호 고정 해제됨"
                                                        }
                                                        .into(),
                                                    );
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .child(if pinned {
                                            "고정됨 (Pin)"
                                        } else {
                                            "고정 (Pin)"
                                        })
                                })
                                .child(
                                    div()
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(p.danger)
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
                                                    this.selected_conversation = None;
                                                    this.selected_audio = None;
                                                    this.selected_markers.clear();
                                                    this.refresh_data(cx);
                                                    this.status_toast =
                                                        Some("대화를 삭제했습니다".into());
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .child("대화 삭제"),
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
                            format!("구간 재생 중 · {ts} / {dur_text}")
                        } else if is_playing_this {
                            format!("전체 재생 중 · {dur_text}")
                        } else {
                            format!("원본 오디오 · {dur_text} (아래 ▶ MM:SS로 구간 재생)")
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
                            .border_1()
                            .border_color(if is_playing_this { p.accent } else { p.border })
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
                                                            Some(format!("재생 실패: {err}"));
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
                                                "재생 중지"
                                            } else {
                                                "오디오 재생"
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
                                    .border_1()
                                    .border_color(p.border)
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
                                                Some("원본 오디오를 삭제했습니다".into());
                                            cx.notify();
                                        }),
                                    )
                                    .child("원음 삭제"),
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
                            .border_1()
                            .border_color(p.border)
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
                                            .child("원본 오디오 없음 — 녹음 당시 '즉시 삭제' 정책이 적용되었거나 삭제된 녹음입니다. 새 녹음은 현재 보관 설정을 따릅니다."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(p.border)
                                    .text_xs()
                                    .text_color(p.accent)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.page = Page::Settings;
                                            this.settings_tab = SettingsTab::General;
                                            cx.notify();
                                        }),
                                    )
                                    .child("보관 설정"),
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
                                .border_1()
                                .border_color(p.border)
                                .text_xs()
                                .text_color(p.text)
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        let note =
                                            this.marker_input.read(cx).value().trim().to_owned();
                                        if let Some(engine) = &this.engine
                                            && !note.is_empty()
                                        {
                                            let _ = engine.add_marker(
                                                &conv_id,
                                                now_ms(),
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
                                .child("마커 추가"),
                        ),
                )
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
                                .border_1()
                                .border_color(p.border)
                                .text_xs()
                                .text_color(p.text)
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        let name =
                                            this.speaker_input.read(cx).value().trim().to_owned();
                                        if let Some(engine) = &this.engine
                                            && !name.is_empty()
                                        {
                                            let _ = engine.rename_speaker(&conv_id_sp, 0, &name);
                                            this.speaker_input.update(cx, |i, cx| i.clear(cx));
                                            this.select_conversation(&conv_id_sp, cx);
                                        }
                                    }),
                                )
                                .child("화자 1 이름 변경"),
                        ),
                );
            for m in &self.selected_markers {
                let mid = m.id;
                let cid = conv.id.clone();
                panel = panel.child(
                    div()
                        .flex()
                        .justify_between()
                        .text_xs()
                        .text_color(p.warn)
                        .child(format!("[{}] {}", m.kind.as_str(), m.note))
                        .child(
                            div()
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
                                .child("삭제"),
                        ),
                );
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
                                                        let _ = engine.edit_segment_text(
                                                            &cid_save, idx, &edited,
                                                        );
                                                        this.editing_segment = None;
                                                        this.select_conversation(&cid_save, cx);
                                                        this.status_toast = Some(
                                                            "구간 텍스트를 수정했습니다".into(),
                                                        );
                                                    }
                                                }),
                                            )
                                            .child("저장"),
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
                                            .child("취소"),
                                    ),
                            ),
                    );
                } else {
                    let initial_text = seg.text.clone();
                    let cid_edit = cid.clone();
                    let seg_start = segment_seek_seconds(
                        seg,
                        conv,
                        retained_audio.as_ref().and_then(|(_, _, s)| s.as_ref()),
                    );
                    let seg_audio = retained_audio.as_ref().map(|(path, _, _)| path.clone());
                    let is_seg_playing = is_playing_this && active_seg_idx == Some(idx);
                    let ts_label = format_clock_ms((seg_start * 1_000.0) as u64);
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
                                                                    this.status_toast = Some(format!(
                                                                        "{ts_toast}부터 오디오 재생"
                                                                    ));
                                                                }
                                                                Err(err) => {
                                                                    this.status_toast = Some(format!(
                                                                        "구간 재생 실패: {err}"
                                                                    ));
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
                                    .when(retained_audio.is_none(), |d| {
                                        d.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded(px(4.))
                                                .bg(p.elevated)
                                                .text_xs()
                                                .text_color(p.muted)
                                                .child(ts_label.clone()),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(format!("{speaker}: {}", seg.text)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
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
                                            .child("편집"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.muted)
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
                                            .child("가리기"),
                                    )
                                    .when(seg.raw_text.is_some(), |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(p.accent)
                                                .on_mouse_down(
                                                    gpui::MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if let Some(engine) = &this.engine {
                                                            let _ = engine
                                                                .restore_segment_raw_text(
                                                                    &cid, idx,
                                                                );
                                                            this.select_conversation(&cid, cx);
                                                        }
                                                    }),
                                                )
                                                .child("원문 복원"),
                                        )
                                    }),
                            ),
                    );
                }
            }
            panel.into_any_element()
        } else {
            ui::components::inset_group(p)
                .flex_1()
                .justify_center()
                .child(ui::components::empty_state(
                    "icons/file-text.svg",
                    "목록에서 대화를 선택하세요",
                    "왼쪽 목록에서 대화를 누르면 요약·마커·전사문·원음 재생을 확인할 수 있습니다.",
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
                            .child("검색"),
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

    fn render_calendar(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tr = |k: Key| t(self.lang, k);
        let year = self.cal_year;
        let month = self.cal_month;
        let selected_day = self.cal_selected_day;
        let selected_iso = format!("{year:04}-{month:02}-{selected_day:02}");
        let (today_y, today_m, today_d) = civil_from_unix_ms(now_ms(), 9 * 60);

        let all_events = filter_events(
            &self.local_events,
            &self.visible_calendar_ids,
            now_ms() - 365 * 86_400_000,
            now_ms() + 365 * 86_400_000,
        );
        let cells = month_grid_cells(year, month);
        let weekdays = ["일", "월", "화", "수", "목", "금", "토"];

        let mut month_grid = div().flex().flex_col().gap(px(6.));
        let mut wd_row = div().flex().gap(px(6.));
        for (i, wd) in weekdays.iter().enumerate() {
            wd_row = wd_row.child(
                div()
                    .flex_1()
                    .text_center()
                    .text_xs()
                    .text_color(if i == 0 { p.danger } else { p.subtle })
                    .child(*wd),
            );
        }
        month_grid = month_grid.child(wd_row);

        for week in cells.chunks(7) {
            let mut row = div().flex().gap(px(6.));
            for (wd_idx, cell) in week.iter().enumerate() {
                if let Some(day) = *cell {
                    let iso = format!("{year:04}-{month:02}-{day:02}");
                    let rec_count = self
                        .day_buckets
                        .iter()
                        .find(|b| b.day == iso)
                        .map(|b| b.count)
                        .unwrap_or(0);
                    let ev_count = all_events
                        .iter()
                        .filter(|ev| civil_from_unix_ms(ev.start_at, 9 * 60) == (year, month, day))
                        .count();
                    let is_selected = day == selected_day;
                    let is_today = (year, month, day) == (today_y, today_m, today_d);
                    row = row.child(
                        div()
                            .flex()
                            .flex_col()
                            .justify_between()
                            .flex_1()
                            .h(px(68.))
                            .p(px(8.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(if is_selected {
                                p.accent
                            } else if is_today {
                                p.warn
                            } else {
                                p.border
                            })
                            .bg(if is_selected {
                                p.accent_soft
                            } else {
                                p.surface
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.cal_selected_day = day;
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if is_selected {
                                        p.accent
                                    } else if wd_idx == 0 {
                                        p.danger
                                    } else {
                                        p.text
                                    })
                                    .child(day.to_string()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .when(rec_count > 0, |d| {
                                        d.child(
                                            div()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(999.))
                                                .bg(p.accent)
                                                .text_xs()
                                                .text_color(p.on_accent)
                                                .child(format!("{rec_count}")),
                                        )
                                    })
                                    .when(ev_count > 0, |d| {
                                        d.child(
                                            div()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(999.))
                                                .bg(p.ok)
                                                .text_xs()
                                                .text_color(p.on_ok)
                                                .child(format!("·{ev_count}")),
                                        )
                                    }),
                            ),
                    );
                } else {
                    row = row.child(div().flex_1().h(px(68.)));
                }
            }
            month_grid = month_grid.child(row);
        }

        let day_convs: Vec<_> = self
            .conversations
            .iter()
            .filter(|c| civil_from_unix_ms(c.created_at, 9 * 60) == (year, month, selected_day))
            .cloned()
            .collect();
        let day_events: Vec<_> = all_events
            .iter()
            .filter(|ev| civil_from_unix_ms(ev.start_at, 9 * 60) == (year, month, selected_day))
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
                    .child(div().text_xs().text_color(p.muted).child(format!(
                        "녹음 {}건 · 선택된 로컬 일정 {}건",
                        day_convs.len(),
                        day_events.len()
                    ))),
            );
        if day_convs.is_empty() && day_events.is_empty() {
            agenda = agenda.child(ui::components::empty_state(
                "icons/calendar.svg",
                "선택한 날짜에 기록이 없습니다",
                "녹음을 남기거나 설정 → 로컬 캘린더에서 표시할 캘린더를 켜세요.",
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
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(p.text)
                                .child(ev.title),
                        ),
                );
            }
            for c in day_convs {
                let cid = c.id.clone();
                let title = if c.title.trim().is_empty() {
                    "(제목 없음)".into()
                } else {
                    c.title
                };
                agenda = agenda.child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(p.accent_soft)
                        .cursor_pointer()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.page = Page::History;
                                this.select_conversation(&cid, cx);
                            }),
                        )
                        .child(div().text_xs().text_color(p.text).child(title))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.accent)
                                .child(format_clock_ms(c.duration_ms.max(0) as u64)),
                        ),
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
                                "새로고침",
                                Some("icons/refresh-cw.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    this.calendar_auth = query_calendar_auth_state();
                                    this.local_calendars = list_local_calendars();
                                    let n = now_ms();
                                    this.local_events = query_events_safe(
                                        this.calendar_auth,
                                        n - 365 * 86_400_000,
                                        n + 365 * 86_400_000,
                                    );
                                    this.status_toast =
                                        Some("로컬 캘린더를 새로고침했습니다".into());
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
                                "이전 달",
                                None,
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    if this.cal_month == 1 {
                                        this.cal_year -= 1;
                                        this.cal_month = 12;
                                    } else {
                                        this.cal_month -= 1;
                                    }
                                    this.cal_selected_day = 1;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .px(px(10.))
                                    .text_sm()
                                    .text_color(p.text)
                                    .child(format!("{year}년 {month}월")),
                            )
                            .child(ui::components::soft_button(
                                "다음 달",
                                None,
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    if this.cal_month == 12 {
                                        this.cal_year += 1;
                                        this.cal_month = 1;
                                    } else {
                                        this.cal_month += 1;
                                    }
                                    this.cal_selected_day = 1;
                                    cx.notify();
                                }),
                            ))
                            .child(ui::components::soft_button(
                                "오늘",
                                None,
                                false,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    this.cal_year = today_y;
                                    this.cal_month = today_m;
                                    this.cal_selected_day = today_d;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(div().text_xs().text_color(p.muted).child(format!(
                        "파란 배지 = 녹음 건수 · 초록 배지 = 로컬 일정 ({}개 캘린더 표시 중)",
                        self.visible_calendar_ids.len()
                    ))),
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
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(month_grid),
                    )
                    .child(agenda),
            )
            .into_any_element()
    }

    fn render_settings(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tr = |k: Key| t(self.lang, k);
        type SettingsGroup = (
            &'static str,
            &'static [(SettingsTab, &'static str, &'static str)],
        );
        let groups: [SettingsGroup; 4] = [
            (
                "처리 · AI",
                &[
                    (
                        SettingsTab::Processing,
                        "처리 구성",
                        "icons/sliders-horizontal.svg",
                    ),
                    (SettingsTab::Models, "온디바이스 모델", "icons/box.svg"),
                    (SettingsTab::Speakers, "화자 이름 사전", "icons/users.svg"),
                ],
            ),
            (
                "오디오 · 기기",
                &[
                    (SettingsTab::Audio, "오디오 · 기기", "icons/audio-lines.svg"),
                    (SettingsTab::Calendar, "로컬 캘린더", "icons/calendar.svg"),
                ],
            ),
            (
                "편집 · 자동화",
                &[
                    (SettingsTab::Replacements, "용어 · 치환", "icons/pencil.svg"),
                    (SettingsTab::Queue, "대기열", "icons/hourglass.svg"),
                    (SettingsTab::Vault, "Markdown 노트", "icons/file-text.svg"),
                    (SettingsTab::Mcp, "MCP 서버", "icons/plug.svg"),
                ],
            ),
            (
                "데이터 · 앱",
                &[
                    (
                        SettingsTab::General,
                        "일반 · 오디오 보관",
                        "icons/settings.svg",
                    ),
                    (SettingsTab::Backup, "백업", "icons/download.svg"),
                    (SettingsTab::Stats, "통계", "icons/history.svg"),
                ],
            ),
        ];
        let mut nav_pane = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .w(px(200.))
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
                        .text_color(if active { p.accent } else { p.text })
                        .cursor_pointer()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.settings_tab = tab;
                                this.refresh_data(cx);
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
            .unwrap_or("설정");
        let tab_desc = settings_tab_description(self.settings_tab);

        let content = match self.settings_tab {
            SettingsTab::General => {
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.))
                    .child(ui::components::section_label("앱 표시 언어", p))
                    .child({
                        let mut track = ui::components::segmented_track(p);
                        for (code, label) in [
                            ("", "시스템 기본 (OS)"),
                            ("en", "English"),
                            ("ko", "한국어"),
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
                                    menus::install_menus(cx, this.lang);
                                    this.status_toast =
                                        Some(format!("표시 언어 변경: {label}"));
                                    cx.notify();
                                }),
                            ));
                        }
                        track
                    })
                    .child(div().text_xs().text_color(p.subtle).child(
                        "시스템 기본을 고르면 OS 언어를 따르고, 한국어가 아닌 환경에서는 English를 기본값으로 씁니다.",
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::section_label(
                        "원본 오디오 보관 기간 (모든 수집원 공통)",
                        p,
                    ))
                    .child({
                        let mut track = ui::components::segmented_track(p);
                        for (ret, label) in [
                            (
                                weft_core::settings::AudioRetention::DeleteAfterTranscribe,
                                "즉시 삭제",
                            ),
                            (weft_core::settings::AudioRetention::Keep1Day, "1일"),
                            (
                                weft_core::settings::AudioRetention::Keep7Days,
                                "7일 (기본·권장)",
                            ),
                            (weft_core::settings::AudioRetention::Keep30Days, "30일"),
                            (
                                weft_core::settings::AudioRetention::KeepUntilDeleted,
                                "직접 삭제",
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
                                        this.status_toast =
                                            Some(format!("오디오 보관 정책: {label}"));
                                        cx.notify();
                                    }
                                }),
                            ));
                        }
                        track
                    })
                    .child(div().text_xs().text_color(p.subtle).child(
                        "마이크·시스템 소리·Omi BLE·가져온 파일 모두에 적용됩니다. 보관 중인 원음은 기록 상세에서 구간 타임스탬프(▶ MM:SS)를 눌러 바로 들을 수 있고, 고정(Pin)한 대화는 만료 삭제에서 제외됩니다.",
                    ))
            }
            SettingsTab::Processing => {
                // 1) 보안 · 전송 정책
                let policy_desc = match self.egress_policy {
                    EgressPolicy::Standard => {
                        "온디바이스·자체 서버·클라우드를 모두 허용합니다."
                    }
                    EgressPolicy::PrivateOnly => {
                        "클라우드를 차단하고 로컬 확인된 자체 서버만 허용합니다."
                    }
                    EgressPolicy::DeviceOnly => {
                        "모든 원격 서버·클라우드 전송을 차단하고 기기 안에서만 처리합니다."
                    }
                };
                let policy_card = ui::components::inset_group(p).child(
                    ui::components::setting_row(
                        "외부 전송 정책",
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
                    ),
                );

                // 2) 전사 · 요약 경로 (엄격한 좌측 정렬 setting_row 그리드)
                let pipeline_card = ui::components::inset_group(p)
                    .child(ui::components::setting_row(
                        "음성 전사 (STT)",
                        "말소리를 텍스트로 변환할 기본 경로를 선택합니다.",
                        {
                            let mut track = ui::components::segmented_track(p);
                            for (b, label) in [
                                (Backend::OnDevice, "온디바이스"),
                                (Backend::Server, "자체 서버"),
                                (Backend::Cloud, "클라우드"),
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
                                            this.status_toast =
                                                Some(format!("STT 엔진: {label}"));
                                            cx.notify();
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
                        "대화 자동 요약",
                        if self.llm_disabled {
                            "꺼짐 — 전사문만 저장하고 요약/LLM 호출을 하지 않습니다."
                        } else {
                            "켜짐 — 녹음이 끝나면 아래 LLM 엔진으로 제목·요약을 만듭니다."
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
                        "요약 생성 (LLM)",
                        "제목·요약·메모리·태스크 추출에 사용할 기본 엔진입니다.",
                        {
                            let mut track = ui::components::segmented_track(p);
                            for (b, label) in [
                                (Backend::OnDevice, "온디바이스"),
                                (Backend::Server, "자체 서버"),
                                (Backend::Cloud, "클라우드"),
                                (Backend::Disabled, "사용 안 함"),
                            ] {
                                track = track.child(ui::components::segmented_item(
                                    label,
                                    None,
                                    self.llm_backend == b,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            s.llm = b;
                                            let _ = engine.save_settings(&s);
                                            this.llm_backend = b;
                                            this.llm_disabled = b == Backend::Disabled;
                                            this.status_toast =
                                                Some(format!("LLM 엔진: {label}"));
                                            cx.notify();
                                        }
                                    }),
                                ));
                            }
                            track
                        },
                        p,
                    ));

                // 3) 자체 서버
                let mut server_card = ui::components::inset_group(p);
                for (i, srv) in self.servers.iter().enumerate() {
                    let sid = srv.id.clone();
                    let sid_del = srv.id.clone();
                    if i > 0 {
                        server_card = server_card.child(ui::components::hairline(p));
                    }
                    server_card = server_card.child(ui::components::setting_row(
                        if srv.name.is_empty() {
                            srv.id.clone()
                        } else {
                            srv.name.clone()
                        },
                        srv.url.clone(),
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(ui::components::soft_button(
                                "연결 시험",
                                None,
                                false,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(engine) = &this.engine {
                                        match engine.test_server_profile(&sid) {
                                            Ok(info) => {
                                                this.status_toast = Some(format!(
                                                    "{sid} 연결 OK ({})",
                                                    info.version
                                                ));
                                            }
                                            Err(err) => {
                                                this.status_toast =
                                                    Some(format!("{sid} 시험 실패: {err}"));
                                            }
                                        }
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(ui::components::soft_button(
                                "삭제",
                                Some("icons/trash.svg"),
                                true,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    let _ = KeychainSecrets::default()
                                        .set(&format!("server_token:{sid_del}"), "");
                                    if let Some(engine) = &this.engine
                                        && let Ok(mut s) = engine.settings()
                                    {
                                        s.servers.retain(|x| x.id != sid_del);
                                        let _ = engine.save_settings(&s);
                                    }
                                    this.refresh_data(cx);
                                    cx.notify();
                                }),
                            )),
                        p,
                    ));
                }
                if !self.servers.is_empty() {
                    server_card = server_card.child(ui::components::hairline(p));
                }
                server_card = server_card.child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.))
                        .p(px(18.))
                        .child(self.server_url_input.clone())
                        .child(self.server_token_input.clone())
                        .child(
                            div().flex().justify_end().child(ui::components::primary_button(
                                "서버 추가",
                                Some("icons/plus.svg"),
                                p,
                                cx.listener(|this, _, _, cx| {
                                    let url = this
                                        .server_url_input
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .to_owned();
                                    let tok = this
                                        .server_token_input
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .to_owned();
                                    if url.is_empty() {
                                        return;
                                    }
                                    let id = format!("srv-{}", &new_id()[..8]);
                                    if !tok.is_empty() {
                                        let _ = KeychainSecrets::default()
                                            .set(&format!("server_token:{id}"), &tok);
                                    }
                                    if let Some(engine) = &this.engine
                                        && let Ok(mut s) = engine.settings()
                                    {
                                        s.servers.push(ServerProfile {
                                            id,
                                            name: String::new(),
                                            url,
                                            enabled: true,
                                        });
                                        let _ = engine.save_settings(&s);
                                    }
                                    this.server_url_input.update(cx, |i, cx| i.clear(cx));
                                    this.server_token_input.update(cx, |i, cx| i.clear(cx));
                                    this.refresh_data(cx);
                                    this.status_toast =
                                        Some("서버를 추가했습니다 (토큰 Keychain 저장)".into());
                                    cx.notify();
                                }),
                            )),
                        ),
                );

                // 4) 클라우드 업체 · API 키
                let cloud_card = ui::components::inset_group(p)
                    .child(ui::components::setting_row(
                        "클라우드 전사 제공자",
                        "클라우드 STT 경로에서 호출할 외부 업체입니다.",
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
                                            cx.notify();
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
                        "클라우드 요약 제공자",
                        "클라우드 LLM 경로에서 호출할 외부 업체입니다.",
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
                                            cx.notify();
                                        }
                                    }),
                                ));
                            }
                            track
                        },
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
                            .child(div().text_xs().text_color(p.muted).child(
                                "API 키 입력 (macOS Keychain에 암호화 저장되며 다시 표시하지 않습니다)",
                            ))
                            .child(self.cloud_api_key_input.clone())
                            .child(div().flex().flex_wrap().gap(px(6.)).children(
                                [
                                    (SecretKey::Gemini, "Gemini 저장"),
                                    (SecretKey::Deepgram, "Deepgram 저장"),
                                    (SecretKey::OpenAi, "OpenAI 저장"),
                                    (SecretKey::Anthropic, "Anthropic 저장"),
                                    (SecretKey::CustomLlm, "Custom 저장"),
                                ]
                                .into_iter()
                                .map(|(key, label)| {
                                    ui::components::soft_button(
                                        label,
                                        None,
                                        false,
                                        p,
                                        cx.listener(move |this, _, _, cx| {
                                            let secret = this
                                                .cloud_api_key_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_owned();
                                            match KeychainSecrets::default()
                                                .set(key.as_str(), &secret)
                                            {
                                                Ok(()) => {
                                                    this.cloud_api_key_input
                                                        .update(cx, |i, cx| i.clear(cx));
                                                    this.status_toast = Some(format!(
                                                        "{} 저장됨 (Keychain)",
                                                        key.as_str()
                                                    ));
                                                }
                                                Err(err) => {
                                                    this.status_toast = Some(format!(
                                                        "Keychain 저장 실패: {err}"
                                                    ));
                                                }
                                            }
                                            cx.notify();
                                        }),
                                    )
                                }),
                            )),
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
                            .child(div().text_xs().text_color(p.muted).child(
                                "Custom OpenAI 호환 엔드포인트 (로컬 llama-server / 사내 LLM 등)",
                            ))
                            .child(self.custom_llm_url_input.clone())
                            .child(self.custom_llm_model_input.clone())
                            .child(
                                div().flex().justify_end().child(ui::components::soft_button(
                                    "URL · 모델 저장",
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
                                        let model = this
                                            .custom_llm_model_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        if let Some(engine) = &this.engine
                                            && let Ok(mut s) = engine.settings()
                                        {
                                            s.custom_llm_url = url.clone();
                                            s.custom_llm_model = model.clone();
                                            let _ = engine.save_settings(&s);
                                            this.custom_llm_url = url;
                                            this.custom_llm_model = model;
                                            this.status_toast =
                                                Some("Custom LLM 설정을 저장했습니다".into());
                                            cx.notify();
                                        }
                                    }),
                                )),
                            ),
                    );

                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.))
                    .child(ui::components::section_label("보안 · 전송 정책", p))
                    .child(policy_card)
                    .child(ui::components::section_label("전사 · 요약 경로", p))
                    .child(pipeline_card)
                    .child(ui::components::section_label(
                        format!("자체 서버 ({}대 등록됨)", self.servers.len()),
                        p,
                    ))
                    .child(server_card)
                    .child(ui::components::section_label("클라우드 업체 · API 키", p))
                    .child(cloud_card)
            }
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
                    .child(ui::components::section_label("마이크 입력 장치", p));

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
                            if dev.is_default { " [기본]" } else { "" }
                        ),
                        format!("{} Hz · {}ch", dev.sample_rate, dev.input_channels),
                        if active {
                            ui::components::soft_button(
                                "선택됨",
                                Some("icons/check.svg"),
                                false,
                                p,
                                cx.listener(|_, _, _, _| {}),
                            )
                            .into_any_element()
                        } else {
                            ui::components::primary_button(
                                "선택",
                                None,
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
                        "시스템 오디오 캡처 · 진단",
                        p,
                    ))
                    .child(ui::components::inset_group(p).child(ui::components::setting_row(
                        "시스템 소리 캡처 시험 (Core Audio Process Tap)",
                        if let Some((tid, aid, frames)) = tap_active {
                            format!("실행 중 · tap={tid}, agg={aid}, 수집 {frames} 샘플 (화면 녹화 권한 불필요)")
                        } else if let Some(err) = &self.tap_error {
                            format!("오류: {err}")
                        } else if process_tap_supported() {
                            "회의 앱(Zoom/Meet/Teams) 상대방 소리를 녹음하기 전에 정상 수집되는지 점검할 때 사용합니다. 평소에는 '실시간 → 시스템 소리'로 바로 녹음하세요.".into()
                        } else {
                            "macOS 14.4 이상이 필요합니다.".into()
                        },
                        if tap_active.is_some() {
                            ui::components::soft_button(
                                "점검 중지",
                                Some("icons/square.svg"),
                                true,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    let _ = this.tap_handle.take();
                                    this.status_toast =
                                        Some("시스템 오디오 점검을 중지했습니다".into());
                                    cx.notify();
                                }),
                            )
                            .into_any_element()
                        } else {
                            ui::components::soft_button(
                                "점검 시작",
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
                                            this.status_toast = Some(format!(
                                                "Process Tap 점검 시작 (tap={tid}, agg={aid})"
                                            ));
                                        }
                                        Err(err) => {
                                            this.tap_error = Some(err.clone());
                                            this.status_toast =
                                                Some(format!("Process Tap 실패: {err}"));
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
                        "Omi 웨어러블 (Bluetooth LE)",
                        p,
                    ));

                let mut ble_group =
                    ui::components::inset_group(p).child(ui::components::setting_row(
                        "주변 Omi 기기 검색 및 연결",
                        format!(
                            "Omi 웨어러블을 Mac에 직접 붙여 오디오와 밀린 녹음을 받습니다. (블루투스 권한: {:?})",
                            ble_auth
                        ),
                        ui::components::primary_button(
                            if is_scanning { "검색 중지" } else { "기기 검색" },
                            Some("icons/bluetooth.svg"),
                            p,
                            cx.listener(|this, _, _, cx| {
                                let central = this
                                    .ble_central
                                    .get_or_insert_with(OmiCentralManager::new);
                                if central.snapshot().scanning {
                                    central.stop_scan();
                                    this.ble.disconnect();
                                    this.status_toast = Some("Omi BLE 검색을 중지했습니다".into());
                                } else {
                                    central.start_scan();
                                    this.ble.start_scan();
                                    this.status_toast = Some("주변 Omi 기기를 검색 중…".into());
                                }
                                cx.notify();
                            }),
                        ),
                        p,
                    ));
                if let Some(snap) = ble_snap {
                    if let Some(name) = &snap.connected_name {
                        ble_group = ble_group.child(ui::components::hairline(p)).child(
                            ui::components::setting_row(
                                format!("연결됨: {name}"),
                                format!(
                                    "배터리: {} · 패킷: {} · 밀린 녹음: {}초",
                                    snap.battery_pct
                                        .map(|b| format!("{b}%"))
                                        .unwrap_or_else(|| "-".into()),
                                    snap.audio_packets,
                                    self.ble.pending_recordings
                                ),
                                ui::components::soft_button(
                                    "연결 해제",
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
                                .child(format!("BLE 오류: {err}")),
                        );
                    }
                    for dev in &snap.discovered {
                        let pid = dev.id.clone();
                        ble_group = ble_group.child(ui::components::hairline(p)).child(
                            ui::components::setting_row(
                                dev.name.clone(),
                                format!("신호 세기: {} dBm", dev.rssi),
                                ui::components::primary_button(
                                    "연결",
                                    Some("icons/bluetooth.svg"),
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(c) = &this.ble_central {
                                            c.stop_scan();
                                            let ok = c.connect_peripheral(&pid);
                                            this.status_toast = Some(if ok {
                                                "Omi 기기에 연결을 요청했습니다".into()
                                            } else {
                                                "연결 대상 기기를 찾지 못했습니다".into()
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
                col.child(ble_group).child(div().text_xs().text_color(p.subtle).child(format!(
                    "원본 오디오 보관 기간은 '일반 · 오디오 보관'에서 전 수집원 공통으로 설정합니다. · 진단용 Omi 서비스 UUID: {}",
                    ids.omi_service
                )))
            }
            SettingsTab::Models => {
                let models_root = state::shared_models_dir();
                let cohere_ready = state::cohere_v2_installed(&models_root);
                let query = self.model_search_input.read(cx).value().trim().to_owned();
                let installed_lang_count = TINYASR_LANGUAGE_PACKS
                    .iter()
                    .filter(|s| pack_installed(&models_root, s))
                    .count();
                let mut filtered_langs: Vec<_> = TINYASR_LANGUAGE_PACKS
                    .iter()
                    .filter(|s| s.matches_query(&query))
                    .collect();
                filtered_langs
                    .sort_by_key(|s| (!pack_installed(&models_root, s), !s.is_primary, s.key));

                let mut col = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.))
                    .child(div().text_xs().text_color(p.muted).w_full().min_w_0().child(format!(
                        "{} · 저장 위치: {}",
                        if self.egress_policy == EgressPolicy::DeviceOnly {
                            "기기 내 완결 모드: 음성·전사문 전송은 계속 차단되며, 공개 모델 파일만 SHA-256 검증 후 내려받습니다."
                        } else {
                            "Android 카탈로그와 동일한 전체 38개 언어팩 + 2개 기능성 모델을 SHA-256 검증으로 설치합니다."
                        },
                        models_root.display()
                    )))
                    .child(ui::components::section_label(
                        "전사 언어 고정 (TinyASR)",
                        p,
                    ))
                    .child({
                        let mut track = ui::components::segmented_track(p);
                        for (code, label) in [
                            ("", "자동 감지"),
                            ("ko", "한국어"),
                            ("en", "English"),
                            ("ja", "日本語"),
                            ("zh", "中文"),
                        ] {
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
                                            "전사 언어: 자동 감지 (TinyLID 사용)".into()
                                        } else {
                                            format!("전사 언어 고정: {label}")
                                        });
                                        cx.notify();
                                    }
                                }),
                            ));
                        }
                        track
                    })
                    .child(div().text_xs().text_color(p.subtle).child(
                        "자동 감지가 부정확할 때 특정 언어를 고정하면 TinyLID 오판 없이 더 정확하게 전사합니다.",
                    ))
                    .child(ui::components::section_label(
                        "필수 · 보조 기능성 모델 (언어팩 아님)",
                        p,
                    ));

                let mut helper_card = ui::components::inset_group(p);
                for (i, spec) in TINYASR_HELPER_PACKS.iter().enumerate() {
                    let installed = pack_installed(&models_root, spec);
                    let is_downloading = self.downloading_pack.as_deref() == Some(spec.id);
                    if i > 0 {
                        helper_card = helper_card.child(ui::components::hairline(p));
                    }
                    helper_card = helper_card.child(ui::components::setting_row(
                        spec.label,
                        if is_downloading {
                            "SHA-256 검증하며 내려받는 중…"
                        } else if installed {
                            "설치됨"
                        } else {
                            spec.description
                        },
                        if installed && !is_downloading {
                            ui::components::soft_button(
                                "재설치",
                                Some("icons/refresh-cw.svg"),
                                false,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    this.start_pack_download(spec, cx);
                                }),
                            )
                            .into_any_element()
                        } else {
                            ui::components::primary_button(
                                if is_downloading {
                                    "받는 중…"
                                } else {
                                    "설치"
                                },
                                Some("icons/download.svg"),
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    this.start_pack_download(spec, cx);
                                }),
                            )
                            .into_any_element()
                        },
                        p,
                    ));
                }
                col = col
                    .child(helper_card)
                    .child(ui::components::section_label(
                        format!(
                            "언어 전사 모델 (설치 {installed_lang_count} / 전체 {}개)",
                            TINYASR_LANGUAGE_PACKS.len()
                        ),
                        p,
                    ))
                    .child(self.model_search_input.clone());

                let mut lang_card = ui::components::inset_group(p);
                if filtered_langs.is_empty() {
                    lang_card = lang_card.child(ui::components::empty_state(
                        "icons/search.svg",
                        "일치하는 언어팩이 없습니다",
                        "다른 언어 이름이나 ISO 코드(예: ko, en, de, fr, ar)로 검색해 보세요.",
                        p,
                    ));
                } else {
                    for (i, spec) in filtered_langs.into_iter().enumerate() {
                        let installed = pack_installed(&models_root, spec);
                        let is_downloading = self.downloading_pack.as_deref() == Some(spec.id);
                        if i > 0 {
                            lang_card = lang_card.child(ui::components::hairline(p));
                        }
                        lang_card = lang_card.child(ui::components::setting_row(
                            spec.label,
                            if is_downloading {
                                "SHA-256 검증하며 내려받는 중…"
                            } else if installed {
                                "설치됨 · 기기 안에서 바로 사용 가능"
                            } else {
                                spec.description
                            },
                            if installed && !is_downloading {
                                ui::components::soft_button(
                                    "재설치",
                                    Some("icons/refresh-cw.svg"),
                                    false,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        this.start_pack_download(spec, cx);
                                    }),
                                )
                                .into_any_element()
                            } else {
                                ui::components::primary_button(
                                    if is_downloading {
                                        "받는 중…"
                                    } else {
                                        "다운로드"
                                    },
                                    Some("icons/download.svg"),
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        this.start_pack_download(spec, cx);
                                    }),
                                )
                                .into_any_element()
                            },
                            p,
                        ));
                    }
                }
                let extra_models = ui::components::inset_group(p)
                    .child(ui::components::setting_row(
                        "Cohere Transcribe 2 (2B, Q8 GGUF)",
                        if cohere_ready {
                            "공용 모델 저장소에서 감지됨 · 현재 자체 서버(weft-server)에서 가동 중이며 macOS 직접 실행은 DQ-1 평가 후 연결됩니다."
                        } else {
                            "미설치 · 자체 서버(weft-server)용 고정확도 모델입니다. macOS 직접 실행은 DQ-1 평가 후 연결됩니다."
                        },
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(999.))
                            .bg(p.elevated)
                            .text_xs()
                            .text_color(if cohere_ready { p.ok } else { p.subtle })
                            .child(if cohere_ready {
                                "공용 저장소 감지됨"
                            } else {
                                "DQ-1 예정"
                            }),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        "Cohere Transcribe 2 Nano (INT8)",
                        "Android는 sherpa-onnx 정식 릴리스(>v2.0.4, OP-52) 대기 중이며, macOS 로컬 ONNX 직접 실행도 DQ-1 평가 후 연결됩니다.",
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(999.))
                            .bg(p.elevated)
                            .text_xs()
                            .text_color(p.subtle)
                            .child("OP-52 / DQ-1 대기"),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        "Nemotron 3.5 Streaming (0.6B)",
                        "Android 전용(sherpa-onnx) 비권장 구버전으로 유지합니다(OQ-8). macOS는 TinyASR 및 Cohere 계열을 사용합니다.",
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(999.))
                            .bg(p.elevated)
                            .text_xs()
                            .text_color(p.subtle)
                            .child("Android 전용"),
                        p,
                    ));
                col.child(lang_card)
                    .child(ui::components::section_label(
                        "고정확도 오프라인 모델 (추가 엔진 로드맵)",
                        p,
                    ))
                    .child(extra_models)
                    .child(div().text_xs().text_color(p.subtle).child(
                        "공용 모델 저장소는 환경 변수 WEFT_MODELS_DIR로 변경할 수 있으며, 기본 경로(~/.local/share/weft/models)는 Weft.app과 weft-server가 함께 공유합니다.",
                    ))
            }
            SettingsTab::Calendar => {
                let auth_label = match self.calendar_auth {
                    CalendarAuthState::Authorized => "허용됨 (읽기 전용)",
                    CalendarAuthState::Denied => "거부됨 — 시스템 설정에서 허용 필요",
                    CalendarAuthState::NotDetermined => "아직 요청하지 않음",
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
                    .child(ui::components::inset_group(p).child(ui::components::setting_row(
                        format!("EventKit 권한 · {auth_label}"),
                        "선택한 캘린더 일정은 이 기기 안에서만 타임라인에 표시되며 외부로 전송되지 않습니다.",
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().w(px(8.)).h(px(8.)).rounded(px(999.)).bg(auth_color))
                            .child(ui::components::primary_button(
                                "권한 요청 / 새로고침",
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
                                        Some("캘린더 권한과 목록을 다시 확인했습니다".into());
                                    cx.notify();
                                }),
                            )),
                        p,
                    )));

                if self.local_calendars.is_empty() {
                    col = col.child(ui::components::inset_group(p).child(
                        ui::components::empty_state(
                            "icons/calendar.svg",
                            "표시할 로컬 캘린더가 없습니다",
                            "권한을 허용한 뒤 새로고침을 누르면 iCloud·Google·로컬 캘린더가 계정별로 표시됩니다.",
                            p,
                        ),
                    ));
                } else {
                    let mut grouped: std::collections::BTreeMap<String, Vec<&LocalCalendar>> =
                        std::collections::BTreeMap::new();
                    for cal in &self.local_calendars {
                        grouped
                            .entry(if cal.source_name.is_empty() {
                                "기타 캘린더".into()
                            } else {
                                cal.source_name.clone()
                            })
                            .or_default()
                            .push(cal);
                    }
                    for (source, cals) in grouped {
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
                                    "타임라인·캘린더 뷰에 표시 중"
                                } else {
                                    "숨김"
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
                        col = col
                            .child(ui::components::section_label(source, p))
                            .child(group_card);
                    }
                }
                col.child(ui::components::inset_group(p).child(
                    ui::components::setting_row(
                        "요약 시 겹치는 일정 제목을 참고 맥락으로 전달 (선택)",
                        "켜두면 녹음 시각과 겹치는 선택된 캘린더 일정 제목을 요약 참고 자료로 사용합니다. 기기 내 완결(DeviceOnly) 모드에서는 외부로 보내지 않습니다.",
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
                                        "요약 캘린더 맥락 참고 켜짐".into()
                                    } else {
                                        "요약 캘린더 맥락 참고 꺼짐".into()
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
                    .child(div().text_sm().text_color(p.text).child(format!(
                        "용어 {}개 · 치환 규칙 {}개",
                        self.terms.len(),
                        self.replacements.len()
                    )))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(div().flex_1().min_w_0().child(self.term_input.clone()))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(p.accent)
                                    .text_xs()
                                    .text_color(p.on_accent)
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
                                    .child("용어 추가"),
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
                                    .child("삭제"),
                            ),
                    );
                }
                col = col
                    .child(div().text_sm().text_color(p.text).child("전사 치환 규칙"))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(div().flex_1().min_w_0().child(self.repl_from_input.clone()))
                            .child(div().flex_1().min_w_0().child(self.repl_to_input.clone()))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(p.accent)
                                    .text_xs()
                                    .text_color(p.on_accent)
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
                                    .child("규칙 추가"),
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
                                    .child("삭제"),
                            ),
                    );
                }
                if let Some(conv) = &self.selected_conversation {
                    let cid = conv.id.clone();
                    col = col.child(
                        div()
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(p.accent)
                            .text_xs()
                            .text_color(p.accent)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(engine) = &this.engine {
                                        match engine.apply_replacements_to_conversation(&cid) {
                                            Ok(n) => {
                                                this.select_conversation(&cid, cx);
                                                this.status_toast = Some(format!(
                                                    "선택 대화에 치환 적용 완료 ({n}개 구간 변경)"
                                                ));
                                            }
                                            Err(err) => {
                                                this.status_toast =
                                                    Some(format!("치환 적용 실패: {err}"));
                                            }
                                        }
                                        cx.notify();
                                    }
                                }),
                            )
                            .child("선택된 대화에 치환 규칙 적용"),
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
                let eta_text = qp
                    .eta_ms
                    .filter(|&ms| ms > 0)
                    .map(|ms| format!("예상 남은 시간 {}", format_clock_ms(ms as u64)))
                    .unwrap_or_else(|| {
                        if qp.active > 0 || qp.queued > 0 {
                            "남은 시간 계산 중".into()
                        } else {
                            "모두 완료됨".into()
                        }
                    });
                let mut col = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.))
                    .child(
                        ui::components::inset_group(p)
                            .child(ui::components::setting_row(
                                match pct {
                                    Some(pc) => format!("처리 진행률 {pc}%"),
                                    None => format!(
                                        "대기 {}건 · 진행 {}건 · 보류 {}건",
                                        qp.queued, qp.active, qp.held
                                    ),
                                },
                                format!(
                                    "전사 {} · 요약 {} · 노트 {} · {eta_text}",
                                    qp.transcribe.active + qp.transcribe.queued + qp.transcribe.held,
                                    qp.summarize.active + qp.summarize.queued + qp.summarize.held,
                                    qp.note.active + qp.note.queued + qp.note.held
                                ),
                                ui::components::soft_button(
                                    "전체 재시도",
                                    Some("icons/refresh-cw.svg"),
                                    false,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(engine) = &this.engine {
                                            let _ = engine.retry_jobs();
                                            this.refresh_data(cx);
                                            this.status_toast =
                                                Some("보류·대기 작업을 다시 시작했습니다".into());
                                            cx.notify();
                                        }
                                    }),
                                ),
                                p,
                            ))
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
                            "대기 중인 작업이 없습니다",
                            "전사·요약·Markdown 노트 작성이 모두 완료됐습니다.",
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
                            "transcribe" => "녹음 전사",
                            "summarize" => "대화 요약",
                            "note" => "Markdown 노트",
                            other => other,
                        };
                        let state_label = if job.held {
                            "보류됨"
                        } else {
                            "대기 중"
                        };
                        let desc = match &job.last_error {
                            Some(err) if !err.trim().is_empty() => {
                                format!("{state_label} · {err} (시도 {}회)", job.attempts)
                            }
                            _ => format!("{state_label} · 시도 {}회", job.attempts),
                        };
                        list_card = list_card.child(ui::components::setting_row(
                            format!("{kind_label} · {}", job.target.chars().take(12).collect::<String>()),
                            desc,
                            ui::components::soft_button(
                                "재시도",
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
                            ),
                            p,
                        ));
                    }
                    col = col.child(list_card);
                }
                col
            }
            SettingsTab::Vault => {
                use weft_core::path_rule::{PathRuleKind, preview};
                let note_draft = self.note_rule_input.read(cx).value().trim().to_owned();
                let note_preview = preview(PathRuleKind::Conversation, &note_draft, "주간 회의");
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
                        "Obsidian Markdown 폴더",
                        if self.vault_folder.is_empty() {
                            "폴더를 고르면 대화와 날짜별 요약을 Markdown(.md) 사본으로 자동 저장합니다."
                                .to_owned()
                        } else {
                            self.vault_folder.clone()
                        },
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(ui::components::primary_button(
                                if self.vault_folder.is_empty() {
                                    "폴더 선택…"
                                } else {
                                    "폴더 변경…"
                                },
                                Some("icons/folder-open.svg"),
                                p,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(folder) =
                                        choose_folder("Markdown 노트 폴더를 선택하세요")
                                        && let Some(engine) = &this.engine
                                        && let Ok(mut s) = engine.settings()
                                    {
                                        s.vault_folder = folder.display().to_string();
                                        let _ = engine.save_settings(&s);
                                        this.refresh_data(cx);
                                        cx.notify();
                                    }
                                }),
                            ))
                            .when(!self.vault_folder.is_empty(), |d| {
                                d.child(ui::components::soft_button(
                                    "끄기",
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
                                format!("노트 동기화 주의 · 실패 {failed_note_jobs}건 (충돌 {conflict_jobs}건)")
                            } else if !note_jobs.is_empty() {
                                format!("노트 작성 중 · 대기 {}건", note_jobs.len())
                            } else {
                                "노트 동기화 정상".into()
                            },
                            "외부에서 직접 수정한 노트는 덮어쓰지 않고 보호합니다.",
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.))
                                .when(failed_note_jobs > 0, |d| {
                                    d.child(ui::components::soft_button(
                                        "재시도",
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
                                        "경고 건너뛰기",
                                        None,
                                        false,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(engine) = &this.engine {
                                                let n = engine
                                                    .resolve_vault_conflicts_skip()
                                                    .unwrap_or(0);
                                                this.refresh_data(cx);
                                                this.status_toast = Some(format!(
                                                    "파일을 건드리지 않고 충돌 경고 {n}건을 정리했습니다"
                                                ));
                                                cx.notify();
                                            }
                                        }),
                                    ))
                                    .child(ui::components::soft_button(
                                        "덮어쓰기",
                                        None,
                                        true,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(engine) = &this.engine {
                                                let n = engine
                                                    .resolve_vault_conflicts_overwrite()
                                                    .unwrap_or(0);
                                                this.refresh_data(cx);
                                                this.status_toast = Some(format!(
                                                    "충돌 노트 {n}건 덮어쓰기 작업을 대기열에 넣었습니다"
                                                ));
                                                cx.notify();
                                            }
                                        }),
                                    ))
                                }),
                            p,
                        ))
                        .child(ui::components::hairline(p))
                        .child(ui::components::setting_row(
                            "날짜 노트",
                            "하루의 대화 링크·메모리·태스크를 날짜별 노트 하나에 모아 씁니다.",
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
                        .child(ui::components::section_label("대화 노트 경로 규칙", p))
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .child(div().flex_1().min_w_0().child(self.note_rule_input.clone()))
                                .child(ui::components::primary_button(
                                    "저장",
                                    None,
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
                                                Some("대화 노트 경로 규칙을 저장했습니다".into());
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child(ui::components::soft_button(
                                    "기본값",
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
                            Ok(ex) => format!("예시 경로: {ex}.md"),
                            Err(err) => format!("규칙 오류: {err:?}"),
                        }))
                        .when(self.daily_notes, |d| {
                            d.child(ui::components::section_label("날짜 노트 경로 규칙", p))
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(6.))
                                        .child(div().flex_1().min_w_0().child(self.daily_rule_input.clone()))
                                        .child(ui::components::primary_button(
                                            "저장",
                                            None,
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
                                                        "날짜 노트 경로 규칙을 저장했습니다".into(),
                                                    );
                                                    cx.notify();
                                                }
                                            }),
                                        ))
                                        .child(ui::components::soft_button(
                                            "기본값",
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
                                    Ok(ex) => format!("예시 경로: {ex}.md"),
                                    Err(err) => format!("규칙 오류: {err:?}"),
                                }))
                        })
                        .child(ui::components::hairline(p))
                        .child(ui::components::setting_row(
                            "전체 다시 내보내기",
                            "지운 노트까지 빠진 것을 다시 씁니다. 직접 고친 노트는 보호합니다.",
                            ui::components::soft_button(
                                "전체 내보내기",
                                Some("icons/download.svg"),
                                false,
                                p,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(engine) = &this.engine {
                                        let _ = engine.export_notes();
                                        this.refresh_data(cx);
                                        this.status_toast =
                                            Some("모든 노트를 대기열에 넣어 작성 중입니다".into());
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
                    "JSON 백업 내보내기",
                    "대화·마커·메모리·태스크·채팅·설정을 JSON v1 파일로 저장합니다. API 키·서버 토큰·화자 음성 임베딩·원음 파일은 제외됩니다.",
                    ui::components::primary_button(
                        "내보내기…",
                        Some("icons/download.svg"),
                        p,
                        cx.listener(|this, _, _, cx| this.export_backup_via_dialog(cx)),
                    ),
                    p,
                ))
                .child(ui::components::hairline(p))
                .child(ui::components::setting_row(
                    "JSON 백업 가져오기 (병합)",
                    "기존 기록을 지우지 않고 백업 파일의 항목을 추가하거나 최신 내용으로 병합합니다.",
                    ui::components::soft_button(
                        "가져오기…",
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
                        "대화 기록",
                        "로컬 SQLite에 저장된 대화 건수와 누적 길이",
                        div().text_sm().text_color(p.text).child(format!(
                            "{}건 · {}",
                            self.conversations.len(),
                            format_clock_ms(total_ms as u64)
                        )),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        "보관 중인 원본 오디오",
                        "기록 상세에서 재생·구간 시크 가능한 파일 수",
                        div()
                            .text_sm()
                            .text_color(p.text)
                            .child(format!("{audio_count}개")),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        "메모리 · 태스크 · 채팅",
                        "요약에서 추출하거나 직접 추가한 항목",
                        div().text_sm().text_color(p.text).child(format!(
                            "메모리 {} · 태스크 {} · 질문 {}",
                            self.memories.len(),
                            self.tasks.len(),
                            self.chat_messages.len()
                        )),
                        p,
                    ))
                    .child(ui::components::hairline(p))
                    .child(ui::components::setting_row(
                        "화자 이름 사전 · 용어 규칙",
                        "기기 내 저장된 화자 이름과 전사 교정 규칙",
                        div().text_sm().text_color(p.text).child(format!(
                            "화자 {} · 용어 {} · 치환 {}",
                            self.speaker_profiles.len(),
                            self.terms.len(),
                            self.replacements.len()
                        )),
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
                                    .child("화자 프로필은 어떻게 쓰나요?"),
                            )
                            .child(div().text_xs().text_color(p.muted).w_full().min_w_0().child(
                                "회의에서 분리된 '화자 1' 같은 익명 화자에 실제 이름을 붙이고 로컬 음성 특징(임베딩)을 이 기기 안에만 보관하는 기능입니다. 백업·클라우드·MCP에는 절대 포함되지 않습니다. 자동 음성 임베딩 추출은 DQ-2 한국어 평가 후 연결될 예정이며, 지금은 수동 등록·이름 변경·삭제가 가능합니다.",
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().child(self.speaker_profile_name_input.clone()))
                            .child(ui::components::primary_button(
                                "프로필 추가",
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
                                            Some("로컬 화자 프로필을 등록했습니다".into());
                                        cx.notify();
                                    }
                                }),
                            )),
                    );

                if self.speaker_profiles.is_empty() {
                    col = col.child(ui::components::inset_group(p).child(
                        ui::components::empty_state(
                            "icons/users.svg",
                            "등록된 화자 프로필이 없습니다",
                            "위 입력란에 자주 대화하는 사람의 이름을 등록하거나, 대화 상세 화면에서 화자 이름을 직접 바꿀 수 있습니다.",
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
                                    "음성 미등록 (이름만 저장됨)".to_owned()
                                } else {
                                    format!("음성 임베딩 샘플 {}개", sp.sample_count)
                                },
                                sp.id
                            ),
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(ui::components::soft_button(
                                    "입력값으로 이름 변경",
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
                                                Some("화자 프로필 이름을 변경했습니다".into());
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child(ui::components::soft_button(
                                    "삭제",
                                    Some("icons/trash.svg"),
                                    true,
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(engine) = &this.engine {
                                            let _ = engine.delete_speaker_profile(&sp_id);
                                            this.refresh_data(cx);
                                            this.status_toast =
                                                Some("화자 프로필을 삭제했습니다".into());
                                            cx.notify();
                                        }
                                    }),
                                )),
                            p,
                        ));
                    }
                    col = col.child(card).child(ui::components::soft_button(
                        "전체 삭제",
                        Some("icons/trash.svg"),
                        true,
                        p,
                        cx.listener(|this, _, _, cx| {
                            if let Some(engine) = &this.engine {
                                let _ = engine.delete_all_speaker_profiles();
                                this.refresh_data(cx);
                                this.status_toast =
                                    Some("모든 로컬 화자 프로필을 삭제했습니다".into());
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
                                "읽기 전용 로컬 MCP 서버",
                                if let Some(url) = &running_url {
                                    format!("실행 중 · {url}")
                                } else if blocked_by_policy {
                                    "기기 내 완결(DeviceOnly) 모드에서 차단됨. 아래 허용 스위치를 켜야 열 수 있습니다."
                                        .to_owned()
                                } else {
                                    format!(
                                        "꺼짐 · 켜면 loopback(127.0.0.1:{})에만 읽기 전용 MCP를 엽니다.",
                                        weft_core::mcp::PORT
                                    )
                                },
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when_some(running_url.clone(), |d, url| {
                                        d.child(ui::components::soft_button(
                                            "주소 복사",
                                            Some("icons/copy.svg"),
                                            false,
                                            p,
                                            cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    url.clone(),
                                                ));
                                                this.status_toast =
                                                    Some("MCP 서버 주소를 복사했습니다".into());
                                                cx.notify();
                                            }),
                                        ))
                                    })
                                    .child(if is_running {
                                        ui::components::soft_button(
                                            "중지",
                                            Some("icons/square.svg"),
                                            true,
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                this.mcp.stop();
                                                this.status_toast =
                                                    Some("로컬 MCP 서버를 중지했습니다".into());
                                                cx.notify();
                                            }),
                                        )
                                        .into_any_element()
                                    } else {
                                        ui::components::primary_button(
                                            "시작",
                                            Some("icons/play.svg"),
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                if this.egress_policy == EgressPolicy::DeviceOnly
                                                    && !this.allow_loopback_mcp
                                                {
                                                    this.status_toast = Some(
                                                        "DeviceOnly 모드에서는 먼저 로컬 loopback MCP 허용을 켜세요"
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
                                                        this.status_toast = Some(format!(
                                                            "로컬 MCP 서버 시작됨: http://{bound}/mcp"
                                                        ));
                                                    }
                                                    Err(err) => {
                                                        this.status_toast =
                                                            Some(format!("MCP 시작 실패: {err}"));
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
                                "접속 토큰 (Bearer)",
                                if has_token {
                                    "발급됨 (해시만 Keychain에 저장됨)"
                                } else {
                                    "미발급 — 클라이언트가 연결하려면 토큰이 필요합니다."
                                },
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(ui::components::soft_button(
                                        if has_token { "재발급" } else { "토큰 발급" },
                                        Some("icons/plus.svg"),
                                        false,
                                        p,
                                        cx.listener(|this, _, _, cx| {
                                            match this.mcp.issue_token() {
                                                Ok(tok) => {
                                                    this.mcp_last_token = Some(tok);
                                                    this.status_toast = Some(
                                                        "새 MCP 토큰을 발급했습니다. 지금 복사해 두세요."
                                                            .into(),
                                                    );
                                                }
                                                Err(err) => {
                                                    this.status_toast =
                                                        Some(format!("토큰 발급 실패: {err:?}"));
                                                }
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .when(has_token, |d| {
                                        d.child(ui::components::soft_button(
                                            "폐기",
                                            Some("icons/trash.svg"),
                                            true,
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                let _ = this.mcp.revoke_token();
                                                this.mcp_last_token = None;
                                                this.status_toast =
                                                    Some("MCP 토큰을 폐기했습니다".into());
                                                cx.notify();
                                            }),
                                        ))
                                    }),
                                p,
                            ))
                            .child(ui::components::hairline(p))
                            .child(ui::components::setting_row(
                                "DeviceOnly에서 로컬 loopback MCP 허용",
                                "외부 인터넷으로 나가지 않는 127.0.0.1 MCP 수신만 예외적으로 허용합니다.",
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
                            "발급된 토큰 (한 번만 표시)",
                            "화면을 떠나거나 지우면 다시 볼 수 없습니다. 지금 복사해 클라이언트에 넣으세요.",
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(ui::components::primary_button(
                                    "토큰 복사",
                                    Some("icons/copy.svg"),
                                    p,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            tok.clone(),
                                        ));
                                        this.status_toast =
                                            Some("MCP 토큰을 복사했습니다".into());
                                        cx.notify();
                                    }),
                                ))
                                .child(ui::components::soft_button(
                                    "닫기",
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
            .w_full()
            .min_w_0()
            .child(nav_pane)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .flex_1()
                    .w_full()
                    .min_w_0()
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
                            SettingsTab::Processing
                                | SettingsTab::Audio
                                | SettingsTab::Models
                                | SettingsTab::Calendar
                                | SettingsTab::Queue
                                | SettingsTab::Backup
                                | SettingsTab::Stats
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
                    )
                    .child(ui::components::soft_button(
                        tr(Key::NavAbout),
                        Some("icons/info.svg"),
                        false,
                        p,
                        cx.listener(|this, _, _, cx| {
                            this.page = Page::About;
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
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
                    this.sidebar_open = !this.sidebar_open;
                    cx.notify();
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
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr(source_label_key(self.capture_mode))),
            )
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
                            .bg(p.accent_soft)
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
            Page::Memories => {
                let mut col =
                    div()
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
                                                .child(tr(Key::NavMemories)),
                                        ),
                                )
                                .child(div().text_xs().text_color(p.muted).child(
                                    "대화에서 추출되거나 직접 저장한 핵심 사실·맥락입니다.",
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(div().flex_1().min_w_0().child(self.memory_input.clone()))
                                .child(ui::components::primary_button(
                                    "추가",
                                    Some("icons/plus.svg"),
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        let content =
                                            this.memory_input.read(cx).value().trim().to_owned();
                                        if let Some(engine) = &this.engine
                                            && !content.is_empty()
                                        {
                                            let mem = Memory {
                                                id: new_id(),
                                                content,
                                                category: "fact".into(),
                                                created_at: now_ms(),
                                                source_conversation_id: None,
                                            };
                                            let _ = engine.with_store(|s| s.save_memory(&mem));
                                            this.memory_input.update(cx, |i, cx| i.clear(cx));
                                            this.refresh_data(cx);
                                            cx.notify();
                                        }
                                    }),
                                )),
                        );
                if self.memories.is_empty() {
                    col = col.child(ui::components::inset_group(p).child(
                        ui::components::empty_state(
                            "icons/lightbulb.svg",
                            "저장된 메모리가 없습니다",
                            "위 입력란에 기억할 사실을 적거나 대화를 녹음해 보세요.",
                            p,
                        ),
                    ));
                } else {
                    let mut group = ui::components::inset_group(p);
                    for (i, mem) in self.memories.iter().enumerate() {
                        let mid = mem.id.clone();
                        if i > 0 {
                            group = group.child(ui::components::hairline(p));
                        }
                        group = group.child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .gap(px(12.))
                                .px(px(16.))
                                .py(px(12.))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_sm()
                                        .text_color(p.text)
                                        .child(mem.content.clone()),
                                )
                                .child(
                                    div()
                                        .p(px(6.))
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(engine) = &this.engine {
                                                    let _ = engine
                                                        .with_store(|s| s.delete_memory(&mid));
                                                    this.refresh_data(cx);
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .child(assets::icon("icons/trash.svg", 14., p.subtle)),
                                ),
                        );
                    }
                    col = col.child(group);
                }
                col.into_any_element()
            }
            Page::Tasks => {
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
                                        div().text_xl().text_color(p.text).child(tr(Key::NavTasks)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child("회의나 기록에서 나온 할 일을 체크하며 관리합니다."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().child(self.task_input.clone()))
                            .child(ui::components::primary_button(
                                "추가",
                                Some("icons/plus.svg"),
                                p,
                                cx.listener(|this, _, _, cx| {
                                    let title = this.task_input.read(cx).value().trim().to_owned();
                                    if let Some(engine) = &this.engine
                                        && !title.is_empty()
                                    {
                                        let now = now_ms();
                                        let task = Task {
                                            id: new_id(),
                                            title,
                                            description: None,
                                            due_date: None,
                                            created_at: now,
                                            source_conversation_id: None,
                                            is_completed: false,
                                            notification_id: weft_core::model::notification_id_for(
                                                now,
                                            ),
                                        };
                                        let _ = engine.with_store(|s| s.save_task(&task));
                                        this.task_input.update(cx, |i, cx| i.clear(cx));
                                        this.refresh_data(cx);
                                        cx.notify();
                                    }
                                }),
                            )),
                    );
                if self.tasks.is_empty() {
                    col = col.child(ui::components::inset_group(p).child(
                        ui::components::empty_state(
                            "icons/list-checks.svg",
                            "등록된 태스크가 없습니다",
                            "위 입력란에 할 일을 추가하거나 대화를 요약해 보세요.",
                            p,
                        ),
                    ));
                } else {
                    let mut group = ui::components::inset_group(p);
                    for (i, task) in self.tasks.iter().enumerate() {
                        let id = task.id.clone();
                        let del_id = task.id.clone();
                        let done = task.is_completed;
                        if i > 0 {
                            group = group.child(ui::components::hairline(p));
                        }
                        group = group.child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .gap(px(12.))
                                .px(px(16.))
                                .py(px(12.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .flex_1()
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(engine) = &this.engine {
                                                    let _ = engine.with_store(|s| {
                                                        s.set_task_completed(&id, !done)
                                                    });
                                                    this.refresh_data(cx);
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .w(px(18.))
                                                .h(px(18.))
                                                .rounded(px(999.))
                                                .bg(if done { p.accent } else { p.elevated })
                                                .border_1()
                                                .border_color(if done {
                                                    p.accent
                                                } else {
                                                    p.border
                                                })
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
                                                .text_sm()
                                                .text_color(if done { p.subtle } else { p.text })
                                                .child(task.title.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .p(px(6.))
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(engine) = &this.engine {
                                                    let _ = engine
                                                        .with_store(|s| s.delete_task(&del_id));
                                                    this.refresh_data(cx);
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .child(assets::icon("icons/trash.svg", 14., p.subtle)),
                                ),
                        );
                    }
                    col = col.child(group);
                }
                col.into_any_element()
            }
            Page::Chat => {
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
                                        div().text_xl().text_color(p.text).child(tr(Key::NavChat)),
                                    ),
                            )
                            .child(div().text_xs().text_color(p.muted).child(
                                "저장된 대화·메모리를 바탕으로 질문하고 답변을 확인합니다.",
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().child(self.chat_input.clone()))
                            .child(ui::components::primary_button(
                                "질문",
                                Some("icons/message-circle.svg"),
                                p,
                                cx.listener(|this, _, _, cx| {
                                    let q = this.chat_input.read(cx).value().trim().to_owned();
                                    if let Some(engine) = &this.engine
                                        && !q.is_empty()
                                    {
                                        let _ = engine.ask(&q);
                                        this.chat_input.update(cx, |i, cx| i.clear(cx));
                                        this.refresh_data(cx);
                                        cx.notify();
                                    }
                                }),
                            )),
                    );
                if self.chat_messages.is_empty() {
                    col = col.child(ui::components::inset_group(p).child(
                        ui::components::empty_state(
                            "icons/message-circle.svg",
                            "아직 대화가 없습니다",
                            "지난 회의 내용이나 기억해 둔 정보를 자유롭게 물어보세요.",
                            p,
                        ),
                    ));
                } else {
                    for msg in &self.chat_messages {
                        col = col.child(
                            div()
                                .flex()
                                .w_full()
                                .when(msg.is_user, |d| d.justify_end())
                                .child(
                                    div()
                                        .max_w(px(560.))
                                        .px(px(14.))
                                        .py(px(10.))
                                        .rounded(px(12.))
                                        .bg(if msg.is_user {
                                            p.accent_soft
                                        } else {
                                            p.surface
                                        })
                                        .text_sm()
                                        .text_color(p.text)
                                        .child(msg.text.clone()),
                                ),
                        );
                    }
                }
                col.into_any_element()
            }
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
                this.zoom_level = (this.zoom_level + 0.1).min(1.6);
                window.set_rem_size(px(16.0 * this.zoom_level));
                this.status_toast = Some(format!("화면 크기: {:.0}%", this.zoom_level * 100.0));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| {
                this.zoom_level = (this.zoom_level - 0.1).max(0.8);
                window.set_rem_size(px(16.0 * this.zoom_level));
                this.status_toast = Some(format!("화면 크기: {:.0}%", this.zoom_level * 100.0));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, window, cx| {
                this.zoom_level = 1.0;
                window.set_rem_size(px(16.0));
                this.status_toast = Some("화면 크기: 100%".into());
                cx.notify();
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
                this.page = Page::History;
                let fh = this.search_input.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                cx.notify();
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
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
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
                    let _ = engine.add_marker(&conv.id, now_ms(), MarkerKind::Bookmark, "북마크");
                    this.selected_markers = engine.markers_for(&conv.id).unwrap_or_default();
                    this.status_toast = Some("북마크를 추가했습니다".into());
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SourceMicOnly, _, cx| {
                this.capture_mode = CaptureMode::MicOnly;
                this.sync_widget_snapshot();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SourceSystemOnly, _, cx| {
                this.capture_mode = CaptureMode::SystemOnly;
                this.sync_widget_snapshot();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SourceMicAndSystem, _, cx| {
                this.capture_mode = CaptureMode::MicAndSystem;
                this.sync_widget_snapshot();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SourceOmiBle, _, cx| {
                this.capture_mode = CaptureMode::OmiBle;
                this.sync_widget_snapshot();
                cx.notify();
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
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowPrivacy, _, cx| {
                this.page = Page::Settings;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowLicenses, _, cx| {
                this.page = Page::About;
                cx.notify();
            }));

        // 접힘 상태에서도 64px 아이콘 레일을 항상 유지한다(LedgerMind 패턴).
        root = root.child(sidebar);
        let mut main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .child(header)
            .child(if matches!(self.page, Page::History | Page::Calendar) {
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
                    .child(body)
                    .into_any_element()
            });
        if let Some(toast) = &self.status_toast {
            main = main.child(
                div()
                    .px(px(20.))
                    .py(px(8.))
                    .bg(p.accent_soft)
                    .text_xs()
                    .text_color(p.accent)
                    .child(toast.clone()),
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
        cx.on_app_quit(|_| async {}).detach();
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
                let fh = view.read(cx).root_focus.clone();
                window.focus(&fh, cx);
                cx.activate(true);
                view
            },
        )
        .detach();
    });
}
