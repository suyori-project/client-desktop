#![forbid(unsafe_code)]
use super::*;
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
    unsupported_rpc!(
        get_airing_schedule,
        GetAiringScheduleRequest,
        GetAiringScheduleResponse
    );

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
