//! Server-defined shelves, catalog search and episode selection.
#![forbid(unsafe_code)]

use eframe::egui::{self, RichText, Ui};
use suyori_contracts::suyori::api::v1::{CanonicalMedia, GetMediaResponse, RenderedShelf};
use suyori_contracts::suyori::common::v1::MediaDomain;

use super::connection::Request;
use super::style::{self, CARD, FAINT, MINT, TEXT};

const TABS: [(&str, &str); 4] = [
    ("Home", "home"),
    ("Anime", "anime_home"),
    ("Shows", "shows_home"),
    ("Movies", "movies_home"),
];

#[derive(Default)]
pub(super) struct Library {
    pub shelves: Vec<RenderedShelf>,
    pub details: Option<Box<GetMediaResponse>>,
    pub profile: String,
    pub playing_title: String,
    tab: Option<usize>,
    query: String,
}

impl Library {
    pub fn new(profile: String) -> Self {
        Self {
            profile,
            tab: Some(0),
            ..Self::default()
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Option<Request> {
        let mut request = None;
        ui.horizontal_wrapped(|ui| {
            for (index, (label, placement)) in TABS.into_iter().enumerate() {
                if ui
                    .selectable_label(self.tab == Some(index), label)
                    .clicked()
                {
                    self.tab = Some(index);
                    self.details = None;
                    self.query.clear();
                    request = Some(Request::Browse(placement));
                }
            }
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Search the catalog")
                    .desired_width(200.)
                    .margin(8),
            );
            let submit = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Search").clicked() || submit) && !self.query.trim().is_empty() {
                self.tab = None;
                self.details = None;
                request = Some(Request::Search(self.query.trim().into()));
            }
        });
        ui.separator();
        if self.details.is_some() && ui.button("Back to results").clicked() {
            self.details = None;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                if let Some(details) = &self.details {
                    if let Some((media, episode, title)) = details_view(ui, details) {
                        self.playing_title = title;
                        request = Some(Request::Resolve(media, episode));
                    }
                } else if self.shelves.is_empty() {
                    style::hint(ui, "Nothing in this view yet. Try searching for a title.");
                } else {
                    for (index, shelf) in self.shelves.iter().enumerate() {
                        ui.add_space(8.);
                        style::heading(ui, &shelf.title);
                        if shelf.degraded {
                            style::hint(ui, "Some sources are temporarily unavailable.");
                        }
                        if shelf.items.is_empty() {
                            style::hint(ui, "No titles found.");
                        }
                        egui::ScrollArea::horizontal()
                            .id_salt(index)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    for media in &shelf.items {
                                        if title_button(ui, media) {
                                            request = Some(Request::Details(
                                                media.r#ref.canonical_id.clone(),
                                            ));
                                        }
                                    }
                                });
                            });
                    }
                }
            });
        request
    }
}

fn domain(media: &CanonicalMedia) -> &'static str {
    match media.r#ref.domain.as_known() {
        Some(MediaDomain::Anime) => "Anime",
        Some(MediaDomain::Show) => "Show",
        Some(MediaDomain::Movie) => "Movie",
        _ => "Media",
    }
}

fn name(media: &CanonicalMedia) -> &str {
    media
        .metadata
        .titles
        .iter()
        .map(|title| title.value.as_str())
        .find(|s| !s.trim().is_empty())
        .unwrap_or("Untitled")
}

fn title_button(ui: &mut Ui, media: &CanonicalMedia) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(204., 124.), egui::Sense::click());
    let bg = if response.hovered() || response.has_focus() {
        egui::Color32::from_rgb(37, 58, 74)
    } else {
        CARD
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 12., bg);
    let mut line = domain(media).to_uppercase();
    if let Some(year) = media.metadata.release_year {
        line.push_str(&format!("  /  {year}"));
    }
    painter.text(
        rect.min + egui::vec2(14., 14.),
        egui::Align2::LEFT_TOP,
        line,
        egui::FontId::proportional(12.),
        MINT,
    );
    let title = painter.layout(
        name(media).into(),
        egui::FontId::proportional(18.),
        TEXT,
        176.,
    );
    painter
        .with_clip_rect(rect.shrink(10.))
        .galley(rect.min + egui::vec2(14., 40.), title, TEXT);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(name(media))
        .clicked()
}

fn details_view(
    ui: &mut Ui,
    details: &GetMediaResponse,
) -> Option<(String, Option<String>, String)> {
    let media = details.media.as_option()?;
    let id = &media.r#ref.canonical_id;
    let title = name(media);
    ui.add_space(10.);
    ui.label(RichText::new(domain(media)).color(MINT));
    style::heading(ui, title);
    if !media.metadata.genres.is_empty() {
        ui.label(RichText::new(media.metadata.genres.join("   /   ")).color(FAINT));
    }
    if let Some(synopsis) = media.metadata.synopses.first() {
        ui.label(&synopsis.value);
    }
    ui.add_space(6.);
    if details.episodes.is_empty() {
        if ui.add(style::primary("Play")).clicked() {
            return Some((id.clone(), None, title.into()));
        }
        return None;
    }
    ui.label(RichText::new("Episodes").size(18.).color(TEXT));
    for episode in &details.episodes {
        let Some(reference) = episode.episode_ref.as_option() else {
            continue;
        };
        let mut label = match reference.season_number {
            Some(n) => format!("S{n}   E{}", reference.episode_number),
            None => format!("Episode {}", reference.episode_number),
        };
        if let Some(name) = episode.titles.first() {
            label.push_str(&format!("    {}", name.value));
        }
        if ui
            .add(
                egui::Button::new(format!("Play    {label}"))
                    .truncate()
                    .min_size(egui::vec2(ui.available_width(), 46.)),
            )
            .clicked()
        {
            return Some((
                id.clone(),
                Some(reference.canonical_episode_id.clone()),
                format!("{title}  /  {label}"),
            ));
        }
    }
    None
}
