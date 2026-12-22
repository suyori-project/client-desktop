//! Top-level GPUI `RootView` coordinating routes, async API worker replies,
//! event-driven `libmpv` wakeups, and global keyboard navigation.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, IntoElement, Render, Window, div, prelude::*, px};
use suyori_client_core::playback::stream_selection_mode;
use suyori_contracts::suyori::api::v1::{
    CanonicalMedia, Profile, RenderedShelf, StreamSelectionMode, TrackerProvider,
};
use tokio::runtime::Runtime;

use super::auth_view::AuthStage;
use super::nav_rail::NavDestination;
use crate::DesktopError;
use crate::ui::Settings;
use crate::ui::components::action_pill::toast_banner;
use crate::ui::components::text_input::TextFieldState;
use crate::ui::components::titlebar::window_titlebar;
use crate::ui::config::DesktopConfig;
use crate::ui::image_cache::ImageCache;
use crate::ui::player::cinema_player::CinemaPlayerState;
use crate::ui::player::stream_selector::StreamSelectorState;
use crate::ui::theme::{FONT_SANS, THEME, TOAST_DURATION_MS};
use crate::ui::views::calendar_view::CalendarState;
use crate::ui::views::detail::title_details::TitleDetailState;
use crate::ui::views::discover_view::DiscoverFilters;
use crate::ui::views::library_view::LibraryState;
use crate::ui::views::settings_modal::SettingsTab;
use crate::ui::worker::{WorkerConnection, WorkerRequest};
use crate::video::VideoPlayer;

/// Top-level route state machine (Title Details and Cinema Player remain strictly separated).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Route {
    Auth,
    Browse(NavDestination),
    TitleDetails(String),
    Player,
}

/// Active transient toast message.
#[derive(Clone)]
pub(crate) struct ToastItem {
    pub message: String,
    pub is_error: bool,
    pub expires_at: Instant,
}

/// Root GPUI desktop application entity.
pub(crate) struct RootView {
    pub(super) settings: Settings,
    pub(super) runtime: Runtime,
    pub(super) wake_tx: async_channel::Sender<()>,
    pub(super) worker: Option<WorkerConnection>,
    pub(super) image_cache: ImageCache,
    pub(super) route: Route,
    pub(super) previous_browse: NavDestination,
    // Auth
    pub(super) auth_stage: AuthStage,
    pub(super) server_field: TextFieldState,
    pub(super) auth_busy: bool,
    pub(super) auth_error: Option<String>,
    // Account & Profiles
    pub(super) profiles: Vec<Profile>,
    pub(super) available_trackers: Vec<TrackerProvider>,
    pub(super) active_profile_id: Option<String>,
    pub(super) avatar_popover_open: bool,
    pub(super) settings_open: bool,
    pub(super) settings_tab: SettingsTab,
    pub(super) new_profile_field: TextFieldState,
    pub(super) pending_queue_count: usize,
    // Browse & Shelves
    pub(super) shelves_by_placement: HashMap<&'static str, Vec<RenderedShelf>>,
    pub(super) shelves_loading: bool,
    pub(super) shelves_error: Option<String>,
    pub(super) hero_index: usize,
    // Discover & Search
    pub(super) search_field: TextFieldState,
    pub(super) search_results: Vec<CanonicalMedia>,
    pub(super) search_loading: bool,
    pub(super) search_error: Option<String>,
    pub(super) discover_filters: DiscoverFilters,
    // Calendar & Library
    pub(super) calendar: CalendarState,
    pub(super) library: LibraryState,
    pub(super) library_filter_field: TextFieldState,
    // Title Details
    pub(super) detail: TitleDetailState,
    pub(super) notes_field: TextFieldState,
    // Stream Selector & Cinema Player
    pub(super) selector: StreamSelectorState,
    pub(super) player_state: CinemaPlayerState,
    pub(super) room_code_field: TextFieldState,
    pub(super) video_player: Rc<RefCell<VideoPlayer>>,
    pub(super) paint_error: Rc<RefCell<Option<DesktopError>>>,
    pub(super) toast: Option<ToastItem>,
}

impl RootView {
    /// Construct the root GPUI view and wire event-driven worker + `libmpv` wakeups.
    pub(crate) fn new(
        mut settings: Settings,
        cx: &mut Context<Self>,
    ) -> Result<Self, DesktopError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        if settings.server_url.trim().is_empty()
            && let Some(saved) = DesktopConfig::load().server_url
        {
            settings.server_url = saved;
        }

        let mut video_player = VideoPlayer::new(None)?;
        if let Some(ca) = &settings.ca_file {
            video_player.trust_ca(ca)?;
        }
        let mpv_rx = video_player.take_wakeup_receiver();

        let (wake_tx, wake_rx) = async_channel::bounded(8);
        let image_cache = ImageCache::new(
            runtime.handle().clone(),
            settings.ca_file.as_deref(),
            wake_tx.clone(),
        );

        let mut server_field =
            TextFieldState::new(settings.server_url.clone(), "https://suyori.example.com");
        server_field.focused = true;

        // Event-driven wakeup task for worker replies & decoded artwork (zero idle polling).
        cx.spawn(async move |this, cx| {
            while wake_rx.recv().await.is_ok() {
                let updated = this.update(cx, |view, cx| {
                    view.drain_worker_replies(cx);
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Event-driven wakeup task for `libmpv` events and new decoded GPU frames.
        if let Some(rx) = mpv_rx {
            cx.spawn(async move |this, cx| {
                while rx.recv().await.is_ok() {
                    let updated = this.update(cx, |view, cx| {
                        view.poll_video_and_timers(cx);
                        cx.notify();
                    });
                    if updated.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }

        Ok(Self {
            settings,
            runtime,
            wake_tx,
            worker: None,
            image_cache,
            route: Route::Auth,
            previous_browse: NavDestination::Home,
            auth_stage: AuthStage::ServerAddress,
            server_field,
            auth_busy: false,
            auth_error: None,
            profiles: Vec::new(),
            available_trackers: Vec::new(),
            active_profile_id: None,
            avatar_popover_open: false,
            settings_open: false,
            settings_tab: SettingsTab::Playback,
            new_profile_field: TextFieldState::new("", "New profile name"),
            pending_queue_count: 0,
            shelves_by_placement: HashMap::new(),
            shelves_loading: false,
            shelves_error: None,
            hero_index: 0,
            search_field: TextFieldState::new("", "Search anime, shows, and movies…"),
            search_results: Vec::new(),
            search_loading: false,
            search_error: None,
            discover_filters: DiscoverFilters::default(),
            calendar: CalendarState::default(),
            library: LibraryState::default(),
            library_filter_field: TextFieldState::new("", "Filter library…"),
            detail: TitleDetailState::default(),
            notes_field: TextFieldState::new("", "Personal notes…"),
            selector: StreamSelectorState::default(),
            player_state: CinemaPlayerState::default(),
            room_code_field: TextFieldState::new("", "Enter room code"),
            video_player: Rc::new(RefCell::new(video_player)),
            paint_error: Rc::new(RefCell::new(None)),
            toast: None,
        })
    }

    pub(crate) fn show_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some(ToastItem {
            message: msg.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_millis(TOAST_DURATION_MS),
        });
    }

    pub(crate) fn send(&mut self, req: WorkerRequest) {
        if let Some(worker) = &self.worker {
            let _ = worker.send(req);
        }
    }

    pub(crate) fn connect_server(&mut self, cx: &mut Context<Self>) {
        let url = self.server_field.value.trim().to_owned();
        if url.is_empty() {
            self.auth_error = Some("Enter a server address to continue.".to_owned());
            cx.notify();
            return;
        }
        if let Some(old) = self.worker.take() {
            old.close();
        }
        self.settings.server_url = url.clone();
        DesktopConfig::save_server_url(&url);
        self.auth_busy = true;
        self.auth_error = None;
        let conn = WorkerConnection::connect(
            self.runtime.handle(),
            self.settings.clone(),
            self.wake_tx.clone(),
        );
        self.worker = Some(conn);
        cx.notify();
    }

    pub(crate) fn active_profile(&self) -> Option<&Profile> {
        let id = self.active_profile_id.as_deref()?;
        self.profiles.iter().find(|p| p.profile_id == id)
    }

    pub(crate) fn current_stream_mode(&self) -> StreamSelectionMode {
        self.active_profile()
            .and_then(|p| p.playback_preferences.as_option())
            .map(stream_selection_mode)
            .unwrap_or(StreamSelectionMode::AutoBest)
    }

    pub(crate) fn navigate_to(&mut self, dest: NavDestination, cx: &mut Context<Self>) {
        self.previous_browse = dest;
        self.route = Route::Browse(dest);
        self.avatar_popover_open = false;
        self.detail.open_popover = None;
        self.detail.open_episode_menu = None;
        if let Some(placement) = dest.placement() {
            self.hero_index = 0;
            if !self.shelves_by_placement.contains_key(placement) {
                self.shelves_loading = true;
                self.shelves_error = None;
                self.send(WorkerRequest::LoadPlacement(placement));
            }
        } else if dest == NavDestination::Calendar {
            self.load_calendar();
        } else if dest == NavDestination::Library {
            self.load_library();
        }
        cx.notify();
    }

    pub(crate) fn open_title_details(&mut self, media_id: String, cx: &mut Context<Self>) {
        // Locked surface contract: card clicks ONLY open Title Details, NEVER ResolvePlayback.
        self.route = Route::TitleDetails(media_id.clone());
        self.detail = TitleDetailState {
            loading: true,
            ..TitleDetailState::default()
        };
        self.send(WorkerRequest::GetMedia(media_id));
        cx.notify();
    }

    pub(crate) fn load_calendar(&mut self) {
        let (_, _, start, end) = self.calendar.window_bounds();
        self.calendar.loading = true;
        self.calendar.error = None;
        self.send(WorkerRequest::GetAiringSchedule {
            start,
            end,
            domain: self.calendar.domain,
        });
    }

    pub(crate) fn load_library(&mut self) {
        self.library.loading = true;
        self.library.error = None;
        self.send(WorkerRequest::ListLibrary {
            domain: None,
            statuses: Vec::new(),
        });
        self.send(WorkerRequest::ListConflicts);
    }
}

impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_w = f32::from(window.bounds().size.width);
        let is_ultrawide = win_w >= 1920.0;
        let is_fullscreen = window.is_fullscreen();

        let body: AnyElement = match &self.route {
            Route::Auth => self.render_auth_screen(cx),
            Route::Player => self.render_player_screen(window, cx),
            _ => {
                let main_area = match &self.route {
                    Route::Browse(NavDestination::Discover) => {
                        self.render_discover_screen(is_ultrawide, cx)
                    }
                    Route::Browse(NavDestination::Calendar) => {
                        self.render_calendar_screen(is_ultrawide, cx)
                    }
                    Route::Browse(NavDestination::Library) => {
                        self.render_library_screen(is_ultrawide, cx)
                    }
                    Route::Browse(dest) => self.render_home_screen(*dest, is_ultrawide, cx),
                    Route::TitleDetails(_) => self.render_detail_screen(is_ultrawide, cx),
                    _ => div().into_any_element(),
                };
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .child(self.render_shell_rail(cx))
                    .child(
                        div()
                            .id("main-scroll-pane")
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .overflow_y_scroll()
                            .bg(THEME.canvas_base)
                            .child(main_area),
                    )
                    .into_any_element()
            }
        };

        let mut root = div()
            .id("suyori-root")
            .size_full()
            .relative()
            .bg(THEME.canvas_base)
            .font_family(FONT_SANS)
            .text_color(THEME.text_primary)
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::handle_key_down));
        if !(self.route == Route::Player && is_fullscreen) {
            root = root.child(window_titlebar("Suyori"));
        }
        root = root.child(body);
        if self.library.conflicts_drawer_open && !self.library.conflicts.is_empty() {
            root = root.child(self.render_conflicts_overlay(cx));
        }
        if self.selector.open {
            root = root.child(self.render_stream_selector_overlay(cx));
        }
        if self.settings_open {
            root = root.child(self.render_settings_overlay(cx));
        }
        if let Some(toast) = &self.toast
            && Instant::now() < toast.expires_at
        {
            root = root.child(
                div()
                    .absolute()
                    .top(px(52.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .flex()
                    .justify_center()
                    .child(toast_banner(&toast.message, toast.is_error)),
            );
        }

        root
    }
}
