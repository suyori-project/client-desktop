#![forbid(unsafe_code)]
use super::*;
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
