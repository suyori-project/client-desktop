//! Playback, profile, tracker OAuth, and Watch Together command handlers for `AccountWorker`.

#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use suyori_client_core::playback::StreamChoice;
use tempfile::TempDir;
use time::OffsetDateTime;

use super::worker::AccountWorker;
use super::worker_types::{WorkerReply, WorkerRequest, parse_authorization_url};
use crate::DesktopError;
use crate::app::{ActivePlaybackSession, LoopbackCallbackListener, PlaybackResolution};
use crate::video::stage_relay_fonts;

impl AccountWorker {
    pub(super) async fn handle_playback_and_settings(
        &mut self,
        req: WorkerRequest,
        send: &impl Fn(WorkerReply),
    ) -> Result<Option<WorkerReply>, DesktopError> {
        match req {
            WorkerRequest::Search { query, domain, seq } => {
                self.refresh().await?;
                let resp = self
                    .api
                    .search_media(query, domain, 48, String::new())
                    .await?;
                Ok(Some(WorkerReply::SearchResults { resp, seq }))
            }
            WorkerRequest::GetMedia { media_id, seq } => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                let details = self.api.get_media(media_id.clone()).await?;
                Ok(Some(WorkerReply::MediaDetails {
                    profile_id,
                    media_id,
                    details: Box::new(details),
                    seq,
                }))
            }
            WorkerRequest::GetAiringSchedule {
                start,
                end,
                domain,
                cache_key,
                seq,
            } => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                let resp = self.api.get_airing_schedule(start, end, domain).await?;
                Ok(Some(WorkerReply::AiringSchedule {
                    profile_id,
                    cache_key,
                    resp,
                    seq,
                }))
            }
            WorkerRequest::ListLibrary {
                domain,
                statuses,
                seq,
            } => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                let resp = self
                    .api
                    .list_library_entries(domain, statuses, 120, String::new())
                    .await?;
                Ok(Some(WorkerReply::LibraryEntries {
                    profile_id,
                    resp,
                    seq,
                }))
            }
            WorkerRequest::EditLibrary(input) => {
                self.refresh().await?;
                let entry = self.api.edit_library_entry(input).await?;
                Ok(Some(WorkerReply::LibraryUpdated(Box::new(entry))))
            }
            WorkerRequest::DeleteLibrary(media_id) => {
                self.refresh().await?;
                self.api.delete_library_entry(&media_id).await?;
                Ok(Some(WorkerReply::LibraryDeleted(media_id)))
            }
            WorkerRequest::MarkEpisodeWatched {
                media_id,
                episode_id,
                watched,
            } => {
                self.refresh().await?;
                let entry = self
                    .api
                    .mark_episode_watched(media_id, episode_id, watched)
                    .await?;
                Ok(Some(WorkerReply::LibraryUpdated(Box::new(entry))))
            }
            WorkerRequest::ListConflicts => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                Ok(Some(WorkerReply::Conflicts {
                    profile_id,
                    conflicts: self.api.list_sync_conflicts().await?,
                }))
            }
            WorkerRequest::ResolveConflict {
                conflict_id,
                policy,
            } => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                let entry = self.api.resolve_sync_conflict(conflict_id, policy).await?;
                send(WorkerReply::LibraryUpdated(Box::new(entry)));
                Ok(Some(WorkerReply::Conflicts {
                    profile_id,
                    conflicts: self.api.list_sync_conflicts().await?,
                }))
            }
            WorkerRequest::TriggerSync => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                let summary = self.api.trigger_library_sync().await?;
                if let Ok(conflicts) = self.api.list_sync_conflicts().await {
                    send(WorkerReply::Conflicts {
                        profile_id,
                        conflicts,
                    });
                }
                Ok(Some(WorkerReply::SyncCompleted(summary)))
            }
            WorkerRequest::ListPlaybackOptions {
                media_id,
                episode_id,
                bypass_cache,
                seq,
            } => {
                self.refresh().await?;
                let response = self
                    .api
                    .list_playback_options(&media_id, episode_id.clone(), bypass_cache)
                    .await?;
                Ok(Some(WorkerReply::PlaybackOptions {
                    media_id,
                    episode_id,
                    response,
                    seq,
                }))
            }
            WorkerRequest::ResolvePlayback {
                media_id,
                episode_id,
                preferred_option_id,
                acquire_uncached,
                start_seconds,
            } => {
                self.refresh().await?;
                let choice = match (preferred_option_id.as_deref(), acquire_uncached) {
                    (Some(id), true) => StreamChoice::CacheAndPlay(id),
                    (Some(id), false) => StreamChoice::Preferred(id),
                    (None, _) => StreamChoice::AutoBest,
                };
                let resolution = self
                    .api
                    .resolve_with_choice(media_id, episode_id, choice, false)
                    .await?;
                let font_dir = self.stage_fonts_for(&resolution).await?;
                Ok(Some(WorkerReply::PlaybackResolved {
                    resolution,
                    start_seconds,
                    continuation: None,
                    font_dir,
                    is_failover: false,
                }))
            }
            WorkerRequest::PollCache {
                media_id,
                episode_id,
                start_seconds,
            } => {
                self.refresh().await?;
                let resolution = self.api.poll_cache_progress(media_id, episode_id).await?;
                let font_dir = self.stage_fonts_for(&resolution).await?;
                Ok(Some(WorkerReply::PlaybackResolved {
                    resolution,
                    start_seconds,
                    continuation: None,
                    font_dir,
                    is_failover: false,
                }))
            }
            WorkerRequest::Failover {
                reason,
                continuation,
            } => {
                self.refresh().await?;
                if let Some(cont) = continuation.as_ref() {
                    self.api.record_playback_continuation(cont);
                }
                let session: ActivePlaybackSession =
                    self.api.failover_active_playback(reason).await?.clone();
                let saved = self.api.playback_continuation().or(continuation);
                let start_seconds = saved
                    .as_ref()
                    .map(|c| c.position_seconds)
                    .filter(|p| *p > 1.0);
                let resolution = PlaybackResolution::Ready(Box::new(session));
                let font_dir = self.stage_fonts_for(&resolution).await?;
                Ok(Some(WorkerReply::PlaybackResolved {
                    resolution,
                    start_seconds,
                    continuation: saved,
                    font_dir,
                    is_failover: true,
                }))
            }
            WorkerRequest::ReportProgress(sample) => {
                self.report(sample).await?;
                Ok(Some(WorkerReply::QueueCount(
                    self.api.offline_queue().len(),
                )))
            }
            WorkerRequest::StopPlayback(sample) => Ok(Some(self.stop(sample).await?)),
            WorkerRequest::UpdatePreferences(prefs) => {
                self.refresh().await?;
                self.api.update_playback_preferences(prefs).await?;
                send(WorkerReply::Toast("Preferences saved".to_owned()));
                Ok(Some(self.profiles_reply()))
            }
            WorkerRequest::CreateProfile(name) => {
                self.refresh().await?;
                self.api.create_profile(name).await?;
                Ok(Some(self.profiles_reply()))
            }
            WorkerRequest::UpdateProfile {
                profile_id,
                name,
                make_default,
            } => {
                self.refresh().await?;
                self.api
                    .update_profile(profile_id, name, make_default)
                    .await?;
                Ok(Some(self.profiles_reply()))
            }
            WorkerRequest::DeleteProfile(profile_id) => {
                self.refresh().await?;
                self.api.delete_profile(profile_id).await?;
                Ok(Some(self.profiles_reply()))
            }
            WorkerRequest::StartTrackerOAuth(plugin_id) => {
                self.refresh().await?;
                let listener = LoopbackCallbackListener::bind().await?;
                let redirect_uri = listener.redirect_uri();
                let resp = self
                    .api
                    .start_tracker_oauth(&plugin_id, &redirect_uri)
                    .await?;
                let (url, state) = parse_authorization_url(&resp.authorization_url)?;
                let _ = open::that_detached(url.as_str());
                let cb = listener
                    .wait_for_callback(&state, Duration::from_secs(180))
                    .await?;
                self.api
                    .complete_tracker_oauth(&plugin_id, cb.code, cb.state, redirect_uri)
                    .await?;
                self.api.load_profiles().await?;
                send(WorkerReply::Toast("Tracker connected".to_owned()));
                Ok(Some(self.profiles_reply()))
            }
            WorkerRequest::UnlinkTracker(plugin_id) => {
                self.refresh().await?;
                self.api.unlink_tracker(plugin_id).await?;
                self.api.load_profiles().await?;
                send(WorkerReply::Toast("Tracker disconnected".to_owned()));
                Ok(Some(self.profiles_reply()))
            }
            WorkerRequest::CreateRoom {
                media_id,
                episode_id,
                sample,
            } => {
                self.refresh().await?;
                self.api
                    .create_watch_together_room(
                        media_id,
                        episode_id,
                        sample,
                        OffsetDateTime::now_utc(),
                    )
                    .await?;
                Ok(Some(WorkerReply::RoomUpdated(
                    self.api.active_room().cloned(),
                )))
            }
            WorkerRequest::JoinRoom { room_id, sample } => {
                self.refresh().await?;
                self.api
                    .join_watch_together_room(room_id, sample, OffsetDateTime::now_utc())
                    .await?;
                Ok(Some(WorkerReply::RoomUpdated(
                    self.api.active_room().cloned(),
                )))
            }
            WorkerRequest::SyncRoom {
                playing,
                position_seconds,
                playback_rate,
                sample,
            } => {
                self.refresh().await?;
                self.api
                    .sync_watch_together_room(
                        playing,
                        position_seconds,
                        playback_rate,
                        sample,
                        OffsetDateTime::now_utc(),
                    )
                    .await?;
                Ok(Some(WorkerReply::RoomUpdated(
                    self.api.active_room().cloned(),
                )))
            }
            WorkerRequest::LeaveRoom => {
                self.refresh().await?;
                self.api.leave_watch_together_room().await?;
                Ok(Some(WorkerReply::RoomUpdated(None)))
            }
            WorkerRequest::RetryQueue => {
                self.refresh().await?;
                self.progress.flush(&mut self.api).await?;
                Ok(Some(WorkerReply::QueueCount(
                    self.api.offline_queue().len(),
                )))
            }
            _ => Ok(None),
        }
    }

    async fn stage_fonts_for(
        &self,
        resolution: &PlaybackResolution,
    ) -> Result<Option<Arc<TempDir>>, DesktopError> {
        let PlaybackResolution::Ready(session) = resolution else {
            return Ok(None);
        };
        let urls = session.font_urls();
        stage_relay_fonts(&session.server_origin, &urls, self.ca_file.as_deref()).await
    }

    fn profiles_reply(&self) -> WorkerReply {
        WorkerReply::ProfilesUpdated {
            profiles: self.api.profiles().to_vec(),
            trackers: self.api.available_trackers().to_vec(),
        }
    }
}
