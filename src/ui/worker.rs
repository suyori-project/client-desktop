//! Single-owner Tokio worker bridging GPUI to `DesktopAppController<HttpClient>`.
//!
//! All network I/O, OIDC loopback listeners, token rotation, and offline queue
//! persistence happen off the GPUI UI thread; replies wake GPUI via `async_channel`.

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use suyori_client_core::ClientCoreError;
use suyori_client_core::client::SuyoriClient;
use suyori_client_core::native::{NativeSession, SessionStore};
use suyori_contracts::connectrpc::client::HttpClient;
use tokio::runtime::Handle as TokioHandle;
use tokio::sync::mpsc as inbox;
use tokio::task::JoinHandle;

use super::Settings;
use super::config::resolve_effective_oidc_port;
use super::progress::Progress;
use super::session_store::DesktopSessionStore;
pub(crate) use super::worker_types::{WorkerReply, WorkerRequest};
use super::worker_types::{
    friendly_connect_error, friendly_error, parse_authorization_url, request_context, request_seq,
};
use crate::DesktopError;
use crate::app::{
    DesktopAppController, DeviceLoginPollOutcome, LoopbackCallbackListener, PlaybackProgress,
};

pub(crate) type Controller = DesktopAppController<HttpClient>;

/// Maximum bounded time spent flushing final playback progress, releasing active
/// playback sessions, and revoking sessions during window close or sign-out.
pub(crate) const WORKER_SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(2500);

/// Handle to the active background worker connection.
pub(crate) struct WorkerConnection {
    tx: inbox::UnboundedSender<WorkerRequest>,
    pub rx: mpsc::Receiver<WorkerReply>,
    handle: JoinHandle<()>,
}

impl WorkerConnection {
    /// Spawn a background worker connecting to `settings.server_url` with `store`.
    pub(crate) fn connect(
        runtime: &TokioHandle,
        settings: Settings,
        store: DesktopSessionStore,
        wake_tx: async_channel::Sender<()>,
    ) -> Self {
        let (tx, requests) = inbox::unbounded_channel();
        let (replies, rx) = mpsc::channel();
        let handle = runtime.spawn(async move {
            let send = move |reply: WorkerReply| {
                let _ = replies.send(reply);
                let _ = wake_tx.try_send(());
            };
            if let Err(err) = worker_loop(settings, store, requests, &send).await {
                send(WorkerReply::Error {
                    context: "connect",
                    message: friendly_connect_error(&err),
                    seq: 0,
                });
            }
        });
        Self { tx, rx, handle }
    }

    /// Send a request to the worker without blocking the UI thread.
    pub(crate) fn send(&self, req: WorkerRequest) -> bool {
        self.tx.send(req).is_ok()
    }

    /// Gracefully flush final playback progress + `StopPlaybackSession` (and optional
    /// server/local logout on explicit sign-out), waiting up to `timeout` before aborting.
    pub(crate) fn shutdown(
        self,
        runtime: &TokioHandle,
        final_sample: Option<PlaybackProgress>,
        logout: bool,
        timeout: Duration,
    ) -> bool {
        let _ = self.tx.send(WorkerRequest::Shutdown {
            final_sample,
            logout,
        });
        drop(self.tx);
        let abort_handle = self.handle.abort_handle();
        let handle = self.handle;
        runtime.block_on(async move {
            if tokio::time::timeout(timeout, handle).await.is_ok() {
                true
            } else {
                abort_handle.abort();
                false
            }
        })
    }

    /// Immediately abort an unauthenticated worker (e.g. canceling an in-flight browser login).
    pub(crate) fn abort_now(self) {
        drop(self.tx);
        self.handle.abort();
    }

    #[cfg(test)]
    pub(crate) fn from_parts_for_test(
        tx: inbox::UnboundedSender<WorkerRequest>,
        rx: mpsc::Receiver<WorkerReply>,
        handle: JoinHandle<()>,
    ) -> Self {
        Self { tx, rx, handle }
    }
}

pub(super) struct AccountWorker {
    pub(super) session: NativeSession<DesktopSessionStore>,
    pub(super) api: Controller,
    pub(super) progress: Progress,
    pub(super) ca_file: Option<PathBuf>,
    pub(super) oidc_loopback_port: Option<u16>,
}

fn sanitize_store_for_endpoint(store: &mut DesktopSessionStore, endpoint: &str) {
    #[derive(serde::Deserialize)]
    struct StoredEndpoint {
        endpoint: String,
        access: String,
        refresh: String,
    }
    let valid = match store.load() {
        Ok(None) => true,
        Ok(Some(bytes)) => serde_json::from_slice::<StoredEndpoint>(&bytes).is_ok_and(|s| {
            s.endpoint == endpoint && !s.access.trim().is_empty() && !s.refresh.trim().is_empty()
        }),
        Err(_) => false,
    };
    if !valid {
        let _ = store.clear();
    }
}

async fn worker_loop(
    settings: Settings,
    mut store: DesktopSessionStore,
    mut requests: inbox::UnboundedReceiver<WorkerRequest>,
    send: &impl Fn(WorkerReply),
) -> Result<(), DesktopError> {
    let server = settings.server_url.trim().to_owned();
    let ca_file = settings.ca_file.clone();
    let client = match &ca_file {
        Some(path) => SuyoriClient::connect_https_with_ca(&server, &std::fs::read(path)?)?,
        None => SuyoriClient::connect_https(&server)?,
    };
    let client = client.with_default_timeout(Duration::from_secs(12));
    let expected_endpoint = client.config().base_uri().to_string();
    sanitize_store_for_endpoint(&mut store, &expected_endpoint);
    let session = match NativeSession::new(client.clone(), store) {
        Ok(session) => session,
        Err(ClientCoreError::Storage) => {
            NativeSession::new(client.clone(), DesktopSessionStore::open(None, "", None))?
        }
        Err(err) => return Err(err.into()),
    };
    let mut worker = AccountWorker {
        session,
        api: Controller::new(settings.client_id, client),
        progress: Progress::new(server, settings.queue_file),
        ca_file,
        oidc_loopback_port: settings.oidc_loopback_port,
    };

    if worker.session.expires_at().is_some() {
        match worker.finish_auth(send).await {
            Ok(reply) => send(reply),
            Err(_) => {
                let providers = worker.api.list_auth_providers().await?;
                send(WorkerReply::Providers(providers));
            }
        }
    } else {
        let providers = worker.api.list_auth_providers().await?;
        send(WorkerReply::Providers(providers));
    }

    let mut shutdown_plan: Option<(Option<PlaybackProgress>, bool)> = None;
    while let Some(req) = requests.recv().await {
        if let WorkerRequest::Shutdown {
            final_sample,
            logout,
        } = req
        {
            shutdown_plan = Some((final_sample, logout));
            break;
        }
        let ctx = request_context(&req);
        let seq = request_seq(&req);
        let is_login = matches!(req, WorkerRequest::Login(_));
        let outcome = match req {
            WorkerRequest::Login(provider) => {
                worker
                    .handle_login(provider, &mut requests, send, &mut shutdown_plan)
                    .await
            }
            other => worker.handle(other, send).await,
        };
        match outcome {
            Ok(Some(reply)) => send(reply),
            Ok(None) => {}
            Err(err) => {
                if is_login {
                    let _ = worker.session.logout().await;
                }
                send(WorkerReply::Error {
                    context: ctx,
                    message: friendly_error(ctx, &err),
                    seq,
                });
            }
        }
        if shutdown_plan.is_some() {
            break;
        }
    }

    let (final_sample, should_logout) = shutdown_plan.unwrap_or((None, false));
    worker.teardown(final_sample, should_logout).await;
    Ok(())
}

impl AccountWorker {
    pub(super) async fn teardown(
        &mut self,
        final_sample: Option<PlaybackProgress>,
        should_logout: bool,
    ) {
        if self.api.active_playback().is_some() || final_sample.is_some() {
            let _ = self.stop(final_sample).await;
        }
        if should_logout && self.session.expires_at().is_some() {
            let _ = self.session.logout().await;
        }
    }

    pub(super) async fn refresh(&mut self) -> Result<(), DesktopError> {
        if self.session.expires_at().is_some() {
            self.api
                .refreshed_client(self.session.authenticated().await?);
            Ok(())
        } else {
            self.api.ensure_fresh_session().await
        }
    }

    async fn finish_auth(
        &mut self,
        send: &impl Fn(WorkerReply),
    ) -> Result<WorkerReply, DesktopError> {
        self.refresh().await?;
        self.api.load_profiles().await?;
        let _ = self.progress.restore(&mut self.api);
        let _ = self.progress.flush(&mut self.api).await;
        send(WorkerReply::QueueCount(self.api.offline_queue().len()));
        Ok(WorkerReply::Authenticated {
            profiles: self.api.profiles().to_vec(),
            trackers: self.api.available_trackers().to_vec(),
            active_profile_id: self.api.active_profile_id().map(str::to_owned),
        })
    }

    async fn handle_login(
        &mut self,
        provider: String,
        requests: &mut inbox::UnboundedReceiver<WorkerRequest>,
        send: &impl Fn(WorkerReply),
        shutdown_plan: &mut Option<(Option<PlaybackProgress>, bool)>,
    ) -> Result<Option<WorkerReply>, DesktopError> {
        let port = match resolve_effective_oidc_port(self.oidc_loopback_port) {
            Ok(port) => port,
            Err(DesktopError::Auth(message)) => {
                return Ok(Some(WorkerReply::Error {
                    context: "auth",
                    message,
                    seq: 0,
                }));
            }
            Err(err) => return Err(err),
        };
        let listener = match LoopbackCallbackListener::bind_port(port).await {
            Ok(listener) => listener,
            Err(DesktopError::Auth(message)) => {
                return Ok(Some(WorkerReply::Error {
                    context: "auth",
                    message,
                    seq: 0,
                }));
            }
            Err(err) => return Err(err),
        };
        let link = self
            .session
            .begin_login(&provider, &listener.redirect_uri())
            .await?;
        let (url, state) = parse_authorization_url(&link)?;
        send(WorkerReply::AuthorizeBrowser(url));

        let callback = tokio::select! {
            cb = listener.wait_for_callback(&state, Duration::from_secs(180)) => cb?,
            next_req = requests.recv() => {
                if let Some(WorkerRequest::Shutdown { final_sample, logout }) = next_req {
                    *shutdown_plan = Some((final_sample, logout));
                } else if next_req.is_none() {
                    *shutdown_plan = Some((None, false));
                }
                return Ok(None);
            }
        };
        self.session
            .finish_login(&callback.code, &callback.state)
            .await?;
        Ok(Some(self.finish_auth(send).await?))
    }

    async fn handle(
        &mut self,
        req: WorkerRequest,
        send: &impl Fn(WorkerReply),
    ) -> Result<Option<WorkerReply>, DesktopError> {
        match req {
            WorkerRequest::BeginDeviceLogin(provider) => {
                let resp = self.api.begin_device_login(provider).await?;
                Ok(Some(WorkerReply::DeviceCode(resp)))
            }
            WorkerRequest::PollDeviceLogin {
                plugin_id,
                device_code,
            } => match self.api.poll_device_login(plugin_id, device_code).await? {
                DeviceLoginPollOutcome::Pending => Ok(Some(WorkerReply::DevicePending)),
                DeviceLoginPollOutcome::Authenticated { .. } => {
                    Ok(Some(self.finish_auth(send).await?))
                }
            },
            WorkerRequest::SelectProfile { profile_id, seq } => {
                self.api.select_profile(profile_id.clone())?;
                self.refresh().await?;
                let shelves = self.api.load_shelves("home", 24).await?;
                if let Ok(conflicts) = self.api.list_sync_conflicts().await {
                    send(WorkerReply::Conflicts {
                        profile_id: profile_id.clone(),
                        conflicts,
                    });
                }
                Ok(Some(WorkerReply::Shelves {
                    profile_id,
                    placement: "home",
                    shelves,
                    seq,
                }))
            }
            WorkerRequest::LoadPlacement { placement, seq } => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                let shelves = self.api.load_shelves(placement, 24).await?;
                Ok(Some(WorkerReply::Shelves {
                    profile_id,
                    placement,
                    shelves,
                    seq,
                }))
            }
            other => self.handle_playback_and_settings(other, send).await,
        }
    }

    pub(super) async fn report(&mut self, sample: PlaybackProgress) -> Result<(), DesktopError> {
        let key = self.progress.stage(&mut self.api, sample)?;
        if self.refresh().await.is_ok()
            && self.api.report_with_key(sample, key.clone()).await.is_ok()
        {
            self.api.offline_queue_mut().ack(&key);
            let _ = self.progress.persist(&self.api);
            let _ = self.progress.flush(&mut self.api).await;
        }
        Ok(())
    }

    pub(super) async fn stop(
        &mut self,
        sample: Option<PlaybackProgress>,
    ) -> Result<WorkerReply, DesktopError> {
        if let Some(mut s) = sample {
            s.paused = true;
            let _ = self.report(s).await;
        } else {
            let _ = self.refresh().await;
        }
        let _ = self.api.stop_active_or_attempt().await;
        Ok(WorkerReply::QueueCount(self.api.offline_queue().len()))
    }
}
