#![forbid(unsafe_code)]

mod fixture;

use fixture::{MockDesktopApi, build_in_memory_router};
use std::sync::{Arc, atomic::Ordering};
use std::time::Duration;
use suyori_contracts::suyori::common::v1::DeliveryMode;
use suyori_desktop::app::PlaybackProgress;

use suyori_client_core::client::SuyoriClient;
use suyori_client_core::offline_queue::OfflineWatchStatus;
use suyori_client_core::watch_together::SyncAction;
use suyori_desktop::app::{
    DesktopAppController, DeviceLoginPollOutcome, EpisodeProgressInput, LibraryUpdateOutcome,
    LoopbackCallbackListener,
};
use tempfile::tempdir;
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[tokio::test]
async fn oidc_pkce_loopback_listener_and_device_code_login_work_end_to_end() {
    let mock = Arc::new(MockDesktopApi::default());
    let router = build_in_memory_router(mock.clone());
    let client = SuyoriClient::in_memory(router).expect("in-memory client");
    let mut controller = DesktopAppController::new("desktop-auth-test", client);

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
async fn controller_preserves_profiles_queue_playback_and_room_state() {
    let mock = Arc::new(MockDesktopApi::default());
    let router = build_in_memory_router(mock.clone());
    let client = SuyoriClient::in_memory(router).expect("in-memory client");
    let mut controller = DesktopAppController::new("desktop-e2e", client);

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

    let session = controller
        .start_playback("media-anime-1", Some("ep-01".to_owned()))
        .await
        .expect("resolve playback");
    assert_eq!(session.playback_session_id, "stream-sess-1");
    assert_eq!(
        session.resolved.trace.selected_mode.as_known(),
        Some(DeliveryMode::DirectStream)
    );
    assert_eq!(
        session.resolved.primary_stream.stream_url,
        "http://localhost/media/streams/ticket-ep01"
    );
    assert_eq!(
        session.resolved.subtitles[0].url.as_deref(),
        Some("http://localhost/media/assets/sub-ass-en.ass")
    );
    assert_eq!(
        session.resolved.font_urls,
        vec!["http://localhost/media/assets/default-font.ttf"]
    );
    assert_eq!(session.resolved.subtitles[0].format, "ass");
    let intro = session.active_skip_segment(95.).expect("intro");
    assert_eq!(intro.label, "Skip Intro");
    assert_eq!(intro.end_seconds, 175.);
    assert!(session.active_skip_segment(175.).is_none());
    let outro = session.active_skip_segment(1330.).expect("outro");
    assert_eq!(outro.label, "Skip Outro");
    assert_eq!(outro.end_seconds, 1410.);

    assert!(controller.select_profile("prof-alt").is_err());
    assert_eq!(controller.active_profile_id(), Some("prof-main"));

    let sample = |position_seconds, paused| PlaybackProgress {
        position_seconds,
        duration_seconds: 1440.,
        paused,
    };
    assert!(
        controller
            .report_current_progress(sample(1410., false))
            .await
            .expect("report progress")
    );
    let decision = controller
        .create_watch_together_room(
            "media-anime-1",
            Some("ep-01".into()),
            sample(1410., false),
            now,
        )
        .await
        .expect("create room");
    assert!(
        matches!(decision.action, SyncAction::HardSeek { target_position_seconds, play: true, .. }
        if (target_position_seconds - 300.).abs() < 1e-6)
    );
    let later = now + time::Duration::seconds(10);
    let nudge = controller
        .apply_watch_together_room_state(
            controller.active_room().expect("room").clone(),
            sample(309.2, false),
            later,
        )
        .expect("room state");
    assert!(matches!(nudge.action, SyncAction::RateNudge { target_rate, .. } if target_rate > 1.));
    let pause = controller
        .sync_watch_together_room(false, 315., 1., sample(315., false), later)
        .await
        .expect("pause");
    assert!(matches!(pause.action, SyncAction::Pause { .. }));
    let play = controller
        .sync_watch_together_room(true, 315., 1., sample(315., true), later)
        .await
        .expect("play");
    assert!(matches!(play.action, SyncAction::Play { .. }));
    controller
        .leave_watch_together_room()
        .await
        .expect("leave room");
    assert!(controller.active_room().is_none());

    assert!(
        controller
            .stop_playback()
            .await
            .expect("release server session")
    );
    assert!(!controller.stop_playback().await.expect("no repeated stop"));
    assert!(controller.active_playback().is_none());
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
