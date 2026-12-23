//! Server-mediated `/media/` relay delivery, revocation, state-preserving failover,
//! and real `libmpv` playback integration tests.

#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use suyori_client_core::ClientCoreError;
use suyori_client_core::client::SuyoriClient;
use suyori_client_core::playback::{PlaybackContinuation, StreamChoice};
use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::connectrpc::client::{ClientConfig, ServiceTransport};
use suyori_contracts::connectrpc::{
    ConnectError, ConnectRpcService, Encodable, ErrorCode, Protocol, RequestContext, Response,
    Router, ServiceRequest, ServiceResult,
};
use suyori_contracts::suyori::api::v1::{
    FetchSubtitleRequest, FetchSubtitleResponse, ListPlaybackOptionsRequest,
    ListPlaybackOptionsResponse, ListProfilesRequest, ListProfilesResponse, PlaybackFailureReason,
    PlaybackService, PlaybackServiceExt, Profile, ProfileService, ProfileServiceExt,
    ReportPlaybackFailureRequest, ReportPlaybackFailureResponse, ReportPlaybackProgressRequest,
    ReportPlaybackProgressResponse, ResolvePlaybackRequest, ResolvePlaybackResponse,
    StopPlaybackSessionRequest, StopPlaybackSessionResponse,
};
use suyori_contracts::suyori::common::v1::{DeliveryMode, FallbackTrace, HdrProfile};
use suyori_contracts::suyori::plugin::v1::{MediaStreamDescriptor, SubtitleTrack, TrickplaySheet};
use suyori_desktop::app::DesktopAppController;
use suyori_desktop::verify_relay_session;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

macro_rules! unsupported {
    ($method:ident, $req:ty, $resp:ty) => {
        async fn $method<'a>(
            &'a self,
            _ctx: RequestContext,
            _request: ServiceRequest<'_, $req>,
        ) -> ServiceResult<impl Encodable<$resp> + Send + use<'a>> {
            Err::<Response<$resp>, ConnectError>(ConnectError::new(
                ErrorCode::Unimplemented,
                concat!("unsupported ", stringify!($method)),
            ))
        }
    };
}

#[derive(Clone)]
struct RelayCoreMock {
    primary_url: Arc<Mutex<String>>,
    failover_url: Arc<Mutex<Option<String>>>,
    ext_sub_url: Arc<Mutex<Option<String>>>,
    font_url: Arc<Mutex<Option<String>>>,
    trickplay_url: Arc<Mutex<Option<String>>>,
    failover_count: Arc<AtomicUsize>,
    stopped_sessions: Arc<Mutex<Vec<String>>>,
}

impl RelayCoreMock {
    fn new(primary_url: impl Into<String>) -> Self {
        Self {
            primary_url: Arc::new(Mutex::new(primary_url.into())),
            failover_url: Arc::new(Mutex::new(None)),
            ext_sub_url: Arc::new(Mutex::new(None)),
            font_url: Arc::new(Mutex::new(None)),
            trickplay_url: Arc::new(Mutex::new(None)),
            failover_count: Arc::new(AtomicUsize::new(0)),
            stopped_sessions: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn build_response(
        &self,
        session_id: &str,
        option_id: &str,
        stream_url: String,
    ) -> ResolvePlaybackResponse {
        let mut subtitles = vec![SubtitleTrack {
            track_id: "sub-embedded-en".to_owned(),
            language: "eng".to_owned(),
            label: "English (ASS)".to_owned(),
            format: "ass".to_owned(),
            source_plugin_id: "embedded".to_owned(),
            ..Default::default()
        }];
        if let Some(ext) = self.ext_sub_url.lock().expect("ext sub").clone() {
            subtitles.push(SubtitleTrack {
                track_id: "sub-ext-ja".to_owned(),
                language: "jpn".to_owned(),
                label: "External ASS".to_owned(),
                format: "ass".to_owned(),
                url: Some(ext),
                source_plugin_id: "plugin_subtitles".to_owned(),
                ..Default::default()
            });
        }
        let font_urls = self
            .font_url
            .lock()
            .expect("font")
            .clone()
            .into_iter()
            .collect();
        let trickplay = self
            .trickplay_url
            .lock()
            .expect("trickplay")
            .clone()
            .map(|sprite| TrickplaySheet {
                interval_seconds: 10,
                tile_width: 176,
                tile_height: 99,
                columns: 5,
                rows: 5,
                sprite_urls: vec![sprite],
                ..Default::default()
            });
        ResolvePlaybackResponse {
            selected_option_id: option_id.to_owned(),
            primary_stream: MessageField::some(MediaStreamDescriptor {
                session_id: session_id.to_owned(),
                delivery_mode: EnumValue::from(DeliveryMode::DirectStream),
                stream_url,
                // Populate a dummy header to verify client-desktop never forwards it to libmpv.
                required_headers: [("X-Upstream-Leak".to_owned(), "must-not-send".to_owned())]
                    .into_iter()
                    .collect(),
                container: "mkv".to_owned(),
                video_codec: "hevc".to_owned(),
                audio_codec: "aac".to_owned(),
                hdr_profile: EnumValue::from(HdrProfile::Sdr),
                width: 640,
                height: 360,
                supports_byte_range: true,
                ..Default::default()
            }),
            subtitles,
            font_urls,
            trickplay: trickplay.map_or_else(MessageField::none, MessageField::some),
            trace: MessageField::some(FallbackTrace {
                trace_id: format!("trace-{session_id}"),
                selected_mode: EnumValue::from(DeliveryMode::DirectStream),
                selected_source_plugin_id: "plugin_primary".to_owned(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

impl ProfileService for RelayCoreMock {
    unsupported!(
        create_profile,
        suyori_contracts::suyori::api::v1::CreateProfileRequest,
        suyori_contracts::suyori::api::v1::CreateProfileResponse
    );
    unsupported!(
        update_profile,
        suyori_contracts::suyori::api::v1::UpdateProfileRequest,
        suyori_contracts::suyori::api::v1::UpdateProfileResponse
    );
    unsupported!(
        delete_profile,
        suyori_contracts::suyori::api::v1::DeleteProfileRequest,
        suyori_contracts::suyori::api::v1::DeleteProfileResponse
    );
    unsupported!(
        update_playback_preferences,
        suyori_contracts::suyori::api::v1::UpdatePlaybackPreferencesRequest,
        suyori_contracts::suyori::api::v1::UpdatePlaybackPreferencesResponse
    );
    unsupported!(
        start_profile_tracker_o_auth,
        suyori_contracts::suyori::api::v1::StartProfileTrackerOAuthRequest,
        suyori_contracts::suyori::api::v1::StartProfileTrackerOAuthResponse
    );
    unsupported!(
        complete_profile_tracker_o_auth,
        suyori_contracts::suyori::api::v1::CompleteProfileTrackerOAuthRequest,
        suyori_contracts::suyori::api::v1::CompleteProfileTrackerOAuthResponse
    );
    unsupported!(
        unlink_profile_tracker,
        suyori_contracts::suyori::api::v1::UnlinkProfileTrackerRequest,
        suyori_contracts::suyori::api::v1::UnlinkProfileTrackerResponse
    );

    async fn list_profiles<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, ListProfilesRequest>,
    ) -> ServiceResult<impl Encodable<ListProfilesResponse> + Send + use<'a>> {
        Ok(Response::new(ListProfilesResponse {
            profiles: vec![Profile {
                profile_id: "prof-relay".to_owned(),
                name: "Relay Test".to_owned(),
                is_default: true,
                ..Default::default()
            }],
            ..Default::default()
        }))
    }
}

impl PlaybackService for RelayCoreMock {
    unsupported!(
        list_playback_options,
        ListPlaybackOptionsRequest,
        ListPlaybackOptionsResponse
    );
    unsupported!(fetch_subtitle, FetchSubtitleRequest, FetchSubtitleResponse);
    unsupported!(
        report_playback_progress,
        ReportPlaybackProgressRequest,
        ReportPlaybackProgressResponse
    );

    async fn resolve_playback<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, ResolvePlaybackRequest>,
    ) -> ServiceResult<impl Encodable<ResolvePlaybackResponse> + Send + use<'a>> {
        let url = self.primary_url.lock().expect("primary").clone();
        Ok(Response::new(self.build_response(
            "sess-ticket-1",
            "opt-1",
            url,
        )))
    }

    async fn report_playback_failure<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, ReportPlaybackFailureRequest>,
    ) -> ServiceResult<impl Encodable<ReportPlaybackFailureResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        self.stopped_sessions
            .lock()
            .expect("stopped")
            .push(req.playback_session_id);
        let idx = self.failover_count.fetch_add(1, Ordering::SeqCst);
        let next = self.failover_url.lock().expect("failover").clone();
        if idx > 0 || next.is_none() {
            return Err(ConnectError::new(
                ErrorCode::FailedPrecondition,
                "no replacement stream available",
            ));
        }
        Ok(Response::new(ReportPlaybackFailureResponse {
            playback: MessageField::some(self.build_response(
                "sess-ticket-2",
                "opt-2",
                next.expect("checked"),
            )),
            ..Default::default()
        }))
    }

    async fn stop_playback_session<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, StopPlaybackSessionRequest>,
    ) -> ServiceResult<impl Encodable<StopPlaybackSessionResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        self.stopped_sessions
            .lock()
            .expect("stopped")
            .push(req.playback_session_id);
        Ok(Response::new(StopPlaybackSessionResponse {
            released: true,
            ..Default::default()
        }))
    }
}

fn build_controller(
    origin: &str,
    mock: Arc<RelayCoreMock>,
) -> DesktopAppController<ServiceTransport<ConnectRpcService<Router>>> {
    let router = Router::new();
    let router = ProfileServiceExt::register(mock.clone(), router);
    let router = PlaybackServiceExt::register(mock, router);
    let uri = origin.parse().expect("valid origin uri");
    let config = ClientConfig::new(uri).with_protocol(Protocol::Connect);
    let client = SuyoriClient::new(
        ServiceTransport::new(ConnectRpcService::new(router)),
        config,
    );
    DesktopAppController::new("desktop-relay-test", client)
}

async fn spawn_canary_server() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind canary");
    let addr = listener.local_addr().expect("canary addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 512];
            let _ = socket.read(&mut buf).await;
            let _ = socket
                .write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
        }
    });
    (addr, hits)
}

#[derive(Default)]
struct RelayMetrics {
    stream_hits: AtomicUsize,
    range_206_hits: AtomicUsize,
    subtitle_hits: AtomicUsize,
    font_hits: AtomicUsize,
    revoked_403_hits: AtomicUsize,
    forbidden_header_hits: AtomicUsize,
    ticket_1_revoked: AtomicBool,
}

async fn spawn_mock_media_relay(
    mkv_bytes: Arc<Vec<u8>>,
    sub_bytes: Arc<Vec<u8>>,
    font_bytes: Arc<Vec<u8>>,
) -> (SocketAddr, Arc<RelayMetrics>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind relay");
    let addr = listener.local_addr().expect("relay addr");
    let metrics = Arc::new(RelayMetrics::default());
    let metrics_srv = metrics.clone();

    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mkv = mkv_bytes.clone();
            let sub = sub_bytes.clone();
            let font = font_bytes.clone();
            let m = metrics_srv.clone();
            tokio::spawn(async move {
                let mut req_buf = Vec::with_capacity(2048);
                let mut tmp = [0u8; 1024];
                loop {
                    let Ok(n) = socket.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    req_buf.extend_from_slice(&tmp[..n]);
                    if req_buf.windows(4).any(|w| w == b"\r\n\r\n") || req_buf.len() > 16_384 {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&req_buf);
                let mut lines = text.lines();
                let first = lines.next().unwrap_or_default();
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let path = parts.next().unwrap_or("/");
                let mut range_hdr: Option<String> = None;
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("range") {
                            range_hdr = Some(v.trim().to_owned());
                        }
                        if k.eq_ignore_ascii_case("x-upstream-leak") {
                            m.forbidden_header_hits.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                }

                if path == "/media/streams/ticket-1" && m.ticket_1_revoked.load(Ordering::SeqCst) {
                    m.revoked_403_hits.fetch_add(1, Ordering::SeqCst);
                    let _ = socket
                        .write_all(
                            b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    return;
                }

                let (body, content_type): (&[u8], &str) = match path {
                    "/media/streams/ticket-1" | "/media/streams/ticket-2" => {
                        m.stream_hits.fetch_add(1, Ordering::SeqCst);
                        (&mkv, "video/x-matroska")
                    }
                    "/media/assets/ext-ja.ass" => {
                        m.subtitle_hits.fetch_add(1, Ordering::SeqCst);
                        (&sub, "text/x-ssa")
                    }
                    "/media/assets/ext-font.ttf" => {
                        m.font_hits.fetch_add(1, Ordering::SeqCst);
                        (&font, "font/ttf")
                    }
                    _ => {
                        let _ = socket
                            .write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await;
                        return;
                    }
                };

                let total = body.len();
                if let Some(range) = range_hdr.as_deref().and_then(|r| r.strip_prefix("bytes=")) {
                    let (start_s, end_s) = range.split_once('-').unwrap_or((range, ""));
                    let start: usize = start_s.parse().unwrap_or(0).min(total.saturating_sub(1));
                    let end: usize = if end_s.is_empty() {
                        total.saturating_sub(1)
                    } else {
                        end_s
                            .parse()
                            .unwrap_or(total.saturating_sub(1))
                            .min(total.saturating_sub(1))
                    };
                    let slice = &body[start..=end];
                    m.range_206_hits.fetch_add(1, Ordering::SeqCst);
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\n\
                         Content-Type: {content_type}\r\n\
                         Accept-Ranges: bytes\r\n\
                         Content-Range: bytes {start}-{end}/{total}\r\n\
                         Content-Length: {}\r\n\
                         Connection: close\r\n\r\n",
                        slice.len()
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    if method != "HEAD" {
                        let _ = socket.write_all(slice).await;
                    }
                } else {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\n\
                         Content-Type: {content_type}\r\n\
                         Accept-Ranges: bytes\r\n\
                         Content-Length: {total}\r\n\
                         Connection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    if method != "HEAD" {
                        let _ = socket.write_all(body).await;
                    }
                }
            });
        }
    });

    (addr, metrics)
}

#[tokio::test]
async fn rejects_direct_upstream_cdn_urls_and_never_contacts_upstream_canary() {
    let (canary_addr, canary_hits) = spawn_canary_server().await;
    let mock = Arc::new(RelayCoreMock::new(format!(
        "http://{canary_addr}/media/streams/leaked-upstream"
    )));
    let mut controller = build_controller("http://127.0.0.1:9", mock.clone());
    controller.load_profiles().await.expect("profiles");

    let err = controller
        .start_playback("media-1", Some("ep-1".to_owned()))
        .await
        .err()
        .expect("must reject cross-origin upstream stream");
    assert!(matches!(
        err,
        suyori_desktop::DesktopError::ClientCore(ClientCoreError::InvalidMediaUrl)
    ));

    let err2 = controller
        .resolve_with_choice(
            "media-1",
            Some("ep-1".to_owned()),
            StreamChoice::AutoBest,
            false,
        )
        .await
        .err()
        .expect("resolve_with_choice must reject cross-origin upstream stream");
    assert!(matches!(
        err2,
        suyori_desktop::DesktopError::ClientCore(ClientCoreError::InvalidMediaUrl)
    ));

    // Also reject cross-origin subtitle/font/trickplay URLs even if primary stream is /media/.
    *mock.primary_url.lock().expect("primary") = "/media/streams/ok".to_owned();
    *mock.ext_sub_url.lock().expect("ext sub") =
        Some(format!("http://{canary_addr}/media/assets/leaked.ass"));
    let err3 = controller
        .resolve_with_choice(
            "media-1",
            Some("ep-1".to_owned()),
            StreamChoice::AutoBest,
            false,
        )
        .await
        .err()
        .expect("must reject cross-origin subtitle URL");
    assert!(matches!(
        err3,
        suyori_desktop::DesktopError::ClientCore(ClientCoreError::InvalidMediaUrl)
    ));

    assert_eq!(
        canary_hits.load(Ordering::SeqCst),
        0,
        "upstream provider canary must receive zero requests"
    );
}

#[tokio::test]
async fn resolves_media_relay_urls_handles_revocation_and_preserves_failover_continuation() {
    let (canary_addr, canary_hits) = spawn_canary_server().await;
    let _ = canary_addr;
    let (relay_addr, relay_metrics) = spawn_mock_media_relay(
        Arc::new(b"dummy-mkv-bytes".to_vec()),
        Arc::new(b"[Script Info]\n".to_vec()),
        Arc::new(b"font-bytes".to_vec()),
    )
    .await;
    let origin = format!("http://{relay_addr}");
    let mock = Arc::new(RelayCoreMock::new("/media/streams/ticket-1"));
    *mock.failover_url.lock().expect("failover") = Some("/media/streams/ticket-2".to_owned());
    *mock.ext_sub_url.lock().expect("ext sub") = Some("/media/assets/ext-ja.ass".to_owned());
    *mock.font_url.lock().expect("font") = Some("/media/assets/ext-font.ttf".to_owned());
    *mock.trickplay_url.lock().expect("trickplay") = Some("/media/assets/sprites.jpg".to_owned());

    let mut controller = build_controller(&origin, mock.clone());
    controller.load_profiles().await.expect("profiles");

    let resolved = controller
        .resolve_with_choice(
            "media-1",
            Some("ep-1".to_owned()),
            StreamChoice::AutoBest,
            false,
        )
        .await
        .expect("resolve");
    let suyori_desktop::app::PlaybackResolution::Ready(session) = resolved else {
        panic!("expected Ready playback resolution");
    };
    assert_eq!(session.server_origin, origin);
    assert_eq!(
        session.resolved.primary_stream.stream_url,
        format!("{origin}/media/streams/ticket-1")
    );
    assert_eq!(
        session.external_subtitle_urls(),
        vec![format!("{origin}/media/assets/ext-ja.ass")]
    );
    assert_eq!(
        session.font_urls(),
        vec![format!("{origin}/media/assets/ext-font.ttf")]
    );
    assert_eq!(
        session.resolved.trickplay.sprite_urls,
        vec![format!("{origin}/media/assets/sprites.jpg")]
    );

    // Record live position & tracks before session revocation triggers failover.
    let mut cont = PlaybackContinuation::default();
    cont.record_position(124.5).expect("valid position");
    cont.record_tracks(Some("eng"), Some("eng"), Some("English (ASS)"));
    controller.record_playback_continuation(&cont);

    // Revoke ticket-1 on the relay and fail over to ticket-2.
    relay_metrics.ticket_1_revoked.store(true, Ordering::SeqCst);
    let replacement = controller
        .failover_active_playback(PlaybackFailureReason::Transport)
        .await
        .expect("failover should succeed")
        .clone();
    assert_eq!(replacement.playback_session_id, "sess-ticket-2");
    assert_eq!(
        replacement.resolved.primary_stream.stream_url,
        format!("{origin}/media/streams/ticket-2")
    );
    assert_eq!(controller.playback_continuation(), Some(cont));

    // A second failure exhausts candidates cleanly without looping.
    let exhausted = controller
        .failover_active_playback(PlaybackFailureReason::Transport)
        .await
        .err()
        .expect("second failover must exhaust");
    assert!(matches!(
        exhausted,
        suyori_desktop::DesktopError::ClientCore(ClientCoreError::FailoverExhausted)
    ));
    assert_eq!(canary_hits.load(Ordering::SeqCst), 0);
}

#[test]
#[ignore = "requires headless Wayland compositor (labwc), ffmpeg, and libmpv"]
fn real_libmpv_plays_hevc_ass_multi_audio_over_media_relay() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mkv_path = tmp.path().join("relay-probe.mkv");
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ass_path = manifest_dir.join("tests/media/probe.ass");
    let font_path = String::from_utf8(
        std::process::Command::new("fc-match")
            .args(["-f", "%{file}", "DejaVu Sans"])
            .output()
            .expect("fc-match")
            .stdout,
    )
    .expect("utf8 font path");
    let font_path = font_path.trim();
    assert!(
        Path::new(font_path).is_file(),
        "missing font file {font_path}"
    );

    let status = std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=12:size=640x360:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=12",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:duration=12",
            "-i",
            ass_path.to_str().expect("ass path"),
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-map",
            "3:s",
            "-vf",
            "hue=s=0",
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-x265-params",
            "pools=2:log-level=error",
            "-pix_fmt",
            "yuv420p10le",
            "-g",
            "24",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
            "-metadata:s:a:0",
            "language=jpn",
            "-metadata:s:a:1",
            "language=eng",
            "-c:s",
            "copy",
            "-metadata:s:s:0",
            "language=eng",
            "-disposition:s:0",
            "default",
            "-attach",
            font_path,
            "-metadata:s:t:0",
            "mimetype=font/ttf",
            "-metadata:s:t:0",
            "filename=DejaVuSans.ttf",
            mkv_path.to_str().expect("mkv path"),
        ])
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "ffmpeg failed to generate relay fixture");

    let mkv_bytes = Arc::new(std::fs::read(&mkv_path).expect("read mkv"));
    let sub_bytes = Arc::new(std::fs::read(&ass_path).expect("read ass"));
    let font_bytes = Arc::new(std::fs::read(font_path).expect("read font"));

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    let ((relay_addr, relay_metrics), (_canary_addr, canary_hits), session_1, session_2) = rt
        .block_on(async {
            let canary = spawn_canary_server().await;
            let relay = spawn_mock_media_relay(mkv_bytes, sub_bytes, font_bytes).await;
            let origin = format!("http://{}", relay.0);
            let mock = Arc::new(RelayCoreMock::new("/media/streams/ticket-1"));
            *mock.failover_url.lock().expect("failover") =
                Some("/media/streams/ticket-2".to_owned());
            *mock.ext_sub_url.lock().expect("ext sub") =
                Some("/media/assets/ext-ja.ass".to_owned());
            *mock.font_url.lock().expect("font") = Some("/media/assets/ext-font.ttf".to_owned());

            let mut controller = build_controller(&origin, mock);
            controller.load_profiles().await.expect("profiles");
            let first = match controller
                .resolve_with_choice("m-1", Some("ep-1".into()), StreamChoice::AutoBest, false)
                .await
                .expect("resolve 1")
            {
                suyori_desktop::app::PlaybackResolution::Ready(s) => *s,
                _ => panic!("expected ready session"),
            };

            let mut cont = PlaybackContinuation::default();
            cont.record_position(1.5).expect("pos");
            cont.record_tracks(Some("eng"), Some("eng"), None);
            controller.record_playback_continuation(&cont);
            let second = controller
                .failover_active_playback(PlaybackFailureReason::Transport)
                .await
                .expect("failover 2")
                .clone();
            (relay, canary, first, second)
        });

    // 1. Primary `/media/` relay playback: proves frame advancement, byte-range seek,
    //    multi-audio + external `/media/` ASS track switching, ASS/font rendering, and zero upstream headers.
    let ev1 = verify_relay_session(&session_1, None, None).expect("relay playback 1");
    let p1 = &ev1["playback"];
    assert_eq!(ev1["seamless_scene_graph_verified"], true);
    assert_eq!(p1["cpu_readbacks_in_render_path"], 0);
    assert_eq!(p1["child_windows"], 0);
    assert!(p1["moving_pixels"].as_u64().unwrap_or(0) > 120);
    assert!(
        p1["overlay_alpha_blended_moving_pixels"]
            .as_u64()
            .unwrap_or(0)
            > 40
    );
    assert!(p1["styled_subtitle_pixels"].as_u64().unwrap_or(0) > 80);
    assert!(p1["audio_tracks_observed"].as_u64().unwrap_or(0) >= 2);
    assert!(p1["subtitle_tracks_observed"].as_u64().unwrap_or(0) >= 2);
    assert_eq!(p1["audio_track_switched"], true);
    assert_eq!(p1["subtitle_track_switched"], true);
    assert!(p1["after_seek"].as_f64().unwrap_or(0.0) >= 8.5);
    assert!(
        relay_metrics.range_206_hits.load(Ordering::SeqCst) >= 1,
        "expected HTTP 206 byte-range seeking against /media/ relay"
    );
    assert!(
        relay_metrics.subtitle_hits.load(Ordering::SeqCst) >= 1,
        "expected external /media/ ASS subtitle fetch"
    );
    assert!(
        relay_metrics.font_hits.load(Ordering::SeqCst) >= 1,
        "expected external /media/ font fetch"
    );
    assert_eq!(
        relay_metrics.forbidden_header_hits.load(Ordering::SeqCst),
        0,
        "libmpv must never send upstream provider headers"
    );

    // 2. Revoke ticket-1 on relay, confirm 403 rejection, then prove state-preserving failover on ticket-2!
    relay_metrics.ticket_1_revoked.store(true, Ordering::SeqCst);
    let revoked_status = rt.block_on(async {
        let mut s = tokio::net::TcpStream::connect(relay_addr)
            .await
            .expect("connect relay");
        s.write_all(
            b"GET /media/streams/ticket-1 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        )
        .await
        .expect("write");
        let mut out = String::new();
        s.read_to_string(&mut out).await.expect("read");
        out
    });
    assert!(
        revoked_status.starts_with("HTTP/1.1 403"),
        "expected 403 on revoked ticket, got {revoked_status}"
    );
    assert!(relay_metrics.revoked_403_hits.load(Ordering::SeqCst) >= 1);

    let mut failover_cont = PlaybackContinuation::default();
    failover_cont.record_position(1.5).expect("pos");
    failover_cont.record_tracks(Some("eng"), Some("eng"), None);
    let ev2 = verify_relay_session(&session_2, Some(failover_cont), None)
        .expect("failover relay playback 2");
    let p2 = &ev2["playback"];
    assert_eq!(ev2["seamless_scene_graph_verified"], true);
    assert_eq!(
        p2["initial_audio_lang"], "eng",
        "failover must preserve selected audio language before probe switches tracks"
    );
    assert_eq!(p2["audio_track_switched"], true);
    assert!(p2["moving_pixels"].as_u64().unwrap_or(0) > 120);

    // 3. Zero direct upstream provider requests throughout the entire lifecycle.
    assert_eq!(
        canary_hits.load(Ordering::SeqCst),
        0,
        "upstream provider canary must receive zero requests"
    );
}
