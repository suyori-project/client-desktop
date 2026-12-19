#![forbid(unsafe_code)]

use eframe::egui::{self, Color32, RichText, Stroke, Ui};

pub(super) const INK: Color32 = Color32::from_rgb(12, 19, 28);
pub(super) const CARD: Color32 = Color32::from_rgb(25, 35, 48);
pub(super) const FAINT: Color32 = Color32::from_rgb(154, 177, 192);
pub(super) const TEXT: Color32 = Color32::from_rgb(237, 243, 250);
pub(super) const MINT: Color32 = Color32::from_rgb(110, 228, 202);

pub(super) fn setup(context: &egui::Context) {
    context.set_visuals(egui::Visuals::dark());
    context.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(10., 10.);
        style.spacing.button_padding = egui::vec2(14., 9.);
        style.spacing.interact_size.y = 32.;
        style.visuals.panel_fill = INK;
        style.visuals.window_fill = CARD;
        style.visuals.extreme_bg_color = INK;
        style.visuals.selection.bg_fill = Color32::from_rgb(22, 86, 81);
        style.visuals.hyperlink_color = MINT;
        style.visuals.widgets.inactive.bg_fill = CARD;
        style.visuals.widgets.inactive.weak_bg_fill = CARD;
        style.visuals.widgets.inactive.fg_stroke = Stroke::new(1_f32, TEXT);
        style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(47, 66, 80);
        style.visuals.widgets.hovered.bg_stroke = Stroke::new(1_f32, MINT);
        style.visuals.widgets.active.bg_stroke = Stroke::new(1_f32, MINT);
        for (key, size) in [
            (egui::TextStyle::Heading, 24.),
            (egui::TextStyle::Body, 15.),
            (egui::TextStyle::Button, 15.),
        ] {
            style
                .text_styles
                .insert(key, egui::FontId::proportional(size));
        }
    });
}

pub(super) fn primary(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(INK).strong())
        .fill(MINT)
        .corner_radius(9)
        .min_size(egui::vec2(110., 38.))
}

pub(super) fn wordmark(ui: &mut Ui) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(28., 28.), egui::Sense::hover());
        let center = rect.center();
        ui.painter().circle_filled(center, 14., MINT);
        let triangle = [(-3., -7.), (8., 0.), (-3., 7.)].map(|(x, y)| center + egui::vec2(x, y));
        ui.painter().add(egui::Shape::convex_polygon(
            triangle.to_vec(),
            INK,
            Stroke::NONE,
        ));
        ui.label(RichText::new("Suyori").strong().size(22.).color(TEXT));
    });
}

pub(super) fn heading(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).color(TEXT).size(25.).strong());
}

pub(super) fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(FAINT));
}
