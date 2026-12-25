//! Top-level GPUI `RootView` coordinating routes, async API worker replies,
//! event-driven `libmpv` wakeups, and global keyboard navigation.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, IntoElement, Render, ScrollHandle, Window, div, prelude::*, px};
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
use crate::ui::session_store::{
    DesktopSessionStore, default_sessions_dir, generate_session_key, session_key_url,
};
use crate::ui::stability::{
    ARTWORK_FADE_DURATION, DeferredLoad, HERO_CROSSFADE_DURATION, MODAL_FADE_DURATION,
    ProfileCacheStore, SKELETON_SUPPRESS_DELAY, ScrollRouteKey, prefers_reduced_motion,
    transition_opacity,
};
use crate::ui::theme::{FONT_SANS, THEME, TOAST_DURATION_MS};
use crate::ui::views::calendar_view::CalendarState;
use crate::ui::views::detail::title_details::TitleDetailState;
use crate::ui::views::discover_view::DiscoverFilters;
use crate::ui::views::library_view::LibraryState;
use crate::ui::views::settings_modal::SettingsTab;
use crate::ui::worker::{WORKER_SHUTDOWN_TIMEOUT, WorkerConnection, WorkerRequest};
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
    pub(super) connect_gen: u64,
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
    // Browse & Shelves + Per-profile cache & scroll restoration
    pub(super) profile_caches: ProfileCacheStore,
    pub(super) scroll_handles: HashMap<ScrollRouteKey, ScrollHandle>,
    pub(super) shelves_by_placement: HashMap<&'static str, Vec<RenderedShelf>>,
    pub(super) shelves_load: DeferredLoad,
    pub(super) shelves_error: Option<String>,
    pub(super) hero_index: usize,
    pub(super) hero_prev_backdrop: Option<String>,
    pub(super) hero_transition_started: Option<Instant>,
    // Discover & Search
    pub(super) search_field: TextFieldState,
    pub(super) search_results: Vec<CanonicalMedia>,
    pub(super) search_load: DeferredLoad,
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
    pub(super) last_positions: HashMap<String, f64>,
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
        let saved_config = DesktopConfig::load();
        if settings.server_url.trim().is_empty()
            && let Some(saved) = saved_config.server_url
        {
            settings.server_url = saved;
        }
        if settings.oidc_loopback_port.is_none() {
            settings.oidc_loopback_port = saved_config.oidc_loopback_port;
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
        let auto_connect = !settings.server_url.trim().is_empty();

        // Event-driven wakeup task for worker replies & decoded artwork (zero idle polling).
        cx.spawn(async move |this, cx| {
            while wake_rx.recv().await.is_ok() {
                if this
                    .update(cx, |v, cx| {
                        v.drain_worker_replies(cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // Event-driven wakeup task for `libmpv` events and new decoded GPU frames.
        if let Some(rx) = mpv_rx {
            cx.spawn(async move |this, cx| {
                while rx.recv().await.is_ok() {
                    if this
                        .update(cx, |v, cx| {
                            v.poll_video_and_timers(cx);
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }

        let mut view = Self {
            settings,
            runtime,
            wake_tx,
            worker: None,
            connect_gen: 0,
            image_cache,
            route: Route::Auth,
            previous_browse: NavDestination::Home,
            auth_stage: AuthStage::ServerAddress,
            server_field,
            auth_busy: auto_connect,
            auth_error: None,
            profiles: Vec::new(),
            available_trackers: Vec::new(),
            active_profile_id: None,
            avatar_popover_open: false,
            settings_open: false,
            settings_tab: SettingsTab::Playback,
            new_profile_field: TextFieldState::new("", "New profile name"),
            pending_queue_count: 0,
            profile_caches: ProfileCacheStore::default(),
            scroll_handles: HashMap::new(),
            shelves_by_placement: HashMap::new(),
            shelves_load: DeferredLoad::default(),
            shelves_error: None,
            hero_index: 0,
            hero_prev_backdrop: None,
            hero_transition_started: None,
            search_field: TextFieldState::new("", "Search anime, shows, and movies…"),
            search_results: Vec::new(),
            search_load: DeferredLoad::default(),
            search_error: None,
            discover_filters: DiscoverFilters::default(),
            calendar: CalendarState::default(),
            library: LibraryState::default(),
            library_filter_field: TextFieldState::new("", "Filter library…"),
            detail: TitleDetailState::default(),
            notes_field: TextFieldState::new("", "Personal notes…"),
            selector: StreamSelectorState::default(),
            player_state: CinemaPlayerState::default(),
            last_positions: HashMap::new(),
            room_code_field: TextFieldState::new("", "Enter room code"),
            video_player: Rc::new(RefCell::new(video_player)),
            paint_error: Rc::new(RefCell::new(None)),
            toast: None,
        };
        if auto_connect {
            view.start_worker_for_server(cx);
        }
        Ok(view)
    }

    /// Resolve OS keyring (with `0600` local fallback) and connect a fresh API worker.
    pub(crate) fn start_worker_for_server(&mut self, cx: &mut Context<Self>) {
        self.connect_gen = self.connect_gen.wrapping_add(1);
        let generation = self.connect_gen;
        let settings = self.settings.clone();
        let server_url = settings.server_url.clone();
        let key_url = session_key_url(&server_url);
        let wake_tx = self.wake_tx.clone();
        let read_task = cx.read_credentials(&key_url);

        cx.spawn(async move |this, cx| {
            let timeout = Duration::from_millis(1500);
            let existing = race_with_timeout(read_task, timeout, cx).await;
            let keyring_key = match existing {
                Some(Ok(Some((_, bytes)))) if bytes.len() == 32 => {
                    let mut arr = suyori_client_core::native::Zeroizing::new([0_u8; 32]);
                    arr.copy_from_slice(&bytes);
                    Some(arr)
                }
                Some(Ok(None)) => {
                    if let Ok(fresh) = generate_session_key() {
                        let write_task = cx
                            .update(|cx| cx.write_credentials(&key_url, "suyori-session", &*fresh));
                        if matches!(
                            race_with_timeout(write_task, timeout, cx).await,
                            Some(Ok(()))
                        ) {
                            Some(fresh)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                _ => None,
            };

            let store = DesktopSessionStore::open(default_sessions_dir(), &server_url, keyring_key);
            let _ = this.update(cx, |view, cx| {
                if view.connect_gen != generation {
                    return;
                }
                let conn =
                    WorkerConnection::connect(view.runtime.handle(), settings, store, wake_tx);
                view.worker = Some(conn);
                cx.notify();
            });
        })
        .detach();
    }

    /// Capture active playback progress, stop `libmpv`, and cleanly release the server
    /// playback session within `2.5s` without logging out persisted OIDC tokens.
    pub(crate) fn shutdown_for_close(&mut self, cx: &mut Context<Self>) {
        self.connect_gen = self.connect_gen.wrapping_add(1);
        let final_sample = self.stop_local_video_for_teardown();
        if let Some(worker) = self.worker.take() {
            let _ = worker.shutdown(
                self.runtime.handle(),
                final_sample,
                false,
                WORKER_SHUTDOWN_TIMEOUT,
            );
        }
        let _ = cx;
    }

    pub(crate) fn stop_local_video_for_teardown(&mut self) -> Option<crate::app::PlaybackProgress> {
        let had_session = self.player_state.session.take().is_some();
        let mut vp = self.video_player.borrow_mut();
        let sample = if had_session {
            vp.state.progress().or_else(|| {
                let pos = vp.state.position?;
                let dur = vp.state.duration.unwrap_or(0.0);
                Some(crate::app::PlaybackProgress {
                    position_seconds: pos,
                    duration_seconds: dur,
                    paused: true,
                })
            })
        } else {
            None
        };
        let _ = vp.stop();
        vp.shutdown();
        sample
    }

    /// Seed Cinema Player auto-skip toggles from the active profile's `PlaybackPreferences`.
    pub(crate) fn sync_playback_preferences_from_profile(&mut self) {
        let prefs = self
            .active_profile()
            .and_then(|p| p.playback_preferences.as_option())
            .cloned();
        self.player_state
            .seed_auto_skip_from_preferences(prefs.as_ref());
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
        if self.auth_busy {
            return;
        }
        let url = self.server_field.value.trim().to_owned();
        if url.is_empty() {
            self.auth_error = Some("Enter a server address to continue.".to_owned());
            cx.notify();
            return;
        }
        if let Some(old) = self.worker.take() {
            let _ = old.shutdown(self.runtime.handle(), None, false, WORKER_SHUTDOWN_TIMEOUT);
        }
        self.blur_all_fields();
        self.settings.server_url = url.clone();
        DesktopConfig::save_server_url(&url);
        self.auth_busy = true;
        self.auth_error = None;
        self.start_worker_for_server(cx);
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

    /// Schedule one delayed re-render at `150ms` so slow cold loads reveal exact-geometry
    /// skeletons while fast (`< 150ms`) responses never flash placeholders.
    pub(crate) fn schedule_skeleton_reveal(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(SKELETON_SUPPRESS_DELAY)
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(crate) fn current_scroll_key(&self) -> Option<ScrollRouteKey> {
        match &self.route {
            Route::Browse(dest) => Some(ScrollRouteKey::Browse(*dest)),
            Route::TitleDetails(id) => Some(ScrollRouteKey::TitleDetails(id.clone())),
            _ => None,
        }
    }

    pub(crate) fn scroll_handle_for(&mut self, key: &ScrollRouteKey) -> ScrollHandle {
        self.scroll_handles.entry(key.clone()).or_default().clone()
    }

    pub(crate) fn save_current_scroll(&mut self) {
        let Some(key) = self.current_scroll_key() else {
            return;
        };
        if let Some(handle) = self.scroll_handles.get(&key) {
            let offset = handle.offset();
            if let Some(pid) = self.active_profile_id.clone() {
                self.profile_caches
                    .for_profile_mut(&pid)
                    .save_scroll(key, offset);
            }
        }
    }

    pub(crate) fn restore_scroll_for(&mut self, key: &ScrollRouteKey) {
        let saved = self
            .active_profile_id
            .as_deref()
            .and_then(|pid| self.profile_caches.for_profile(pid))
            .and_then(|cache| cache.saved_scroll(key));
        let handle = self.scroll_handle_for(key);
        if let Some(offset) = saved {
            handle.set_offset(offset);
        }
    }

    /// Switch active profile using isolated per-profile cache and stale-while-revalidate refresh.
    pub(crate) fn switch_active_profile(&mut self, profile_id: String, cx: &mut Context<Self>) {
        self.save_current_scroll();
        self.active_profile_id = Some(profile_id.clone());
        self.sync_playback_preferences_from_profile();
        self.avatar_popover_open = false;
        self.shelves_error = None;
        self.detail.open_popover = None;
        self.detail.open_episode_menu = None;
        self.detail.load.cancel();
        self.library.load.cancel();
        self.calendar.load.cancel();

        if let Some(cached) = self.profile_caches.for_profile(&profile_id) {
            self.shelves_by_placement = cached.shelves.clone();
            self.library.items = cached.library_items.clone().unwrap_or_default();
            self.library.conflicts = cached.conflicts.clone().unwrap_or_default();
            let cal_key = (
                self.calendar.week_offset,
                self.calendar.domain,
                self.calendar.mode,
            );
            self.calendar.entries = cached.calendar.get(&cal_key).cloned().unwrap_or_default();
        } else {
            self.shelves_by_placement.clear();
            self.library.items.clear();
            self.library.conflicts.clear();
            self.calendar.entries.clear();
        }
        self.hero_index = 0;
        self.hero_prev_backdrop = None;
        self.hero_transition_started = None;

        let seq = self.shelves_load.begin(Instant::now());
        if !self.shelves_by_placement.contains_key("home") {
            self.schedule_skeleton_reveal(cx);
        }
        self.send(WorkerRequest::SelectProfile { profile_id, seq });
        cx.notify();
    }

    /// Return from Title Details to the previous Browse tab instantaneously (< 50ms)
    /// from in-memory cache while restoring the exact scroll offset.
    pub(crate) fn go_back_to_browse(&mut self, cx: &mut Context<Self>) {
        self.save_current_scroll();
        self.blur_all_fields();
        self.detail.open_popover = None;
        self.detail.open_episode_menu = None;
        let dest = self.previous_browse;
        self.route = Route::Browse(dest);
        self.restore_scroll_for(&ScrollRouteKey::Browse(dest));
        cx.notify();
    }

    pub(crate) fn navigate_to(&mut self, dest: NavDestination, cx: &mut Context<Self>) {
        self.save_current_scroll();
        self.blur_all_fields();
        self.previous_browse = dest;
        self.route = Route::Browse(dest);
        self.avatar_popover_open = false;
        self.detail.open_popover = None;
        self.detail.open_episode_menu = None;
        self.restore_scroll_for(&ScrollRouteKey::Browse(dest));

        if let Some(placement) = dest.placement() {
            self.hero_index = 0;
            self.hero_prev_backdrop = None;
            self.hero_transition_started = None;
            if !self.shelves_by_placement.contains_key(placement) {
                let seq = self.shelves_load.begin(Instant::now());
                self.shelves_error = None;
                self.schedule_skeleton_reveal(cx);
                self.send(WorkerRequest::LoadPlacement { placement, seq });
            }
        } else if dest == NavDestination::Calendar {
            self.load_calendar(cx);
        } else if dest == NavDestination::Library {
            self.load_library(cx);
        }
        cx.notify();
    }

    pub(crate) fn open_title_details(&mut self, media_id: String, cx: &mut Context<Self>) {
        // Locked surface contract: card clicks ONLY open Title Details, NEVER ResolvePlayback.
        self.save_current_scroll();
        self.blur_all_fields();
        self.route = Route::TitleDetails(media_id.clone());

        let cached = self
            .active_profile_id
            .as_deref()
            .and_then(|pid| self.profile_caches.for_profile(pid))
            .and_then(|cache| cache.get_detail(&media_id))
            .cloned();

        let seq = self.detail.load.begin(Instant::now());
        self.detail.active_media_id = Some(media_id.clone());
        self.detail.error = None;
        self.detail.synopsis_expanded = false;
        self.detail.selected_season = None;
        self.detail.open_popover = None;
        self.detail.open_episode_menu = None;

        if let Some(details) = cached {
            if let Some(entry) = details.media.profile_entry.as_option() {
                self.detail.draft_score = entry.score_normalized.unwrap_or(80);
                self.detail.draft_progress = entry.progress_count;
                self.detail.draft_rewatch = entry.rewatch_count;
                self.notes_field.value = entry.notes.clone();
            } else {
                self.notes_field.value.clear();
            }
            self.detail.data = Some(details);
            self.restore_scroll_for(&ScrollRouteKey::TitleDetails(media_id.clone()));
        } else {
            self.detail.data = None;
            let key = ScrollRouteKey::TitleDetails(media_id.clone());
            self.scroll_handle_for(&key)
                .set_offset(gpui::Point::new(px(0.0), px(0.0)));
            self.schedule_skeleton_reveal(cx);
        }
        self.send(WorkerRequest::GetMedia { media_id, seq });
        cx.notify();
    }

    /// Record a hero spotlight index change with smooth `200ms` fixed-height crossfade.
    pub(crate) fn set_hero_index(&mut self, next_index: usize, prev_backdrop: Option<String>) {
        if self.hero_index == next_index {
            return;
        }
        self.hero_prev_backdrop = prev_backdrop;
        self.hero_transition_started = Some(Instant::now());
        self.hero_index = next_index;
    }

    fn has_active_transitions(&self, now: Instant) -> bool {
        let reduced = prefers_reduced_motion();
        if reduced {
            return false;
        }
        let (_, hero_anim) = transition_opacity(
            self.hero_transition_started,
            HERO_CROSSFADE_DURATION,
            now,
            false,
        );
        let (_, modal_anim) = if self.selector.open {
            transition_opacity(self.selector.opened_at, MODAL_FADE_DURATION, now, false)
        } else {
            (1.0, false)
        };
        hero_anim || modal_anim || self.image_cache.has_active_fade(now, ARTWORK_FADE_DURATION)
    }
}

impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        if self.has_active_transitions(now) {
            let weak = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                if let Some(ent) = weak.upgrade() {
                    ent.update(cx, |_, cx| cx.notify());
                }
            });
        }

        let win_w = f32::from(window.bounds().size.width);
        let is_ultrawide = win_w >= 1920.0;

        let body: AnyElement = match &self.route {
            Route::Auth => self.render_auth_screen(cx),
            Route::Player => self.render_player_screen(window, cx),
            _ => {
                let scroll_handle = self
                    .current_scroll_key()
                    .map(|key| self.scroll_handle_for(&key))
                    .unwrap_or_default();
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
                            .track_scroll(&scroll_handle)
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
        if self.route != Route::Player {
            let close_entity = cx.entity().downgrade();
            root = root.child(window_titlebar("Suyori", move |_, cx| {
                if let Some(ent) = close_entity.upgrade() {
                    ent.update(cx, |view, cx| view.shutdown_for_close(cx));
                }
            }));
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

impl Drop for RootView {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let sample = self.stop_local_video_for_teardown();
            let _ = worker.shutdown(
                self.runtime.handle(),
                sample,
                false,
                WORKER_SHUTDOWN_TIMEOUT,
            );
        }
    }
}

async fn race_with_timeout<T: Send + 'static>(
    task: gpui::Task<T>,
    timeout: Duration,
    cx: &gpui::AsyncApp,
) -> Option<T> {
    let (tx, rx) = async_channel::bounded(1);
    let tx_val = tx.clone();
    cx.background_spawn(async move {
        let _ = tx_val.send(Some(task.await)).await;
    })
    .detach();
    let timer_exec = cx.background_executor().clone();
    cx.background_executor()
        .spawn(async move {
            timer_exec.timer(timeout).await;
            let _ = tx.send(None).await;
        })
        .detach();
    rx.recv().await.ok().flatten()
}
