//! Public API controller. GPU objects stay on the native window thread.
#![forbid(unsafe_code)]

mod auth;
mod discovery;
mod library;
mod library_ext;
mod loopback;
mod playback;
mod profiles;
mod watch;

pub use auth::{DeviceLoginPollOutcome, PendingOidcLogin};
pub use discovery::PlaybackResolution;
pub use library::{EpisodeProgressInput, LibraryUpdateOutcome};
pub use library_ext::LibraryEditInput;
pub use loopback::{
    LoopbackCallbackListener, LoopbackCallbackResult, OIDC_LOOPBACK_PORT_ENV, parse_loopback_port,
    resolve_loopback_port, validate_loopback_port,
};
pub use playback::{ActivePlaybackSession, PlaybackProgress, SkipSegmentTrigger};

use crate::DesktopError;
use std::collections::BTreeMap;
use suyori_client_core::capabilities::desktop_libmpv;
use suyori_client_core::client::SuyoriClient;
use suyori_client_core::offline_queue::OfflineProgressQueue;
use suyori_client_core::playback::PlaybackAttempt;
use suyori_client_core::session::SessionTracker;
use suyori_client_core::watch_together::WatchTogetherClockSync;
use suyori_contracts::connectrpc::client::ClientTransport;
use suyori_contracts::suyori::api::v1::{
    GetLayoutRequest, ListProfilesRequest, Profile, RenderedShelf, TrackerProvider, UserAccount,
    WatchTogetherRoom,
};
use suyori_contracts::suyori::common::v1::ClientCapabilities;

/// Standard server-evaluated shelf placements rendered by the desktop navigation shell.
pub const STANDARD_SHELF_PLACEMENTS: &[&str] = &["home", "anime_home", "shows_home", "movies_home"];

/// Full Suyori Desktop client controller generic over ConnectRPC transport `T`.
pub struct DesktopAppController<T> {
    client_id: String,
    client: SuyoriClient<T>,
    capabilities: ClientCapabilities,
    session: Option<SessionTracker>,
    account: Option<UserAccount>,
    profiles: Vec<Profile>,
    available_trackers: Vec<TrackerProvider>,
    active_profile_id: Option<String>,
    offline_queue: OfflineProgressQueue,
    active_playback: Option<ActivePlaybackSession>,
    active_attempt: Option<PlaybackAttempt>,
    active_room: Option<WatchTogetherRoom>,
    watch_together_sync: WatchTogetherClockSync,
}

impl<T> DesktopAppController<T>
where
    T: ClientTransport + Clone,
    <T::ResponseBody as suyori_contracts::connectrpc::http_body::Body>::Error:
        Into<Box<dyn std::error::Error + Send + Sync>>,
{
    /// Configure a desktop controller for the selected Public API endpoint.
    pub fn new(client_id: impl Into<String>, client: SuyoriClient<T>) -> Self {
        let client_id = client_id.into();
        let capabilities = desktop_libmpv(client_id.clone());
        Self {
            client_id,
            client,
            capabilities,
            session: None,
            account: None,
            profiles: Vec::new(),
            available_trackers: Vec::new(),
            active_profile_id: None,
            offline_queue: OfflineProgressQueue::new(),
            active_playback: None,
            active_attempt: None,
            active_room: None,
            watch_together_sync: WatchTogetherClockSync::default(),
        }
    }

    /// Return the declarative [`ClientCapabilities`] advertised during `ResolvePlayback`.
    pub const fn capabilities(&self) -> &ClientCapabilities {
        &self.capabilities
    }

    /// Return the configured desktop client identifier.
    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// Access the underlying [`SuyoriClient`].
    pub const fn client(&self) -> &SuyoriClient<T> {
        &self.client
    }

    pub(crate) fn refreshed_client(&mut self, client: SuyoriClient<T>) {
        self.client = client;
    }

    /// Access the active [`SessionTracker`], if authenticated.
    pub const fn session(&self) -> Option<&SessionTracker> {
        self.session.as_ref()
    }

    /// Access the authenticated [`UserAccount`], if signed in.
    pub const fn account(&self) -> Option<&UserAccount> {
        self.account.as_ref()
    }

    /// Access cached profiles loaded from `ProfileService`.
    pub fn profiles(&self) -> &[Profile] {
        &self.profiles
    }

    /// Access configured tracker providers available for self-service OAuth linking.
    pub fn available_trackers(&self) -> &[TrackerProvider] {
        &self.available_trackers
    }

    /// Return the currently selected profile identifier.
    pub fn active_profile_id(&self) -> Option<&str> {
        self.active_profile_id.as_deref()
    }

    /// Return the currently selected [`Profile`], if any.
    pub fn active_profile(&self) -> Option<&Profile> {
        let id = self.active_profile_id.as_deref()?;
        self.profiles.iter().find(|p| p.profile_id == id)
    }

    /// Access the [`OfflineProgressQueue`].
    pub const fn offline_queue(&self) -> &OfflineProgressQueue {
        &self.offline_queue
    }

    /// Mutably access the [`OfflineProgressQueue`].
    pub const fn offline_queue_mut(&mut self) -> &mut OfflineProgressQueue {
        &mut self.offline_queue
    }

    /// Access the active playback session, if media is loaded.
    pub const fn active_playback(&self) -> Option<&ActivePlaybackSession> {
        self.active_playback.as_ref()
    }

    /// Access the active Watch Together room snapshot, if joined.
    pub const fn active_room(&self) -> Option<&WatchTogetherRoom> {
        self.active_room.as_ref()
    }

    /// Mutably access the [`WatchTogetherClockSync`] controller (e.g. for RTT clock samples).
    pub const fn watch_together_sync_mut(&mut self) -> &mut WatchTogetherClockSync {
        &mut self.watch_together_sync
    }

    /// Fetch profiles from `ProfileService` and auto-select the default profile if none is active.
    pub async fn load_profiles(&mut self) -> Result<&[Profile], DesktopError> {
        let resp = self
            .client
            .profiles()
            .list_profiles(ListProfilesRequest::default())
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "ProfileService.ListProfiles",
                message: err.to_string(),
            })?
            .into_owned();

        self.profiles = resp.profiles;
        self.available_trackers = resp.available_trackers;
        if self.active_profile_id.is_none()
            && let Some(default_profile) = self
                .profiles
                .iter()
                .find(|p| p.is_default)
                .or_else(|| self.profiles.first())
        {
            self.active_profile_id = Some(default_profile.profile_id.clone());
        }
        Ok(&self.profiles)
    }

    /// Select an active profile by identifier.
    pub fn select_profile(
        &mut self,
        profile_id: impl Into<String>,
    ) -> Result<&Profile, DesktopError> {
        let profile_id = profile_id.into();
        if self
            .active_playback
            .as_ref()
            .is_some_and(|play| play.profile_id != profile_id)
        {
            return Err(DesktopError::InvalidState(
                "stop playback before changing profile".into(),
            ));
        }
        if !self.profiles.iter().any(|p| p.profile_id == profile_id) {
            return Err(DesktopError::InvalidState(format!(
                "profile `{profile_id}` not found in loaded profile list"
            )));
        }
        self.active_profile_id = Some(profile_id.clone());
        self.profiles
            .iter()
            .find(|p| p.profile_id == profile_id)
            .ok_or_else(|| DesktopError::InvalidState("selected profile disappeared".to_owned()))
    }

    /// Fetch server-evaluated shelves for a placement (`home`, `anime_home`, `shows_home`, `movies_home`).
    pub async fn load_shelves(
        &self,
        placement: &str,
        items_per_shelf: u32,
    ) -> Result<Vec<RenderedShelf>, DesktopError> {
        let profile_id = self.require_active_profile_id()?;
        let resp = self
            .client
            .views()
            .get_layout(GetLayoutRequest {
                profile_id: profile_id.to_owned(),
                placement: placement.to_owned(),
                items_per_shelf,
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "ViewService.GetLayout",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp.shelves)
    }

    /// Fetch all four standard desktop placements (`home`, `anime_home`, `shows_home`, `movies_home`).
    pub async fn load_standard_placements(
        &self,
        items_per_shelf: u32,
    ) -> Result<BTreeMap<String, Vec<RenderedShelf>>, DesktopError> {
        let mut by_placement = BTreeMap::new();
        for &placement in STANDARD_SHELF_PLACEMENTS {
            let shelves = self.load_shelves(placement, items_per_shelf).await?;
            by_placement.insert(placement.to_owned(), shelves);
        }
        Ok(by_placement)
    }

    pub(crate) fn require_active_profile_id(&self) -> Result<&str, DesktopError> {
        self.active_profile_id.as_deref().ok_or_else(|| {
            DesktopError::InvalidState(
                "no active profile selected; call load_profiles() first".to_owned(),
            )
        })
    }
}
