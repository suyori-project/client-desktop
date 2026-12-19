#![forbid(unsafe_code)]

use super::{DesktopAppController, PlaybackProgress};
use crate::DesktopError;
use suyori_client_core::watch_together::SyncDecision;
use suyori_contracts::connectrpc::client::ClientTransport;
use suyori_contracts::suyori::api::v1::{
    CreateWatchTogetherRoomRequest, JoinWatchTogetherRoomRequest, LeaveWatchTogetherRoomRequest,
    SyncWatchTogetherStateRequest, WatchTogetherRoom,
};
use time::OffsetDateTime;

impl<T> DesktopAppController<T>
where
    T: ClientTransport + Clone,
    <T::ResponseBody as suyori_contracts::connectrpc::http_body::Body>::Error:
        Into<Box<dyn std::error::Error + Send + Sync>>,
{
    /// Create a Watch Together room for a media item and compute the first synchronization action.
    pub async fn create_watch_together_room(
        &mut self,
        canonical_media_id: impl Into<String>,
        canonical_episode_id: Option<String>,
        sample: PlaybackProgress,
        now: OffsetDateTime,
    ) -> Result<SyncDecision, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .watch_together()
            .create_watch_together_room(CreateWatchTogetherRoomRequest {
                profile_id,
                canonical_media_id: canonical_media_id.into(),
                canonical_episode_id,
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "WatchTogetherService.CreateWatchTogetherRoom",
                message: err.to_string(),
            })?
            .into_owned();

        let room = resp.room.into_option().ok_or_else(|| {
            DesktopError::InvalidState("CreateWatchTogetherRoom missing room".to_owned())
        })?;
        self.apply_watch_together_room_state(room, sample, now)
    }

    /// Join an existing Watch Together room and compute the first synchronization action.
    pub async fn join_watch_together_room(
        &mut self,
        room_id: impl Into<String>,
        sample: PlaybackProgress,
        now: OffsetDateTime,
    ) -> Result<SyncDecision, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .watch_together()
            .join_watch_together_room(JoinWatchTogetherRoomRequest {
                profile_id,
                room_id: room_id.into(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "WatchTogetherService.JoinWatchTogetherRoom",
                message: err.to_string(),
            })?
            .into_owned();

        let room = resp.room.into_option().ok_or_else(|| {
            DesktopError::InvalidState("JoinWatchTogetherRoom missing room".to_owned())
        })?;
        self.apply_watch_together_room_state(room, sample, now)
    }

    /// Publish local host playback state to the Watch Together room and compute the synchronization action.
    pub async fn sync_watch_together_room(
        &mut self,
        playing: bool,
        position_seconds: f64,
        playback_rate: f64,
        sample: PlaybackProgress,
        now: OffsetDateTime,
    ) -> Result<SyncDecision, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let room = self.active_room.as_ref().ok_or_else(|| {
            DesktopError::InvalidState("not currently in a Watch Together room".to_owned())
        })?;

        let resp = self
            .client
            .watch_together()
            .sync_watch_together_state(SyncWatchTogetherStateRequest {
                profile_id,
                room_id: room.room_id.clone(),
                playing,
                position_seconds,
                playback_rate,
                expected_revision: room.revision,
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "WatchTogetherService.SyncWatchTogetherState",
                message: err.to_string(),
            })?
            .into_owned();

        let updated = resp.room.into_option().ok_or_else(|| {
            DesktopError::InvalidState("SyncWatchTogetherState missing room".to_owned())
        })?;
        self.apply_watch_together_room_state(updated, sample, now)
    }

    /// Leave the active Watch Together room and clear its local state.
    pub async fn leave_watch_together_room(&mut self) -> Result<(), DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let room = self.active_room.take().ok_or_else(|| {
            DesktopError::InvalidState("not currently in a Watch Together room".to_owned())
        })?;
        self.client
            .watch_together()
            .leave_watch_together_room(LeaveWatchTogetherRoomRequest {
                profile_id,
                room_id: room.room_id,
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "WatchTogetherService.LeaveWatchTogetherRoom",
                message: err.to_string(),
            })?;
        Ok(())
    }

    /// Compute the player action for a room snapshot and locally observed playback.
    pub fn apply_watch_together_room_state(
        &mut self,
        room: WatchTogetherRoom,
        sample: PlaybackProgress,
        now: OffsetDateTime,
    ) -> Result<SyncDecision, DesktopError> {
        let decision = self.watch_together_sync.evaluate(
            &room,
            !sample.paused,
            sample.position_seconds,
            now,
        )?;

        self.active_room = Some(room);
        Ok(decision)
    }
}
