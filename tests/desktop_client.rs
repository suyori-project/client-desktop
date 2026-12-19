use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use suyori_client_core::client::SuyoriClient;
use suyori_client_core::offline_queue::OfflineWatchStatus;
use suyori_client_core::watch_together::SyncAction;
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
use suyori_desktop::app::{
    DesktopAppController, DeviceLoginPollOutcome, EpisodeProgressInput, LibraryUpdateOutcome,
    LoopbackCallbackListener,
};
use suyori_desktop::video::compositor::{
    ColorspaceHint, CompositorTarget, OVERLAY_MIN_Z_INDEX, OverlayKind, OverlayLayer,
    RenderSurfaceCompositor, SceneGraphCompositor, SceneRect, VIDEO_NODE_BASE_Z_INDEX,
    VideoFrameTexture, probe_compositor_target_from_env,
};
use suyori_desktop::video::mpv_render::{MpvRenderAdapter, MpvRenderConfig, probe_libmpv_runtime};
use tempfile::tempdir;
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Default)]
struct MockDesktopApi {
    device_polls: AtomicU32,
    fail_library_writes: AtomicBool,
    seen_auth_headers: Mutex<Vec<Option<String>>>,
    seen_idempotency_keys: Mutex<Vec<String>>,
    seen_statuses: Mutex<Vec<WatchStatus>>,
    seen_placements: Mutex<Vec<String>>,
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

impl AuthService for MockDesktopApi {
    unsupported_rpc!(
        refresh_session,
        RefreshSessionRequest,
        RefreshSessionResponse
    );
    unsupported_rpc!(logout, LogoutRequest, LogoutResponse);
    unsupported_rpc!(
        get_current_user,
        GetCurrentUserRequest,
        GetCurrentUserResponse
    );

    async fn list_auth_providers<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, ListAuthProvidersRequest>,
    ) -> ServiceResult<impl Encodable<ListAuthProvidersResponse> + Send + use<'a>> {
        Ok(Response::new(ListAuthProvidersResponse {
            providers: vec![AuthProviderInfo {
                plugin_id: "identity_oidc".to_owned(),
                display_name: "OIDC SSO".to_owned(),
                supports_oidc_pkce: true,
                supports_device_flow: true,
                ..Default::default()
            }],
            ..Default::default()
        }))
    }

    async fn begin_login<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, BeginLoginRequest>,
    ) -> ServiceResult<impl Encodable<BeginLoginResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        Ok(Response::new(BeginLoginResponse {
            authorization_url: format!(
                "https://id.example.org/authorize?redirect_uri={}&code_challenge={}",
                req.redirect_uri, req.code_challenge
            ),
            state: "csrf-state-xyz".to_owned(),
            ..Default::default()
        }))
    }

    async fn finish_login<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, FinishLoginRequest>,
    ) -> ServiceResult<impl Encodable<FinishLoginResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        if req.code_verifier.len() < 43 {
            return Err(ConnectError::invalid_argument("invalid PKCE verifier"));
        }
        Ok(Response::new(FinishLoginResponse {
            tokens: MessageField::some(SessionTokens {
                access_token: "desktop-access-token".to_owned(),
                refresh_token: "desktop-refresh-token".to_owned(),
                expires_at: MessageField::some(Timestamp {
                    seconds: 1_900_000_000,
                    nanos: 0,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            user: MessageField::some(UserAccount {
                user_id: "user-42".to_owned(),
                username: "sora".to_owned(),
                display_name: "Sora".to_owned(),
                roles: vec!["member".to_owned()],
                can_manage_multiple_profiles: true,
                ..Default::default()
            }),
            ..Default::default()
        }))
    }

    async fn begin_device_login<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, BeginDeviceLoginRequest>,
    ) -> ServiceResult<impl Encodable<BeginDeviceLoginResponse> + Send + use<'a>> {
        Ok(Response::new(BeginDeviceLoginResponse {
            device_code: "dev-code-001".to_owned(),
            user_code: "ABCD-EFGH".to_owned(),
            verification_uri: "https://id.example.org/device".to_owned(),
            verification_uri_complete: "https://id.example.org/device?user_code=ABCD-EFGH"
                .to_owned(),
            expires_in_seconds: 600,
            poll_interval_seconds: 5,
            ..Default::default()
        }))
    }

    async fn poll_device_login<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, PollDeviceLoginRequest>,
    ) -> ServiceResult<impl Encodable<PollDeviceLoginResponse> + Send + use<'a>> {
        let attempt = self.device_polls.fetch_add(1, Ordering::SeqCst);
        if attempt == 0 {
            return Ok(Response::new(PollDeviceLoginResponse {
                pending: true,
                ..Default::default()
            }));
        }
        Ok(Response::new(PollDeviceLoginResponse {
            pending: false,
            tokens: MessageField::some(SessionTokens {
                access_token: "device-access-token".to_owned(),
                refresh_token: "device-refresh-token".to_owned(),
                expires_at: MessageField::some(Timestamp {
                    seconds: 1_900_000_000,
                    nanos: 0,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            user: MessageField::some(UserAccount {
                user_id: "user-42".to_owned(),
                username: "sora".to_owned(),
                display_name: "Sora".to_owned(),
                roles: vec!["member".to_owned()],
                can_manage_multiple_profiles: true,
                ..Default::default()
            }),
            ..Default::default()
        }))
    }
}

impl ProfileService for MockDesktopApi {
    unsupported_rpc!(update_profile, UpdateProfileRequest, UpdateProfileResponse);
    unsupported_rpc!(delete_profile, DeleteProfileRequest, DeleteProfileResponse);

    async fn list_profiles<'a>(
        &'a self,
        ctx: RequestContext,
        _request: ServiceRequest<'_, ListProfilesRequest>,
    ) -> ServiceResult<impl Encodable<ListProfilesResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        Ok(Response::new(ListProfilesResponse {
            profiles: vec![
                Profile {
                    profile_id: "prof-main".to_owned(),
                    user_id: "user-42".to_owned(),
                    name: "Main".to_owned(),
                    is_default: true,
                    ..Default::default()
                },
                Profile {
                    profile_id: "prof-alt".to_owned(),
                    user_id: "user-42".to_owned(),
                    name: "Living Room".to_owned(),
                    is_default: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }))
    }

    async fn create_profile<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, CreateProfileRequest>,
    ) -> ServiceResult<impl Encodable<CreateProfileResponse> + Send + use<'a>> {
        Err::<Response<CreateProfileResponse>, _>(ConnectError::unimplemented("unused"))
    }

    async fn update_playback_preferences<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, UpdatePlaybackPreferencesRequest>,
    ) -> ServiceResult<impl Encodable<UpdatePlaybackPreferencesResponse> + Send + use<'a>> {
        Err::<Response<UpdatePlaybackPreferencesResponse>, _>(ConnectError::unimplemented("unused"))
    }

    async fn start_profile_tracker_o_auth<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, StartProfileTrackerOAuthRequest>,
    ) -> ServiceResult<impl Encodable<StartProfileTrackerOAuthResponse> + Send + use<'a>> {
        Err::<Response<StartProfileTrackerOAuthResponse>, _>(ConnectError::unimplemented("unused"))
    }

    async fn complete_profile_tracker_o_auth<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, CompleteProfileTrackerOAuthRequest>,
    ) -> ServiceResult<impl Encodable<CompleteProfileTrackerOAuthResponse> + Send + use<'a>> {
        Err::<Response<CompleteProfileTrackerOAuthResponse>, _>(ConnectError::unimplemented(
            "unused",
        ))
    }

    async fn unlink_profile_tracker<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, UnlinkProfileTrackerRequest>,
    ) -> ServiceResult<impl Encodable<UnlinkProfileTrackerResponse> + Send + use<'a>> {
        Err::<Response<UnlinkProfileTrackerResponse>, _>(ConnectError::unimplemented("unused"))
    }
}

impl LibraryService for MockDesktopApi {
    unsupported_rpc!(
        delete_library_entry,
        DeleteLibraryEntryRequest,
        DeleteLibraryEntryResponse
    );
    unsupported_rpc!(
        list_sync_conflicts,
        ListSyncConflictsRequest,
        ListSyncConflictsResponse
    );
    unsupported_rpc!(
        trigger_library_sync,
        TriggerLibrarySyncRequest,
        TriggerLibrarySyncResponse
    );

    async fn get_library_entry<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, GetLibraryEntryRequest>,
    ) -> ServiceResult<impl Encodable<GetLibraryEntryResponse> + Send + use<'a>> {
        Ok(Response::new(GetLibraryEntryResponse::default()))
    }

    async fn list_library_entries<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, ListLibraryEntriesRequest>,
    ) -> ServiceResult<impl Encodable<ListLibraryEntriesResponse> + Send + use<'a>> {
        Ok(Response::new(ListLibraryEntriesResponse::default()))
    }

    async fn update_library_entry<'a>(
        &'a self,
        ctx: RequestContext,
        request: ServiceRequest<'_, UpdateLibraryEntryRequest>,
    ) -> ServiceResult<impl Encodable<UpdateLibraryEntryResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        if self.fail_library_writes.load(Ordering::SeqCst) {
            return Err(ConnectError::unavailable("simulated offline outage"));
        }
        let req = request.to_owned_message();
        self.seen_idempotency_keys
            .lock()
            .expect("lock keys")
            .push(req.idempotency_key);
        let status = req
            .status
            .and_then(|s| s.as_known())
            .unwrap_or(WatchStatus::WATCH_STATUS_WATCHING);
        self.seen_statuses
            .lock()
            .expect("lock statuses")
            .push(status);

        Ok(Response::new(UpdateLibraryEntryResponse {
            entry: MessageField::some(LibraryEntry {
                profile_id: req.profile_id,
                media: MessageField::some(CanonicalRef {
                    canonical_id: req.canonical_media_id,
                    domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME),
                    ..Default::default()
                }),
                status: EnumValue::from(status),
                score_normalized: req.score_normalized,
                rewatch_count: req.rewatch_count.unwrap_or(0),
                notes: req.notes.unwrap_or_default(),
                ..Default::default()
            }),
            ..Default::default()
        }))
    }

    async fn mark_episode_watched<'a>(
        &'a self,
        ctx: RequestContext,
        request: ServiceRequest<'_, MarkEpisodeWatchedRequest>,
    ) -> ServiceResult<impl Encodable<MarkEpisodeWatchedResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        if self.fail_library_writes.load(Ordering::SeqCst) {
            return Err(ConnectError::unavailable("simulated offline outage"));
        }
        let req = request.to_owned_message();
        self.seen_idempotency_keys
            .lock()
            .expect("lock keys")
            .push(req.idempotency_key);
        Ok(Response::new(MarkEpisodeWatchedResponse {
            entry: MessageField::some(LibraryEntry {
                profile_id: req.profile_id,
                progress_count: 1,
                watched_episode_ids: vec![req.canonical_episode_id],
                ..Default::default()
            }),
            ..Default::default()
        }))
    }

    async fn resolve_sync_conflict<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, ResolveSyncConflictRequest>,
    ) -> ServiceResult<impl Encodable<ResolveSyncConflictResponse> + Send + use<'a>> {
        Err::<Response<ResolveSyncConflictResponse>, _>(ConnectError::unimplemented("unused"))
    }
}

impl MediaService for MockDesktopApi {
    async fn get_media<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, GetMediaRequest>,
    ) -> ServiceResult<impl Encodable<GetMediaResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        Ok(Response::new(GetMediaResponse {
            media: MessageField::some(CanonicalMedia {
                r#ref: MessageField::some(CanonicalRef {
                    canonical_id: req.canonical_media_id,
                    domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        }))
    }

    async fn search_media<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, SearchMediaRequest>,
    ) -> ServiceResult<impl Encodable<SearchMediaResponse> + Send + use<'a>> {
        Ok(Response::new(SearchMediaResponse::default()))
    }
}

impl ViewService for MockDesktopApi {
    async fn get_layout<'a>(
        &'a self,
        ctx: RequestContext,
        request: ServiceRequest<'_, GetLayoutRequest>,
    ) -> ServiceResult<impl Encodable<GetLayoutResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        let req = request.to_owned_message();
        self.seen_placements
            .lock()
            .expect("lock placements")
            .push(req.placement.clone());

        let (shelf_id, title) = match req.placement.as_str() {
            "home" => ("home_continue", "Continue Watching"),
            "anime_home" => ("anime_airing", "Airing Anime"),
            "shows_home" => ("shows_next_up", "Next Up Shows"),
            "movies_home" => ("movies_watchlist", "Movie Watchlist"),
            other => ("custom_shelf", other),
        };
        Ok(Response::new(GetLayoutResponse {
            shelves: vec![RenderedShelf {
                shelf_id: shelf_id.to_owned(),
                title: title.to_owned(),
                placement: req.placement,
                ..Default::default()
            }],
            profile_customization_allowed: true,
            ..Default::default()
        }))
    }

    async fn evaluate_smart_view<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, EvaluateSmartViewRequest>,
    ) -> ServiceResult<impl Encodable<EvaluateSmartViewResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        Ok(Response::new(EvaluateSmartViewResponse {
            view_id: req.view_id,
            title: "Smart View".to_owned(),
            ..Default::default()
        }))
    }
}

impl PlaybackService for MockDesktopApi {
    unsupported_rpc!(fetch_subtitle, FetchSubtitleRequest, FetchSubtitleResponse);
    unsupported_rpc!(
        stop_playback_session,
        StopPlaybackSessionRequest,
        StopPlaybackSessionResponse
    );

    async fn resolve_playback<'a>(
        &'a self,
        ctx: RequestContext,
        request: ServiceRequest<'_, ResolvePlaybackRequest>,
    ) -> ServiceResult<impl Encodable<ResolvePlaybackResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        let req = request.to_owned_message();
        let client = req.client.into_option().expect("client capabilities");
        assert_eq!(client.player_engine, "libmpv");
        assert!(client.supports_embedded_fonts);

        Ok(Response::new(ResolvePlaybackResponse {
            primary_stream: MessageField::some(MediaStreamDescriptor {
                session_id: "stream-sess-1".to_owned(),
                delivery_mode: EnumValue::from(DeliveryMode::DELIVERY_MODE_DIRECT_REDIRECT),
                stream_url: "https://cdn.example.org/anime/ep01.mkv".to_owned(),
                required_headers: [(
                    "X-Stream-Token".to_owned(),
                    "direct-signed-token".to_owned(),
                )]
                .into_iter()
                .collect(),
                container: "mkv".to_owned(),
                video_codec: "hevc".to_owned(),
                audio_codec: "flac".to_owned(),
                hdr_profile: EnumValue::from(HdrProfile::HDR_PROFILE_HDR10),
                width: 3840,
                height: 2160,
                supports_byte_range: true,
                ..Default::default()
            }),
            subtitles: vec![SubtitleTrack {
                track_id: "sub-ass-en".to_owned(),
                language: "en".to_owned(),
                label: "English (Styled ASS)".to_owned(),
                format: "ass".to_owned(),
                source_plugin_id: "embedded".to_owned(),
                ..Default::default()
            }],
            segments: vec![
                MediaSegment {
                    kind: EnumValue::from(MediaSegmentKind::MEDIA_SEGMENT_KIND_INTRO),
                    start_seconds: 85.0,
                    end_seconds: 175.0,
                    source_plugin_id: "enrichment_segments".to_owned(),
                    ..Default::default()
                },
                MediaSegment {
                    kind: EnumValue::from(MediaSegmentKind::MEDIA_SEGMENT_KIND_OUTRO),
                    start_seconds: 1320.0,
                    end_seconds: 1410.0,
                    source_plugin_id: "enrichment_segments".to_owned(),
                    ..Default::default()
                },
            ],
            trace: MessageField::some(FallbackTrace {
                trace_id: "trace-desktop-1".to_owned(),
                selected_mode: EnumValue::from(DeliveryMode::DELIVERY_MODE_DIRECT_REDIRECT),
                selected_source_plugin_id: "source_http".to_owned(),
                ..Default::default()
            }),
            ..Default::default()
        }))
    }

    async fn report_playback_progress<'a>(
        &'a self,
        ctx: RequestContext,
        request: ServiceRequest<'_, ReportPlaybackProgressRequest>,
    ) -> ServiceResult<impl Encodable<ReportPlaybackProgressResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        let req = request.to_owned_message();
        let watched =
            req.duration_seconds > 0.0 && (req.position_seconds / req.duration_seconds) >= 0.85;
        Ok(Response::new(ReportPlaybackProgressResponse {
            auto_marked_watched: watched,
            ..Default::default()
        }))
    }
}

impl WatchTogetherService for MockDesktopApi {
    unsupported_rpc!(get_server_time, GetServerTimeRequest, GetServerTimeResponse);

    async fn create_watch_together_room<'a>(
        &'a self,
        ctx: RequestContext,
        request: ServiceRequest<'_, CreateWatchTogetherRoomRequest>,
    ) -> ServiceResult<impl Encodable<CreateWatchTogetherRoomResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        let req = request.to_owned_message();
        self.room_revision.store(1, Ordering::SeqCst);
        Ok(Response::new(CreateWatchTogetherRoomResponse {
            room: MessageField::some(WatchTogetherRoom {
                room_id: "room-desktop-1".to_owned(),
                host_profile_id: req.profile_id.clone(),
                playing: true,
                position_seconds: 300.0,
                playback_rate: 1.0,
                revision: 1,
                state_timestamp: MessageField::some(Timestamp {
                    seconds: 1_800_000_000,
                    nanos: 0,
                    ..Default::default()
                }),
                participant_profile_ids: vec![req.profile_id],
                ..Default::default()
            }),
            ..Default::default()
        }))
    }

    async fn join_watch_together_room<'a>(
        &'a self,
        ctx: RequestContext,
        request: ServiceRequest<'_, JoinWatchTogetherRoomRequest>,
    ) -> ServiceResult<impl Encodable<JoinWatchTogetherRoomResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        let req = request.to_owned_message();
        Ok(Response::new(JoinWatchTogetherRoomResponse {
            room: MessageField::some(WatchTogetherRoom {
                room_id: req.room_id,
                host_profile_id: "prof-host".to_owned(),
                playing: true,
                position_seconds: 300.0,
                playback_rate: 1.0,
                revision: 2,
                state_timestamp: MessageField::some(Timestamp {
                    seconds: 1_800_000_000,
                    nanos: 0,
                    ..Default::default()
                }),
                participant_profile_ids: vec!["prof-host".to_owned(), req.profile_id],
                ..Default::default()
            }),
            ..Default::default()
        }))
    }

    async fn sync_watch_together_state<'a>(
        &'a self,
        ctx: RequestContext,
        request: ServiceRequest<'_, SyncWatchTogetherStateRequest>,
    ) -> ServiceResult<impl Encodable<SyncWatchTogetherStateResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        let req = request.to_owned_message();
        let next_rev = u64::from(self.room_revision.fetch_add(1, Ordering::SeqCst) + 1);
        Ok(Response::new(SyncWatchTogetherStateResponse {
            room: MessageField::some(WatchTogetherRoom {
                room_id: req.room_id,
                host_profile_id: req.profile_id.clone(),
                playing: req.playing,
                position_seconds: req.position_seconds,
                playback_rate: req.playback_rate,
                revision: next_rev,
                state_timestamp: MessageField::some(Timestamp {
                    seconds: 1_800_000_010,
                    nanos: 0,
                    ..Default::default()
                }),
                participant_profile_ids: vec![req.profile_id],
                ..Default::default()
            }),
            ..Default::default()
        }))
    }

    async fn leave_watch_together_room<'a>(
        &'a self,
        ctx: RequestContext,
        _request: ServiceRequest<'_, LeaveWatchTogetherRoomRequest>,
    ) -> ServiceResult<impl Encodable<LeaveWatchTogetherRoomResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        Ok(Response::new(LeaveWatchTogetherRoomResponse::default()))
    }
}

fn build_in_memory_router(mock: Arc<MockDesktopApi>) -> Router {
    let router = Router::new();
    let router = AuthServiceExt::register(mock.clone(), router);
    let router = ProfileServiceExt::register(mock.clone(), router);
    let router = LibraryServiceExt::register(mock.clone(), router);
    let router = MediaServiceExt::register(mock.clone(), router);
    let router = ViewServiceExt::register(mock.clone(), router);
    let router = PlaybackServiceExt::register(mock.clone(), router);
    WatchTogetherServiceExt::register(mock, router)
}

#[test]
fn seamless_scene_graph_compositor_enforces_zero_child_window_invariant() {
    let targets = [
        CompositorTarget::WaylandDmaBuf {
            display: "wayland-0".to_owned(),
            width: 3840,
            height: 2160,
            hdr_enabled: true,
        },
        CompositorTarget::WaylandEgl {
            display: "wayland-0".to_owned(),
            width: 1920,
            height: 1080,
            hdr_enabled: true,
        },
        CompositorTarget::WgpuTexture {
            adapter_label: "Vulkan RADV".to_owned(),
            width: 2560,
            height: 1440,
            hdr_enabled: true,
        },
        CompositorTarget::WindowsD3D11 {
            adapter_label: "DXGI Adapter".to_owned(),
            width: 3840,
            height: 2160,
            hdr_enabled: true,
        },
        CompositorTarget::WindowsOpenGl {
            adapter_label: "WGL Interop".to_owned(),
            width: 1920,
            height: 1080,
            hdr_enabled: false,
        },
    ];

    for target in targets {
        assert!(!target.uses_child_window());
        let mut compositor = SceneGraphCompositor::new(target.clone());
        let (w, h) = target.dimensions();

        // Overlays at or below video z-index are rejected to guarantee video stays underneath.
        let invalid_overlay = OverlayLayer {
            id: "bad-z".to_owned(),
            kind: OverlayKind::OsdControls,
            z_index: VIDEO_NODE_BASE_Z_INDEX,
            visible: true,
            label: "Invalid".to_owned(),
            bounds: SceneRect::full(w, h),
        };
        assert!(compositor.upsert_overlay(invalid_overlay).is_err());

        compositor
            .upsert_overlay(OverlayLayer {
                id: "osd".to_owned(),
                kind: OverlayKind::OsdControls,
                z_index: OVERLAY_MIN_Z_INDEX + 10,
                visible: true,
                label: "OSD".to_owned(),
                bounds: SceneRect::full(w, h),
            })
            .expect("attach osd");
        compositor
            .upsert_overlay(OverlayLayer {
                id: "ass".to_owned(),
                kind: OverlayKind::AssSubtitles,
                z_index: OVERLAY_MIN_Z_INDEX,
                visible: true,
                label: "ASS".to_owned(),
                bounds: SceneRect::full(w, h),
            })
            .expect("attach ass");
        compositor
            .upsert_overlay(OverlayLayer {
                id: "wt".to_owned(),
                kind: OverlayKind::WatchTogetherBanner,
                z_index: OVERLAY_MIN_Z_INDEX + 20,
                visible: true,
                label: "Room".to_owned(),
                bounds: SceneRect::full(400, 48),
            })
            .expect("attach watch together");

        let node = compositor
            .upload_frame(VideoFrameTexture {
                frame_id: 1,
                texture_handle: 7,
                width: w,
                height: h,
                pts_seconds: 12.5,
                colorspace: ColorspaceHint::Hdr10Pq,
                flip_y: true,
            })
            .expect("upload frame");
        assert!(!node.uses_child_window);
        assert_eq!(node.z_index, VIDEO_NODE_BASE_Z_INDEX);

        let composited = compositor.composite_frame().expect("composite");
        assert!(!composited.uses_child_window);
        assert_eq!(composited.video_z_index, VIDEO_NODE_BASE_Z_INDEX);
        assert_eq!(
            composited.active_overlay_kinds,
            vec![
                OverlayKind::AssSubtitles,
                OverlayKind::OsdControls,
                OverlayKind::WatchTogetherBanner
            ]
        );
        assert!(
            composited
                .overlay_z_indices
                .iter()
                .all(|&z| z > composited.video_z_index)
        );
        assert_eq!(compositor.composited_frame_count(), 1);
    }

    let wayland_probe =
        probe_compositor_target_from_env("linux", Some("wayland-1"), Some("wayland"));
    assert_eq!(
        wayland_probe.recommended_target.backend_name(),
        "wayland_dmabuf"
    );
    assert!(wayland_probe.zero_airspace_guaranteed);

    let windows_probe = probe_compositor_target_from_env("windows", None, None);
    assert_eq!(
        windows_probe.recommended_target.backend_name(),
        "windows_d3d11"
    );
    assert!(windows_probe.zero_airspace_guaranteed);
}

#[test]
fn mpv_render_contract_enforces_seamless_libmpv_ass_and_hdr_options() {
    let cfg = MpvRenderConfig::default();
    let opts = cfg.to_option_pairs().expect("valid default options");
    assert!(opts.contains(&("vo".to_owned(), "libmpv".to_owned())));
    assert!(opts.contains(&("hwdec".to_owned(), "auto-safe".to_owned())));
    assert!(opts.contains(&("sub-ass".to_owned(), "yes".to_owned())));
    assert!(opts.contains(&("embeddedfonts".to_owned(), "yes".to_owned())));
    assert!(opts.contains(&("target-colorspace-hint".to_owned(), "yes".to_owned())));
    assert!(opts.contains(&("osc".to_owned(), "no".to_owned())));

    // Non-libmpv video outputs are rejected at configuration time.
    let bad_cfg = MpvRenderConfig {
        vo: "gpu".to_owned(),
        ..MpvRenderConfig::default()
    };
    assert!(bad_cfg.to_option_pairs().is_err());

    let mut adapter = MpvRenderAdapter::simulated(cfg).expect("simulated mpv");
    assert_eq!(adapter.get_property_string("vo").expect("vo"), "libmpv");
    assert_eq!(
        adapter.get_property_string("sub-ass").expect("sub-ass"),
        "yes"
    );
    assert_eq!(
        adapter
            .get_property_string("embeddedfonts")
            .expect("embeddedfonts"),
        "yes"
    );
    assert_eq!(
        adapter
            .get_property_string("target-colorspace-hint")
            .expect("hdr"),
        "yes"
    );

    // Child-window `wid` property is strictly forbidden.
    assert!(adapter.set_property_string("wid", "12345").is_err());
    assert!(adapter.set_property_string("vo", "x11").is_err());

    // Runtime probe & fallback loader must never panic in headless environments.
    let probe = probe_libmpv_runtime();
    assert!(!probe.searched_libraries.is_empty());
    let fallback = MpvRenderAdapter::try_load_or_fallback(MpvRenderConfig::default())
        .expect("try_load_or_fallback succeeds");
    assert_eq!(
        fallback.configured_options().get("vo").map(String::as_str),
        Some("libmpv")
    );
}

#[tokio::test]
async fn oidc_pkce_loopback_listener_and_device_code_login_work_end_to_end() {
    let mock = Arc::new(MockDesktopApi::default());
    let router = build_in_memory_router(mock.clone());
    let client = SuyoriClient::in_memory(router).expect("in-memory client");
    let mpv = MpvRenderAdapter::simulated(MpvRenderConfig::default()).expect("mpv");
    let compositor = SceneGraphCompositor::new(CompositorTarget::HeadlessSurface {
        width: 1920,
        height: 1080,
        hdr_enabled: true,
    });
    let mut controller = DesktopAppController::new("desktop-auth-test", client, mpv, compositor);

    // 1. OIDC Authorization Code + PKCE over real 127.0.0.1:0 loopback callback.
    let providers = controller.list_auth_providers().await.expect("providers");
    assert_eq!(providers.len(), 1);
    assert!(providers[0].supports_oidc_pkce);
    assert!(providers[0].supports_device_flow);

    let listener = LoopbackCallbackListener::bind()
        .await
        .expect("bind loopback");
    let addr = listener.local_addr();
    assert!(addr.ip().is_loopback());
    let redirect_uri = listener.redirect_uri();
    assert!(redirect_uri.starts_with("http://127.0.0.1:"));

    let pending = controller
        .begin_oidc_login("identity_oidc", redirect_uri)
        .await
        .expect("begin oidc");
    assert!(pending.authorization_url.contains(pending.pkce.challenge()));

    let expected_state = pending.state.clone();
    let server_task = tokio::spawn(async move {
        listener
            .wait_for_callback(&expected_state, Duration::from_secs(5))
            .await
    });

    let mut browser_sim = TcpStream::connect(addr).await.expect("connect loopback");
    let http_req = format!(
        "GET /callback?code=auth-code-999&state={} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        pending.state
    );
    browser_sim
        .write_all(http_req.as_bytes())
        .await
        .expect("send callback");
    let mut response_buf = String::new();
    browser_sim
        .read_to_string(&mut response_buf)
        .await
        .expect("read response");
    assert!(response_buf.starts_with("HTTP/1.1 200 OK"));

    let callback = server_task
        .await
        .expect("join callback task")
        .expect("valid callback");
    assert_eq!(callback.code, "auth-code-999");

    let user = controller
        .finish_oidc_login(&pending, callback.code, callback.state)
        .await
        .expect("finish oidc");
    assert_eq!(user.username, "sora");
    assert!(controller.session().is_some());

    // 2. RFC 8628 Device Code login (Pending -> Authenticated).
    let dev = controller
        .begin_device_login("identity_oidc")
        .await
        .expect("begin device");
    assert_eq!(dev.user_code, "ABCD-EFGH");

    let first_poll = controller
        .poll_device_login("identity_oidc", &dev.device_code)
        .await
        .expect("poll 1");
    assert!(matches!(first_poll, DeviceLoginPollOutcome::Pending));

    let second_poll = controller
        .poll_device_login("identity_oidc", &dev.device_code)
        .await
        .expect("poll 2");
    assert!(matches!(
        second_poll,
        DeviceLoginPollOutcome::Authenticated { .. }
    ));
    assert_eq!(
        controller.session().expect("session").access_token(),
        "device-access-token"
    );
}

#[tokio::test]
async fn desktop_controller_e2e_shelves_6_status_offline_queue_playback_skip_and_watch_together() {
    let mock = Arc::new(MockDesktopApi::default());
    let router = build_in_memory_router(mock.clone());
    let client = SuyoriClient::in_memory(router).expect("in-memory client");
    let mpv = MpvRenderAdapter::simulated(MpvRenderConfig::default()).expect("mpv");
    let compositor = SceneGraphCompositor::new(CompositorTarget::WaylandDmaBuf {
        display: "wayland-0".to_owned(),
        width: 3840,
        height: 2160,
        hdr_enabled: true,
    });
    let mut controller = DesktopAppController::new("desktop-e2e", client, mpv, compositor);

    // Authenticate via OIDC PKCE.
    let pending = controller
        .begin_oidc_login("identity_oidc", "http://127.0.0.1:43210/callback")
        .await
        .expect("begin login");
    controller
        .finish_oidc_login(&pending, "code-123", pending.state.clone())
        .await
        .expect("finish login");

    // Load profiles (default auto-selected) and switch between them.
    let profiles = controller.load_profiles().await.expect("load profiles");
    assert_eq!(profiles.len(), 2);
    assert_eq!(controller.active_profile_id(), Some("prof-main"));
    controller
        .select_profile("prof-alt")
        .expect("switch to alt profile");
    assert_eq!(controller.active_profile_id(), Some("prof-alt"));
    controller
        .select_profile("prof-main")
        .expect("switch back to main");

    // Load Home / Anime / Shows / Movies server-evaluated shelves.
    let placements = controller
        .load_standard_placements(20)
        .await
        .expect("standard placements");
    assert_eq!(placements.len(), 4);
    assert_eq!(placements["home"][0].shelf_id, "home_continue");
    assert_eq!(placements["anime_home"][0].shelf_id, "anime_airing");
    assert_eq!(placements["shows_home"][0].shelf_id, "shows_next_up");
    assert_eq!(placements["movies_home"][0].shelf_id, "movies_watchlist");

    // Exercise all 6 native watch statuses online.
    let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("valid ts");
    let all_six = [
        OfflineWatchStatus::Watching,
        OfflineWatchStatus::Rewatching,
        OfflineWatchStatus::Paused,
        OfflineWatchStatus::Completed,
        OfflineWatchStatus::PlanToWatch,
        OfflineWatchStatus::Dropped,
    ];
    for (idx, status) in all_six.into_iter().enumerate() {
        let outcome = controller
            .update_library_status(
                format!("media-{idx}"),
                status,
                Some(88),
                Some(1),
                Some("desktop note".to_owned()),
                now,
            )
            .await
            .expect("online library update");
        assert!(matches!(outcome, LibraryUpdateOutcome::SyncedOnline(_)));
    }
    assert_eq!(mock.seen_statuses.lock().expect("statuses").len(), 6);

    // Simulate offline outage -> library update + episode progress coalesce into OfflineProgressQueue,
    // persist to disk, reload, restore network, and flush idempotently!
    mock.fail_library_writes.store(true, Ordering::SeqCst);
    let offline_outcome = controller
        .update_library_status(
            "media-offline",
            OfflineWatchStatus::Paused,
            Some(92),
            None,
            None,
            now,
        )
        .await
        .expect("offline fallback");
    let queued_lib_key = match offline_outcome {
        LibraryUpdateOutcome::QueuedOffline {
            idempotency_key, ..
        } => idempotency_key,
        LibraryUpdateOutcome::SyncedOnline(_) => panic!("expected offline fallback"),
    };
    let queued_ep_key = controller
        .queue_episode_progress(
            EpisodeProgressInput {
                canonical_media_id: "media-offline".to_owned(),
                canonical_episode_id: "ep-01".to_owned(),
                watched: true,
                position_seconds: Some(1380.0),
                duration_seconds: Some(1440.0),
                paused: false,
            },
            now,
        )
        .expect("queue episode progress");
    assert_eq!(controller.offline_queue().len(), 2);

    let tmp = tempdir().expect("tempdir");
    let queue_path = tmp.path().join("offline-queue.json");
    controller
        .save_offline_queue(&queue_path)
        .expect("save queue");
    let restored_count = controller
        .load_offline_queue(&queue_path)
        .expect("load queue");
    assert_eq!(restored_count, 2);

    mock.fail_library_writes.store(false, Ordering::SeqCst);
    let report = controller.flush_offline_queue(now).await;
    assert_eq!(report.acknowledged, 2);
    assert_eq!(report.retried, 0);
    assert!(controller.offline_queue().is_empty());
    {
        let keys = mock.seen_idempotency_keys.lock().expect("keys");
        assert!(keys.contains(&queued_lib_key));
        assert!(keys.contains(&queued_ep_key));
    }

    // Start playback with desktop_libmpv -> Direct Redirect, ASS overlay, HDR10 frame compositing.
    let first_frame = controller
        .start_playback("media-anime-1", Some("ep-01".to_owned()))
        .await
        .expect("start playback");
    assert!(!first_frame.uses_child_window);
    assert_eq!(first_frame.width, 3840);
    assert_eq!(first_frame.height, 2160);
    assert_eq!(first_frame.colorspace, ColorspaceHint::Hdr10Pq);
    assert!(
        first_frame
            .active_overlay_kinds
            .contains(&OverlayKind::AssSubtitles)
    );
    assert!(
        first_frame
            .active_overlay_kinds
            .contains(&OverlayKind::OsdControls)
    );
    assert_eq!(
        controller
            .active_playback()
            .expect("playback")
            .resolved
            .trace
            .as_option()
            .expect("trace")
            .selected_mode,
        EnumValue::from(DeliveryMode::DELIVERY_MODE_DIRECT_REDIRECT)
    );

    // Move into intro segment (85..175s) -> render displays SkipSegmentPrompt overlay -> trigger skip seeks to 175s!
    controller
        .mpv_mut()
        .seek_absolute(95.0)
        .expect("seek into intro");
    let intro_frame = controller.render_video_frame().expect("render intro frame");
    assert!(
        intro_frame
            .active_overlay_kinds
            .contains(&OverlayKind::SkipSegmentPrompt)
    );
    let skipped_intro = controller
        .trigger_active_skip_segment()
        .expect("skip intro")
        .expect("intro trigger present");
    assert_eq!(skipped_intro.label, "Skip Intro");
    assert!((controller.mpv().position_seconds() - 175.0).abs() < 1e-6);

    // Move into outro segment (1320..1410s) -> trigger skip seeks to 1410s and reports watched!
    controller
        .mpv_mut()
        .seek_absolute(1330.0)
        .expect("seek into outro");
    let skipped_outro = controller
        .trigger_active_skip_segment()
        .expect("skip outro")
        .expect("outro trigger present");
    assert_eq!(skipped_outro.label, "Skip Outro");
    assert!((controller.mpv().position_seconds() - 1410.0).abs() < 1e-6);
    assert!(
        controller
            .report_current_progress(1440.0)
            .await
            .expect("report progress")
    );

    // Watch Together clock sync:
    // 1. Create room (position=300s at anchor=now, playing=true). Local is at 1410s -> HardSeek to 300s.
    let create_decision = controller
        .create_watch_together_room("media-anime-1", Some("ep-01".to_owned()), now)
        .await
        .expect("create watch together");
    assert!(matches!(
        create_decision.action,
        SyncAction::HardSeek {
            target_position_seconds,
            play: true,
            ..
        } if (target_position_seconds - 300.0).abs() < 1e-6
    ));
    assert!((controller.mpv().position_seconds() - 300.0).abs() < 1e-6);
    assert!(controller.mpv().is_playing());

    // 2. Moderate drift (+0.8s behind room) -> RateNudge speeds up mpv smoothly.
    controller
        .mpv_mut()
        .seek_absolute(309.2)
        .expect("local slightly behind");
    let nudge_room = controller.active_room().expect("room").clone();
    let nudge_decision = controller
        .apply_watch_together_room_state(nudge_room, now + time::Duration::seconds(10))
        .expect("apply rate nudge");
    assert!(matches!(
        nudge_decision.action,
        SyncAction::RateNudge { .. }
    ));
    assert!(controller.mpv().playback_rate() > 1.0);

    // 3. Host pauses room -> SyncAction::Pause pauses mpv and seeks accurately.
    let pause_decision = controller
        .sync_watch_together_room(false, 315.0, 1.0, now + time::Duration::seconds(10))
        .await
        .expect("pause room");
    assert!(matches!(pause_decision.action, SyncAction::Pause { .. }));
    assert!(controller.mpv().is_paused());

    // 4. Host resumes room while local is paused -> SyncAction::Play unpauses mpv.
    let play_decision = controller
        .sync_watch_together_room(true, 315.0, 1.0, now + time::Duration::seconds(10))
        .await
        .expect("resume room");
    assert!(matches!(play_decision.action, SyncAction::Play { .. }));
    assert!(controller.mpv().is_playing());

    // Confirm Watch Together banner composites above video, then leaves cleanly.
    let wt_frame = controller
        .render_video_frame()
        .expect("render with wt banner");
    assert!(
        wt_frame
            .active_overlay_kinds
            .contains(&OverlayKind::WatchTogetherBanner)
    );
    controller
        .leave_watch_together_room()
        .await
        .expect("leave room");
    assert!(controller.active_room().is_none());

    // Confirm bearer auth propagated across authenticated RPCs.
    assert!(
        mock.seen_auth_headers
            .lock()
            .expect("headers")
            .iter()
            .all(|h| h.as_deref() == Some("Bearer desktop-access-token"))
    );
}

#[tokio::test]
async fn loopback_callback_rejects_mismatched_csrf_state() {
    let listener = LoopbackCallbackListener::bind()
        .await
        .expect("bind loopback");
    let addr = listener.local_addr();
    let server_task = tokio::spawn(async move {
        listener
            .wait_for_callback("expected-state-token", Duration::from_secs(5))
            .await
    });

    let mut client = TcpStream::connect(addr).await.expect("connect");
    client
        .write_all(
            b"GET /callback?code=abc&state=tampered-state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        )
        .await
        .expect("write req");
    let mut resp = String::new();
    client.read_to_string(&mut resp).await.expect("read resp");
    assert!(resp.starts_with("HTTP/1.1 400 Bad Request"));

    let result = server_task.await.expect("join");
    assert!(result.is_err());
}

#[test]
fn compositor_rejects_invalid_frames_and_unloaded_composite() {
    let mut compositor = SceneGraphCompositor::new(CompositorTarget::WgpuTexture {
        adapter_label: "Test GPU".to_owned(),
        width: 1920,
        height: 1080,
        hdr_enabled: true,
    });
    assert!(compositor.composite_frame().is_err());
    assert!(
        compositor
            .upload_frame(VideoFrameTexture {
                frame_id: 1,
                texture_handle: 1,
                width: 0,
                height: 1080,
                pts_seconds: 0.0,
                colorspace: ColorspaceHint::SdrBt709,
                flip_y: false,
            })
            .is_err()
    );
    assert!(
        compositor
            .upload_frame(VideoFrameTexture {
                frame_id: 2,
                texture_handle: 1,
                width: 1920,
                height: 1080,
                pts_seconds: -1.0,
                colorspace: ColorspaceHint::SdrBt709,
                flip_y: false,
            })
            .is_err()
    );
}
