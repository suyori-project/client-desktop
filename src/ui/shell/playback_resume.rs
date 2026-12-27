//! Saved resume resolution, playback launch intent, next-episode advancement, and replay.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::time::Instant;

use gpui::Context;
use suyori_client_core::playback::{
    ResumeProgress, episode_resume_progress, library_resume_progress,
};
use suyori_contracts::suyori::api::v1::{CanonicalMedia, GetMediaResponse, StreamSelectionMode};
use suyori_contracts::suyori::plugin::v1::EpisodeMetadata;

use super::root_view::RootView;
use crate::ui::format::{episode_code, pick_title};
use crate::ui::player::cinema_player::NextEpisodeInfo;
use crate::ui::player::stream_selector::StreamSelectorState;
use crate::ui::stability::DeferredLoad;
use crate::ui::worker::WorkerRequest;

/// Validate whether a saved resume timestamp is actionable (past intro threshold & not at EOF).
pub(crate) fn actionable_resume_seconds(position: f64, duration: f64) -> Option<f64> {
    if !position.is_finite() || position <= 10.0 {
        return None;
    }
    if duration.is_finite() && duration > 0.0 && (duration - position) <= 15.0 {
        return None;
    }
    Some(position)
}

fn resume_seconds_from_progress(progress: &ResumeProgress) -> Option<f64> {
    actionable_resume_seconds(progress.position_seconds, progress.duration_seconds)
}

/// Resolve the saved resume `(episode_id_override, start_seconds)` from in-session positions,
/// server `GetMediaResponse::episode_progress`, and `CanonicalMedia::profile_entry.resume`.
pub(crate) fn resolve_saved_resume(
    local_positions: &HashMap<String, f64>,
    detail_data: Option<&GetMediaResponse>,
    media: &CanonicalMedia,
    episode_id: Option<&str>,
) -> (Option<String>, Option<f64>) {
    let media_id = media.r#ref.canonical_id.as_str();
    let matching_detail = detail_data.filter(|d| d.media.r#ref.canonical_id == media_id);

    // 1. Explicit episode (or movie with matching local key) in-session resume position.
    let direct_key = episode_id.unwrap_or(media_id);
    if let Some(pos) = local_positions
        .get(direct_key)
        .copied()
        .and_then(|p| actionable_resume_seconds(p, 0.0))
    {
        return (episode_id.map(str::to_owned), Some(pos));
    }

    // 2. Server `GetMediaResponse::episode_progress` (and `media.profile_entry.resume` via client-core).
    if let Some(details) = matching_detail
        && let Some(resume) = episode_resume_progress(details, episode_id)
        && let Some(secs) = resume_seconds_from_progress(&resume)
    {
        return (
            episode_id
                .map(str::to_owned)
                .or(resume.canonical_episode_id),
            Some(secs),
        );
    }

    // 3. Fallback to `media.profile_entry.resume` (e.g. launching directly from Home / Continue Watching).
    if let Some(resume) = media
        .profile_entry
        .as_option()
        .and_then(library_resume_progress)
    {
        let matches_target = match episode_id {
            Some(ep) => resume.canonical_episode_id.as_deref() == Some(ep),
            None => true,
        };
        if matches_target {
            let effective_ep = episode_id
                .map(str::to_owned)
                .or_else(|| resume.canonical_episode_id.clone());
            if let Some(ep_key) = effective_ep.as_deref()
                && let Some(pos) = local_positions
                    .get(ep_key)
                    .copied()
                    .and_then(|p| actionable_resume_seconds(p, 0.0))
            {
                return (effective_ep, Some(pos));
            }
            if let Some(secs) = resume_seconds_from_progress(&resume) {
                return (effective_ep, Some(secs));
            }
        }
    }

    (episode_id.map(str::to_owned), None)
}

impl RootView {
    pub(crate) fn cached_detail_for(&self, media_id: &str) -> Option<&GetMediaResponse> {
        self.detail
            .data
            .as_ref()
            .filter(|d| d.media.r#ref.canonical_id == media_id)
            .or_else(|| {
                self.active_profile_id
                    .as_deref()
                    .and_then(|pid| self.profile_caches.for_profile(pid))
                    .and_then(|cache| cache.get_detail(media_id))
            })
    }

    pub(crate) fn saved_resume_for(
        &self,
        media: &CanonicalMedia,
        episode_id: Option<&str>,
    ) -> (Option<String>, Option<f64>) {
        let cached_detail = self.cached_detail_for(&media.r#ref.canonical_id);
        resolve_saved_resume(&self.last_positions, cached_detail, media, episode_id)
    }

    pub(crate) fn launch_playback_intent(
        &mut self,
        media: &CanonicalMedia,
        episode: Option<&EpisodeMetadata>,
        force_choose: bool,
        cx: &mut Context<Self>,
    ) {
        let media_id = media.r#ref.canonical_id.clone();
        let explicit_ep_id = episode.map(|e| e.episode_ref.canonical_episode_id.clone());
        let (effective_ep_id, resume_seconds) =
            self.saved_resume_for(media, explicit_ep_id.as_deref());

        let cached_ep = effective_ep_id.as_deref().and_then(|id| {
            self.cached_detail_for(&media_id).and_then(|d| {
                d.episodes
                    .iter()
                    .find(|e| e.episode_ref.canonical_episode_id == id)
            })
        });
        let resolved_ep = episode.or(cached_ep);

        let title = pick_title(&media.metadata.titles);
        let subtitle = resolved_ep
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

        self.player_state.media_domain = media
            .r#ref
            .domain
            .as_known()
            .map(|domain| (media_id.clone(), domain));
        self.player_state.series_title = title.clone();
        self.player_state.episode_subtitle = subtitle.clone();
        self.player_state.next_episode =
            self.compute_next_episode(&media_id, effective_ep_id.as_deref());

        let always_choose =
            force_choose || self.current_stream_mode() == StreamSelectionMode::AlwaysChoose;
        if always_choose {
            let now = Instant::now();
            let mut load = DeferredLoad::default();
            let seq = load.begin(now);
            self.selector = StreamSelectorState {
                open: true,
                opened_at: Some(now),
                canonical_media_id: media_id.clone(),
                canonical_episode_id: effective_ep_id.clone(),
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
                episode_id: effective_ep_id,
                bypass_cache: false,
                seq,
            });
        } else {
            self.send(WorkerRequest::ResolvePlayback {
                media_id,
                episode_id: effective_ep_id,
                preferred_option_id: None,
                acquire_uncached: false,
                start_seconds: resume_seconds,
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
        let resume_seconds = self
            .cached_detail_for(&next.canonical_media_id)
            .and_then(|d| episode_resume_progress(d, Some(next.canonical_episode_id.as_str())))
            .and_then(|r| resume_seconds_from_progress(&r));
        self.player_state.episode_subtitle = subtitle;
        self.video_player.borrow_mut().state.ended = false;
        self.player_state.prepare_for_pending_episode();
        self.player_state.next_episode = self.compute_next_episode(
            &next.canonical_media_id,
            Some(next.canonical_episode_id.as_str()),
        );
        self.send(WorkerRequest::ResolvePlayback {
            media_id: next.canonical_media_id,
            episode_id: Some(next.canonical_episode_id),
            preferred_option_id: None,
            acquire_uncached: false,
            start_seconds: resume_seconds,
        });
        cx.notify();
    }

    pub(crate) fn replay_current_episode(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.player_state.session.clone() else {
            return;
        };
        let key = sess
            .canonical_episode_id
            .clone()
            .unwrap_or_else(|| sess.canonical_media_id.clone());
        self.last_positions.remove(&key);
        self.video_player.borrow_mut().state.ended = false;
        self.player_state.prepare_for_pending_episode();
        let preferred = (!sess.resolved.selected_option_id.trim().is_empty())
            .then_some(sess.resolved.selected_option_id);
        self.send(WorkerRequest::ResolvePlayback {
            media_id: sess.canonical_media_id,
            episode_id: sess.canonical_episode_id,
            preferred_option_id: preferred,
            acquire_uncached: false,
            start_seconds: None,
        });
        cx.notify();
    }

    fn compute_next_episode(
        &self,
        media_id: &str,
        current_ep_id: Option<&str>,
    ) -> Option<NextEpisodeInfo> {
        let details = self.cached_detail_for(media_id)?;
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
}
