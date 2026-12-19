#![forbid(unsafe_code)]

use eframe::egui::{self, RichText};
use suyori_contracts::suyori::api::v1::{AuthProviderInfo, Profile};
use url::Url;

use super::Settings;
use super::connection::{Connection, Reply, Request};
use super::controls::{Action, Playback};
use super::library::Library;
use super::style::{self, CARD, MINT};
use crate::DesktopError;
use crate::video::Player;

enum Page {
    Connect,
    SignIn(Vec<AuthProviderInfo>),
    Browser(Url),
    Profiles,
    Library,
}

pub(super) struct Application {
    settings: Settings,
    connection: Option<Connection>,
    page: Page,
    profiles: Vec<Profile>,
    busy: bool,
    pending: usize,
    error: Option<&'static str>,
    library: Library,
    playback: Option<Playback>,
    player: Option<Player>,
}

impl Application {
    pub fn new(cc: &eframe::CreationContext<'_>, settings: Settings) -> Result<Self, DesktopError> {
        super::backend(cc)?;
        style::setup(&cc.egui_ctx);
        let player = Player::new(cc)?;
        if let Some(path) = &settings.ca_file {
            player.trust_ca(path)?;
        }
        Ok(Self {
            settings,
            connection: None,
            page: Page::Connect,
            profiles: Vec::new(),
            busy: false,
            pending: 0,
            error: None,
            library: Library::default(),
            playback: None,
            player: Some(player),
        })
    }

    fn connect(&mut self, ctx: &egui::Context) {
        if let Some(previous) = self.connection.take() {
            previous.close(false);
        }
        self.error = None;
        match Connection::connect(ctx, self.settings.clone()) {
            Ok(connection) => {
                self.connection = Some(connection);
                self.busy = true;
            }
            Err(_) => self.error = Some("Could not start the network client."),
        }
    }

    fn request(&mut self, request: Request) {
        let background = matches!(
            request,
            Request::Report(_) | Request::Stop(_) | Request::Retry
        );
        if self.connection.as_ref().is_some_and(|c| c.request(request)) {
            if !background {
                self.busy = true;
                self.error = None;
            }
        } else {
            self.error = Some("Disconnected. Please sign in again.");
        }
    }

    fn receive(&mut self) {
        while let Some(reply) = self.connection.as_ref().and_then(|c| c.rx.try_recv().ok()) {
            if !matches!(reply, Reply::Queue(_)) {
                self.busy = false;
            }
            match reply {
                Reply::Providers(providers) => self.page = Page::SignIn(providers),
                Reply::Authorize(url) => self.page = Page::Browser(url),
                Reply::Profiles(profiles) => {
                    self.profiles = profiles;
                    self.page = Page::Profiles;
                }
                Reply::Shelves(shelves) => {
                    self.library.shelves = shelves;
                    self.page = Page::Library;
                }
                Reply::Details(details) => self.library.details = Some(details),
                Reply::Play(session) => {
                    let result = self
                        .player
                        .as_mut()
                        .zip(session.resolved.primary_stream.as_option())
                        .map(|(player, stream)| player.stream(stream));
                    if matches!(result, Some(Ok(()))) {
                        self.playback = Some(Playback::new(session));
                    } else {
                        self.request(Request::Stop(None));
                        self.error = Some("Cannot open this stream. Check its HTTPS address.");
                    }
                }
                Reply::Queue(count) => self.pending = count,
                Reply::Error(message) => {
                    self.error = Some(message);
                    if matches!(self.page, Page::Browser(_)) {
                        self.page = Page::Connect;
                    }
                }
            }
        }
    }

    fn onboarding(&mut self, ui: &mut egui::Ui) {
        let width = (ui.available_width() - 78.).clamp(220., 410.);
        ui.vertical_centered(|ui| {
            ui.add_space(((ui.available_height() - 300.) * 0.40).max(0.));
            egui::Frame::new()
                .fill(CARD)
                .corner_radius(18)
                .inner_margin(26)
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.add_enabled_ui(!self.busy, |ui| self.form(ui));
                        if self.busy {
                            ui.spinner();
                        }
                    });
                });
        });
    }

    fn form(&mut self, ui: &mut egui::Ui) {
        match &self.page {
            Page::Connect => {
                style::heading(ui, "Connect to Suyori");
                style::hint(ui, "Enter the HTTPS address of your server.");
                ui.add_space(6.);
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.server_url)
                        .desired_width(f32::INFINITY)
                        .margin(12)
                        .hint_text("https://suyori.example.org"),
                );
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let button = ui.add_enabled(
                    !self.settings.server_url.trim().is_empty(),
                    style::primary("Connect"),
                );
                if button.clicked() || enter {
                    self.connect(ui.ctx());
                }
            }
            Page::SignIn(providers) => {
                style::heading(ui, "Sign in");
                if providers.is_empty() {
                    style::hint(
                        ui,
                        "This server has no compatible browser sign-in providers.",
                    );
                }
                let login = providers.iter().find_map(|provider| {
                    ui.add(style::primary(&provider.display_name))
                        .clicked()
                        .then(|| Request::Login(provider.plugin_id.clone()))
                });
                if let Some(request) = login {
                    self.request(request);
                }
            }
            Page::Browser(url) => {
                style::heading(ui, "Continue in your browser");
                style::hint(ui, "Check the identity provider before opening it.");
                ui.label(RichText::new(url.origin().ascii_serialization()).color(MINT));
                if ui.add(style::primary("Open browser")).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url.as_str()));
                }
                style::hint(ui, "This window will update when you finish signing in.");
            }
            Page::Profiles => {
                style::heading(ui, "Who’s watching?");
                if self.profiles.is_empty() {
                    style::hint(ui, "No profiles available for this account.");
                }
                let profile = self
                    .profiles
                    .iter()
                    .find(|p| ui.add(style::primary(&p.name)).clicked());
                if let Some(profile) = profile {
                    self.library = Library::new(profile.name.clone());
                    self.request(Request::Profile(profile.profile_id.clone()));
                }
            }
            Page::Library => {}
        }
    }

    fn stop(&mut self, ctx: &egui::Context) {
        if self.playback.take().is_none() {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        let sample = self.player.as_mut().and_then(|player| {
            let sample = player.state.progress();
            let _ = player.stop();
            sample
        });
        self.request(Request::Stop(sample));
    }

    fn disconnect(&mut self) {
        if let Some(connection) = self.connection.take() {
            connection.close(!self.profiles.is_empty());
        }
        self.page = Page::Connect;
        self.error = None;
        self.busy = false;
        self.profiles.clear();
        self.pending = 0;
        self.library = Library::default();
    }

    fn navigation(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            style::wordmark(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !matches!(self.page, Page::Connect) {
                    let label = if self.profiles.is_empty() {
                        "Cancel"
                    } else {
                        "Sign out"
                    };
                    if ui.button(label).clicked() {
                        self.disconnect();
                    }
                }
                if matches!(self.page, Page::Library)
                    && ui
                        .add_enabled(!self.busy, egui::Button::new(&self.library.profile))
                        .clicked()
                {
                    self.page = Page::Profiles;
                }
                if self.pending > 0
                    && ui
                        .button(format!("Sync {} pending", self.pending))
                        .clicked()
                {
                    self.request(Request::Retry);
                }
                if self.busy && matches!(self.page, Page::Library) {
                    ui.spinner();
                }
            });
        });
        if let Some(message) = self.error {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(egui::Color32::LIGHT_RED, message);
                if ui.small_button("Dismiss").clicked() {
                    self.error = None;
                }
            });
        }
    }
}

impl eframe::App for Application {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.receive();
        if let (Some(playback), Some(player)) = (&mut self.playback, &mut self.player) {
            match playback.ui(ctx, frame, player, &self.library.playing_title) {
                Ok(Action::Continue) => {}
                Ok(Action::Report(sample)) => self.request(Request::Report(sample)),
                Ok(Action::Finish) => self.stop(ctx),
                Err(_) => {
                    self.stop(ctx);
                    self.error =
                        Some("Playback failed. Check the media source and graphics driver.");
                }
            }
            return;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(style::INK).inner_margin(22))
            .show(ctx, |ui| {
                self.navigation(ui);
                if matches!(self.page, Page::Library) {
                    if let Some(request) = ui
                        .add_enabled_ui(!self.busy, |ui| self.library.ui(ui))
                        .inner
                    {
                        self.request(request);
                    }
                } else {
                    egui::ScrollArea::vertical().show(ui, |ui| self.onboarding(ui));
                }
            });
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if self.playback.is_some() {
            let sample = self
                .player
                .as_ref()
                .and_then(|player| player.state.progress());
            self.request(Request::Stop(sample));
        }
        self.player.take();
        self.disconnect();
    }
}
