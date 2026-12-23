//! Request/reply protocol enums and user-friendly error mapping for the background API worker.

#![forbid(unsafe_code)]

use std::sync::Arc;

use suyori_client_core::playback::PlaybackContinuation;
use suyori_contracts::suyori::api::v1::{
    AuthProviderInfo, BeginDeviceLoginResponse, GetAiringScheduleResponse, GetMediaResponse,
    LibraryEntry, ListLibraryEntriesResponse, ListPlaybackOptionsResponse, PlaybackFailureReason,
    PlaybackPreferences, Profile, RenderedShelf, SearchMediaResponse, SyncConflict,
    TrackerProvider, TriggerLibrarySyncResponse, WatchTogetherRoom,
};
use suyori_contracts::suyori::common::v1::{ConflictPolicy, MediaDomain, WatchStatus};
use tempfile::TempDir;
use time::OffsetDateTime;
use url::Url;

use crate::DesktopError;
use crate::app::{LibraryEditInput, PlaybackProgress, PlaybackResolution};

/// Command sent from the GPUI UI thread to the background API worker.
pub(crate) enum WorkerRequest {
    Login(String),
    BeginDeviceLogin(String),
    PollDeviceLogin {
        plugin_id: String,
        device_code: String,
    },
    SelectProfile(String),
    LoadPlacement(&'static str),
    Search {
        query: String,
        domain: Option<MediaDomain>,
    },
    GetMedia(String),
    GetAiringSchedule {
        start: OffsetDateTime,
        end: OffsetDateTime,
        domain: Option<MediaDomain>,
    },
    ListLibrary {
        domain: Option<MediaDomain>,
        statuses: Vec<WatchStatus>,
    },
    EditLibrary(LibraryEditInput),
    DeleteLibrary(String),
    MarkEpisodeWatched {
        media_id: String,
        episode_id: String,
        watched: bool,
    },
    ListConflicts,
    ResolveConflict {
        conflict_id: String,
        policy: ConflictPolicy,
    },
    TriggerSync,
    ListPlaybackOptions {
        media_id: String,
        episode_id: Option<String>,
        bypass_cache: bool,
    },
    ResolvePlayback {
        media_id: String,
        episode_id: Option<String>,
        preferred_option_id: Option<String>,
        acquire_uncached: bool,
        start_seconds: Option<f64>,
    },
    PollCache {
        media_id: String,
        episode_id: Option<String>,
        start_seconds: Option<f64>,
    },
    Failover {
        reason: PlaybackFailureReason,
        continuation: Option<PlaybackContinuation>,
    },
    ReportProgress(PlaybackProgress),
    StopPlayback(Option<PlaybackProgress>),
    UpdatePreferences(PlaybackPreferences),
    CreateProfile(String),
    UpdateProfile {
        profile_id: String,
        name: Option<String>,
        make_default: bool,
    },
    DeleteProfile(String),
    StartTrackerOAuth(String),
    UnlinkTracker(String),
    CreateRoom {
        media_id: String,
        episode_id: Option<String>,
        sample: PlaybackProgress,
    },
    JoinRoom {
        room_id: String,
        sample: PlaybackProgress,
    },
    SyncRoom {
        playing: bool,
        position_seconds: f64,
        playback_rate: f64,
        sample: PlaybackProgress,
    },
    LeaveRoom,
    RetryQueue,
}

/// Reply delivered from the background API worker back to GPUI.
pub(crate) enum WorkerReply {
    Providers(Vec<AuthProviderInfo>),
    AuthorizeBrowser(Url),
    DeviceCode(BeginDeviceLoginResponse),
    DevicePending,
    Authenticated {
        profiles: Vec<Profile>,
        trackers: Vec<TrackerProvider>,
        active_profile_id: Option<String>,
    },
    Shelves {
        placement: &'static str,
        shelves: Vec<RenderedShelf>,
    },
    SearchResults(SearchMediaResponse),
    MediaDetails(Box<GetMediaResponse>),
    AiringSchedule(GetAiringScheduleResponse),
    LibraryEntries(ListLibraryEntriesResponse),
    LibraryUpdated(Box<LibraryEntry>),
    LibraryDeleted(String),
    Conflicts(Vec<SyncConflict>),
    SyncCompleted(TriggerLibrarySyncResponse),
    PlaybackOptions {
        media_id: String,
        episode_id: Option<String>,
        response: ListPlaybackOptionsResponse,
    },
    PlaybackResolved {
        resolution: PlaybackResolution,
        start_seconds: Option<f64>,
        continuation: Option<PlaybackContinuation>,
        font_dir: Option<Arc<TempDir>>,
        is_failover: bool,
    },
    ProfilesUpdated {
        profiles: Vec<Profile>,
        trackers: Vec<TrackerProvider>,
    },
    RoomUpdated(Option<WatchTogetherRoom>),
    QueueCount(usize),
    Toast(String),
    Error {
        context: &'static str,
        message: String,
    },
}

pub(crate) fn request_context(req: &WorkerRequest) -> &'static str {
    match req {
        WorkerRequest::Login(_)
        | WorkerRequest::BeginDeviceLogin(_)
        | WorkerRequest::PollDeviceLogin { .. } => "auth",
        WorkerRequest::LoadPlacement(_) => "shelves",
        WorkerRequest::Search { .. } => "search",
        WorkerRequest::GetMedia(_) => "details",
        WorkerRequest::GetAiringSchedule { .. } => "calendar",
        WorkerRequest::ListLibrary { .. } => "library",
        WorkerRequest::ListPlaybackOptions { .. } => "options",
        WorkerRequest::ResolvePlayback { .. }
        | WorkerRequest::PollCache { .. }
        | WorkerRequest::Failover { .. } => "playback",
        _ => "action",
    }
}

pub(crate) fn friendly_connect_error(_err: &DesktopError) -> String {
    "Could not connect to that server. Check the address and try again.".to_owned()
}

pub(crate) fn friendly_error(context: &'static str, _err: &DesktopError) -> String {
    match context {
        "auth" => "Sign-in wasn't completed. Try again.".to_owned(),
        "shelves" => "Couldn't load shelves right now.".to_owned(),
        "search" => "Couldn't search right now. Try again.".to_owned(),
        "details" => "Couldn't load title details.".to_owned(),
        "calendar" => "Couldn't load the airing schedule.".to_owned(),
        "library" => "Couldn't load your library.".to_owned(),
        "options" => "Couldn't load available versions.".to_owned(),
        "playback" => "Playback couldn't start. Try another version.".to_owned(),
        _ => "Couldn't complete that request. Try again.".to_owned(),
    }
}

pub(crate) fn parse_authorization_url(link: &str) -> Result<(Url, String), DesktopError> {
    let invalid = || DesktopError::Auth("invalid authorization URL".into());
    let url = Url::parse(link).map_err(|_| invalid())?;
    if url.scheme() != "https"
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    let state = url
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, value)| value.into_owned())
        .filter(|v| !v.is_empty())
        .ok_or_else(invalid)?;
    Ok((url, state))
}
