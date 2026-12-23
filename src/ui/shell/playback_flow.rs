//! Playback launch, session lifecycle, auto-hide/device-poll timers, and keyboard navigation.

#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, KeyDownEvent, Window};
use suyori_client_core::playback::PlaybackContinuation;
use suyori_contracts::suyori::api::v1::{
    CanonicalMedia, PlaybackFailureReason, StreamSelectionMode,
};
use suyori_contracts::suyori::plugin::v1::EpisodeMetadata;
use tempfile::TempDir;

use super::focus::ActiveTextInput;
use super::nav_rail::NavDestination;
use super::root_view::{RootView, Route};
use crate::app::ActivePlaybackSession;
use crate::ui::components::text_input::TextKeyAction;
use crate::ui::format::{episode_code, pick_title};
use crate::ui::player::cinema_player::{NextEpisodeInfo, map_player_hotkey};
use crate::ui::player::stream_selector::StreamSelectorState;
use crate::ui::stability::DeferredLoad;
use crate::ui::worker::WorkerRequest;
use crate::video::VideoSource;

impl RootView {
    pub(crate) fn launch_playback_intent(
        &mut self,
        media: &CanonicalMedia,
        episode: Option<&EpisodeMetadata>,
        force_choose: bool,
        cx: &mut Context<Self>,
    ) {
        let media_id = media.r#ref.canonical_id.clone();
        let ep_id = episode.map(|e| e.episode_ref.canonical_episode_id.clone());
        let title = pick_title(&media.metadata.titles);
        let subtitle = episode
            .map(|e| {
                let code = episode_code(e);
                let et = pick_title(&e.titles);
                if et == "Untitled" {
                    code
                } else {
                    format!("{code} · {et}")
                }
            })
            .unwrap_or_else(|| {
                media
                    .metadata
                    .release_year
                    .map(|y| y.to_string())
                    .unwrap_or_default()
            });

        self.player_state.series_title = title.clone();
        self.player_state.episode_subtitle = subtitle.clone();
        self.player_state.next_episode = self.compute_next_episode(ep_id.as_deref());

        let always_choose =
            force_choose || self.current_stream_mode() == StreamSelectionMode::AlwaysChoose;
        let pos_key = ep_id.as_deref().unwrap_or(media_id.as_str());
        let resume_seconds = self
            .last_positions
            .get(pos_key)
            .copied()
            .filter(|&s| s > 10.0);
        if always_choose {
            let now = Instant::now();
            let mut load = DeferredLoad::default();
            let seq = load.begin(now);
            self.selector = StreamSelectorState {
                open: true,
                opened_at: Some(now),
                canonical_media_id: media_id.clone(),
                canonical_episode_id: ep_id.clone(),
                title,
                subtitle,
                resume_seconds,
                active_option_id: self
                    .player_state
                    .session
                    .as_ref()
                    .map(|s| s.resolved.selected_option_id.clone()),
                load,
                ..StreamSelectorState::default()
            };
            self.schedule_skeleton_reveal(cx);
            self.send(WorkerRequest::ListPlaybackOptions {
                media_id,
                episode_id: ep_id,
                bypass_cache: false,
                seq,
            });
        } else {
            self.send(WorkerRequest::ResolvePlayback {
                media_id,
                episode_id: ep_id,
                preferred_option_id: None,
                acquire_uncached: false,
                start_seconds: None,
            });
        }
        cx.notify();
    }

    pub(crate) fn advance_to_next_episode(
        &mut self,
        next: NextEpisodeInfo,
        cx: &mut Context<Self>,
    ) {
        let subtitle = if next.title == "Untitled" || next.title.trim().is_empty() {
            next.code_label.clone()
        } else {
            format!("{} · {}", next.code_label, next.title)
        };
        self.player_state.episode_subtitle = subtitle;
        self.player_state.up_next_dismissed = false;
        self.player_state.next_episode =
            self.compute_next_episode(Some(next.canonical_episode_id.as_str()));
        self.send(WorkerRequest::ResolvePlayback {
            media_id: next.canonical_media_id,
            episode_id: Some(next.canonical_episode_id),
            preferred_option_id: None,
            acquire_uncached: false,
            start_seconds: None,
        });
        cx.notify();
    }

    fn compute_next_episode(&self, current_ep_id: Option<&str>) -> Option<NextEpisodeInfo> {
        let details = self.detail.data.as_ref()?;
        let cur = current_ep_id?;
        let pos = details
            .episodes
            .iter()
            .position(|e| e.episode_ref.canonical_episode_id == cur)?;
        let next = details.episodes.get(pos + 1)?;
        Some(NextEpisodeInfo {
            canonical_media_id: details.media.r#ref.canonical_id.clone(),
            canonical_episode_id: next.episode_ref.canonical_episode_id.clone(),
            code_label: episode_code(next),
            title: pick_title(&next.titles),
            still_url: crate::ui::format::episode_still_url(next, &details.media),
        })
    }

    pub(crate) fn exit_player(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        let sample = {
            let mut vp = self.video_player.borrow_mut();
            let prog = vp.state.progress();
            let _ = vp.stop();
            prog
        };
        if let Some(sess) = self.player_state.session.take() {
            if let Some(prog) = sample {
                let key = sess.canonical_episode_id.unwrap_or(sess.canonical_media_id);
                if prog.position_seconds > 10.0
                    && (prog.duration_seconds <= 0.0
                        || prog.duration_seconds - prog.position_seconds > 15.0)
                {
                    self.last_positions.insert(key, prog.position_seconds);
                } else {
                    self.last_positions.remove(&key);
                }
            }
            self.send(WorkerRequest::StopPlayback(sample));
        }
        self.blur_all_fields();
        self.player_state.open_popover = None;
        self.player_state.stats_open = false;
        self.player_state.recovery_error = None;
        self.selector.open = false;
        self.route = if let Some(d) = &self.detail.data {
            Route::TitleDetails(d.media.r#ref.canonical_id.clone())
        } else {
            Route::Browse(self.previous_browse)
        };
        cx.notify();
    }

    pub(super) fn start_video_session(
        &mut self,
        session: ActivePlaybackSession,
        start_seconds: Option<f64>,
        continuation: Option<PlaybackContinuation>,
        font_dir: Option<Arc<TempDir>>,
        is_failover: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(stream) = session.resolved.primary_stream.as_option().cloned() else {
            self.player_state.recovery_error = Some("No playable stream returned.".to_owned());
            return;
        };
        let ext_subs = session.external_subtitle_urls();
        let load_res = self.video_player.borrow_mut().load(VideoSource::Stream {
            server_origin: session.server_origin.clone(),
            stream: Box::new(stream),
            start_seconds,
            external_subtitles: ext_subs,
            font_dir,
            continuation,
        });
        if load_res.is_err() {
            self.player_state.recovery_error =
                Some("Couldn't open this stream. Try another version.".to_owned());
            return;
        }
        self.blur_all_fields();
        self.selector.open = false;
        self.selector.acquiring_option_id = None;
        self.selector.cache_progress = None;
        self.player_state.session = Some(session);
        self.player_state.recovery_error = None;
        self.player_state.up_next_dismissed = false;
        self.player_state.wake_hud();
        self.route = Route::Player;
        if is_failover {
            self.show_toast("Switched stream", false);
        }
        self.schedule_hud_autohide_check(cx);
    }

    pub(super) fn schedule_hud_autohide_check(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2900))
                .await;
            let _ = this.update(cx, |view, cx| {
                let paused = view.video_player.borrow().state.paused;
                let modal = view.selector.open || view.settings_open;
                if view.player_state.update_auto_hide(paused, modal) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn poll_video_and_timers(&mut self, cx: &mut Context<Self>) {
        let mut trigger_failover: Option<PlaybackContinuation> = None;
        let mut progress_to_report = None;
        let paused_now;
        {
            let mut vp = self.video_player.borrow_mut();
            let _ = vp.poll();
            paused_now = vp.state.paused;
            if let Some(_code) = vp.state.last_error.take() {
                trigger_failover = Some(vp.state.active_continuation());
            }
            if let Some(prog) = vp.state.progress() {
                if self.player_state.last_reported_at.elapsed() >= Duration::from_secs(10) {
                    progress_to_report = Some(prog);
                    self.player_state.last_reported_at = Instant::now();
                }
                if self.player_state.active_room.is_none()
                    && let Some(seg) = self.player_state.active_skip(prog.position_seconds)
                {
                    let should_auto = (seg.label.contains("Intro")
                        && self.player_state.auto_skip_intro)
                        || (seg.label.contains("Outro") && self.player_state.auto_skip_outro);
                    if should_auto
                        && self.player_state.last_auto_skipped_end != Some(seg.end_seconds)
                    {
                        self.player_state.last_auto_skipped_end = Some(seg.end_seconds);
                        let _ = vp.seek_exact(seg.end_seconds);
                    }
                }
            }
        }
        if let Some(prog) = progress_to_report {
            if let Some(sess) = &self.player_state.session {
                let key = sess
                    .canonical_episode_id
                    .as_deref()
                    .unwrap_or(sess.canonical_media_id.as_str())
                    .to_owned();
                if prog.position_seconds > 10.0 {
                    self.last_positions.insert(key, prog.position_seconds);
                }
            }
            self.send(WorkerRequest::ReportProgress(prog));
        }
        if let Some(continuation) = trigger_failover
            && self.route == Route::Player
            && self.player_state.session.is_some()
        {
            self.send(WorkerRequest::Failover {
                reason: PlaybackFailureReason::Transport,
                continuation: Some(continuation),
            });
        }
        if self.route == Route::Player {
            self.player_state
                .update_auto_hide(paused_now, self.selector.open || self.settings_open);
        }
        if let Some(t) = &self.toast
            && Instant::now() >= t.expires_at
        {
            self.toast = None;
        }
        let _ = cx;
    }

    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());

        // 1. Route text input ONLY to a focused field whose owning route/stage/popover is active.
        match self.active_text_input() {
            Some(ActiveTextInput::ServerAddress) => {
                match self.server_field.handle_key(event, clipboard) {
                    TextKeyAction::Submit => self.connect_server(cx),
                    TextKeyAction::Changed | TextKeyAction::Escape => cx.notify(),
                    TextKeyAction::Ignored => {}
                }
                return;
            }
            Some(ActiveTextInput::DiscoverSearch) => {
                match self.search_field.handle_key(event, clipboard) {
                    TextKeyAction::Submit => {
                        let q = self.search_field.value.trim().to_owned();
                        if !q.is_empty() {
                            let seq = self.search_load.begin(Instant::now());
                            if self.search_results.is_empty() {
                                self.schedule_skeleton_reveal(cx);
                            }
                            self.send(WorkerRequest::Search {
                                query: q,
                                domain: self.discover_filters.domain,
                                seq,
                            });
                        }
                        cx.notify();
                    }
                    TextKeyAction::Changed | TextKeyAction::Escape => cx.notify(),
                    TextKeyAction::Ignored => {}
                }
                return;
            }
            Some(ActiveTextInput::LibraryFilter) => {
                if self.library_filter_field.handle_key(event, clipboard) != TextKeyAction::Ignored
                {
                    cx.notify();
                }
                return;
            }
            Some(ActiveTextInput::DetailNotes) => {
                if self.notes_field.handle_key(event, clipboard) != TextKeyAction::Ignored {
                    cx.notify();
                }
                return;
            }
            Some(ActiveTextInput::NewProfile) => {
                if self.new_profile_field.handle_key(event, clipboard) != TextKeyAction::Ignored {
                    cx.notify();
                }
                return;
            }
            Some(ActiveTextInput::RoomCode) => {
                if self.room_code_field.handle_key(event, clipboard) != TextKeyAction::Ignored {
                    cx.notify();
                }
                return;
            }
            None => {}
        }

        // 2. Cinema Player hotkeys (suppressed when external modals are open except Esc).
        if self.route == Route::Player {
            if let Some(hotkey) = map_player_hotkey(event) {
                self.dispatch_player_hotkey(hotkey, window, cx);
            }
            return;
        }

        // 3. Global browsing shortcuts (`/` or `Ctrl+K` focuses Search, `Esc` closes modals/back).
        let ks = &event.keystroke;
        let ctrl_or_cmd = ks.modifiers.control || ks.modifiers.platform;
        if (ks.key == "/" && !ctrl_or_cmd) || (ks.key == "k" && ctrl_or_cmd) {
            if self.route != Route::Auth {
                self.navigate_to(NavDestination::Discover, cx);
                self.search_field.focused = true;
                cx.notify();
            }
        } else if ks.key == "escape" {
            self.blur_all_fields();
            if self.selector.open {
                self.selector.open = false;
            } else if self.settings_open {
                self.settings_open = false;
            } else if self.avatar_popover_open {
                self.avatar_popover_open = false;
            } else if self.library.conflicts_drawer_open {
                self.library.conflicts_drawer_open = false;
            } else if self.detail.open_popover.is_some() {
                self.detail.open_popover = None;
            } else if self.detail.open_episode_menu.is_some() {
                self.detail.open_episode_menu = None;
            } else if matches!(self.route, Route::TitleDetails(_)) {
                self.go_back_to_browse(cx);
                return;
            }
            cx.notify();
        }
    }
}
