//! Single-owner Tokio worker bridging GPUI to `DesktopAppController<HttpClient>`.
//!
//! All network I/O, OIDC loopback listeners, token rotation, and offline queue
//! persistence happen off the GPUI UI thread; replies wake GPUI via `async_channel`.

#![forbid(unsafe_code)]

use std::sync::mpsc;
use std::time::Duration;

use suyori_client_core::client::SuyoriClient;
use suyori_client_core::native::{MemoryStore, NativeSession};
use suyori_contracts::connectrpc::client::HttpClient;
use tokio::runtime::Handle as TokioHandle;
use tokio::sync::mpsc as inbox;
use tokio::task::JoinHandle;

use super::Settings;
use super::progress::Progress;
pub(crate) use super::worker_types::{WorkerReply, WorkerRequest};
use super::worker_types::{
    friendly_connect_error, friendly_error, parse_authorization_url, request_context,
};
use crate::DesktopError;
use crate::app::{
    DesktopAppController, DeviceLoginPollOutcome, LoopbackCallbackListener, PlaybackProgress,
};

pub(crate) type Controller = DesktopAppController<HttpClient>;

/// Handle to the active background worker connection.
pub(crate) struct WorkerConnection {
    tx: inbox::UnboundedSender<WorkerRequest>,
    pub rx: mpsc::Receiver<WorkerReply>,
    handle: JoinHandle<()>,
}

impl WorkerConnection {
    /// Spawn a background worker connecting to `settings.server_url`.
    pub(crate) fn connect(
        runtime: &TokioHandle,
        settings: Settings,
        wake_tx: async_channel::Sender<()>,
    ) -> Self {
        let (tx, requests) = inbox::unbounded_channel();
        let (replies, rx) = mpsc::channel();
        let handle = runtime.spawn(async move {
            let send = move |reply: WorkerReply| {
                let _ = replies.send(reply);
                let _ = wake_tx.try_send(());
            };
            if let Err(err) = worker_loop(settings, requests, &send).await {
                send(WorkerReply::Error {
                    context: "connect",
                    message: friendly_connect_error(&err),
                });
            }
        });
        Self { tx, rx, handle }
    }

    /// Send a request to the worker without blocking the UI thread.
    pub(crate) fn send(&self, req: WorkerRequest) -> bool {
        self.tx.send(req).is_ok()
    }

    /// Abort the worker cleanly when changing server or signing out.
    pub(crate) fn close(self) {
        drop(self.tx);
        self.handle.abort();
    }
}

pub(super) struct AccountWorker {
    pub(super) session: NativeSession<MemoryStore>,
    pub(super) api: Controller,
    pub(super) progress: Progress,
}

async fn worker_loop(
    settings: Settings,
    mut requests: inbox::UnboundedReceiver<WorkerRequest>,
    send: &impl Fn(WorkerReply),
) -> Result<(), DesktopError> {
    let server = settings.server_url.trim().to_owned();
    let client = match settings.ca_file {
        Some(path) => SuyoriClient::connect_https_with_ca(&server, &std::fs::read(path)?)?,
        None => SuyoriClient::connect_https(&server)?,
    };
    let client = client.with_default_timeout(Duration::from_secs(12));
    let mut worker = AccountWorker {
        session: NativeSession::new(client.clone(), MemoryStore::default())?,
        api: Controller::new(settings.client_id, client),
        progress: Progress::new(server, settings.queue_file),
    };
    let providers = worker.api.list_auth_providers().await?;
    send(WorkerReply::Providers(providers));

    while let Some(req) = requests.recv().await {
        let ctx = request_context(&req);
        let is_login = matches!(req, WorkerRequest::Login(_));
        match worker.handle(req, send).await {
            Ok(Some(reply)) => send(reply),
            Ok(None) => {}
            Err(err) => {
                if is_login {
                    let _ = worker.session.logout().await;
                }
                send(WorkerReply::Error {
                    context: ctx,
                    message: friendly_error(ctx, &err),
                });
            }
        }
    }

    if worker.session.expires_at().is_some() {
        if worker.api.active_playback().is_some() {
            let _ = worker.stop(None).await;
        }
        let _ = worker.session.logout().await;
    }
    Ok(())
}

impl AccountWorker {
    pub(super) async fn refresh(&mut self) -> Result<(), DesktopError> {
        self.api
            .refreshed_client(self.session.authenticated().await?);
        Ok(())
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

    async fn handle(
        &mut self,
        req: WorkerRequest,
        send: &impl Fn(WorkerReply),
    ) -> Result<Option<WorkerReply>, DesktopError> {
        match req {
            WorkerRequest::Login(provider) => {
                let listener = LoopbackCallbackListener::bind().await?;
                let link = self
                    .session
                    .begin_login(&provider, &listener.redirect_uri())
                    .await?;
                let (url, state) = parse_authorization_url(&link)?;
                send(WorkerReply::AuthorizeBrowser(url));
                let callback = listener
                    .wait_for_callback(&state, Duration::from_secs(180))
                    .await?;
                self.session
                    .finish_login(&callback.code, &callback.state)
                    .await?;
                Ok(Some(self.finish_auth(send).await?))
            }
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
                    self.api.load_profiles().await?;
                    Ok(Some(WorkerReply::Authenticated {
                        profiles: self.api.profiles().to_vec(),
                        trackers: self.api.available_trackers().to_vec(),
                        active_profile_id: self.api.active_profile_id().map(str::to_owned),
                    }))
                }
            },
            WorkerRequest::SelectProfile(id) => {
                self.api.select_profile(id)?;
                self.refresh().await?;
                let shelves = self.api.load_shelves("home", 24).await?;
                if let Ok(conflicts) = self.api.list_sync_conflicts().await {
                    send(WorkerReply::Conflicts(conflicts));
                }
                Ok(Some(WorkerReply::Shelves {
                    placement: "home",
                    shelves,
                }))
            }
            WorkerRequest::LoadPlacement(placement) => {
                self.refresh().await?;
                let shelves = self.api.load_shelves(placement, 24).await?;
                Ok(Some(WorkerReply::Shelves { placement, shelves }))
            }
            WorkerRequest::Search { query, domain } => {
                self.refresh().await?;
                let resp = self
                    .api
                    .search_media(query, domain, 48, String::new())
                    .await?;
                Ok(Some(WorkerReply::SearchResults(resp)))
            }
            WorkerRequest::GetMedia(id) => {
                self.refresh().await?;
                let details = self.api.get_media(id).await?;
                Ok(Some(WorkerReply::MediaDetails(Box::new(details))))
            }
            WorkerRequest::GetAiringSchedule { start, end, domain } => {
                self.refresh().await?;
                let resp = self.api.get_airing_schedule(start, end, domain).await?;
                Ok(Some(WorkerReply::AiringSchedule(resp)))
            }
            WorkerRequest::ListLibrary { domain, statuses } => {
                self.refresh().await?;
                let resp = self
                    .api
                    .list_library_entries(domain, statuses, 120, String::new())
                    .await?;
                Ok(Some(WorkerReply::LibraryEntries(resp)))
            }
            WorkerRequest::EditLibrary(input) => {
                self.refresh().await?;
                let entry = self.api.edit_library_entry(input).await?;
                Ok(Some(WorkerReply::LibraryUpdated(Box::new(entry))))
            }
            WorkerRequest::DeleteLibrary(media_id) => {
                self.refresh().await?;
                self.api.delete_library_entry(&media_id).await?;
                Ok(Some(WorkerReply::LibraryDeleted(media_id)))
            }
            WorkerRequest::MarkEpisodeWatched {
                media_id,
                episode_id,
                watched,
            } => {
                self.refresh().await?;
                let entry = self
                    .api
                    .mark_episode_watched(media_id, episode_id, watched)
                    .await?;
                Ok(Some(WorkerReply::LibraryUpdated(Box::new(entry))))
            }
            WorkerRequest::ListConflicts => {
                self.refresh().await?;
                Ok(Some(WorkerReply::Conflicts(
                    self.api.list_sync_conflicts().await?,
                )))
            }
            WorkerRequest::ResolveConflict {
                conflict_id,
                policy,
            } => {
                self.refresh().await?;
                let entry = self.api.resolve_sync_conflict(conflict_id, policy).await?;
                send(WorkerReply::LibraryUpdated(Box::new(entry)));
                Ok(Some(WorkerReply::Conflicts(
                    self.api.list_sync_conflicts().await?,
                )))
            }
            WorkerRequest::TriggerSync => {
                self.refresh().await?;
                let summary = self.api.trigger_library_sync().await?;
                if let Ok(conflicts) = self.api.list_sync_conflicts().await {
                    send(WorkerReply::Conflicts(conflicts));
                }
                Ok(Some(WorkerReply::SyncCompleted(summary)))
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
