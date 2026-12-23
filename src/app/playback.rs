#![forbid(unsafe_code)]

use super::DesktopAppController;
use crate::DesktopError;
use serde::{Deserialize, Serialize};
use suyori_client_core::playback::{resolve_playback_media_urls, server_origin};
use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::connectrpc::client::ClientTransport;
use suyori_contracts::suyori::api::v1::{
    ReportPlaybackProgressRequest, ResolvePlaybackRequest, ResolvePlaybackResponse,
    StopPlaybackSessionRequest,
};
use suyori_contracts::suyori::plugin::v1::{MediaSegment, MediaSegmentKind};
use uuid::Uuid;

/// A playback sample captured from the player event stream.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct PlaybackProgress {
    /// Playback time measured by libmpv, in seconds.
    pub position_seconds: f64,
    /// Total media duration in seconds.
    pub duration_seconds: f64,
    /// Current pause state.
    pub paused: bool,
}

/// Active intro/outro/recap skip prompt triggered by media segments at the current playback position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkipSegmentTrigger {
    /// Human-readable action label (e.g. `"Skip Intro"`, `"Skip Outro"`).
    pub label: String,
    /// Protobuf segment kind (`INTRO`, `OUTRO`, `RECAP`, `CREDITS`, etc.).
    pub kind_code: i32,
    /// Start boundary in seconds.
    pub start_seconds: f64,
    /// End boundary in seconds (target seek position).
    pub end_seconds: f64,
    /// Source plugin identifier providing this segment marker.
    pub source_plugin_id: String,
}

/// Active media playback session coordinated by [`DesktopAppController`].
#[derive(Clone)]
pub struct ActivePlaybackSession {
    /// Canonical `scheme://authority` origin of the authenticated Suyori server.
    pub server_origin: String,
    /// Session identifier returned by Core for progress and explicit release.
    pub playback_session_id: String,
    /// Profile identifier owning this playback session.
    pub profile_id: String,
    /// Canonical UUIDv7 media identifier.
    pub canonical_media_id: String,
    /// Optional canonical UUIDv7 episode identifier.
    pub canonical_episode_id: Option<String>,
    /// Full server response containing primary stream, subtitles, segments, chapters, and `FallbackTrace`.
    pub resolved: ResolvePlaybackResponse,
}

impl<T> DesktopAppController<T>
where
    T: ClientTransport + Clone,
    <T::ResponseBody as suyori_contracts::connectrpc::http_body::Body>::Error:
        Into<Box<dyn std::error::Error + Send + Sync>>,
{
    /// Resolve playback. The window thread owns the GL context and loads the returned stream.
    pub async fn start_playback(
        &mut self,
        canonical_media_id: impl Into<String>,
        canonical_episode_id: Option<String>,
    ) -> Result<&ActivePlaybackSession, DesktopError> {
        self.stop_playback().await?;
        let profile_id = self.require_active_profile_id()?.to_owned();
        let canonical_media_id = canonical_media_id.into();

        let mut resolved = self
            .client
            .playback()
            .resolve_playback(ResolvePlaybackRequest {
                profile_id: profile_id.clone(),
                canonical_media_id: canonical_media_id.clone(),
                canonical_episode_id: canonical_episode_id.clone(),
                client: MessageField::some(self.capabilities.clone()),
                preferred_option_id: None,
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "PlaybackService.ResolvePlayback",
                message: err.to_string(),
            })?
            .into_owned();

        let base_url = self.client.config().base_uri().to_string();
        resolve_playback_media_urls(&base_url, &mut resolved)?;
        let origin = server_origin(&base_url)?;

        let stream = resolved.primary_stream.as_option().ok_or_else(|| {
            DesktopError::InvalidState("ResolvePlayback returned no primary_stream".to_owned())
        })?;
        if stream.session_id.is_empty() {
            return Err(DesktopError::InvalidState(
                "missing playback session identifier".into(),
            ));
        }
        Ok(self.active_playback.insert(ActivePlaybackSession {
            server_origin: origin,
            playback_session_id: stream.session_id.clone(),
            profile_id,
            canonical_media_id,
            canonical_episode_id,
            resolved,
        }))
    }

    /// Report active playback progress to `PlaybackService.ReportPlaybackProgress`.
    pub async fn report_current_progress(
        &self,
        progress: PlaybackProgress,
    ) -> Result<bool, DesktopError> {
        self.report_with_key(progress, Uuid::now_v7().to_string())
            .await
    }

    pub(crate) async fn report_with_key(
        &self,
        progress: PlaybackProgress,
        idempotency_key: String,
    ) -> Result<bool, DesktopError> {
        let session = self.active_playback.as_ref().ok_or_else(|| {
            DesktopError::InvalidState("no active playback session to report".to_owned())
        })?;
        let resp = self
            .client
            .playback()
            .report_playback_progress(ReportPlaybackProgressRequest {
                profile_id: session.profile_id.clone(),
                canonical_media_id: session.canonical_media_id.clone(),
                canonical_episode_id: session.canonical_episode_id.clone(),
                position_seconds: progress.position_seconds,
                duration_seconds: progress.duration_seconds,
                paused: progress.paused,
                idempotency_key,
                playback_session_id: session.playback_session_id.clone(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "PlaybackService.ReportPlaybackProgress",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp.auto_marked_watched)
    }

    /// Ask Core to release provider resources. A repeated stop is idempotent.
    pub async fn stop_playback(&mut self) -> Result<bool, DesktopError> {
        let Some(session) = &self.active_playback else {
            return Ok(false);
        };
        let result = self
            .client
            .playback()
            .stop_playback_session(StopPlaybackSessionRequest {
                profile_id: session.profile_id.clone(),
                playback_session_id: session.playback_session_id.clone(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "PlaybackService.StopPlaybackSession",
                message: err.to_string(),
            })?;
        self.active_playback = None;
        Ok(result.into_owned().released)
    }
}

impl ActivePlaybackSession {
    /// Collect all server-mediated external subtitle `/media/` URLs on this session.
    pub fn external_subtitle_urls(&self) -> Vec<String> {
        self.resolved
            .subtitles
            .iter()
            .filter_map(|sub| sub.url.clone())
            .collect()
    }

    /// Collect all unique server-mediated external font `/media/` URLs on this session.
    pub fn font_urls(&self) -> Vec<String> {
        let mut urls = Vec::new();
        for url in self.resolved.font_urls.iter().chain(
            self.resolved
                .subtitles
                .iter()
                .flat_map(|sub| sub.font_urls.iter()),
        ) {
            if !url.trim().is_empty() && !urls.contains(url) {
                urls.push(url.clone());
            }
        }
        urls
    }

    /// Return the active intro/outro/recap/credits skip trigger at `position_seconds`, if any.
    pub fn active_skip_segment(&self, position_seconds: f64) -> Option<SkipSegmentTrigger> {
        self.resolved
            .segments
            .iter()
            .find(|seg| {
                is_skippable_segment(seg)
                    && position_seconds >= seg.start_seconds
                    && position_seconds < seg.end_seconds
            })
            .map(|seg| SkipSegmentTrigger {
                label: segment_skip_label(seg.kind),
                kind_code: seg.kind.to_i32(),
                start_seconds: seg.start_seconds,
                end_seconds: seg.end_seconds,
                source_plugin_id: seg.source_plugin_id.clone(),
            })
    }
}

fn is_skippable_segment(seg: &MediaSegment) -> bool {
    matches!(
        seg.kind.as_known(),
        Some(
            MediaSegmentKind::MEDIA_SEGMENT_KIND_INTRO
                | MediaSegmentKind::MEDIA_SEGMENT_KIND_OUTRO
                | MediaSegmentKind::MEDIA_SEGMENT_KIND_RECAP
                | MediaSegmentKind::MEDIA_SEGMENT_KIND_CREDITS
        )
    ) && seg.end_seconds > seg.start_seconds
}

fn segment_skip_label(kind: EnumValue<MediaSegmentKind>) -> String {
    match kind.as_known() {
        Some(MediaSegmentKind::MEDIA_SEGMENT_KIND_INTRO) => "Skip Intro".to_owned(),
        Some(MediaSegmentKind::MEDIA_SEGMENT_KIND_OUTRO) => "Skip Outro".to_owned(),
        Some(MediaSegmentKind::MEDIA_SEGMENT_KIND_RECAP) => "Skip Recap".to_owned(),
        Some(MediaSegmentKind::MEDIA_SEGMENT_KIND_CREDITS) => "Skip Credits".to_owned(),
        _ => "Skip Segment".to_owned(),
    }
}
