#![forbid(unsafe_code)]

use super::DesktopAppController;
use crate::DesktopError;
use std::path::Path;
use suyori_client_core::offline_queue::{
    DrainReport, EpisodeProgressMutation, LibraryUpdateMutation, OfflineProgressQueue,
    OfflineWatchStatus,
};
use suyori_contracts::buffa::EnumValue;
use suyori_contracts::connectrpc::client::ClientTransport;
use suyori_contracts::suyori::api::v1::{LibraryEntry, UpdateLibraryEntryRequest};
use time::OffsetDateTime;
use uuid::Uuid;

/// Episode watch progress parameters queued into [`OfflineProgressQueue`].
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeProgressInput {
    /// Canonical UUIDv7 media identifier.
    pub canonical_media_id: String,
    /// Canonical UUIDv7 episode identifier.
    pub canonical_episode_id: String,
    /// Whether the episode should be marked watched.
    pub watched: bool,
    /// Optional playback position in seconds.
    pub position_seconds: Option<f64>,
    /// Optional episode duration in seconds.
    pub duration_seconds: Option<f64>,
    /// Whether playback was paused when captured.
    pub paused: bool,
}

/// Outcome of submitting a 6-status library update (online immediate write vs offline queue fallback).
#[derive(Debug, Clone)]
pub enum LibraryUpdateOutcome {
    /// Server immediately accepted the update and returned the updated [`LibraryEntry`].
    SyncedOnline(Box<LibraryEntry>),
    /// Server was unreachable or returned an error; mutation was coalesced in [`OfflineProgressQueue`].
    QueuedOffline {
        /// Active UUIDv7 idempotency key in the offline queue.
        idempotency_key: String,
        /// Diagnostic message describing why the immediate write fell back to the queue.
        reason: String,
    },
}

impl<T> DesktopAppController<T>
where
    T: ClientTransport + Clone,
    <T::ResponseBody as suyori_contracts::connectrpc::http_body::Body>::Error:
        Into<Box<dyn std::error::Error + Send + Sync>>,
{
    /// Submit a title-level library update across all 6 native watch statuses, falling back to the
    /// coalescing [`OfflineProgressQueue`] if the server request fails.
    pub async fn update_library_status(
        &mut self,
        canonical_media_id: impl Into<String>,
        status: OfflineWatchStatus,
        score_normalized: Option<u32>,
        rewatch_count: Option<u32>,
        notes: Option<String>,
        now: OffsetDateTime,
    ) -> Result<LibraryUpdateOutcome, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let canonical_media_id = canonical_media_id.into();
        let idempotency_key = Uuid::now_v7().to_string();

        let request = UpdateLibraryEntryRequest {
            profile_id: profile_id.clone(),
            canonical_media_id: canonical_media_id.clone(),
            status: Some(EnumValue::from(status.into_proto())),
            score_normalized,
            rewatch_count,
            notes: notes.clone(),
            is_private: None,
            custom_lists: Vec::new(),
            idempotency_key,
            ..Default::default()
        };

        match self.client.library().update_library_entry(request).await {
            Ok(resp) => {
                let entry =
                    resp.into_owned()
                        .entry
                        .into_option()
                        .ok_or_else(|| DesktopError::Rpc {
                            method: "LibraryService.UpdateLibraryEntry",
                            message: "response missing updated library entry".to_owned(),
                        })?;
                Ok(LibraryUpdateOutcome::SyncedOnline(Box::new(entry)))
            }
            Err(err) => {
                let queued_key = self.offline_queue.enqueue_library_update(
                    LibraryUpdateMutation {
                        profile_id,
                        canonical_media_id,
                        status: Some(status),
                        score_normalized,
                        rewatch_count,
                        notes,
                        is_private: None,
                        custom_lists: None,
                    },
                    now,
                )?;
                Ok(LibraryUpdateOutcome::QueuedOffline {
                    idempotency_key: queued_key,
                    reason: err.to_string(),
                })
            }
        }
    }

    /// Record episode watch progress directly into the coalescing offline progress queue.
    pub fn queue_episode_progress(
        &mut self,
        input: EpisodeProgressInput,
        now: OffsetDateTime,
    ) -> Result<String, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let playback_session_id = self
            .active_playback
            .as_ref()
            .map(|s| s.playback_session_id.clone());
        let key = self.offline_queue.enqueue_episode_progress(
            EpisodeProgressMutation {
                profile_id,
                canonical_media_id: input.canonical_media_id,
                canonical_episode_id: input.canonical_episode_id,
                watched: input.watched,
                position_seconds: input.position_seconds,
                duration_seconds: input.duration_seconds,
                paused: input.paused,
                playback_session_id,
            },
            now,
        )?;
        Ok(key)
    }

    /// Record a title-level library mutation directly into the offline queue.
    pub fn queue_library_update(
        &mut self,
        canonical_media_id: impl Into<String>,
        status: Option<OfflineWatchStatus>,
        score_normalized: Option<u32>,
        rewatch_count: Option<u32>,
        notes: Option<String>,
        now: OffsetDateTime,
    ) -> Result<String, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let key = self.offline_queue.enqueue_library_update(
            LibraryUpdateMutation {
                profile_id,
                canonical_media_id: canonical_media_id.into(),
                status,
                score_normalized,
                rewatch_count,
                notes,
                is_private: None,
                custom_lists: None,
            },
            now,
        )?;
        Ok(key)
    }

    /// Persist the offline mutation queue to a JSON file on disk.
    pub fn save_offline_queue(&self, path: &Path) -> Result<(), DesktopError> {
        let json = self.offline_queue.to_json()?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, json)?;
        Ok(())
    }

    /// Restore a persisted offline mutation queue from JSON on disk.
    pub fn load_offline_queue(&mut self, path: &Path) -> Result<usize, DesktopError> {
        let raw = std::fs::read_to_string(path)?;
        self.offline_queue = OfflineProgressQueue::from_json(&raw)?;
        Ok(self.offline_queue.len())
    }

    /// Replay every ready mutation in [`OfflineProgressQueue`] against `LibraryService`.
    pub async fn flush_offline_queue(&mut self, now: OffsetDateTime) -> DrainReport {
        self.client
            .flush_offline_queue(&mut self.offline_queue, now)
            .await
    }
}
