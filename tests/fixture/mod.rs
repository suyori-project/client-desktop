#![forbid(unsafe_code)]
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::buffa_types::google::protobuf::Timestamp;
use suyori_contracts::connectrpc::{
    ConnectError, Encodable, RequestContext, Response, Router, ServiceRequest, ServiceResult,
};
use suyori_contracts::suyori::api::v1::{
    AuthProviderInfo, AuthService, AuthServiceExt, BeginDeviceLoginRequest,
    BeginDeviceLoginResponse, BeginLoginRequest, BeginLoginResponse, CanonicalMedia,
    CompleteProfileTrackerOAuthRequest, CompleteProfileTrackerOAuthResponse, CreateProfileRequest,
    CreateProfileResponse, CreateWatchTogetherRoomRequest, CreateWatchTogetherRoomResponse,
    EvaluateSmartViewRequest, EvaluateSmartViewResponse, FinishLoginRequest, FinishLoginResponse,
    GetLayoutRequest, GetLayoutResponse, GetLibraryEntryRequest, GetLibraryEntryResponse,
    GetMediaRequest, GetMediaResponse, JoinWatchTogetherRoomRequest, JoinWatchTogetherRoomResponse,
    LeaveWatchTogetherRoomRequest, LeaveWatchTogetherRoomResponse, LibraryEntry, LibraryService,
    LibraryServiceExt, ListAuthProvidersRequest, ListAuthProvidersResponse,
    ListLibraryEntriesRequest, ListLibraryEntriesResponse, ListProfilesRequest,
    ListProfilesResponse, MarkEpisodeWatchedRequest, MarkEpisodeWatchedResponse, MediaService,
    MediaServiceExt, PlaybackService, PlaybackServiceExt, PollDeviceLoginRequest,
    PollDeviceLoginResponse, Profile, ProfileService, ProfileServiceExt, RenderedShelf,
    ReportPlaybackProgressRequest, ReportPlaybackProgressResponse, ResolvePlaybackRequest,
    ResolvePlaybackResponse, ResolveSyncConflictRequest, ResolveSyncConflictResponse,
    SearchMediaRequest, SearchMediaResponse, SessionTokens, StartProfileTrackerOAuthRequest,
    StartProfileTrackerOAuthResponse, SyncWatchTogetherStateRequest,
    SyncWatchTogetherStateResponse, UnlinkProfileTrackerRequest, UnlinkProfileTrackerResponse,
    UpdateLibraryEntryRequest, UpdateLibraryEntryResponse, UpdatePlaybackPreferencesRequest,
    UpdatePlaybackPreferencesResponse, UserAccount, ViewService, ViewServiceExt, WatchTogetherRoom,
    WatchTogetherService, WatchTogetherServiceExt,
};
use suyori_contracts::suyori::common::v1::{
    CanonicalRef, DeliveryMode, FallbackTrace, HdrProfile, MediaDomain, WatchStatus,
};
use suyori_contracts::suyori::plugin::v1::{
    MediaSegment, MediaSegmentKind, MediaStreamDescriptor, SubtitleTrack,
};
#[derive(Default)]
pub(super) struct MockDesktopApi {
    device_polls: AtomicU32,
    pub(super) fail_library_writes: AtomicBool,
    pub(super) seen_auth_headers: Mutex<Vec<Option<String>>>,
    pub(super) seen_idempotency_keys: Mutex<Vec<String>>,
    pub(super) seen_statuses: Mutex<Vec<WatchStatus>>,
    pub(super) seen_placements: Mutex<Vec<String>>,
    room_revision: AtomicU32,
}

impl MockDesktopApi {
    fn record_auth(&self, ctx: &RequestContext) {
        let header = ctx
            .header(http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        self.seen_auth_headers
            .lock()
            .expect("lock auth headers")
            .push(header);
    }
}

// Keep unused methods explicit when extending the public API exercised by this fixture.
macro_rules! unsupported_rpc {
    ($method:ident, $request:ident, $response:ident) => {
        async fn $method<'a>(
            &'a self,
            _ctx: RequestContext,
            _request: ServiceRequest<'_, suyori_contracts::suyori::api::v1::$request>,
        ) -> ServiceResult<
            impl Encodable<suyori_contracts::suyori::api::v1::$response> + Send + use<'a>,
        > {
            Err::<Response<suyori_contracts::suyori::api::v1::$response>, _>(
                ConnectError::unimplemented(stringify!($method)),
            )
        }
    };
}

mod auth;
mod library;
mod playback;
pub(super) fn build_in_memory_router(mock: Arc<MockDesktopApi>) -> Router {
    let router = Router::new();
    let router = AuthServiceExt::register(mock.clone(), router);
    let router = ProfileServiceExt::register(mock.clone(), router);
    let router = LibraryServiceExt::register(mock.clone(), router);
    let router = MediaServiceExt::register(mock.clone(), router);
    let router = ViewServiceExt::register(mock.clone(), router);
    let router = PlaybackServiceExt::register(mock.clone(), router);
    WatchTogetherServiceExt::register(mock, router)
}
