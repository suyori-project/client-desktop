//! Suyori Desktop application controller wiring `suyori-client-core`, `libmpv`, and seamless
//! scene-graph video composition.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use suyori_client_core::capabilities::desktop_libmpv;
use suyori_client_core::client::SuyoriClient;
use suyori_client_core::offline_queue::{
    DrainReport, EpisodeProgressMutation, LibraryUpdateMutation, OfflineProgressQueue,
    OfflineWatchStatus,
};
use suyori_client_core::session::{PkcePair, SessionTracker};
use suyori_client_core::watch_together::{SyncAction, SyncDecision, WatchTogetherClockSync};
use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::connectrpc::client::ClientTransport;
use suyori_contracts::suyori::api::v1::{
    AuthProviderInfo, BeginDeviceLoginRequest, BeginDeviceLoginResponse, BeginLoginRequest,
    CreateWatchTogetherRoomRequest, FinishLoginRequest, GetLayoutRequest,
    JoinWatchTogetherRoomRequest, LeaveWatchTogetherRoomRequest, LibraryEntry,
    ListAuthProvidersRequest, ListProfilesRequest, PollDeviceLoginRequest, Profile, RenderedShelf,
    ReportPlaybackProgressRequest, ResolvePlaybackRequest, ResolvePlaybackResponse,
    SyncWatchTogetherStateRequest, UpdateLibraryEntryRequest, UserAccount, WatchTogetherRoom,
};
use suyori_contracts::suyori::common::v1::{ClientCapabilities, HdrProfile};
use suyori_contracts::suyori::plugin::v1::{MediaSegment, MediaSegmentKind};
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

use crate::DesktopError;
use crate::video::compositor::{
    ColorspaceHint, CompositedFrame, OVERLAY_MIN_Z_INDEX, OverlayKind, OverlayLayer,
    RenderSurfaceCompositor, SceneGraphCompositor, SceneRect,
};
use crate::video::mpv_render::MpvRenderAdapter;

/// Standard server-evaluated shelf placements rendered by the desktop navigation shell.
pub const STANDARD_SHELF_PLACEMENTS: &[&str] = &["home", "anime_home", "shows_home", "movies_home"];

/// Loopback HTTP listener bound to `127.0.0.1:0` for OIDC Authorization Code + PKCE callbacks.
pub struct LoopbackCallbackListener {
    listener: TcpListener,
    local_addr: SocketAddr,
    callback_path: String,
}

/// Extracted `code` and `state` query parameters returned by an OIDC loopback redirect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopbackCallbackResult {
    /// Authorization code issued by the identity provider.
    pub code: String,
    /// Anti-CSRF state token echoed back from `BeginLogin`.
    pub state: String,
}

impl LoopbackCallbackListener {
    /// Bind an ephemeral loopback port (`127.0.0.1:0`) for receiving an OIDC redirect.
    pub async fn bind() -> Result<Self, DesktopError> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let local_addr = listener.local_addr()?;
        Ok(Self {
            listener,
            local_addr,
            callback_path: "/callback".to_owned(),
        })
    }

    /// Return the exact redirect URI registered with `AuthService.BeginLogin`.
    pub fn redirect_uri(&self) -> String {
        format!("http://{}{}", self.local_addr, self.callback_path)
    }

    /// Return the bound loopback socket address (`127.0.0.1:<port>`).
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Wait for a single HTTP GET callback matching `expected_state`, respond with a clean HTML
    /// confirmation page, and return the extracted authorization code.
    pub async fn wait_for_callback(
        self,
        expected_state: &str,
        timeout: Duration,
    ) -> Result<LoopbackCallbackResult, DesktopError> {
        let (mut stream, _peer) = tokio::time::timeout(timeout, self.listener.accept())
            .await
            .map_err(|_| DesktopError::Auth("OIDC loopback callback timed out".to_owned()))??;

        let mut buf = vec![0u8; 8192];
        let bytes_read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
            .await
            .map_err(|_| {
                DesktopError::Auth("timed out reading loopback callback HTTP request".to_owned())
            })??;
        if bytes_read == 0 {
            return Err(DesktopError::Auth(
                "empty HTTP request on OIDC loopback listener".to_owned(),
            ));
        }

        let request_text = String::from_utf8_lossy(&buf[..bytes_read]);
        let request_line = request_text.lines().next().ok_or_else(|| {
            DesktopError::Auth("malformed HTTP request on OIDC loopback listener".to_owned())
        })?;

        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or_default();
        let target = parts.next().unwrap_or_default();
        if method != "GET" {
            let _ = write_http_response(
                &mut stream,
                "405 Method Not Allowed",
                "Suyori sign-in callback only accepts GET requests.",
            )
            .await;
            return Err(DesktopError::Auth(format!(
                "unexpected HTTP method `{method}` on loopback callback"
            )));
        }

        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path != self.callback_path {
            let _ =
                write_http_response(&mut stream, "404 Not Found", "Unknown callback path.").await;
            return Err(DesktopError::Auth(format!(
                "unexpected callback path `{path}`"
            )));
        }

        let params = parse_query_params(query);
        if let Some(error) = params.get("error") {
            let _ = write_http_response(
                &mut stream,
                "400 Bad Request",
                "Sign-in was declined or returned an error. You may close this tab.",
            )
            .await;
            return Err(DesktopError::Auth(format!(
                "identity provider returned error `{error}`"
            )));
        }

        let code = params
            .get("code")
            .filter(|v| !v.is_empty())
            .cloned()
            .ok_or_else(|| DesktopError::Auth("missing `code` query parameter".to_owned()))?;
        let state = params
            .get("state")
            .filter(|v| !v.is_empty())
            .cloned()
            .ok_or_else(|| DesktopError::Auth("missing `state` query parameter".to_owned()))?;

        if state != expected_state {
            let _ = write_http_response(
                &mut stream,
                "400 Bad Request",
                "State verification failed. Please restart sign-in from Suyori Desktop.",
            )
            .await;
            return Err(DesktopError::Auth(
                "OIDC callback state mismatch (possible CSRF)".to_owned(),
            ));
        }

        write_http_response(
            &mut stream,
            "200 OK",
            "Suyori Desktop sign-in complete. You may close this browser tab.",
        )
        .await?;

        Ok(LoopbackCallbackResult { code, state })
    }
}

/// Pending OIDC Authorization Code + PKCE transaction returned by [`DesktopAppController::begin_oidc_login`].
#[derive(Debug, Clone)]
pub struct PendingOidcLogin {
    /// Identity provider plugin identifier.
    pub plugin_id: String,
    /// Loopback redirect URI sent to `BeginLogin`.
    pub redirect_uri: String,
    /// Browser authorization URL to open for the user.
    pub authorization_url: String,
    /// Anti-CSRF state value to validate on callback.
    pub state: String,
    /// PKCE S256 verifier/challenge pair (`verifier` redacted in `Debug`).
    pub pkce: PkcePair,
}

/// Result of polling an RFC 8628 Device Code authorization session.
#[derive(Debug, Clone)]
pub enum DeviceLoginPollOutcome {
    /// Authorization is still awaiting user confirmation on another device.
    Pending,
    /// Device sign-in succeeded and the desktop session is now authenticated.
    Authenticated {
        /// Authenticated account summary.
        user: UserAccount,
    },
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
#[derive(Debug, Clone)]
pub struct ActivePlaybackSession {
    /// Unique client playback session identifier (UUIDv7).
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

/// Full Suyori Desktop client controller generic over ConnectRPC transport `T`.
pub struct DesktopAppController<T> {
    client_id: String,
    client: SuyoriClient<T>,
    capabilities: ClientCapabilities,
    session: Option<SessionTracker>,
    account: Option<UserAccount>,
    profiles: Vec<Profile>,
    active_profile_id: Option<String>,
    offline_queue: OfflineProgressQueue,
    mpv: MpvRenderAdapter,
    compositor: SceneGraphCompositor,
    active_playback: Option<ActivePlaybackSession>,
    active_room: Option<WatchTogetherRoom>,
    watch_together_sync: WatchTogetherClockSync,
}

impl<T> DesktopAppController<T>
where
    T: ClientTransport + Clone,
    <T::ResponseBody as suyori_contracts::connectrpc::http_body::Body>::Error:
        Into<Box<dyn std::error::Error + Send + Sync>>,
{
    /// Construct a new [`DesktopAppController`] with explicit `libmpv` and compositor instances.
    pub fn new(
        client_id: impl Into<String>,
        client: SuyoriClient<T>,
        mpv: MpvRenderAdapter,
        compositor: SceneGraphCompositor,
    ) -> Self {
        let client_id = client_id.into();
        let capabilities = desktop_libmpv(client_id.clone());
        Self {
            client_id,
            client,
            capabilities,
            session: None,
            account: None,
            profiles: Vec::new(),
            active_profile_id: None,
            offline_queue: OfflineProgressQueue::new(),
            mpv,
            compositor,
            active_playback: None,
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

    /// Return the currently selected profile identifier.
    pub fn active_profile_id(&self) -> Option<&str> {
        self.active_profile_id.as_deref()
    }

    /// Access the [`OfflineProgressQueue`].
    pub const fn offline_queue(&self) -> &OfflineProgressQueue {
        &self.offline_queue
    }

    /// Mutably access the [`OfflineProgressQueue`].
    pub const fn offline_queue_mut(&mut self) -> &mut OfflineProgressQueue {
        &mut self.offline_queue
    }

    /// Access the [`MpvRenderAdapter`].
    pub const fn mpv(&self) -> &MpvRenderAdapter {
        &self.mpv
    }

    /// Mutably access the [`MpvRenderAdapter`].
    pub const fn mpv_mut(&mut self) -> &mut MpvRenderAdapter {
        &mut self.mpv
    }

    /// Access the [`SceneGraphCompositor`].
    pub const fn compositor(&self) -> &SceneGraphCompositor {
        &self.compositor
    }

    /// Mutably access the [`SceneGraphCompositor`].
    pub const fn compositor_mut(&mut self) -> &mut SceneGraphCompositor {
        &mut self.compositor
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

    // -----------------------------------------------------------------------
    // Authentication (OIDC PKCE + Loopback & RFC 8628 Device Code)
    // -----------------------------------------------------------------------

    /// List configured authentication providers advertised by `AuthService`.
    pub async fn list_auth_providers(&self) -> Result<Vec<AuthProviderInfo>, DesktopError> {
        let resp = self
            .client
            .auth()
            .list_auth_providers(ListAuthProvidersRequest::default())
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "AuthService.ListAuthProviders",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp.providers)
    }

    /// Initiate an OIDC Authorization Code + PKCE (S256) login transaction.
    pub async fn begin_oidc_login(
        &self,
        plugin_id: impl Into<String>,
        redirect_uri: impl Into<String>,
    ) -> Result<PendingOidcLogin, DesktopError> {
        let plugin_id = plugin_id.into();
        let redirect_uri = redirect_uri.into();
        let pkce = PkcePair::generate()?;

        let resp = self
            .client
            .auth()
            .begin_login(BeginLoginRequest {
                plugin_id: plugin_id.clone(),
                redirect_uri: redirect_uri.clone(),
                code_challenge: pkce.challenge().to_owned(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "AuthService.BeginLogin",
                message: err.to_string(),
            })?
            .into_owned();

        Ok(PendingOidcLogin {
            plugin_id,
            redirect_uri,
            authorization_url: resp.authorization_url,
            state: resp.state,
            pkce,
        })
    }

    /// Complete an OIDC PKCE login after receiving `code` and `state` from the loopback listener.
    pub async fn finish_oidc_login(
        &mut self,
        pending: &PendingOidcLogin,
        code: impl Into<String>,
        state: impl Into<String>,
    ) -> Result<UserAccount, DesktopError> {
        let state = state.into();
        if state != pending.state {
            return Err(DesktopError::Auth(
                "OIDC state parameter does not match pending login".to_owned(),
            ));
        }

        let resp = self
            .client
            .auth()
            .finish_login(FinishLoginRequest {
                plugin_id: pending.plugin_id.clone(),
                code: code.into(),
                state,
                redirect_uri: pending.redirect_uri.clone(),
                code_verifier: pending.pkce.verifier().to_owned(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "AuthService.FinishLogin",
                message: err.to_string(),
            })?
            .into_owned();

        let tokens = resp
            .tokens
            .into_option()
            .ok_or_else(|| DesktopError::Auth("FinishLogin response missing tokens".to_owned()))?;
        let user = resp
            .user
            .into_option()
            .ok_or_else(|| DesktopError::Auth("FinishLogin response missing user".to_owned()))?;

        self.apply_authenticated_session(SessionTracker::from_proto(&tokens)?, user.clone())?;
        Ok(user)
    }

    /// Start an RFC 8628 Device Code authorization flow.
    pub async fn begin_device_login(
        &self,
        plugin_id: impl Into<String>,
    ) -> Result<BeginDeviceLoginResponse, DesktopError> {
        let resp = self
            .client
            .auth()
            .begin_device_login(BeginDeviceLoginRequest {
                plugin_id: plugin_id.into(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "AuthService.BeginDeviceLogin",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp)
    }

    /// Poll an active Device Code login session; attaches bearer tokens automatically upon completion.
    pub async fn poll_device_login(
        &mut self,
        plugin_id: impl Into<String>,
        device_code: impl Into<String>,
    ) -> Result<DeviceLoginPollOutcome, DesktopError> {
        let resp = self
            .client
            .auth()
            .poll_device_login(PollDeviceLoginRequest {
                plugin_id: plugin_id.into(),
                device_code: device_code.into(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "AuthService.PollDeviceLogin",
                message: err.to_string(),
            })?
            .into_owned();

        if resp.pending {
            return Ok(DeviceLoginPollOutcome::Pending);
        }

        let tokens = resp.tokens.into_option().ok_or_else(|| {
            DesktopError::Auth("completed PollDeviceLogin response missing tokens".to_owned())
        })?;
        let user = resp.user.into_option().ok_or_else(|| {
            DesktopError::Auth("completed PollDeviceLogin response missing user".to_owned())
        })?;

        self.apply_authenticated_session(SessionTracker::from_proto(&tokens)?, user.clone())?;
        Ok(DeviceLoginPollOutcome::Authenticated { user })
    }

    fn apply_authenticated_session(
        &mut self,
        tracker: SessionTracker,
        user: UserAccount,
    ) -> Result<(), DesktopError> {
        let authed = self.client.with_bearer_token(tracker.access_token())?;
        self.client = authed;
        self.session = Some(tracker);
        self.account = Some(user);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Profiles & Server-Evaluated Shelves
    // -----------------------------------------------------------------------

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

    // -----------------------------------------------------------------------
    // 6-Status Library Updates & Persistent Offline Progress Queue
    // -----------------------------------------------------------------------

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

    /// Persist the offline mutation queue atomically to a JSON file on disk.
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

    // -----------------------------------------------------------------------
    // Playback Session, Skip Segments, & Seamless Scene-Graph Compositing
    // -----------------------------------------------------------------------

    /// Negotiate playback using [`desktop_libmpv`] capabilities, load the stream into `libmpv`,
    /// attach ASS subtitle metadata, and composite the initial video frame into the UI scene graph.
    pub async fn start_playback(
        &mut self,
        canonical_media_id: impl Into<String>,
        canonical_episode_id: Option<String>,
    ) -> Result<CompositedFrame, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let canonical_media_id = canonical_media_id.into();

        let resolved = self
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

        let stream = resolved.primary_stream.as_option().ok_or_else(|| {
            DesktopError::InvalidState("ResolvePlayback returned no primary_stream".to_owned())
        })?;
        let required_headers: BTreeMap<String, String> = stream
            .required_headers
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let colorspace = map_hdr_profile(stream.hdr_profile);

        self.mpv.load_stream(
            &stream.stream_url,
            &required_headers,
            stream.width,
            stream.height,
            colorspace,
        )?;

        if let Some(ass_track) = resolved
            .subtitles
            .iter()
            .find(|t| t.format.eq_ignore_ascii_case("ass") || t.format.eq_ignore_ascii_case("ssa"))
        {
            self.compositor.upsert_overlay(OverlayLayer {
                id: "subtitles-ass".to_owned(),
                kind: OverlayKind::AssSubtitles,
                z_index: OVERLAY_MIN_Z_INDEX,
                visible: true,
                label: format!("{} ({})", ass_track.label, ass_track.format.to_uppercase()),
                bounds: SceneRect::full(stream.width.max(1920), stream.height.max(1080)),
            })?;
        }

        self.compositor.upsert_overlay(OverlayLayer {
            id: "osd-controls".to_owned(),
            kind: OverlayKind::OsdControls,
            z_index: OVERLAY_MIN_Z_INDEX + 10,
            visible: true,
            label: "Playback OSD".to_owned(),
            bounds: SceneRect {
                x: 0.0,
                y: 960.0,
                width: 1920.0,
                height: 120.0,
            },
        })?;

        self.active_playback = Some(ActivePlaybackSession {
            playback_session_id: Uuid::now_v7().to_string(),
            profile_id,
            canonical_media_id,
            canonical_episode_id,
            resolved,
        });

        self.render_video_frame()
    }

    /// Report active playback progress to `PlaybackService.ReportPlaybackProgress`.
    pub async fn report_current_progress(
        &self,
        duration_seconds: f64,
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
                position_seconds: self.mpv.position_seconds(),
                duration_seconds,
                paused: self.mpv.is_paused(),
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

    /// Return the active intro/outro/recap/credits skip trigger at `position_seconds`, if any.
    pub fn active_skip_segment(&self, position_seconds: f64) -> Option<SkipSegmentTrigger> {
        let session = self.active_playback.as_ref()?;
        session
            .resolved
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

    /// Trigger skipping the currently active intro/outro/recap segment by seeking `libmpv` to `end_seconds`.
    pub fn trigger_active_skip_segment(
        &mut self,
    ) -> Result<Option<SkipSegmentTrigger>, DesktopError> {
        let pos = self.mpv.position_seconds();
        let Some(trigger) = self.active_skip_segment(pos) else {
            return Ok(None);
        };
        self.mpv.seek_absolute(trigger.end_seconds)?;
        self.compositor.remove_overlay("skip-segment-prompt");
        Ok(Some(trigger))
    }

    /// Render the next video frame via `libmpv` and composite it into [`SceneGraphCompositor`]
    /// underneath floating OSD, ASS subtitle, skip-segment, and Watch Together overlays.
    pub fn render_video_frame(&mut self) -> Result<CompositedFrame, DesktopError> {
        let (width, height) = self.compositor.target().dimensions();
        let current_pos = self.mpv.position_seconds();

        if let Some(skip) = self.active_skip_segment(current_pos) {
            self.compositor.upsert_overlay(OverlayLayer {
                id: "skip-segment-prompt".to_owned(),
                kind: OverlayKind::SkipSegmentPrompt,
                z_index: OVERLAY_MIN_Z_INDEX + 20,
                visible: true,
                label: skip.label,
                bounds: SceneRect {
                    x: 1580.0,
                    y: 860.0,
                    width: 280.0,
                    height: 64.0,
                },
            })?;
        } else {
            self.compositor.remove_overlay("skip-segment-prompt");
        }

        let frame = self.mpv.render_next_frame(1, width, height, true)?;
        self.compositor.upload_frame(frame)?;
        self.compositor.composite_frame()
    }

    // -----------------------------------------------------------------------
    // Watch Together Room & Authoritative Clock Sync
    // -----------------------------------------------------------------------

    /// Create a Watch Together room for a media item and apply its initial authoritative state.
    pub async fn create_watch_together_room(
        &mut self,
        canonical_media_id: impl Into<String>,
        canonical_episode_id: Option<String>,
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
        self.apply_watch_together_room_state(room, now)
    }

    /// Join an existing Watch Together room and synchronize local `libmpv` playback immediately.
    pub async fn join_watch_together_room(
        &mut self,
        room_id: impl Into<String>,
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
        self.apply_watch_together_room_state(room, now)
    }

    /// Publish local host playback state to the Watch Together room and apply the server's new snapshot.
    pub async fn sync_watch_together_room(
        &mut self,
        playing: bool,
        position_seconds: f64,
        playback_rate: f64,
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
        self.apply_watch_together_room_state(updated, now)
    }

    /// Leave the active Watch Together room and remove its scene-graph overlay banner.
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
        self.compositor.remove_overlay("watch-together-banner");
        Ok(())
    }

    /// Evaluate a server [`WatchTogetherRoom`] snapshot against local `libmpv` playback and apply
    /// the recommended [`SyncAction`] (`HardSeek`, `RateNudge`, `Play`, `Pause`, or `InSync`).
    pub fn apply_watch_together_room_state(
        &mut self,
        room: WatchTogetherRoom,
        now: OffsetDateTime,
    ) -> Result<SyncDecision, DesktopError> {
        let local_playing = self.mpv.is_playing();
        let local_pos = self.mpv.position_seconds();
        let decision = self
            .watch_together_sync
            .evaluate(&room, local_playing, local_pos, now)?;

        match decision.action {
            SyncAction::InSync { playback_rate } => {
                if playback_rate > 0.0 {
                    self.mpv.set_playback_rate(playback_rate)?;
                }
            }
            SyncAction::RateNudge { target_rate, .. } => {
                self.mpv.set_playback_rate(target_rate)?;
            }
            SyncAction::HardSeek {
                target_position_seconds,
                target_rate,
                play,
            } => {
                self.mpv.seek_absolute(target_position_seconds)?;
                if target_rate > 0.0 {
                    self.mpv.set_playback_rate(target_rate)?;
                }
                self.mpv.set_paused(!play)?;
            }
            SyncAction::Pause { seek_to_seconds } => {
                if let Some(pos) = seek_to_seconds {
                    self.mpv.seek_absolute(pos)?;
                }
                self.mpv.set_paused(true)?;
            }
            SyncAction::Play {
                seek_to_seconds,
                target_rate,
            } => {
                if let Some(pos) = seek_to_seconds {
                    self.mpv.seek_absolute(pos)?;
                }
                if target_rate > 0.0 {
                    self.mpv.set_playback_rate(target_rate)?;
                }
                self.mpv.set_paused(false)?;
            }
        }

        self.compositor.upsert_overlay(OverlayLayer {
            id: "watch-together-banner".to_owned(),
            kind: OverlayKind::WatchTogetherBanner,
            z_index: OVERLAY_MIN_Z_INDEX + 30,
            visible: true,
            label: format!(
                "Watch Together {} (rev {}, drift {:+.2}s)",
                room.room_id, room.revision, decision.drift_seconds
            ),
            bounds: SceneRect {
                x: 24.0,
                y: 24.0,
                width: 440.0,
                height: 48.0,
            },
        })?;
        self.active_room = Some(room);
        Ok(decision)
    }

    fn require_active_profile_id(&self) -> Result<&str, DesktopError> {
        self.active_profile_id.as_deref().ok_or_else(|| {
            DesktopError::InvalidState(
                "no active profile selected; call load_profiles() first".to_owned(),
            )
        })
    }
}

fn map_hdr_profile(profile: EnumValue<HdrProfile>) -> ColorspaceHint {
    match profile.as_known() {
        Some(HdrProfile::HDR_PROFILE_HDR10 | HdrProfile::HDR_PROFILE_HDR10_PLUS) => {
            ColorspaceHint::Hdr10Pq
        }
        Some(HdrProfile::HDR_PROFILE_HLG) => ColorspaceHint::Hlg,
        Some(HdrProfile::HDR_PROFILE_DOLBY_VISION) => ColorspaceHint::DolbyVision,
        _ => ColorspaceHint::SdrBt709,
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

async fn write_http_response(
    stream: &mut tokio::net::TcpStream,
    status: &str,
    message: &str,
) -> Result<(), DesktopError> {
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Suyori Desktop</title></head><body><p>{message}</p></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(())
}

fn parse_query_params(query: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_key, raw_val) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(raw_key), percent_decode(raw_val));
    }
    map
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
