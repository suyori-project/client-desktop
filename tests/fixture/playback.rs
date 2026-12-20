#![forbid(unsafe_code)]
use super::*;
use suyori_contracts::suyori::api::v1::{StopPlaybackSessionRequest, StopPlaybackSessionResponse};
impl PlaybackService for MockDesktopApi {
    unsupported_rpc!(
        list_playback_options,
        ListPlaybackOptionsRequest,
        ListPlaybackOptionsResponse
    );
    unsupported_rpc!(
        report_playback_failure,
        ReportPlaybackFailureRequest,
        ReportPlaybackFailureResponse
    );
    unsupported_rpc!(fetch_subtitle, FetchSubtitleRequest, FetchSubtitleResponse);

    async fn stop_playback_session<'a>(
        &'a self,
        ctx: RequestContext,
        request: ServiceRequest<'_, StopPlaybackSessionRequest>,
    ) -> ServiceResult<impl Encodable<StopPlaybackSessionResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        let request = request.to_owned_message();
        assert_eq!(request.profile_id, "prof-main");
        assert_eq!(request.playback_session_id, "stream-sess-1");
        Ok(Response::new(StopPlaybackSessionResponse {
            released: true,
            ..Default::default()
        }))
    }

    async fn resolve_playback<'a>(
        &'a self,
        ctx: RequestContext,
        request: ServiceRequest<'_, ResolvePlaybackRequest>,
    ) -> ServiceResult<impl Encodable<ResolvePlaybackResponse> + Send + use<'a>> {
        self.record_auth(&ctx);
        let req = request.to_owned_message();
        assert!(!req.acquire_uncached);
        assert!(!req.bypass_discovery_cache);
        assert!(req.acquisition_session_id.is_none());
        assert!(req.exclude_option_ids.is_empty());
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
