//! Weft macOS 데스크톱 앱(GPUI 0.3.0) — 실제 OS 런타임 통합 셸.

mod i18n;
mod menus;
mod platform;
mod state;
mod theme;
mod transcribe;
mod ui;
mod vad_chunker;

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, Entity, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, Styled, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, prelude::FluentBuilder, px, size,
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
    settings::{EgressPolicy, ServerProfile},
    store::Job,
    transcript_format::{CopyOptions, CopyPreset},
};

use crate::{
    i18n::{Key, Lang, t},
    menus::{
        About, AddBookmark, CloseWindow, CopyTranscript, ExportBackup, Find, HideApp, HideOthers,
        ImportBackup, ImportFile, OpenMainWindow, OpenSettings, PauseResume, PolicyDeviceOnly,
        PolicyPrivateOnly, PolicyStandard, Quit, ShowAll, ShowLicenses, ShowPrivacy, ShowShortcuts,
        SourceMicAndSystem, SourceMicOnly, SourceOmiBle, SourceSystemOnly, ToggleFullscreen,
        ToggleRecording, ToggleScreenShareHide, ToggleSidebar, ViewCalendar, ViewChat, ViewHistory,
        ViewLive, ViewMemories, ViewTasks,
    },
    platform::{
        audio_capture::MicCaptureHandle,
        audio_import,
        audio_input::{AudioInputDevice, list_input_devices},
        ble::{OmiBleAdapter, bluetooth_auth_state, omi_gatt_ids},
        calendar::{
            CalendarAuthState, CalendarEvent, LocalCalendar, filter_events, list_local_calendars,
            query_calendar_auth_state, query_events_safe, request_calendar_access,
        },
        keychain::KeychainSecrets,
        menubar::{QueueCounts, StatusBarItem, WidgetSnapshot},
        model_download::{TINYASR_CORE_PACKS, download_pack_verified, pack_installed},
        system_audio::{CaptureMode, process_tap_supported},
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

#[derive(Default)]
struct LiveAudioStats {
    recorded_ms: u64,
    last_level: Option<AudioLevel>,
}

struct WeftView {
    engine: Option<Arc<Engine>>,
    status_item: Option<StatusBarItem>,
    mic_handle: Option<MicCaptureHandle>,
    mic_stop_flag: Arc<AtomicBool>,
    live_audio_stats: Arc<Mutex<LiveAudioStats>>,
    page: Page,
    settings_tab: SettingsTab,
    lang: Lang,
    sidebar_open: bool,
    hide_screen_share: bool,
    recording: bool,
    paused: bool,
    capture_mode: CaptureMode,
    egress_policy: EgressPolicy,
    llm_disabled: bool,
    gain_db: f32,
    input_devices: Vec<AudioInputDevice>,
    selected_device_uid: Option<String>,
    ble: OmiBleAdapter,
    metrics: LiveMetrics,
    conversations: Vec<ConversationSummary>,
    selected_conversation: Option<Conversation>,
    selected_markers: Vec<Marker>,
    day_buckets: Vec<DayBucket>,
    memories: Vec<Memory>,
    tasks: Vec<Task>,
    chat_messages: Vec<ChatMessage>,
    jobs: Vec<Job>,
    speaker_profiles: Vec<SpeakerProfile>,
    servers: Vec<ServerProfile>,
    terms: Vec<String>,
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
    memory_input: Entity<TextInput>,
    task_input: Entity<TextInput>,
    chat_input: Entity<TextInput>,
    server_url_input: Entity<TextInput>,
    server_token_input: Entity<TextInput>,
    term_input: Entity<TextInput>,
    build_info: BuildInfo,
    about_copied: bool,
    quit_confirm_open: bool,
}

impl WeftView {
    fn new(cx: &mut Context<Self>) -> Self {
        let engine = match state::open_engine() {
            Ok(e) => Some(Arc::new(e)),
            Err(err) => {
                log::error!("event=engine_open_failed error={err}");
                None
            }
        };
        let (
            egress_policy,
            lang,
            llm_disabled,
            visible_calendar_ids,
            servers,
            terms,
            vault_folder,
            daily_notes,
        ) = engine
            .as_ref()
            .and_then(|e| e.settings().ok())
            .map(|s| {
                (
                    s.egress_policy,
                    Lang::from_setting(&s.app_language),
                    s.llm == Backend::Disabled,
                    s.visible_calendar_ids,
                    s.servers,
                    s.terms,
                    s.vault_folder,
                    s.daily_notes,
                )
            })
            .unwrap_or((
                EgressPolicy::Standard,
                Lang::Ko,
                false,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                String::new(),
                true,
            ));

        let input_devices = list_input_devices();
        let selected_device_uid = input_devices.first().map(|d| d.uid.clone());
        let calendar_auth = query_calendar_auth_state();
        let local_calendars = list_local_calendars();
        let now = now_ms();
        let local_events =
            query_events_safe(calendar_auth, now - 30 * 86_400_000, now + 86_400_000);
        let status_item = StatusBarItem::install();

        let search_input = cx.new(|cx| TextInput::new("대화 검색… (Cmd+F)", false, cx));
        let marker_input = cx.new(|cx| TextInput::new("북마크/메모 내용…", false, cx));
        let speaker_input = cx.new(|cx| TextInput::new("화자 1 새 이름…", false, cx));
        let memory_input = cx.new(|cx| TextInput::new("새 메모리 내용…", false, cx));
        let task_input = cx.new(|cx| TextInput::new("새 할 일 제목…", false, cx));
        let chat_input = cx.new(|cx| TextInput::new("기록에 관해 질문하기…", false, cx));
        let server_url_input = cx.new(|cx| TextInput::new("https://host:8443", false, cx));
        let server_token_input = cx.new(|cx| TextInput::new("서버 토큰 (Keychain 저장)", true, cx));
        let term_input = cx.new(|cx| TextInput::new("용어/고유명사 추가…", false, cx));

        let mut view = Self {
            engine,
            status_item,
            mic_handle: None,
            mic_stop_flag: Arc::new(AtomicBool::new(false)),
            live_audio_stats: Arc::new(Mutex::new(LiveAudioStats::default())),
            page: Page::Live,
            settings_tab: SettingsTab::Processing,
            lang,
            sidebar_open: true,
            hide_screen_share: false,
            recording: false,
            paused: false,
            capture_mode: CaptureMode::MicOnly,
            egress_policy,
            llm_disabled,
            gain_db: 0.0,
            input_devices,
            selected_device_uid,
            ble: OmiBleAdapter::default(),
            metrics: LiveMetrics::default(),
            conversations: Vec::new(),
            selected_conversation: None,
            selected_markers: Vec::new(),
            day_buckets: Vec::new(),
            memories: Vec::new(),
            tasks: Vec::new(),
            chat_messages: Vec::new(),
            jobs: Vec::new(),
            speaker_profiles: Vec::new(),
            servers,
            terms,
            vault_folder,
            daily_notes,
            visible_calendar_ids,
            local_calendars,
            local_events,
            calendar_auth,
            status_toast: None,
            search_input,
            marker_input,
            speaker_input,
            memory_input,
            task_input,
            chat_input,
            server_url_input,
            server_token_input,
            term_input,
            build_info: BuildInfo::current(),
            about_copied: false,
            quit_confirm_open: false,
        };
        view.refresh_data(cx);
        view.sync_widget_snapshot();
        view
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
            self.servers = s.servers;
            self.terms = s.terms;
            self.vault_folder = s.vault_folder;
            self.daily_notes = s.daily_notes;
            self.visible_calendar_ids = s.visible_calendar_ids;
        }
        if let Ok(stats) = self.live_audio_stats.lock() {
            self.metrics.recorded_ms = stats.recorded_ms;
        }
    }

    fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording {
            self.mic_stop_flag.store(true, Ordering::Relaxed);
            if let Some(handle) = self.mic_handle.take() {
                handle.stop();
            }
            if let Some(engine) = &self.engine {
                engine.stop();
            }
            self.recording = false;
            self.paused = false;
            self.status_toast = Some("녹음을 종료하고 저장했습니다".into());
            send_local_notification("Weft", "녹음을 종료하고 저장했습니다");
            self.refresh_data(cx);
        } else {
            let preferred = self
                .input_devices
                .iter()
                .find(|d| self.selected_device_uid.as_deref() == Some(d.uid.as_str()))
                .map(|d| d.name.as_str());
            let eng_opt = self.engine.clone();
            let stats = self.live_audio_stats.clone();
            if let Some(engine) = &self.engine {
                let _ = engine.start(Source::PhoneMic, None);
            }
            if let Ok(mut st) = self.live_audio_stats.lock() {
                *st = LiveAudioStats::default();
            }
            match MicCaptureHandle::start_with_sink(preferred, self.gain_db, false, move |pkt| {
                let chunk_ms = (pkt.pcm.len() as u64 * 1_000) / 16_000;
                if let Ok(mut st) = stats.lock() {
                    st.recorded_ms = st.recorded_ms.saturating_add(chunk_ms);
                    st.last_level = Some(pkt.level);
                }
                if let Some(engine) = &eng_opt {
                    engine.mic_pcm(&weft_core::audio::pcm_to_bytes(&pkt.pcm));
                }
            }) {
                Ok(handle) => {
                    self.mic_stop_flag.store(false, Ordering::Relaxed);
                    self.mic_handle = Some(handle);
                    self.recording = true;
                    self.paused = false;
                    self.status_toast = Some("마이크 녹음을 시작했습니다".into());
                }
                Err(err) => {
                    if let Some(engine) = &self.engine {
                        engine.stop();
                    }
                    self.status_toast = Some(format!("녹음 시작 실패: {err}"));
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
                    for chunk in pcm.chunks(3_200) {
                        engine.mic_pcm(&weft_core::audio::pcm_to_bytes(chunk));
                    }
                    engine.stop();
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
            "Process Tap 지원 (화면 녹화 권한 불필요)"
        } else {
            "macOS 14.4 이상 필요"
        };

        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(div().text_xl().text_color(p.text).child(tr(Key::NavLive)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .bg(if self.recording { p.danger } else { p.accent })
                            .text_sm()
                            .text_color(gpui::rgb(0xFFFFFF))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.toggle_recording(cx)),
                            )
                            .child(if self.recording {
                                tr(Key::ActionStop)
                            } else {
                                tr(Key::ActionStart)
                            }),
                    )
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(p.border)
                            .bg(p.surface)
                            .text_sm()
                            .text_color(p.text)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.toggle_pause(cx)),
                            )
                            .child(if self.paused {
                                tr(Key::ActionResume)
                            } else {
                                tr(Key::ActionPause)
                            }),
                    )
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(p.border)
                            .bg(p.surface)
                            .text_sm()
                            .text_color(p.text)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.import_audio_via_dialog(cx)),
                            )
                            .child("파일 가져오기… (Cmd+O)"),
                    )
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(p.border)
                            .bg(p.surface)
                            .text_sm()
                            .text_color(p.text)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.copy_selected_transcript(CopyPreset::MeetingFull, cx);
                                }),
                            )
                            .child(tr(Key::ActionCopyAll)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(14.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.surface)
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text)
                            .child(format!("입력 장치: {device_name}")),
                    )
                    .child(div().text_xs().text_color(p.muted).child(tap_status))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text)
                                    .child(format!("마이크 Gain: {:+.1} dB", self.gain_db)),
                            )
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(p.border)
                                    .text_xs()
                                    .text_color(p.text)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| this.adjust_gain(-3.0, cx)),
                                    )
                                    .child("-3 dB"),
                            )
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(p.border)
                                    .text_xs()
                                    .text_color(p.text)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| this.adjust_gain(3.0, cx)),
                                    )
                                    .child("+3 dB"),
                            ),
                    )
                    .child(div().text_xs().text_color(p.muted).child(format!(
                        "녹음 {} · 전사 {} · 밀림 {} · 속도 {rt_text}",
                        format_clock_ms(self.metrics.recorded_ms),
                        format_clock_ms(self.metrics.transcribed_ms),
                        format_clock_ms(self.metrics.backlog_ms()),
                    )))
                    .child({
                        let level_opt = self
                            .live_audio_stats
                            .lock()
                            .ok()
                            .and_then(|st| st.last_level);
                        let (db, clipped) = level_opt
                            .map(|l| (l.rms_dbfs, l.clipped))
                            .unwrap_or((-96.0, false));
                        let pct = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().text_xs().text_color(p.muted).child(format!(
                                "입력 레벨: {db:.1} dBFS{}",
                                if clipped { " [클리핑]" } else { "" }
                            )))
                            .child(
                                div().w_full().h(px(6.)).rounded(px(3.)).bg(p.bg).child(
                                    div()
                                        .h(px(6.))
                                        .w(px(280. * pct))
                                        .rounded(px(3.))
                                        .bg(if clipped { p.danger } else { p.ok }),
                                ),
                            )
                    })
                    .child(div().text_xs().text_color(p.muted).child(format!(
                        "화면 공유 숨김: {} · 요약: {}",
                        if self.hide_screen_share {
                            "켜짐"
                        } else {
                            "꺼짐"
                        },
                        if self.llm_disabled {
                            tr(Key::LlmDisabled)
                        } else {
                            "활성"
                        }
                    ))),
            )
            .into_any_element()
    }

    fn render_history(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tr = |k: Key| t(self.lang, k);
        let mut list = div().flex().flex_col().gap(px(6.)).w(px(300.));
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
            let mut panel = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .flex_1()
                .p(px(14.))
                .rounded(px(10.))
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .child(
                    div()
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
                                .text_color(gpui::rgb(0xFFFFFF))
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
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(p.danger)
                                .text_xs()
                                .text_color(p.danger)
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(engine) = &this.engine {
                                            let _ = engine.delete_conversation(&cid);
                                            this.selected_conversation = None;
                                            this.selected_markers.clear();
                                            this.refresh_data(cx);
                                            this.status_toast = Some("대화를 삭제했습니다".into());
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child("대화 삭제")
                        }),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(div().flex_1().child(self.marker_input.clone()))
                        .child(
                            div()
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
                        .gap(px(6.))
                        .child(div().flex_1().child(self.speaker_input.clone()))
                        .child(
                            div()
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
                let speaker = weft_core::diarization::display_speaker_name(
                    &conv.speaker_names,
                    seg.speaker_id,
                    self.lang == Lang::Ko,
                );
                panel = panel.child(
                    div()
                        .flex()
                        .justify_between()
                        .gap(px(8.))
                        .text_sm()
                        .text_color(p.text)
                        .child(format!("{speaker}: {}", seg.text))
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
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
                                                            .restore_segment_raw_text(&cid, idx);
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
            panel
        } else {
            div()
                .flex_1()
                .p(px(14.))
                .rounded(px(10.))
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("목록에서 대화를 선택하세요."),
                )
        };

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xl()
                            .text_color(p.text)
                            .child(tr(Key::NavHistory)),
                    )
                    .child(
                        div().flex().gap(px(6.)).child(
                            div()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(p.surface)
                                .border_1()
                                .border_color(p.border)
                                .text_xs()
                                .text_color(p.text)
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.page = Page::Calendar;
                                        cx.notify();
                                    }),
                                )
                                .child(tr(Key::HistoryCalendar)),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(div().flex_1().child(self.search_input.clone()))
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
            .child(div().flex().gap(px(14.)).child(list).child(detail))
            .into_any_element()
    }

    fn render_calendar(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tr = |k: Key| t(self.lang, k);
        let events = filter_events(
            &self.local_events,
            &self.visible_calendar_ids,
            now_ms() - 30 * 86_400_000,
            now_ms() + 86_400_000,
        );
        let mut grid = div().flex().flex_col().gap(px(8.));
        for ev in &events {
            grid = grid.child(
                div()
                    .p(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(p.accent)
                    .bg(p.accent_soft)
                    .text_sm()
                    .text_color(p.accent)
                    .child(format!("[로컬 일정] {}", ev.title)),
            );
        }
        if self.day_buckets.is_empty() && events.is_empty() {
            grid = grid.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("최근 30일 기록이 없습니다."),
            );
        } else {
            for b in &self.day_buckets {
                grid = grid.child(
                    div()
                        .flex()
                        .justify_between()
                        .p(px(10.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(p.border)
                        .bg(p.surface)
                        .child(div().text_sm().text_color(p.text).child(b.day.clone()))
                        .child(div().text_xs().text_color(p.muted).child(format!(
                            "{}건 · {}",
                            b.count,
                            format_clock_ms(b.total_duration_ms.max(0) as u64)
                        ))),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xl()
                            .text_color(p.text)
                            .child(tr(Key::HistoryCalendar)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(p.border)
                                    .bg(p.surface)
                                    .text_xs()
                                    .text_color(p.text)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.calendar_auth = query_calendar_auth_state();
                                            this.local_calendars = list_local_calendars();
                                            let n = now_ms();
                                            this.local_events = query_events_safe(
                                                this.calendar_auth,
                                                n - 30 * 86_400_000,
                                                n + 86_400_000,
                                            );
                                            this.status_toast =
                                                Some("로컬 캘린더를 새로고침했습니다".into());
                                            cx.notify();
                                        }),
                                    )
                                    .child("새로고침"),
                            )
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(p.border)
                                    .bg(p.surface)
                                    .text_xs()
                                    .text_color(p.text)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.page = Page::History;
                                            cx.notify();
                                        }),
                                    )
                                    .child(tr(Key::HistoryList)),
                            ),
                    ),
            )
            .child(div().text_xs().text_color(p.muted).child(format!(
                "EventKit 권한: {:?} · 로컬 캘린더 {}개 · 선택 {}개 · 표시 일정 {}건",
                self.calendar_auth,
                self.local_calendars.len(),
                self.visible_calendar_ids.len(),
                events.len()
            )))
            .child(grid)
            .into_any_element()
    }

    fn render_settings(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tr = |k: Key| t(self.lang, k);
        let tabs = [
            (SettingsTab::Processing, tr(Key::SettingsProcessing)),
            (SettingsTab::Audio, tr(Key::SettingsAudio)),
            (SettingsTab::Models, tr(Key::SettingsModels)),
            (SettingsTab::Calendar, tr(Key::SettingsCalendar)),
            (SettingsTab::Replacements, tr(Key::SettingsReplacements)),
            (SettingsTab::Queue, tr(Key::SettingsQueue)),
            (SettingsTab::Vault, tr(Key::SettingsVault)),
            (SettingsTab::Mcp, tr(Key::SettingsMcp)),
            (SettingsTab::Backup, tr(Key::SettingsBackup)),
            (SettingsTab::Stats, tr(Key::SettingsStats)),
            (SettingsTab::Speakers, "화자 프로필"),
        ];
        let mut tab_bar = div().flex().flex_wrap().gap(px(6.));
        for (tab, label) in tabs {
            let active = self.settings_tab == tab;
            tab_bar = tab_bar.child(
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if active { p.accent } else { p.border })
                    .bg(if active { p.accent_soft } else { p.surface })
                    .text_xs()
                    .text_color(if active { p.accent } else { p.text })
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.settings_tab = tab;
                            this.refresh_data(cx);
                            cx.notify();
                        }),
                    )
                    .child(label),
            );
        }

        let content = match self.settings_tab {
            SettingsTab::Processing => {
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text)
                            .child("전송 정책(보안 모드)"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(p.border)
                                    .text_xs()
                                    .text_color(p.text)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.set_policy(EgressPolicy::Standard, cx);
                                        }),
                                    )
                                    .child(tr(Key::PolicyStandard)),
                            )
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(p.border)
                                    .text_xs()
                                    .text_color(p.warn)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.set_policy(EgressPolicy::PrivateOnly, cx);
                                        }),
                                    )
                                    .child(tr(Key::PolicyPrivateOnly)),
                            )
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(p.border)
                                    .text_xs()
                                    .text_color(p.ok)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.set_policy(EgressPolicy::DeviceOnly, cx);
                                        }),
                                    )
                                    .child(tr(Key::PolicyDeviceOnly)),
                            ),
                    )
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.text)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.set_llm_disabled(!this.llm_disabled, cx);
                                }),
                            )
                            .child(if self.llm_disabled {
                                "요약: 사용 안 함(전사 전용) — 클릭하여 켜기"
                            } else {
                                "요약: 켜짐 — 클릭하여 끄기(전사 전용)"
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(format!("등록된 자체 서버: {}대", self.servers.len())),
                    );
                for srv in &self.servers {
                    let sid = srv.id.clone();
                    col = col.child(
                        div()
                            .flex()
                            .justify_between()
                            .p(px(8.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.text)
                            .child(format!(
                                "{} — {}",
                                if srv.name.is_empty() {
                                    &srv.id
                                } else {
                                    &srv.name
                                },
                                srv.url
                            ))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_color(p.accent)
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener({
                                                    let sid = sid.clone();
                                                    move |this, _, _, cx| {
                                                        if let Some(engine) = &this.engine {
                                                            match engine.test_server_profile(&sid) {
                                                                Ok(info) => {
                                                                    this.status_toast =
                                                                        Some(format!(
                                                                            "{} 연결 OK ({})",
                                                                            sid, info.version
                                                                        ));
                                                                }
                                                                Err(err) => {
                                                                    this.status_toast =
                                                                        Some(format!(
                                                                            "{sid} 시험 실패: {err}"
                                                                        ));
                                                                }
                                                            }
                                                            cx.notify();
                                                        }
                                                    }
                                                }),
                                            )
                                            .child("연결 시험"),
                                    )
                                    .child(
                                        div()
                                            .text_color(p.danger)
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    let _ = KeychainSecrets::default()
                                                        .set(&format!("server_token:{sid}"), "");
                                                    if let Some(engine) = &this.engine
                                                        && let Ok(mut s) = engine.settings()
                                                    {
                                                        s.servers.retain(|x| x.id != sid);
                                                        let _ = engine.save_settings(&s);
                                                    }
                                                    this.refresh_data(cx);
                                                    cx.notify();
                                                }),
                                            )
                                            .child("삭제"),
                                    ),
                            ),
                    );
                }
                col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(self.server_url_input.clone())
                        .child(self.server_token_input.clone())
                        .child(
                            div()
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(p.accent)
                                .text_xs()
                                .text_color(gpui::rgb(0xFFFFFF))
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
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
                                            Some("서버를 추가했습니다(토큰 Keychain 저장)".into());
                                        cx.notify();
                                    }),
                                )
                                .child("서버 추가"),
                        ),
                )
            }
            SettingsTab::Audio => {
                let ids = omi_gatt_ids();
                let ble_auth = bluetooth_auth_state();
                let mut col = div().flex().flex_col().gap(px(6.)).child(
                    div().text_sm().text_color(p.text).child(format!(
                        "감지된 입력 장치: {}개 · BLE 권한: {:?}",
                        self.input_devices.len(),
                        ble_auth
                    )),
                );
                for dev in &self.input_devices {
                    let uid = dev.uid.clone();
                    col = col.child(
                        div()
                            .p(px(8.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(
                                if self.selected_device_uid.as_deref() == Some(uid.as_str()) {
                                    p.accent
                                } else {
                                    p.border
                                },
                            )
                            .text_xs()
                            .text_color(p.text)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.selected_device_uid = Some(uid.clone());
                                    cx.notify();
                                }),
                            )
                            .child(format!(
                                "{} ({} Hz, {}ch){}",
                                dev.name,
                                dev.sample_rate,
                                dev.input_channels,
                                if dev.is_default { " [기본]" } else { "" }
                            )),
                    );
                }
                col.child(div().text_xs().text_color(p.muted).child(format!(
                    "Omi BLE UUID: {} (상태: {:?})",
                    ids.omi_service, self.ble.state
                )))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(div().text_xs().text_color(p.muted).child("오디오 보관:"))
                        .children(
                            [
                                (
                                    weft_core::settings::AudioRetention::DeleteAfterTranscribe,
                                    "즉시 삭제",
                                ),
                                (weft_core::settings::AudioRetention::Keep7Days, "7일"),
                                (weft_core::settings::AudioRetention::Keep30Days, "30일"),
                                (
                                    weft_core::settings::AudioRetention::KeepUntilDeleted,
                                    "직접 삭제",
                                ),
                            ]
                            .into_iter()
                            .map(|(ret, label)| {
                                div()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(p.border)
                                    .text_xs()
                                    .text_color(p.text)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(engine) = &this.engine
                                                && let Ok(mut s) = engine.settings()
                                            {
                                                s.audio_retention = ret;
                                                let _ = engine.save_settings(&s);
                                                this.status_toast =
                                                    Some(format!("오디오 보관 정책: {label}"));
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(label)
                            }),
                        ),
                )
            }
            SettingsTab::Models => {
                let data_dir = state::app_data_dir();
                let models_root = data_dir.join("models");
                let can_dl = transcribe::can_download_tinyasr(self.egress_policy, false);
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text)
                            .child(format!("TinyASR 모델 폴더: {}", models_root.display())),
                    )
                    .child(div().text_xs().text_color(p.muted).child(format!(
                        "다운로드 정책: {}",
                        if can_dl {
                            "허용 (SHA-256 검증)"
                        } else {
                            "차단됨(기기 내 완결 모드)"
                        }
                    )));
                for spec in TINYASR_CORE_PACKS {
                    let installed = pack_installed(&models_root, spec);
                    let root_clone = models_root.clone();
                    let policy = self.egress_policy;
                    let eng_opt = self.engine.clone();
                    col = col.child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .p(px(8.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.text)
                            .child(format!(
                                "{} — {}",
                                spec.label,
                                if installed { "설치됨" } else { "미설치" }
                            ))
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(4.))
                                    .bg(if installed || !can_dl {
                                        p.bg
                                    } else {
                                        p.accent
                                    })
                                    .text_color(if installed || !can_dl {
                                        p.muted
                                    } else {
                                        gpui::rgb(0xFFFFFF)
                                    })
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if !can_dl {
                                                this.status_toast = Some(
                                                    "기기 내 완결 모드에서 다운로드가 차단되었습니다".into(),
                                                );
                                                cx.notify();
                                                return;
                                            }
                                            let root = root_clone.clone();
                                            let eng = eng_opt.clone();
                                            this.status_toast = Some(format!(
                                                "{} 다운로드 시작(백그라운드)…",
                                                spec.id
                                            ));
                                            std::thread::spawn(move || {
                                                let res = download_pack_verified(
                                                    spec, &root, policy, false,
                                                );
                                                if res.is_ok()
                                                    && let Some(e) = eng
                                                {
                                                    e.set_tinyasr_dir(Some(root));
                                                }
                                                if let Err(err) = res {
                                                    log::warn!(
                                                        "event=tinyasr_download_failed id={} err={err}",
                                                        spec.id
                                                    );
                                                }
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .child(if installed { "재설치" } else { "다운로드" }),
                            ),
                    );
                }
                col
            }
            SettingsTab::Calendar => {
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_sm().text_color(p.text).child(format!(
                        "EventKit 권한: {:?} (읽기 전용·외부 미전송)",
                        self.calendar_auth
                    )))
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(p.accent)
                            .text_xs()
                            .text_color(gpui::rgb(0xFFFFFF))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    request_calendar_access();
                                    this.status_toast = Some(
                                        "캘린더 접근 권한을 요청했습니다(허용 후 새로고침)".into(),
                                    );
                                    cx.notify();
                                }),
                            )
                            .child("캘린더 권한 요청 / 다시 확인"),
                    );
                for cal in &self.local_calendars {
                    let cid = cal.id.clone();
                    let active = self.visible_calendar_ids.contains(&cid);
                    col = col.child(
                        div()
                            .p(px(8.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if active { p.accent } else { p.border })
                            .text_xs()
                            .text_color(p.text)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(engine) = &this.engine
                                        && let Ok(mut s) = engine.settings()
                                    {
                                        if let Some(pos) =
                                            s.visible_calendar_ids.iter().position(|x| x == &cid)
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
                            )
                            .child(format!(
                                "{} {} ({})",
                                if active { "[✓]" } else { "[ ]" },
                                cal.title,
                                cal.source_name
                            )),
                    );
                }
                col
            }
            SettingsTab::Replacements => {
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text)
                            .child(format!("용어 {}개", self.terms.len())),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(div().flex_1().child(self.term_input.clone()))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(p.accent)
                                    .text_xs()
                                    .text_color(gpui::rgb(0xFFFFFF))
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
                                    .child("추가"),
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
                col
            }
            SettingsTab::Queue => {
                let mut col = div().flex().flex_col().gap(px(6.)).child(
                    div().text_sm().text_color(p.text).child(format!(
                        "대기 작업: {}건 (보류 {}건)",
                        self.jobs.len(),
                        self.jobs.iter().filter(|j| j.held).count()
                    )),
                );
                for job in self.jobs.iter().take(20) {
                    let jid = job.id.clone();
                    col = col.child(
                        div()
                            .flex()
                            .justify_between()
                            .text_xs()
                            .text_color(if job.held { p.warn } else { p.text })
                            .child(format!(
                                "{} ({})",
                                job.kind,
                                if job.held { "보류" } else { "대기" }
                            ))
                            .child(
                                div()
                                    .text_color(p.accent)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            let _ = &jid;
                                            if let Some(engine) = &this.engine {
                                                let _ = engine.retry_jobs();
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child("재시도"),
                            ),
                    );
                }
                col
            }
            SettingsTab::Vault => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_sm().text_color(p.text).child(format!(
                    "Vault 폴더: {}",
                    if self.vault_folder.is_empty() {
                        "(미설정)"
                    } else {
                        &self.vault_folder
                    }
                )))
                .child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(p.accent)
                        .text_xs()
                        .text_color(gpui::rgb(0xFFFFFF))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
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
                        )
                        .child("폴더 선택…"),
                )
                .child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.border)
                        .text_xs()
                        .text_color(p.text)
                        .on_mouse_down(
                            gpui::MouseButton::Left,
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
                        )
                        .child(if self.daily_notes {
                            "날짜 노트: 켜짐 (클릭하여 끄기)"
                        } else {
                            "날짜 노트: 꺼짐 (클릭하여 켜기)"
                        }),
                ),
            SettingsTab::Backup => div()
                .flex()
                .gap(px(8.))
                .child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(p.accent)
                        .text_xs()
                        .text_color(gpui::rgb(0xFFFFFF))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.export_backup_via_dialog(cx)),
                        )
                        .child("JSON 백업 내보내기…"),
                )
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
                            cx.listener(|this, _, _, cx| this.import_backup_via_dialog(cx)),
                        )
                        .child("JSON 백업 가져오기…"),
                ),
            SettingsTab::Stats => {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_sm().text_color(p.text).child(format!(
                        "대화 {}건 · 메모리 {}건 · 태스크 {}건 · 채팅 {}건",
                        self.conversations.len(),
                        self.memories.len(),
                        self.tasks.len(),
                        self.chat_messages.len()
                    )))
            }
            SettingsTab::Speakers => {
                let mut col = div().flex().flex_col().gap(px(6.)).child(
                    div().text_sm().text_color(p.text).child(format!(
                        "로컬 화자 음성 프로필: {}건 (백업·외부 전송 제외)",
                        self.speaker_profiles.len()
                    )),
                );
                if !self.speaker_profiles.is_empty() {
                    col = col.child(
                        div()
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(p.danger)
                            .text_xs()
                            .text_color(p.danger)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(engine) = &this.engine {
                                        let _ = engine.delete_all_speaker_profiles();
                                        this.refresh_data(cx);
                                        cx.notify();
                                    }
                                }),
                            )
                            .child("전체 삭제"),
                    );
                }
                col
            }
            SettingsTab::Mcp => div()
                .text_sm()
                .text_color(p.muted)
                .child("읽기 전용 MCP 서버는 로컬/Tailscale 경계 안에서만 동작합니다."),
        };

        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .max_w(px(760.))
            .child(
                div()
                    .text_xl()
                    .text_color(p.text)
                    .child(tr(Key::NavSettings)),
            )
            .child(tab_bar)
            .child(
                div()
                    .p(px(14.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.surface)
                    .child(content),
            )
            .child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.surface)
                    .text_sm()
                    .text_color(p.text)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.page = Page::About;
                            cx.notify();
                        }),
                    )
                    .child(tr(Key::NavAbout)),
            )
            .into_any_element()
    }
}

impl Render for WeftView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(window.appearance());
        let tr = |k: Key| t(self.lang, k);

        let nav_items = [
            (Page::Live, Key::NavLive),
            (Page::History, Key::NavHistory),
            (Page::Memories, Key::NavMemories),
            (Page::Tasks, Key::NavTasks),
            (Page::Chat, Key::NavChat),
            (Page::Settings, Key::NavSettings),
            (Page::About, Key::NavAbout),
        ];

        let mut sidebar = div()
            .flex()
            .flex_col()
            .w(px(220.))
            .h_full()
            .p(px(12.))
            .gap(px(4.))
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.border)
            .child(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .text_lg()
                    .text_color(p.text)
                    .child(tr(Key::AppName)),
            );

        for (page, key) in nav_items {
            let active =
                self.page == page || (page == Page::History && self.page == Page::Calendar);
            sidebar = sidebar.child(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(if active { p.accent_soft } else { p.sidebar })
                    .text_sm()
                    .text_color(if active { p.accent } else { p.text })
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.page = page;
                            this.about_copied = false;
                            this.refresh_data(cx);
                            cx.notify();
                        }),
                    )
                    .child(tr(key)),
            );
        }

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
                                EgressPolicy::Standard => p.accent,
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
                            .bg(p.bg)
                            .text_xs()
                            .text_color(if self.recording { p.danger } else { p.muted })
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
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_xl()
                            .text_color(p.text)
                            .child(tr(Key::NavMemories)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(div().flex_1().child(self.memory_input.clone()))
                            .child(
                                div()
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(p.accent)
                                    .text_xs()
                                    .text_color(gpui::rgb(0xFFFFFF))
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let content = this
                                                .memory_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_owned();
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
                                    )
                                    .child("추가"),
                            ),
                    );
                for mem in &self.memories {
                    let mid = mem.id.clone();
                    col = col.child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(p.border)
                            .bg(p.surface)
                            .text_sm()
                            .text_color(p.text)
                            .child(mem.content.clone())
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.danger)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(engine) = &this.engine {
                                                let _ =
                                                    engine.with_store(|s| s.delete_memory(&mid));
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child("삭제"),
                            ),
                    );
                }
                col.into_any_element()
            }
            Page::Tasks => {
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_xl().text_color(p.text).child(tr(Key::NavTasks)))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(div().flex_1().child(self.task_input.clone()))
                            .child(
                                div()
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(p.accent)
                                    .text_xs()
                                    .text_color(gpui::rgb(0xFFFFFF))
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let title =
                                                this.task_input.read(cx).value().trim().to_owned();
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
                                                    notification_id:
                                                        weft_core::model::notification_id_for(now),
                                                };
                                                let _ = engine.with_store(|s| s.save_task(&task));
                                                this.task_input.update(cx, |i, cx| i.clear(cx));
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child("추가"),
                            ),
                    );
                for task in &self.tasks {
                    let id = task.id.clone();
                    let del_id = task.id.clone();
                    let done = task.is_completed;
                    col = col.child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(p.border)
                            .bg(p.surface)
                            .text_sm()
                            .text_color(if done { p.muted } else { p.text })
                            .child(
                                div()
                                    .flex_1()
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
                                    .child(format!(
                                        "{} {}",
                                        if done { "[x]" } else { "[ ]" },
                                        task.title
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.danger)
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(engine) = &this.engine {
                                                let _ =
                                                    engine.with_store(|s| s.delete_task(&del_id));
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child("삭제"),
                            ),
                    );
                }
                col.into_any_element()
            }
            Page::Chat => {
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_xl().text_color(p.text).child(tr(Key::NavChat)))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(div().flex_1().child(self.chat_input.clone()))
                            .child(
                                div()
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(p.accent)
                                    .text_xs()
                                    .text_color(gpui::rgb(0xFFFFFF))
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let q =
                                                this.chat_input.read(cx).value().trim().to_owned();
                                            if let Some(engine) = &this.engine
                                                && !q.is_empty()
                                            {
                                                let _ = engine.ask(&q);
                                                this.chat_input.update(cx, |i, cx| i.clear(cx));
                                                this.refresh_data(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child("질문"),
                            ),
                    );
                for msg in &self.chat_messages {
                    col = col.child(
                        div()
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(p.border)
                            .bg(if msg.is_user {
                                p.accent_soft
                            } else {
                                p.surface
                            })
                            .text_sm()
                            .text_color(p.text)
                            .child(msg.text.clone()),
                    );
                }
                col.into_any_element()
            }
            Page::Settings => self.render_settings(p, cx),
        };

        let mut root = div()
            .flex()
            .w_full()
            .h_full()
            .bg(p.bg)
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

        if self.sidebar_open {
            root = root.child(sidebar);
        }
        let mut main = div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .child(header)
            .child(div().flex_1().p(px(24.)).child(body));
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
                                            .text_color(gpui::rgb(0xFFFFFF))
                                            .on_mouse_down(
                                                gpui::MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    if let Some(handle) = this.mic_handle.take() {
                                                        handle.stop();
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
    let app = gpui_platform::application();
    app.on_reopen(|cx| cx.activate(true));
    app.run(|cx: &mut App| {
        menus::bind_keys(cx);
        menus::install_menus(cx, Lang::Ko);
        cx.on_app_quit(|_| async {}).detach();
        cx.on_action(|_: &HideApp, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
        cx.on_action(|_: &CloseWindow, cx| {
            if let Some(w) = cx.active_window() {
                let _ = w.update(cx, |_, window, _| window.remove_window());
            }
        });
        cx.on_action(|_: &ToggleFullscreen, cx| {
            if let Some(w) = cx.active_window() {
                let _ = w.update(cx, |_, window, _| window.toggle_fullscreen());
            }
        });
        cx.on_action(|_: &OpenMainWindow, cx| cx.activate(true));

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
            |_, cx| cx.new(WeftView::new),
        )
        .detach();
    });
}
