//! Single-owner Tokio worker bridging GPUI to `DesktopAppController<HttpClient>`.
//!
//! All network I/O, OIDC loopback listeners, token rotation, and offline queue
//! persistence happen off the GPUI UI thread; replies wake GPUI via `async_channel`.

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use suyori_client_core::client::SuyoriClient;
use suyori_client_core::native::{MemoryStore, NativeSession};
use suyori_contracts::connectrpc::client::HttpClient;
use tokio::runtime::Handle as TokioHandle;
use tokio::sync::mpsc as inbox;
use tokio::task::JoinHandle;

use super::Settings;
use super::config::resolve_effective_oidc_port;
use super::progress::Progress;
pub(crate) use super::worker_types::{WorkerReply, WorkerRequest};
use super::worker_types::{
    friendly_connect_error, friendly_error, parse_authorization_url, request_context, request_seq,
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
    pub(super) ca_file: Option<PathBuf>,
    pub(super) oidc_loopback_port: Option<u16>,
}

async fn worker_loop(
    settings: Settings,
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
    let mut worker = AccountWorker {
        session: NativeSession::new(client.clone(), MemoryStore::default())?,
        api: Controller::new(settings.client_id, client),
        progress: Progress::new(server, settings.queue_file),
        ca_file,
        oidc_loopback_port: settings.oidc_loopback_port,
    };
    let providers = worker.api.list_auth_providers().await?;
    send(WorkerReply::Providers(providers));

    while let Some(req) = requests.recv().await {
        let ctx = request_context(&req);
        let seq = request_seq(&req);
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
                    seq,
                });
            }
        }
    }

    if worker.session.expires_at().is_some() || worker.api.session().is_some() {
        if worker.api.active_playback().is_some() {
            let _ = worker.stop(None).await;
        }
        if worker.session.expires_at().is_some() {
            let _ = worker.session.logout().await;
        }
    }
    Ok(())
}

impl AccountWorker {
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

    async fn handle(
        &mut self,
        req: WorkerRequest,
        send: &impl Fn(WorkerReply),
    ) -> Result<Option<WorkerReply>, DesktopError> {
        match req {
            WorkerRequest::Login(provider) => {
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
            WorkerRequest::Search { query, domain, seq } => {
                self.refresh().await?;
                let resp = self
                    .api
                    .search_media(query, domain, 48, String::new())
                    .await?;
                Ok(Some(WorkerReply::SearchResults { resp, seq }))
            }
            WorkerRequest::GetMedia { media_id, seq } => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                let details = self.api.get_media(media_id.clone()).await?;
                Ok(Some(WorkerReply::MediaDetails {
                    profile_id,
                    media_id,
                    details: Box::new(details),
                    seq,
                }))
            }
            WorkerRequest::GetAiringSchedule {
                start,
                end,
                domain,
                cache_key,
                seq,
            } => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                let resp = self.api.get_airing_schedule(start, end, domain).await?;
                Ok(Some(WorkerReply::AiringSchedule {
                    profile_id,
                    cache_key,
                    resp,
                    seq,
                }))
            }
            WorkerRequest::ListLibrary {
                domain,
                statuses,
                seq,
            } => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                let resp = self
                    .api
                    .list_library_entries(domain, statuses, 120, String::new())
                    .await?;
                Ok(Some(WorkerReply::LibraryEntries {
                    profile_id,
                    resp,
                    seq,
                }))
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
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                Ok(Some(WorkerReply::Conflicts {
                    profile_id,
                    conflicts: self.api.list_sync_conflicts().await?,
                }))
            }
            WorkerRequest::ResolveConflict {
                conflict_id,
                policy,
            } => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                let entry = self.api.resolve_sync_conflict(conflict_id, policy).await?;
                send(WorkerReply::LibraryUpdated(Box::new(entry)));
                Ok(Some(WorkerReply::Conflicts {
                    profile_id,
                    conflicts: self.api.list_sync_conflicts().await?,
                }))
            }
            WorkerRequest::TriggerSync => {
                self.refresh().await?;
                let profile_id = self.api.active_profile_id().unwrap_or_default().to_owned();
                let summary = self.api.trigger_library_sync().await?;
                if let Ok(conflicts) = self.api.list_sync_conflicts().await {
                    send(WorkerReply::Conflicts {
                        profile_id,
                        conflicts,
                    });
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

#[cfg(test)]
mod tests {
    use super::*;
    use suyori_contracts::buffa::MessageField;
    use suyori_contracts::buffa_types::google::protobuf::Timestamp;
    use suyori_contracts::suyori::api::v1::{PollDeviceLoginResponse, SessionTokens, UserAccount};
    use time::OffsetDateTime;

    #[tokio::test]
    async fn refresh_succeeds_after_device_code_session_without_native_oidc_tokens() {
        use suyori_contracts::connectrpc::{Protocol, client::ClientConfig};

        let uri = "https://suyori.example.test".parse().expect("uri");
        let client = SuyoriClient::new(
            HttpClient::plaintext(),
            ClientConfig::new(uri).with_protocol(Protocol::Connect),
        );
        let mut worker = AccountWorker {
            session: NativeSession::new(client.clone(), MemoryStore::default()).expect("session"),
            api: Controller::new("desktop-test", client),
            progress: Progress::new("https://suyori.example.test".to_owned(), None),
            ca_file: None,
            oidc_loopback_port: None,
        };
        // Unauthenticated worker fails refresh closed.
        assert!(worker.refresh().await.is_err());

        // Simulate completed device login populating DesktopAppController's SessionTracker.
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
}
