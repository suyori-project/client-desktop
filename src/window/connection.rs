//! A single owner for token rotation and ordered progress and stop requests.
//! The window never waits on networking while rendering.
#![forbid(unsafe_code)]

use std::sync::mpsc;
use std::time::Duration;

use eframe::egui;
use suyori_client_core::client::SuyoriClient;
use suyori_client_core::native::{MemoryStore, NativeSession};
use suyori_contracts::connectrpc::client::HttpClient;
use suyori_contracts::suyori::api::v1::{
    AuthProviderInfo, GetMediaRequest, GetMediaResponse, Profile, RenderedShelf, SearchMediaRequest,
};
use tokio::{runtime::Runtime, sync::mpsc as inbox, task::JoinHandle};
use url::Url;

use super::Settings;
use super::progress::Progress;
use crate::DesktopError;
use crate::app::{
    ActivePlaybackSession, DesktopAppController, LoopbackCallbackListener, PlaybackProgress,
};

pub(super) type Controller = DesktopAppController<HttpClient>;

pub(super) enum Request {
    Login(String),
    Profile(String),
    Browse(&'static str),
    Search(String),
    Details(String),
    Resolve(String, Option<String>),
    Report(PlaybackProgress),
    Stop(Option<PlaybackProgress>),
    Retry,
}

pub(super) enum Reply {
    Providers(Vec<AuthProviderInfo>),
    Authorize(Url),
    Profiles(Vec<Profile>),
    Shelves(Vec<RenderedShelf>),
    Details(Box<GetMediaResponse>),
    Play(Box<ActivePlaybackSession>),
    Queue(usize),
    Error(&'static str),
}

pub(super) struct Connection {
    tx: inbox::UnboundedSender<Request>,
    pub rx: mpsc::Receiver<Reply>,
    worker: JoinHandle<()>,
    runtime: Runtime,
}

impl Connection {
    pub fn connect(ctx: &egui::Context, settings: Settings) -> Result<Self, DesktopError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let (tx, requests) = inbox::unbounded_channel();
        let (replies, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let worker = runtime.spawn(async move {
            let send = move |reply| {
                let _ = replies.send(reply);
                ctx.request_repaint();
            };
            if work(settings, requests, &send).await.is_err() {
                send(Reply::Error(
                    "Could not connect. Check the server address and certificate.",
                ));
            }
        });
        Ok(Self {
            tx,
            rx,
            worker,
            runtime,
        })
    }

    pub fn request(&self, request: Request) -> bool {
        self.tx.send(request).is_ok()
    }

    pub fn close(self, signed_in: bool) {
        drop(self.tx);
        if signed_in {
            // Drain final progress and release resources before signing out.
            self.runtime.block_on(async {
                let _ = tokio::time::timeout(Duration::from_secs(6), self.worker).await;
            });
        } else {
            self.worker.abort();
        }
        self.runtime.shutdown_timeout(Duration::from_millis(250));
    }
}

struct Account {
    session: NativeSession<MemoryStore>,
    api: Controller,
    progress: Progress,
}

async fn work(
    settings: Settings,
    mut requests: inbox::UnboundedReceiver<Request>,
    send: &impl Fn(Reply),
) -> Result<(), DesktopError> {
    let server = settings.server_url.trim().to_owned();
    let client = match settings.ca_file {
        Some(path) => SuyoriClient::connect_https_with_ca(&server, &std::fs::read(path)?)?,
        None => SuyoriClient::connect_https(&server)?,
    };
    let client = client.with_default_timeout(Duration::from_secs(10));
    let mut account = Account {
        session: NativeSession::new(client.clone(), MemoryStore::default())?,
        api: Controller::new(settings.client_id, client),
        progress: Progress::new(server, settings.queue_file),
    };
    let mut providers = account.api.list_auth_providers().await?;
    providers.retain(|provider| provider.supports_oidc_pkce);
    send(Reply::Providers(providers));
    while let Some(command) = requests.recv().await {
        let message = match command {
            Request::Login(_) => "Sign-in failed. Check your provider or offline queue.",
            Request::Resolve(..) => "No compatible stream could be opened for this title.",
            Request::Stop(_) => "The server did not confirm playback cleanup.",
            Request::Report(_) | Request::Retry => "Could not save playback progress.",
            _ => "Could not load this selection. Check your connection and try again.",
        };
        let login = matches!(command, Request::Login(_));
        match account.run(command, send).await {
            Ok(reply) => send(reply),
            Err(_) => {
                if login {
                    let _ = account.session.logout().await;
                }
                send(Reply::Error(message));
            }
        }
    }
    if account.session.expires_at().is_some() {
        if account.api.active_playback().is_some() {
            let _ = account.stop(None).await;
        }
        let _ = account.session.logout().await;
    }
    Ok(())
}

impl Account {
    async fn refresh(&mut self) -> Result<(), DesktopError> {
        self.api
            .refreshed_client(self.session.authenticated().await?);
        Ok(())
    }

    async fn login(
        &mut self,
        provider: String,
        send: &impl Fn(Reply),
    ) -> Result<Reply, DesktopError> {
        let listener = LoopbackCallbackListener::bind().await?;
        let link = self
            .session
            .begin_login(&provider, &listener.redirect_uri())
            .await?;
        let (url, state) = authorization(&link)?;
        send(Reply::Authorize(url));
        let callback = listener
            .wait_for_callback(&state, Duration::from_secs(180))
            .await?;
        self.session
            .finish_login(&callback.code, &callback.state)
            .await?;
        self.refresh().await?;
        self.api.load_profiles().await?;
        self.progress.restore(&mut self.api)?;
        self.progress.flush(&mut self.api).await?;
        send(Reply::Queue(self.api.offline_queue().len()));
        Ok(Reply::Profiles(self.api.profiles().to_vec()))
    }

    async fn run(
        &mut self,
        command: Request,
        send: &impl Fn(Reply),
    ) -> Result<Reply, DesktopError> {
        match command {
            Request::Login(provider) => self.login(provider, send).await,
            Request::Report(sample) => {
                self.report(sample).await?;
                Ok(Reply::Queue(self.api.offline_queue().len()))
            }
            Request::Stop(sample) => self.stop(sample).await,
            Request::Retry => {
                self.refresh().await?;
                self.progress.flush(&mut self.api).await?;
                Ok(Reply::Queue(self.api.offline_queue().len()))
            }
            Request::Resolve(media, episode) => {
                self.refresh().await?;
                let playback = self.api.start_playback(media, episode).await?;
                Ok(Reply::Play(Box::new(playback.clone())))
            }
            Request::Profile(id) => {
                self.api.select_profile(id)?;
                self.browse("home").await
            }
            Request::Browse(placement) => self.browse(placement).await,
            Request::Search(query) => {
                self.refresh().await?;
                let request = SearchMediaRequest {
                    profile_id: self.profile()?,
                    query: query.clone(),
                    ..Default::default()
                };
                let result = self
                    .api
                    .client()
                    .media()
                    .search_media(request)
                    .await
                    .map_err(|_| DesktopError::InvalidState("search failed".into()))?
                    .into_owned();
                Ok(Reply::Shelves(vec![RenderedShelf {
                    title: format!("Results for “{query}”"),
                    items: result.items,
                    ..Default::default()
                }]))
            }
            Request::Details(media) => {
                self.refresh().await?;
                let request = GetMediaRequest {
                    profile_id: self.profile()?,
                    canonical_media_id: media,
                    ..Default::default()
                };
                let result = self
                    .api
                    .client()
                    .media()
                    .get_media(request)
                    .await
                    .map_err(|_| DesktopError::InvalidState("title unavailable".into()))?
                    .into_owned();
                Ok(Reply::Details(Box::new(result)))
            }
        }
    }

    fn profile(&self) -> Result<String, DesktopError> {
        self.api
            .active_profile_id()
            .map(str::to_owned)
            .ok_or_else(|| DesktopError::InvalidState("select a profile".into()))
    }

    async fn browse(&mut self, placement: &str) -> Result<Reply, DesktopError> {
        self.refresh().await?;
        Ok(Reply::Shelves(self.api.load_shelves(placement, 24).await?))
    }

    async fn report(&mut self, sample: PlaybackProgress) -> Result<(), DesktopError> {
        let key = self.progress.stage(&mut self.api, sample)?;
        if self.refresh().await.is_ok()
            && self.api.report_with_key(sample, key.clone()).await.is_ok()
        {
            self.api.offline_queue_mut().ack(&key);
            self.progress.persist(&self.api)?;
            self.progress.flush(&mut self.api).await?;
        }
        Ok(())
    }

    async fn stop(&mut self, sample: Option<PlaybackProgress>) -> Result<Reply, DesktopError> {
        let report = if let Some(mut sample) = sample {
            sample.paused = true;
            self.report(sample).await
        } else {
            self.refresh().await
        };
        self.api.stop_playback().await?;
        report?;
        Ok(Reply::Queue(self.api.offline_queue().len()))
    }
}

fn authorization(link: &str) -> Result<(Url, String), DesktopError> {
    let invalid = || DesktopError::Auth("invalid authorization URL".into());
    let url = Url::parse(link).map_err(|_| invalid())?;
    if url.scheme() != "https"
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    let state = url
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, value)| value.into_owned())
        .filter(|v| !v.is_empty())
        .ok_or_else(invalid)?;
    Ok((url, state))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_handoff_requires_https_and_state() {
        assert!(authorization("http://login.example/?state=a").is_err());
        assert!(authorization("https://user@login.example/?state=a").is_err());
        assert!(authorization("https://login.example/").is_err());
        assert!(authorization("https://login.example/?state=a").is_ok());
    }
}
