//! Weft macOS 데스크톱 앱(GPUI 0.3.0) 진입점.
//! DT-20/DT-21/DT-22/DT-23/DT-32/DT-42/DT-51/DT-52/DT-60/DT-61 통합 셸.

mod i18n;
mod menus;
mod platform;
mod state;
mod theme;
mod transcribe;
mod ui;
mod vad_chunker;

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, InteractiveElement, IntoElement,
    ParentElement, Render, Styled, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px,
    size,
};
use weft_core::{
    audio::{MAX_GAIN_DB, MIN_GAIN_DB},
    diarization::SpeakerProfile,
    engine::Engine,
    model::{
        Backend, Conversation, ConversationSummary, DayBucket, Marker, MarkerKind, Memory, Task,
    },
    settings::EgressPolicy,
    store::Job,
    transcript_format::{CopyOptions, CopyPreset},
};

use crate::{
    i18n::{Key, Lang, t},
    menus::{
        About, AddBookmark, CloseWindow, CopyTranscript, HideApp, HideOthers, OpenMainWindow,
        OpenSettings, PauseResume, PolicyDeviceOnly, PolicyPrivateOnly, PolicyStandard, Quit,
        ShowAll, ShowLicenses, ShowPrivacy, ShowShortcuts, SourceMicAndSystem, SourceMicOnly,
        SourceOmiBle, SourceSystemOnly, ToggleFullscreen, ToggleRecording, ToggleScreenShareHide,
        ToggleSidebar, ViewCalendar, ViewChat, ViewHistory, ViewLive, ViewMemories, ViewTasks,
    },
    platform::{
        audio_import,
        audio_input::{AudioInputDevice, list_input_devices},
        ble::{OmiBleAdapter, omi_gatt_ids},
        calendar::{CalendarAuthState, filter_events, query_events_safe},
        menubar::{QueueCounts, WidgetSnapshot},
        system_audio::{CaptureMode, DualChannelProcessor, process_tap_supported},
        widget_bridge::{widget_state_path, write_widget_snapshot},
    },
    theme::{Palette, palette},
    transcribe::{LiveMetrics, format_clock_ms, tinyasr_models_dir},
    ui::{
        about::{BuildInfo, render_about},
        text_input::TextBuffer,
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

struct WeftView {
    engine: Option<Engine>,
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
    dsp: DualChannelProcessor,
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
    jobs: Vec<Job>,
    speaker_profiles: Vec<SpeakerProfile>,
    visible_calendar_ids: Vec<String>,
    calendar_auth: CalendarAuthState,
    status_toast: Option<String>,
    search_buf: TextBuffer,
    build_info: BuildInfo,
    about_copied: bool,
    quit_confirm_open: bool,
}

impl WeftView {
    fn new(_cx: &mut Context<Self>) -> Self {
        let engine = match state::open_engine() {
            Ok(e) => Some(e),
            Err(err) => {
                log::error!("event=engine_open_failed error={err}");
                None
            }
        };
        let (egress_policy, lang, llm_disabled, visible_calendar_ids) = engine
            .as_ref()
            .and_then(|e| e.settings().ok())
            .map(|s| {
                (
                    s.egress_policy,
                    Lang::from_setting(&s.app_language),
                    s.llm == Backend::Disabled,
                    s.visible_calendar_ids,
                )
            })
            .unwrap_or((EgressPolicy::Standard, Lang::Ko, false, Vec::new()));

        let input_devices = list_input_devices();
        let selected_device_uid = input_devices.first().map(|d| d.uid.clone());
        let mut view = Self {
            engine,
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
            dsp: DualChannelProcessor::new(0.0, false, true),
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
            jobs: Vec::new(),
            speaker_profiles: Vec::new(),
            visible_calendar_ids,
            calendar_auth: CalendarAuthState::NotDetermined,
            status_toast: None,
            search_buf: TextBuffer::default(),
            build_info: BuildInfo::current(),
            about_copied: false,
            quit_confirm_open: false,
        };
        view.refresh_data();
        view.sync_widget_snapshot();
        view
    }

    fn refresh_data(&mut self) {
        let Some(engine) = &self.engine else {
            return;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let month_ago = now.saturating_sub(30 * 86_400_000);
        let _ = engine.with_store(|s| {
            if let Ok(list) = s.conversations("", 100, 0) {
                self.conversations = list;
            }
            if let Ok(mems) = s.memories() {
                self.memories = mems;
            }
            if let Ok(tasks) = s.tasks() {
                self.tasks = tasks;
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
        self.dsp.set_gain_db(self.gain_db);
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
                                cx.listener(|this, _, _, cx| {
                                    this.recording = !this.recording;
                                    if !this.recording {
                                        this.paused = false;
                                    }
                                    this.sync_widget_snapshot();
                                    cx.notify();
                                }),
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
                                cx.listener(|this, _, _, cx| {
                                    if this.recording {
                                        this.paused = !this.paused;
                                        this.sync_widget_snapshot();
                                        cx.notify();
                                    }
                                }),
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
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(if self.llm_disabled {
                                tr(Key::LlmDisabled)
                            } else {
                                "요약 활성화됨"
                            }),
                    ),
            )
            .child(div().text_xs().text_color(p.muted).child(format!(
                "지원 가져오기 형식: {}",
                audio_import::SUPPORTED_EXTENSIONS.join(", ")
            )))
            .into_any_element()
    }

    fn render_history(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tr = |k: Key| t(self.lang, k);
        let mut list = div().flex().flex_col().gap(px(6.)).w(px(320.));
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
                        .gap(px(8.))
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
                        ),
                );
            if !self.selected_markers.is_empty() {
                for m in &self.selected_markers {
                    panel = panel.child(div().text_xs().text_color(p.warn).child(format!(
                        "[{}] {}",
                        m.kind.as_str(),
                        m.note
                    )));
                }
            }
            for seg in &conv.segments {
                let speaker = weft_core::diarization::display_speaker_name(
                    &conv.speaker_names,
                    seg.speaker_id,
                    self.lang == Lang::Ko,
                );
                panel = panel.child(
                    div()
                        .text_sm()
                        .text_color(p.text)
                        .child(format!("{speaker}: {}", seg.text)),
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
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(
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
                                            this.page = Page::History;
                                            cx.notify();
                                        }),
                                    )
                                    .child(tr(Key::HistoryList)),
                            )
                            .child(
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
                    .text_xs()
                    .text_color(p.muted)
                    .child(if self.search_buf.text.is_empty() {
                        tr(Key::SearchPlaceholder).to_owned()
                    } else {
                        self.search_buf.text.clone()
                    }),
            )
            .child(div().flex().gap(px(14.)).child(list).child(detail))
            .into_any_element()
    }

    fn render_calendar(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tr = |k: Key| t(self.lang, k);
        let events = filter_events(
            &query_events_safe(self.calendar_auth, 0, i64::MAX),
            &self.visible_calendar_ids,
            0,
            i64::MAX,
        );
        let mut grid = div().flex().flex_col().gap(px(8.));
        if self.day_buckets.is_empty() {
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
            )
            .child(div().text_xs().text_color(p.muted).child(format!(
                "로컬 캘린더(EventKit, 읽기 전용·외부 미전송): 선택 {}개 / 표시 일정 {}건",
                self.visible_calendar_ids.len(),
                events.len()
            )))
            .child(grid)
            .into_any_element()
    }

    fn render_settings(&self, p: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tr = |k: Key| t(self.lang, k);
        let tabs = [
            (SettingsTab::Processing, Key::SettingsProcessing),
            (SettingsTab::Audio, Key::SettingsAudio),
            (SettingsTab::Models, Key::SettingsModels),
            (SettingsTab::Calendar, Key::SettingsCalendar),
            (SettingsTab::Replacements, Key::SettingsReplacements),
            (SettingsTab::Queue, Key::SettingsQueue),
            (SettingsTab::Vault, Key::SettingsVault),
            (SettingsTab::Mcp, Key::SettingsMcp),
            (SettingsTab::Backup, Key::SettingsBackup),
            (SettingsTab::Stats, Key::SettingsStats),
            (SettingsTab::Speakers, Key::SettingsAudio),
        ];
        let mut tab_bar = div().flex().flex_wrap().gap(px(6.));
        for (tab, key) in tabs {
            let label = if tab == SettingsTab::Speakers {
                "화자 프로필"
            } else {
                tr(key)
            };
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
                            cx.notify();
                        }),
                    )
                    .child(label),
            );
        }

        let content =
            match self.settings_tab {
                SettingsTab::Processing => div()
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
                                    .bg(if self.egress_policy == EgressPolicy::Standard {
                                        p.accent_soft
                                    } else {
                                        p.surface
                                    })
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
                                    .bg(if self.egress_policy == EgressPolicy::PrivateOnly {
                                        p.accent_soft
                                    } else {
                                        p.surface
                                    })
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
                                    .bg(if self.egress_policy == EgressPolicy::DeviceOnly {
                                        p.accent_soft
                                    } else {
                                        p.surface
                                    })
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
                            .bg(p.surface)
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
                    ),
                SettingsTab::Audio => {
                    let ids = omi_gatt_ids();
                    let mut col = div().flex().flex_col().gap(px(6.)).child(
                        div()
                            .text_sm()
                            .text_color(p.text)
                            .child(format!("감지된 입력 장치: {}개", self.input_devices.len())),
                    );
                    for dev in &self.input_devices {
                        let uid = dev.uid.clone();
                        col = col.child(
                            div()
                                .p(px(8.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(p.border)
                                .bg(p.surface)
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
                        "Omi BLE 서비스 UUID: {} (상태: {:?})",
                        ids.omi_service, self.ble.state
                    )))
                }
                SettingsTab::Models => {
                    let data_dir = state::app_data_dir();
                    let dir = tinyasr_models_dir(&data_dir);
                    let installed = transcribe::tinyasr_installed(&data_dir);
                    let can_dl = transcribe::can_download_tinyasr(self.egress_policy, false);
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.text)
                                .child(format!("TinyASR 모델 폴더: {}", dir.display())),
                        )
                        .child(div().text_xs().text_color(p.muted).child(format!(
                            "설치 상태: {} · 다운로드 허용: {}",
                            if installed { "설치됨" } else { "미설치" },
                            if can_dl {
                                "허용"
                            } else {
                                "차단됨(기기 내 완결 모드)"
                            }
                        )))
                }
                SettingsTab::Calendar => div().flex().flex_col().gap(px(6.)).child(
                    div().text_sm().text_color(p.text).child(format!(
                        "로컬 캘린더 권한: {:?}, 선택 {}개 (SQLite/백업/외부 전송 제외)",
                        self.calendar_auth,
                        self.visible_calendar_ids.len()
                    )),
                ),
                SettingsTab::Queue => div().flex().flex_col().gap(px(6.)).child(
                    div().text_sm().text_color(p.text).child(format!(
                        "대기 작업: {}건 (보류 {}건)",
                        self.jobs.len(),
                        self.jobs.iter().filter(|j| j.held).count()
                    )),
                ),
                SettingsTab::Speakers => {
                    let mut col = div().flex().flex_col().gap(px(6.)).child(
                        div().text_sm().text_color(p.text).child(format!(
                            "로컬 화자 음성 프로필: {}건 (임베딩만 보관, 백업·외부 전송 제외)",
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
                                            this.refresh_data();
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child("전체 삭제"),
                        );
                    }
                    col
                }
                _ => div().flex().flex_col().gap(px(6.)).child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("코어 엔진(weft-core)과 연결된 설정 영역입니다."),
                ),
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
                            this.refresh_data();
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
                let mut col = div().flex().flex_col().gap(px(8.)).child(
                    div()
                        .text_xl()
                        .text_color(p.text)
                        .child(tr(Key::NavMemories)),
                );
                if self.memories.is_empty() {
                    col = col.child(
                        div()
                            .text_sm()
                            .text_color(p.muted)
                            .child(tr(Key::EmptyMemories)),
                    );
                } else {
                    for mem in &self.memories {
                        col = col.child(
                            div()
                                .p(px(10.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(p.border)
                                .bg(p.surface)
                                .text_sm()
                                .text_color(p.text)
                                .child(mem.content.clone()),
                        );
                    }
                }
                col.into_any_element()
            }
            Page::Tasks => {
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_xl().text_color(p.text).child(tr(Key::NavTasks)));
                if self.tasks.is_empty() {
                    col = col.child(
                        div()
                            .text_sm()
                            .text_color(p.muted)
                            .child(tr(Key::EmptyTasks)),
                    );
                } else {
                    for task in &self.tasks {
                        let id = task.id.clone();
                        let done = task.is_completed;
                        col = col.child(
                            div()
                                .p(px(10.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(p.border)
                                .bg(p.surface)
                                .text_sm()
                                .text_color(if done { p.muted } else { p.text })
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(engine) = &this.engine {
                                            let _ = engine
                                                .with_store(|s| s.set_task_completed(&id, !done));
                                            this.refresh_data();
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child(format!(
                                    "{} {}",
                                    if done { "[x]" } else { "[ ]" },
                                    task.title
                                )),
                        );
                    }
                }
                col.into_any_element()
            }
            Page::Chat => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(div().text_xl().text_color(p.text).child(tr(Key::NavChat)))
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr(Key::PlaceholderChat)),
                )
                .into_any_element(),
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
            .on_action(cx.listener(|this, _: &ViewLive, _, cx| {
                this.page = Page::Live;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewHistory, _, cx| {
                this.page = Page::History;
                this.refresh_data();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewCalendar, _, cx| {
                this.page = Page::Calendar;
                this.refresh_data();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewMemories, _, cx| {
                this.page = Page::Memories;
                this.refresh_data();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewTasks, _, cx| {
                this.page = Page::Tasks;
                this.refresh_data();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewChat, _, cx| {
                this.page = Page::Chat;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleScreenShareHide, _, cx| {
                this.hide_screen_share = !this.hide_screen_share;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleRecording, _, cx| {
                this.recording = !this.recording;
                if !this.recording {
                    this.paused = false;
                }
                this.sync_widget_snapshot();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PauseResume, _, cx| {
                if this.recording {
                    this.paused = !this.paused;
                    this.sync_widget_snapshot();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &AddBookmark, _, cx| {
                if let (Some(engine), Some(conv)) = (&this.engine, &this.selected_conversation) {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    let _ = engine.add_marker(&conv.id, now, MarkerKind::Bookmark, "북마크");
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
