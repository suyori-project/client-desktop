//! Unit tests for `AccountWorker`, bounded graceful shutdown, OIDC persistence,
//! and desktop capability advertisement.

#![cfg(test)]
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use suyori_client_core::client::SuyoriClient;
use suyori_client_core::native::{NativeSession, SessionStore};
use suyori_contracts::buffa::MessageField;
use suyori_contracts::buffa_types::google::protobuf::Timestamp;
use suyori_contracts::connectrpc::{Protocol, client::ClientConfig, client::HttpClient};
use suyori_contracts::suyori::api::v1::{PollDeviceLoginResponse, SessionTokens, UserAccount};
use time::OffsetDateTime;

use super::progress::Progress;
use super::session_store::{DesktopSessionStore, generate_session_key};
use super::worker::{AccountWorker, Controller, WORKER_SHUTDOWN_TIMEOUT, WorkerConnection};
use super::worker_types::WorkerRequest;
use crate::app::PlaybackProgress;

#[tokio::test]
async fn refresh_succeeds_after_device_code_session_without_native_oidc_tokens() {
    let uri = "https://suyori.example.test".parse().expect("uri");
    let client = SuyoriClient::new(
        HttpClient::plaintext(),
        ClientConfig::new(uri).with_protocol(Protocol::Connect),
    );
    let mut worker = AccountWorker {
        session: NativeSession::new(client.clone(), DesktopSessionStore::memory())
            .expect("session"),
        api: Controller::new("desktop-test", client),
        progress: Progress::new("https://suyori.example.test".to_owned(), None),
        ca_file: None,
        oidc_loopback_port: None,
    };
    assert!(worker.refresh().await.is_err());

    let future_exp = (OffsetDateTime::now_utc() + time::Duration::hours(1)).unix_timestamp();
    let resp = PollDeviceLoginResponse {
        pending: false,
        tokens: MessageField::some(SessionTokens {
            access_token: "device-access-token".to_owned(),
            refresh_token: "device-refresh-token".to_owned(),
            expires_at: MessageField::some(Timestamp {
                seconds: future_exp,
                nanos: 0,
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: MessageField::some(UserAccount {
            user_id: "user-dev-1".to_owned(),
            display_name: "Device User".to_owned(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let tracker = suyori_client_core::session::SessionTracker::from_proto(
        resp.tokens.as_option().expect("tokens"),
    )
    .expect("tracker");
    worker
        .api
        .apply_device_session_for_test(tracker, resp.user.into_option().expect("user"))
        .expect("apply");
    assert!(worker.session.expires_at().is_none());
    worker
        .refresh()
        .await
        .expect("device-code session refresh must succeed");
}

#[test]
fn desktop_capabilities_advertise_hls_direct_container() {
    let uri = "https://suyori.example.test".parse().expect("uri");
    let client = SuyoriClient::new(
        HttpClient::plaintext(),
        ClientConfig::new(uri).with_protocol(Protocol::Connect),
    );
    let controller = Controller::new("desktop-hls-test", client);
    assert!(
        controller
            .capabilities()
            .direct_containers
            .iter()
            .any(|c| c == "hls"),
        "desktop_libmpv must advertise hls direct container"
    );
}

#[test]
fn encrypted_oidc_session_survives_restart_and_clears_only_on_logout() {
    let dir = tempfile::tempdir().expect("temp dir");
    let server = "https://suyori.example.test/";
    let key = generate_session_key().expect("key");
    let future_exp = OffsetDateTime::now_utc() + time::Duration::hours(1);

    let payload = serde_json::json!({
        "endpoint": server,
        "access": "access-abc",
        "refresh": "refresh-xyz",
        "expires_at": future_exp
            .format(&time::format_description::well_known::Rfc3339)
            .expect("rfc3339"),
    });
    let mut store =
        DesktopSessionStore::open(Some(dir.path().to_path_buf()), server, Some(key.clone()));
    store
        .save(&serde_json::to_vec(&payload).expect("json"))
        .expect("save");

    let uri = server.parse().expect("uri");
    let client = SuyoriClient::new(
        HttpClient::plaintext(),
        ClientConfig::new(uri).with_protocol(Protocol::Connect),
    );
    let restored_store =
        DesktopSessionStore::open(Some(dir.path().to_path_buf()), server, Some(key.clone()));
    let restored = NativeSession::new(client.clone(), restored_store).expect("restore session");
    assert!(
        restored.expires_at().is_some(),
        "persisted OIDC session must reload across restarts"
    );

    // Explicitly clearing on sign-out removes the persisted session.
    let mut clearing =
        DesktopSessionStore::open(Some(dir.path().to_path_buf()), server, Some(key.clone()));
    clearing.clear().expect("clear");
    let after_logout_store =
        DesktopSessionStore::open(Some(dir.path().to_path_buf()), server, Some(key));
    let after_logout = NativeSession::new(client, after_logout_store).expect("empty session");
    assert!(after_logout.expires_at().is_none());
}

#[test]
fn worker_shutdown_waits_for_flush_within_bound_and_aborts_when_hung() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("runtime");

    // 1. Clean flush completes well inside WORKER_SHUTDOWN_TIMEOUT without aborting.
    let flushed = Arc::new(AtomicBool::new(false));
    let flushed_inner = flushed.clone();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let (_reply_tx, reply_rx) = std::sync::mpsc::channel();
    let handle = rt.spawn(async move {
        if let Some(WorkerRequest::Shutdown {
            final_sample,
            logout,
        }) = rx.recv().await
        {
            assert!(final_sample.is_some());
            assert!(!logout);
            tokio::time::sleep(Duration::from_millis(30)).await;
            flushed_inner.store(true, Ordering::SeqCst);
        }
    });
    let conn = WorkerConnection::from_parts_for_test(tx, reply_rx, handle);
    let sample = PlaybackProgress {
        position_seconds: 120.0,
        duration_seconds: 1440.0,
        paused: true,
    };
    let completed = conn.shutdown(rt.handle(), Some(sample), false, WORKER_SHUTDOWN_TIMEOUT);
    assert!(completed, "graceful flush should finish within 2.5s bound");
    assert!(flushed.load(Ordering::SeqCst));

    // 2. Hung worker is bounded and aborted cleanly at the timeout ceiling.
    let (tx2, mut rx2) = tokio::sync::mpsc::unbounded_channel();
    let (_reply_tx2, reply_rx2) = std::sync::mpsc::channel();
    let hung = rt.spawn(async move {
        let _ = rx2.recv().await;
        tokio::time::sleep(Duration::from_secs(30)).await;
    });
    let conn2 = WorkerConnection::from_parts_for_test(tx2, reply_rx2, hung);
    let started = Instant::now();
    let completed2 = conn2.shutdown(rt.handle(), None, true, Duration::from_millis(80));
    assert!(!completed2, "hung worker must hit bounded timeout");
    assert!(
        started.elapsed() < Duration::from_millis(600),
        "bounded shutdown must not block indefinitely"
    );
}
