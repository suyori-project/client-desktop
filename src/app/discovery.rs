//! Discovery, airing schedule, stream selection, failover, and Cache & Play RPCs.

#![forbid(unsafe_code)]

use suyori_client_core::catalog::AiringSchedule;
use suyori_client_core::playback::{
    PlaybackAttempt, PlaybackContinuation, PlaybackTarget, StreamChoice, server_origin,
};
use suyori_contracts::connectrpc::client::ClientTransport;
use suyori_contracts::suyori::api::v1::{
    GetAiringScheduleResponse, GetMediaRequest, GetMediaResponse, ListPlaybackOptionsResponse,
    PlaybackFailureReason, SearchMediaRequest, SearchMediaResponse,
};
use suyori_contracts::suyori::common::v1::{CacheProgress, CacheState, MediaDomain, PageRequest};
use time::OffsetDateTime;

use super::{ActivePlaybackSession, DesktopAppController};
use crate::DesktopError;

const MAX_FAILOVERS: u8 = 4;

/// Result of resolving or polling a playback option.
#[derive(Clone)]
pub enum PlaybackResolution {
    /// Playable stream is ready immediately.
    Ready(Box<ActivePlaybackSession>),
    /// Uncached stream acquisition is in progress (`Cache & Play`).
    Acquiring {
        /// Latest server cache observation (percent and retry delay).
        progress: CacheProgress,
        /// Next allowed UTC poll instant.
        next_poll_at: OffsetDateTime,
        /// Reservation expiration UTC instant.
        expires_at: OffsetDateTime,
    },
    /// Acquisition failed terminally.
    Failed,
}

impl<T> DesktopAppController<T>
where
    T: ClientTransport + Clone,
    <T::ResponseBody as suyori_contracts::connectrpc::http_body::Body>::Error:
        Into<Box<dyn std::error::Error + Send + Sync>>,
{
    /// Inspect eligible ranked stream options without opening a playback session or acquiring media.
    pub async fn list_playback_options(
        &self,
        canonical_media_id: impl Into<String>,
        canonical_episode_id: Option<String>,
        bypass_discovery_cache: bool,
    ) -> Result<ListPlaybackOptionsResponse, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let target = PlaybackTarget::new(
            profile_id,
            canonical_media_id.into(),
            canonical_episode_id,
            self.capabilities.clone(),
        )?;
        Ok(self
            .client
            .list_playback_options(&target, bypass_discovery_cache)
            .await?)
    }

    /// Resolve playback for an explicit choice (`AutoBest`, `Preferred`, or `CacheAndPlay`).
    pub async fn resolve_with_choice(
        &mut self,
        canonical_media_id: impl Into<String>,
        canonical_episode_id: Option<String>,
        choice: StreamChoice<'_>,
        bypass_discovery_cache: bool,
    ) -> Result<PlaybackResolution, DesktopError> {
        self.stop_active_or_attempt().await?;
        let profile_id = self.require_active_profile_id()?.to_owned();
        let canonical_media_id = canonical_media_id.into();
        let target = PlaybackTarget::new(
            profile_id.clone(),
            canonical_media_id.clone(),
            canonical_episode_id.clone(),
            self.capabilities.clone(),
        )?;
        let mut attempt = PlaybackAttempt::new(target, MAX_FAILOVERS);
        let resolved = self
            .client
            .resolve_playback(&mut attempt, choice, bypass_discovery_cache)
            .await?;

        self.handle_resolved(
            attempt,
            profile_id,
            canonical_media_id,
            canonical_episode_id,
            resolved,
        )
    }

    /// Poll an active `Cache & Play` reservation once after its retry delay.
    pub async fn poll_cache_progress(
        &mut self,
        canonical_media_id: String,
        canonical_episode_id: Option<String>,
    ) -> Result<PlaybackResolution, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let mut attempt = self.active_attempt.take().ok_or_else(|| {
            DesktopError::InvalidState("no active acquisition to poll".to_owned())
        })?;
        match self.client.poll_cache_progress(&mut attempt).await {
            Ok(resolved) => self.handle_resolved(
                attempt,
                profile_id,
                canonical_media_id,
                canonical_episode_id,
                resolved,
            ),
            Err(err) => {
                self.active_attempt = Some(attempt);
                Err(DesktopError::ClientCore(err))
            }
        }
    }

    /// Record current playback position and selected tracks to preserve across failover.
    pub fn record_playback_continuation(&mut self, continuation: &PlaybackContinuation) {
        if let Some(attempt) = &mut self.active_attempt {
            let _ = attempt.record_position(continuation.position_seconds);
            attempt.record_tracks(
                continuation.audio_language.as_deref(),
                continuation.subtitle_language.as_deref(),
                continuation.subtitle_track_id.as_deref(),
            );
        }
    }

    /// Return the saved playback continuation context for the active attempt, if any.
    pub fn playback_continuation(&self) -> Option<PlaybackContinuation> {
        self.active_attempt
            .as_ref()
            .map(|attempt| attempt.continuation().clone())
    }

    /// Report a player failure for the active session and fail over to the next eligible stream.
    pub async fn failover_active_playback(
        &mut self,
        reason: PlaybackFailureReason,
    ) -> Result<&ActivePlaybackSession, DesktopError> {
        let current = self.active_playback.as_ref().ok_or_else(|| {
            DesktopError::InvalidState("no active playback session for failover".to_owned())
        })?;
        let profile_id = current.profile_id.clone();
        let media_id = current.canonical_media_id.clone();
        let episode_id = current.canonical_episode_id.clone();
        let failed_session_id = current.playback_session_id.clone();

        let mut attempt = match self.active_attempt.take() {
            Some(existing) => existing,
            None => {
                return Err(DesktopError::InvalidState(
                    "failover requires an active playback attempt".to_owned(),
                ));
            }
        };

        let resolved = match self
            .client
            .report_playback_failure_and_failover(&mut attempt, &failed_session_id, reason)
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                self.active_playback = None;
                return Err(DesktopError::ClientCore(err));
            }
        };
        let stream = resolved.primary_stream.as_option().ok_or_else(|| {
            DesktopError::InvalidState("failover returned no primary_stream".to_owned())
        })?;
        let origin = server_origin(&self.client.config().base_uri().to_string())?;
        let session = ActivePlaybackSession {
            server_origin: origin,
            playback_session_id: stream.session_id.clone(),
            profile_id,
            canonical_media_id: media_id,
            canonical_episode_id: episode_id,
            resolved,
        };
        self.active_attempt = Some(attempt);
        Ok(self.active_playback.insert(session))
    }

    /// Cancel a pending `Cache & Play` reservation or release the active playback session.
    pub async fn stop_active_or_attempt(&mut self) -> Result<bool, DesktopError> {
        if let Some(mut attempt) = self.active_attempt.take() {
            let released = self.client.stop_playback_session(&mut attempt).await?;
            self.active_playback = None;
            return Ok(released);
        }
        self.stop_playback().await
    }

    /// Fetch the airing schedule for a half-open UTC time window `[start, end)`.
    pub async fn get_airing_schedule(
        &self,
        start: OffsetDateTime,
        end: OffsetDateTime,
        domain: Option<MediaDomain>,
    ) -> Result<GetAiringScheduleResponse, DesktopError> {
        let profile_id = self.active_profile_id.clone();
        let schedule = AiringSchedule::new(start, end, domain, profile_id)?;
        let page = PageRequest {
            page_size: 200,
            ..Default::default()
        };
        Ok(self
            .client
            .get_airing_schedule(&schedule, Some(page))
            .await?)
    }

    /// Fetch full canonical details, episodes, and relations for a title.
    pub async fn get_media(
        &self,
        canonical_media_id: impl Into<String>,
    ) -> Result<GetMediaResponse, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .media()
            .get_media(GetMediaRequest {
                profile_id,
                canonical_media_id: canonical_media_id.into(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "MediaService.GetMedia",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp)
    }

    /// Search canonical media with optional domain filter and pagination.
    pub async fn search_media(
        &self,
        query: impl Into<String>,
        domain: Option<MediaDomain>,
        page_size: u32,
        page_token: String,
    ) -> Result<SearchMediaResponse, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .media()
            .search_media(SearchMediaRequest {
                profile_id,
                domain: domain.map(Into::into),
                query: query.into(),
                page: suyori_contracts::buffa::MessageField::some(PageRequest {
                    page_size,
                    page_token,
                    ..Default::default()
                }),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "MediaService.SearchMedia",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp)
    }

    fn handle_resolved(
        &mut self,
        attempt: PlaybackAttempt,
        profile_id: String,
        canonical_media_id: String,
        canonical_episode_id: Option<String>,
        resolved: suyori_contracts::suyori::api::v1::ResolvePlaybackResponse,
    ) -> Result<PlaybackResolution, DesktopError> {
        if let Some(progress) = resolved.cache_progress.as_option() {
            match progress.state.as_known() {
                Some(CacheState::Queued | CacheState::Caching) => {
                    let (next_poll_at, expires_at) = attempt.poll_window().ok_or_else(|| {
                        DesktopError::InvalidState("missing acquisition poll window".to_owned())
                    })?;
                    let cloned = progress.clone();
                    self.active_attempt = Some(attempt);
                    return Ok(PlaybackResolution::Acquiring {
                        progress: cloned,
                        next_poll_at,
                        expires_at,
                    });
                }
                Some(CacheState::Failed) => {
                    return Ok(PlaybackResolution::Failed);
                }
                _ => {}
            }
        }
        let stream = resolved.primary_stream.as_option().ok_or_else(|| {
            DesktopError::InvalidState("ResolvePlayback returned no primary_stream".to_owned())
        })?;
        let origin = server_origin(&self.client.config().base_uri().to_string())?;
        let session = ActivePlaybackSession {
            server_origin: origin,
            playback_session_id: stream.session_id.clone(),
            profile_id,
            canonical_media_id,
            canonical_episode_id,
            resolved,
        };
        self.active_attempt = Some(attempt);
        self.active_playback = Some(session.clone());
        Ok(PlaybackResolution::Ready(Box::new(session)))
    }
}
