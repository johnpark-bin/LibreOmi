//! Weft macOS 데스크톱 앱(GPUI 0.3.0) 진입점.

mod i18n;
mod menus;
mod platform;
mod state;
mod theme;
mod ui;

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, InteractiveElement, IntoElement,
    ParentElement, Render, Styled, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px,
    size,
};
use weft_core::{engine::Engine, settings::EgressPolicy};

use crate::{
    i18n::{Key, Lang, t},
    menus::{
        About, CloseWindow, CopyTranscript, HideApp, HideOthers, OpenMainWindow, OpenSettings,
        PauseResume, PolicyDeviceOnly, PolicyPrivateOnly, PolicyStandard, Quit, ShowAll,
        ShowLicenses, ShowPrivacy, ShowShortcuts, SourceMicAndSystem, SourceMicOnly, SourceOmiBle,
        SourceSystemOnly, ToggleFullscreen, ToggleRecording, ToggleScreenShareHide, ToggleSidebar,
        ViewCalendar, ViewChat, ViewHistory, ViewLive, ViewMemories, ViewTasks,
    },
    platform::menubar::{QueueCounts, WidgetSnapshot},
    theme::palette,
    ui::about::{BuildInfo, render_about},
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
enum InputSource {
    MicOnly,
    SystemOnly,
    MicAndSystem,
    OmiBle,
}

impl InputSource {
    fn key(self) -> Key {
        match self {
            Self::MicOnly => Key::SourceMicOnly,
            Self::SystemOnly => Key::SourceSystemOnly,
            Self::MicAndSystem => Key::SourceMicAndSystem,
            Self::OmiBle => Key::SourceOmiBle,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::MicOnly => "mic",
            Self::SystemOnly => "system",
            Self::MicAndSystem => "mic_and_system",
            Self::OmiBle => "omi_ble",
        }
    }
}

struct WeftView {
    engine: Option<Engine>,
    page: Page,
    lang: Lang,
    sidebar_open: bool,
    hide_screen_share: bool,
    recording: bool,
    paused: bool,
    input_source: InputSource,
    egress_policy: EgressPolicy,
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
        let (egress_policy, lang) = engine
            .as_ref()
            .and_then(|e| e.settings().ok())
            .map(|s| (s.egress_policy, Lang::from_setting(&s.app_language)))
            .unwrap_or((EgressPolicy::Standard, Lang::Ko));
        let _ = state::load_egress_policy;
        Self {
            engine,
            page: Page::Live,
            lang,
            sidebar_open: true,
            hide_screen_share: false,
            recording: false,
            paused: false,
            input_source: InputSource::MicOnly,
            egress_policy,
            build_info: BuildInfo::current(),
            about_copied: false,
            quit_confirm_open: false,
        }
    }

    fn set_policy(&mut self, policy: EgressPolicy, cx: &mut Context<Self>) {
        self.egress_policy = policy;
        if let Some(engine) = &self.engine
            && let Ok(mut settings) = engine.settings()
        {
            settings.egress_policy = policy;
            let _ = engine.save_settings(&settings);
        }
        cx.notify();
    }

    fn widget_snapshot(&self) -> WidgetSnapshot {
        WidgetSnapshot::from_state(
            self.recording,
            self.paused,
            0,
            self.egress_policy,
            self.input_source.as_str(),
            QueueCounts::default(),
        )
    }

    fn policy_label(&self) -> &'static str {
        let k = match self.egress_policy {
            EgressPolicy::Standard => Key::PolicyStandard,
            EgressPolicy::PrivateOnly => Key::PolicyPrivateOnly,
            EgressPolicy::DeviceOnly => Key::PolicyDeviceOnly,
        };
        t(self.lang, k)
    }
}

impl Render for WeftView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(window.appearance());
        let tr = |k: Key| t(self.lang, k);
        let _snap = self.widget_snapshot();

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
                    .child(t(self.lang, self.input_source.key())),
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
            Page::Live => div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(div().text_xl().text_color(p.text).child(tr(Key::NavLive)))
                .child(
                    div()
                        .flex()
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
                                    cx.listener(|_, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            String::new(),
                                        ));
                                    }),
                                )
                                .child(tr(Key::ActionCopyAll)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(tr(Key::LlmDisabled)),
                )
                .into_any_element(),
            Page::History | Page::Calendar => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xl().text_color(p.text).child(
                            if self.page == Page::Calendar {
                                tr(Key::HistoryCalendar)
                            } else {
                                tr(Key::NavHistory)
                            },
                        ))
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
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr(Key::SearchPlaceholder)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr(Key::EmptyHistory)),
                )
                .into_any_element(),
            Page::Memories => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_xl()
                        .text_color(p.text)
                        .child(tr(Key::NavMemories)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr(Key::EmptyMemories)),
                )
                .into_any_element(),
            Page::Tasks => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(div().text_xl().text_color(p.text).child(tr(Key::NavTasks)))
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr(Key::EmptyTasks)),
                )
                .into_any_element(),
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
            Page::Settings => {
                let sections = [
                    Key::SettingsProcessing,
                    Key::SettingsAudio,
                    Key::SettingsModels,
                    Key::SettingsCalendar,
                    Key::SettingsReplacements,
                    Key::SettingsQueue,
                    Key::SettingsVault,
                    Key::SettingsMcp,
                    Key::SettingsBackup,
                    Key::SettingsStats,
                    Key::NavAbout,
                ];
                let mut list = div().flex().flex_col().gap(px(8.)).max_w(px(640.)).child(
                    div()
                        .text_xl()
                        .text_color(p.text)
                        .child(tr(Key::NavSettings)),
                );
                for key in sections {
                    list = list.child(
                        div()
                            .px(px(14.))
                            .py(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(p.border)
                            .bg(p.surface)
                            .text_sm()
                            .text_color(p.text)
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    if key == Key::NavAbout {
                                        this.page = Page::About;
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(tr(key)),
                    );
                }
                list.into_any_element()
            }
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
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewCalendar, _, cx| {
                this.page = Page::Calendar;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewMemories, _, cx| {
                this.page = Page::Memories;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewTasks, _, cx| {
                this.page = Page::Tasks;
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
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PauseResume, _, cx| {
                if this.recording {
                    this.paused = !this.paused;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SourceMicOnly, _, cx| {
                this.input_source = InputSource::MicOnly;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SourceSystemOnly, _, cx| {
                this.input_source = InputSource::SystemOnly;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SourceMicAndSystem, _, cx| {
                this.input_source = InputSource::MicAndSystem;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SourceOmiBle, _, cx| {
                this.input_source = InputSource::OmiBle;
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
            .on_action(cx.listener(|this, _: &Quit, _, cx| {
                if this.recording {
                    this.quit_confirm_open = true;
                    cx.notify();
                } else {
                    cx.quit();
                }
            }))
            .on_action(cx.listener(|_, _: &CopyTranscript, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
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
        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .child(header)
            .child(div().flex_1().p(px(24.)).child(body));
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
