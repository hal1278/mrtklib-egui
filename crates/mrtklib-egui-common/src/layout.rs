//! Content measurements used before laying out widgets, including the first frame.
use eframe::egui::{self, TextStyle};

pub fn text_width(ui: &egui::Ui, text: &str, style: TextStyle) -> f32 {
    ui.painter()
        .layout_no_wrap(
            text.into(),
            style.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
}

pub fn row_height(ui: &egui::Ui) -> f32 {
    ui.spacing().interact_size.y.max(
        ui.text_style_height(&TextStyle::Button)
            .max(ui.text_style_height(&TextStyle::Body))
            + ui.spacing().button_padding.y * 2.0,
    )
}

pub fn button_size(ui: &egui::Ui, labels: &[&str]) -> egui::Vec2 {
    egui::vec2(
        labels
            .iter()
            .map(|s| text_width(ui, s, TextStyle::Button))
            .fold(0.0, f32::max)
            + ui.spacing().button_padding.x * 2.0,
        row_height(ui),
    )
}

pub fn edit_width(ui: &egui::Ui, texts: &[&str]) -> f32 {
    texts
        .iter()
        .map(|s| text_width(ui, s, TextStyle::Body))
        .fold(ui.spacing().interact_size.x, f32::max)
        + ui.spacing().button_padding.x * 2.0
}

pub fn combo_width(ui: &egui::Ui, choices: &[&str]) -> f32 {
    button_size(ui, choices).x + ui.spacing().icon_width + ui.spacing().icon_spacing
}

pub fn choice_height(ui: &egui::Ui, count: usize) -> f32 {
    count as f32 * (row_height(ui) + ui.spacing().item_spacing.y)
}

/// Available modal content, after its frame and a style-derived gap on every side.
pub fn modal_size(ui: &egui::Ui) -> egui::Vec2 {
    (ui.ctx().content_rect().size()
        - egui::Frame::popup(ui.style()).total_margin().sum()
        - ui.spacing().item_spacing * 2.0)
        .max(egui::Vec2::ZERO)
}

/// Reserve heading, footer and an optional validation message outside a scrolling body.
pub fn modal_body_height(ui: &egui::Ui) -> f32 {
    (modal_size(ui).y
        - ui.text_style_height(&TextStyle::Heading)
        - row_height(ui)
        - ui.text_style_height(&TextStyle::Body)
        - ui.spacing().item_spacing.y * 4.0)
        .max(0.0)
}

/// Use style padding for edits as well as buttons.
pub fn text_edit<'a>(ui: &egui::Ui, text: &'a mut String) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(text).margin(ui.spacing().button_padding)
}

/// Anchor in the parent's inset so cached area sizes cannot move growing
/// contents outside the viewport on the first frame after a style change.
pub fn modal(ctx: &egui::Context, id: egui::Id) -> egui::Modal {
    let gap = ctx.global_style().spacing.item_spacing;
    egui::Modal::new(id).area(
        egui::Modal::default_area(id)
            .anchor(egui::Align2::LEFT_TOP, gap)
            .default_size((ctx.content_rect().size() - gap * 2.0).max(egui::Vec2::ZERO)),
    )
}
