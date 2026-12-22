//! Extended library listing, edit/delete, episode watch toggle, conflict resolution, and sync RPCs.

#![forbid(unsafe_code)]

use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::buffa_types::google::protobuf::FieldMask;
use suyori_contracts::connectrpc::client::ClientTransport;
use suyori_contracts::suyori::api::v1::{
    DeleteLibraryEntryRequest, LibraryEntry, ListLibraryEntriesRequest, ListLibraryEntriesResponse,
    ListSyncConflictsRequest, MarkEpisodeWatchedRequest, ResolveSyncConflictRequest, SyncConflict,
    TriggerLibrarySyncRequest, TriggerLibrarySyncResponse, UpdateLibraryEntryRequest,
};
use suyori_contracts::suyori::common::v1::{ConflictPolicy, MediaDomain, PageRequest, WatchStatus};
use uuid::Uuid;

use super::DesktopAppController;
use crate::DesktopError;

/// Parameters for updating a library entry from Title Details or Library views.
#[derive(Debug, Clone, Default)]
pub struct LibraryEditInput {
    /// Target canonical media identifier.
    pub canonical_media_id: String,
    /// Updated watch status, if changed.
    pub status: Option<WatchStatus>,
    /// Updated 0–100 score (`Some(None)` clears the score via `update_mask`).
    pub score_normalized: Option<Option<u32>>,
    /// Updated watched episode count, if changed.
    pub progress_count: Option<u32>,
    /// Updated rewatch count, if changed.
    pub rewatch_count: Option<u32>,
    /// Updated personal notes, if changed.
    pub notes: Option<String>,
}

impl<T> DesktopAppController<T>
where
    T: ClientTransport + Clone,
    <T::ResponseBody as suyori_contracts::connectrpc::http_body::Body>::Error:
        Into<Box<dyn std::error::Error + Send + Sync>>,
{
    /// List library entries with embedded canonical media projections (`include_media = true`).
    pub async fn list_library_entries(
        &self,
        domain: Option<MediaDomain>,
        statuses: Vec<WatchStatus>,
        page_size: u32,
        page_token: String,
    ) -> Result<ListLibraryEntriesResponse, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .library()
            .list_library_entries(ListLibraryEntriesRequest {
                profile_id,
                domain: domain.map(Into::into),
                statuses: statuses.into_iter().map(EnumValue::from).collect(),
                include_media: true,
                page: MessageField::some(PageRequest {
                    page_size,
                    page_token,
                    ..Default::default()
                }),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "LibraryService.ListLibraryEntries",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp)
    }

    /// Update a library entry with explicit `update_mask` support (including clearing score/notes).
    pub async fn edit_library_entry(
        &self,
        input: LibraryEditInput,
    ) -> Result<LibraryEntry, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let mut paths = Vec::new();
        if input.status.is_some() {
            paths.push("status".to_owned());
        }
        let score_normalized = match input.score_normalized {
            Some(value) => {
                paths.push("score_normalized".to_owned());
                value
            }
            None => None,
        };
        if input.progress_count.is_some() {
            paths.push("progress_count".to_owned());
        }
        if input.rewatch_count.is_some() {
            paths.push("rewatch_count".to_owned());
        }
        if input.notes.is_some() {
            paths.push("notes".to_owned());
        }
        let req = UpdateLibraryEntryRequest {
            profile_id,
            canonical_media_id: input.canonical_media_id,
            status: input.status.map(EnumValue::from),
            score_normalized,
            progress_count: input.progress_count,
            rewatch_count: input.rewatch_count,
            notes: input.notes,
            idempotency_key: Uuid::now_v7().to_string(),
            update_mask: if paths.is_empty() {
                MessageField::none()
            } else {
                MessageField::some(FieldMask {
                    paths,
                    ..Default::default()
                })
            },
            ..Default::default()
        };
        let resp = self
            .client
            .library()
            .update_library_entry(req)
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "LibraryService.UpdateLibraryEntry",
                message: err.to_string(),
            })?
            .into_owned();
        resp.entry.into_option().ok_or_else(|| DesktopError::Rpc {
            method: "LibraryService.UpdateLibraryEntry",
            message: "missing updated library entry".to_owned(),
        })
    }

    /// Remove a title from the active profile's library.
    pub async fn delete_library_entry(
        &self,
        canonical_media_id: impl Into<String>,
    ) -> Result<bool, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .library()
            .delete_library_entry(DeleteLibraryEntryRequest {
                profile_id,
                canonical_media_id: canonical_media_id.into(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "LibraryService.DeleteLibraryEntry",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp.deleted)
    }

    /// Toggle an individual episode's watched flag on the server.
    pub async fn mark_episode_watched(
        &self,
        canonical_media_id: impl Into<String>,
        canonical_episode_id: impl Into<String>,
        watched: bool,
    ) -> Result<LibraryEntry, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .library()
            .mark_episode_watched(MarkEpisodeWatchedRequest {
                profile_id,
                canonical_media_id: canonical_media_id.into(),
                canonical_episode_id: canonical_episode_id.into(),
                watched,
                idempotency_key: Uuid::now_v7().to_string(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "LibraryService.MarkEpisodeWatched",
                message: err.to_string(),
            })?
            .into_owned();
        resp.entry.into_option().ok_or_else(|| DesktopError::Rpc {
            method: "LibraryService.MarkEpisodeWatched",
            message: "missing library entry".to_owned(),
        })
    }

    /// List open 3-way sync conflicts for the active profile.
    pub async fn list_sync_conflicts(&self) -> Result<Vec<SyncConflict>, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .library()
            .list_sync_conflicts(ListSyncConflictsRequest {
                profile_id,
                page: MessageField::some(PageRequest {
                    page_size: 100,
                    ..Default::default()
                }),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "LibraryService.ListSyncConflicts",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp.conflicts)
    }

    /// Resolve a single sync conflict using the chosen policy.
    pub async fn resolve_sync_conflict(
        &self,
        conflict_id: impl Into<String>,
        resolution: ConflictPolicy,
    ) -> Result<LibraryEntry, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .library()
            .resolve_sync_conflict(ResolveSyncConflictRequest {
                conflict_id: conflict_id.into(),
                resolution: EnumValue::from(resolution),
                profile_id,
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "LibraryService.ResolveSyncConflict",
                message: err.to_string(),
            })?
            .into_owned();
        resp.entry.into_option().ok_or_else(|| DesktopError::Rpc {
            method: "LibraryService.ResolveSyncConflict",
            message: "missing resolved entry".to_owned(),
        })
    }

    /// Trigger a bidirectional library sync with linked trackers.
    pub async fn trigger_library_sync(&self) -> Result<TriggerLibrarySyncResponse, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .library()
            .trigger_library_sync(TriggerLibrarySyncRequest {
                profile_id,
                plugin_id: None,
                pull_remote: true,
                push_local: true,
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "LibraryService.TriggerLibrarySync",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp)
    }
}
