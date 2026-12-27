//! Playback session lifecycle, EOF auto-next ticking, auto-hide/cursor control,
//! and periodic progress reporting.

#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, Window};
use suyori_client_core::playback::PlaybackContinuation;
use suyori_contracts::suyori::api::v1::PlaybackFailureReason;
use suyori_contracts::suyori::common::v1::MediaDomain;
use tempfile::TempDir;

use super::playback_resume::actionable_resume_seconds;
use super::root_view::{RootView, Route};
use crate::app::{ActivePlaybackSession, PlaybackProgress};
use crate::ui::player::cinema_player::PlaybackEofState;
use crate::ui::worker::WorkerRequest;
use crate::video::{VideoSource, format_mpv_alang};

impl RootView {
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
                if actionable_resume_seconds(prog.position_seconds, prog.duration_seconds).is_some()
                {
                    self.last_positions.insert(key, prog.position_seconds);
                } else {
                    self.last_positions.remove(&key);
                }
            }
            self.send(WorkerRequest::StopPlayback(sample));
        }
        self.blur_all_fields();
        self.player_state.media_domain = None;
        self.player_state.reset_for_episode();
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

    /// Resolve the known [`MediaDomain`] for `media_id` from cached details, active launch state,
    /// browse shelves, search results, or library items.
    pub(crate) fn media_domain_for(&self, media_id: &str) -> Option<MediaDomain> {
        if let Some(domain) = self
            .cached_detail_for(media_id)
            .and_then(|d| d.media.r#ref.domain.as_known())
        {
            return Some(domain);
        }
        if let Some((ref id, domain)) = self.player_state.media_domain
            && id == media_id
        {
            return Some(domain);
        }
        if let Some(domain) = self
            .shelves_by_placement
            .values()
            .flat_map(|shelves| shelves.iter().flat_map(|s| s.items.iter()))
            .find(|m| m.r#ref.canonical_id == media_id)
            .and_then(|m| m.r#ref.domain.as_known())
        {
            return Some(domain);
        }
        if let Some(domain) = self
            .search_results
            .iter()
            .find(|m| m.r#ref.canonical_id == media_id)
            .and_then(|m| m.r#ref.domain.as_known())
        {
            return Some(domain);
        }
        self.library
            .items
            .iter()
            .find(|item| item.media.r#ref.canonical_id == media_id)
            .and_then(|item| item.media.r#ref.domain.as_known())
    }

    /// Compute the active profile's `libmpv` `alang` value for `media_id`.
    pub(crate) fn preferred_audio_alang(&self, media_id: &str) -> Option<String> {
        let prefs = self
            .active_profile()
            .and_then(|p| p.playback_preferences.as_option())?;
        let is_anime = self.media_domain_for(media_id) == Some(MediaDomain::Anime);
        format_mpv_alang(
            &prefs.preferred_audio_languages,
            prefs.prefer_original_audio,
            is_anime,
        )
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
        let alang = self.preferred_audio_alang(&session.canonical_media_id);
        let ext_subs = session.external_subtitle_urls();
        let load_res = self.video_player.borrow_mut().load(VideoSource::Stream {
            server_origin: session.server_origin.clone(),
            stream: Box::new(stream),
            start_seconds,
            external_subtitles: ext_subs,
            font_dir,
            continuation,
            alang,
        });
        if load_res.is_err() {
            self.player_state.recovery_error =
                Some("Couldn't open this stream. Try another version.".to_owned());
            return;
        }
        let episode_changed = self.player_state.session.as_ref().is_none_or(|prev| {
            prev.canonical_media_id != session.canonical_media_id
                || prev.canonical_episode_id != session.canonical_episode_id
        });
        if !is_failover || episode_changed {
            self.player_state.reset_for_episode();
        } else {
            self.player_state.eof_state = None;
            self.player_state.eof_handled = false;
        }
        self.blur_all_fields();
        self.selector.open = false;
        self.selector.acquiring_option_id = None;
        self.selector.cache_progress = None;
        self.player_state.session = Some(session);
        self.player_state.recovery_error = None;
        self.player_state.wake_hud();
        self.route = Route::Player;
        if is_failover {
            self.show_toast("Switched stream", false);
        }
        self.schedule_hud_autohide_check(cx);
    }

    pub(super) fn sync_player_cursor_visibility(
        &mut self,
        paused: bool,
        buffering: bool,
        cx: &mut Context<Self>,
    ) {
        if self.route != Route::Player {
            self.player_state.cursor_hidden = false;
            return;
        }
        let modal = self.selector.open || self.settings_open;
        if self
            .player_state
            .should_hide_cursor(paused, buffering, modal)
        {
            if !self.player_state.cursor_hidden {
                self.player_state.cursor_hidden = true;
                cx.platform().hide_cursor_until_mouse_moves();
            }
        } else {
            self.player_state.cursor_hidden = false;
        }
    }

    pub(super) fn schedule_hud_autohide_check(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2900))
                .await;
            let _ = this.update(cx, |view, cx| {
                let (paused, buffering) = {
                    let vp = view.video_player.borrow();
                    (vp.state.paused, vp.state.buffering)
                };
                let modal = view.selector.open || view.settings_open;
                let changed = view.player_state.update_auto_hide(paused, buffering, modal);
                view.sync_player_cursor_visibility(paused, buffering, cx);
                if changed {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn schedule_auto_next_tick(&self, generation: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |view, cx| {
                if view.route != Route::Player {
                    return;
                }
                if view.player_state.tick_auto_next(generation) {
                    if let Some(next) = view.player_state.next_episode.clone() {
                        view.advance_to_next_episode(next, cx);
                    }
                } else if matches!(
                    view.player_state.eof_state,
                    Some(PlaybackEofState::AutoNextCountdown { generation: g, .. }) if g == generation
                ) {
                    view.schedule_auto_next_tick(generation, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn poll_video_and_timers(&mut self, cx: &mut Context<Self>) {
        let mut trigger_failover: Option<PlaybackContinuation> = None;
        let mut progress_to_report = None;
        let mut eof_progress: Option<PlaybackProgress> = None;
        let paused_now;
        let buffering_now;
        let ended_now;
        {
            let mut vp = self.video_player.borrow_mut();
            let _ = vp.poll();
            paused_now = vp.state.paused;
            buffering_now = vp.state.buffering;
            ended_now = vp.state.ended;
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
                        || ((seg.label.contains("Outro") || seg.label.contains("Credits"))
                            && self.player_state.auto_skip_outro);
                    if should_auto
                        && self.player_state.last_auto_skipped_end != Some(seg.end_seconds)
                    {
                        self.player_state.last_auto_skipped_end = Some(seg.end_seconds);
                        let _ = vp.seek_exact(seg.end_seconds);
                    }
                }
            }
            if ended_now && !self.player_state.eof_handled {
                let dur = vp.state.duration.unwrap_or(0.0);
                let pos = if dur.is_finite() && dur > 0.0 {
                    dur
                } else {
                    vp.state.position.unwrap_or(0.0)
                };
                if pos.is_finite() && pos > 0.0 {
                    eof_progress = Some(PlaybackProgress {
                        position_seconds: pos,
                        duration_seconds: dur.max(0.0),
                        paused: true,
                    });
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
                if actionable_resume_seconds(prog.position_seconds, prog.duration_seconds).is_some()
                {
                    self.last_positions.insert(key, prog.position_seconds);
                }
            }
            self.send(WorkerRequest::ReportProgress(prog));
        }
        if ended_now
            && !self.player_state.eof_handled
            && self.route == Route::Player
            && let Some(sess) = &self.player_state.session
        {
            let key = sess
                .canonical_episode_id
                .as_deref()
                .unwrap_or(sess.canonical_media_id.as_str())
                .to_owned();
            self.last_positions.remove(&key);
            if let Some(final_prog) = eof_progress {
                self.send(WorkerRequest::ReportProgress(final_prog));
            }
            if let Some(generation) = self.player_state.handle_eof() {
                self.schedule_auto_next_tick(generation, cx);
            }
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
            let modal = self.selector.open || self.settings_open;
            self.player_state
                .update_auto_hide(paused_now, buffering_now, modal);
            self.sync_player_cursor_visibility(paused_now, buffering_now, cx);
        }
        if let Some(t) = &self.toast
            && Instant::now() >= t.expires_at
        {
            self.toast = None;
        }
    }
}
