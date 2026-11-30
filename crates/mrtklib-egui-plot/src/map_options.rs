//! The same draft widgets are used in Options and the Map notice.
use crate::{
    map_presets::{self, Preset},
    settings::Options,
};
use eframe::egui::{self, Color32};
use mrtklib_egui_common::{
    file_dialog::{FileDialog, Target},
    layout,
};
use mrtklib_egui_supervisor::mask::mask;
use std::path::PathBuf;

const OSM_NOTE: &str = "OpenStreetMap access is best effort and may be blocked without notice. Providers needing an API key can be used through Custom.";
const ENABLED_NOTE: &str = "Disk cache was turned on because OpenStreetMap requires it.";
const DIRECTORY_LABEL: &str = "Cache directory (empty = default)";
const FRESHNESS_LABEL: &str = "Freshness when the server gives none";
const NOTICE_LABEL: &str = "Show this notice when turning Map on";
fn size_text(size: Option<u64>) -> String {
    match size {
        Some(size) => format!("Current size: {:.2} MB", size as f64 / 1_000_000.0),
        None => "Current size: available when Map is on".into(),
    }
}

fn note(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    ui.add(egui::Label::new(text).wrap())
}
fn note_link(ui: &mut egui::Ui, text: &str, url: &str) -> egui::Response {
    let response = ui
        .scope(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.hyperlink_to(text, url)
        })
        .inner;
    // Selectable hyperlink text is exposed as a Label by egui's text-selection
    // pass; preserve its link semantics after that pass has built the text runs.
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Link)
    });
    response
}

#[derive(Default)]
pub(crate) struct MapSection {
    pub cache_required_note: bool,
    picker: Option<FileDialog>,
}
impl MapSection {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        draft: &mut Options,
        width: f32,
        cache_path: Result<PathBuf, String>,
        size: Option<u64>,
    ) -> bool {
        let mut picker_error = None;
        if let Some(picker) = &self.picker {
            ui.ctx().request_repaint();
            match picker.poll() {
                Ok(Some(selection)) => {
                    if let Some(path) = selection.path {
                        draft.cache_directory = path.to_string_lossy().into_owned();
                    }
                    self.picker = None;
                }
                Err(error) => {
                    picker_error = Some(mask(&error, &[]));
                    self.picker = None;
                }
                Ok(None) => {}
            }
        }
        let mut clear = false;
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.horizontal(|ui| {
                ui.heading("Map");
                ui.label("?").on_hover_text(map_presets::MAP_NOTES);
            });
            ui.horizontal(|ui| {
                ui.label("Preset");
                let choices: Vec<_> = Preset::ALL.iter().map(|p| p.label()).collect();
                egui::ComboBox::from_id_salt("map preset")
                    .width(layout::combo_width(ui, &choices))
                    .height(layout::choice_height(ui, choices.len()))
                    .selected_text(draft.tile_preset.label())
                    .show_ui(ui, |ui| {
                        for preset in Preset::ALL {
                            ui.selectable_value(&mut draft.tile_preset, preset, preset.label());
                        }
                    });
            });
            if draft.tile_preset == Preset::Custom {
                let label = ui.label("Tile URL ({z}/{x}/{y})");
                ui.add(layout::text_edit(ui, &mut draft.tile_url).desired_width(width))
                    .labelled_by(label.id);
                let label = ui.label("Tile attribution");
                ui.add(layout::text_edit(ui, &mut draft.tile_attribution).desired_width(width))
                    .labelled_by(label.id);
            }
            let osm = draft.tile_preset == Preset::OpenStreetMap;
            if osm && !draft.disk_cache {
                draft.disk_cache = true;
                self.cache_required_note = true;
            }
            if let Some(link) = draft.tile_preset.attribution_link() {
                note_link(ui, draft.map_attribution(), link);
            } else {
                note(ui, format!("Attribution: {}", draft.map_attribution()));
            }
            for (range, credit) in draft.tile_preset.attribution_rule().extras {
                note(
                    ui,
                    format!("Zoom {}–{}: {credit}", range.start(), range.end()),
                );
            }
            let (min, max) = draft.tile_preset.zooms();
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Zoom {min}–{max}"));
                if !matches!(draft.tile_preset, Preset::OpenStreetMap | Preset::Custom) {
                    ui.label("Japan and surrounding area");
                }
                if let Some(link) = draft.tile_preset.terms() {
                    note_link(ui, "Provider terms", link);
                } else {
                    note(ui, "Follow your provider's terms, including attribution.");
                }
            });
            if osm {
                note(ui, OSM_NOTE);
            }
            ui.add_enabled(
                !osm,
                egui::Checkbox::new(&mut draft.disk_cache, "Disk cache"),
            )
            .on_disabled_hover_text(map_presets::CACHE_REASON);
            if osm && self.cache_required_note {
                note(ui, ENABLED_NOTE);
            }
            let directory_label = ui.label(DIRECTORY_LABEL);
            ui.horizontal(|ui| {
                let browse_width = layout::button_size(ui, &["Browse..."]).x;
                let edit_width = (width - browse_width - ui.spacing().item_spacing.x).max(0.0);
                ui.add(layout::text_edit(ui, &mut draft.cache_directory).desired_width(edit_width))
                    .labelled_by(directory_label.id);
                if ui
                    .add_enabled(self.picker.is_none(), egui::Button::new("Browse..."))
                    .clicked()
                {
                    let ctx = ui.ctx().clone();
                    match FileDialog::open(
                        Target::Directory,
                        cache_path.as_ref().ok().cloned(),
                        move || ctx.request_repaint(),
                    ) {
                        Ok(picker) => self.picker = Some(picker),
                        Err(error) => {
                            picker_error = Some(mask(&error, &[]));
                        }
                    }
                }
            });
            match cache_path {
                Ok(path) => {
                    let text = mask(&path.display().to_string(), &[]);
                    let label = ui.label("Resolved cache directory");
                    // A borrowed str is a read-only TextBuffer: selection and
                    // the single-line edit's horizontal scrolling remain active.
                    let mut value = text.as_str();
                    let response = ui
                        .add(
                            egui::TextEdit::singleline(&mut value)
                                .margin(ui.spacing().button_padding)
                                .desired_width(width),
                        )
                        .labelled_by(label.id);
                    ui.ctx()
                        .accesskit_node_builder(response.id, |node| node.set_read_only());
                }
                Err(error) => {
                    note(
                        ui,
                        egui::RichText::new(mask(&error, &[])).color(Color32::RED),
                    );
                }
            }
            ui.horizontal(|ui| {
                ui.label("Size cap");
                ui.add(egui::DragValue::new(&mut draft.cache_size_mb).suffix(" MB"));
                ui.label(size_text(size));
                clear = ui.button("Clear cache").clicked();
            });
            ui.horizontal(|ui| {
                ui.label(FRESHNESS_LABEL);
                ui.add(egui::DragValue::new(&mut draft.cache_fallback_days).suffix(" days"));
            });
            ui.checkbox(&mut draft.show_map_notice, NOTICE_LABEL);
            if let Some(error) = picker_error {
                note(ui, egui::RichText::new(error).color(Color32::RED));
            }
        });
        clear
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{
        Harness,
        kittest::{By, Queryable},
    };

    #[test]
    fn wrapped_links_remain_clickable_at_measured_field_width() {
        let text =
            "Read the provider's attribution and terms before fetching map tiles. ".repeat(8);
        for scale in [1.0, 1.6] {
            let mut styled = false;
            let label = text.clone();
            let mut h = Harness::builder()
                .with_size(
                    egui::vec2(crate::ui::INITIAL_SIZE[0], crate::ui::INITIAL_SIZE[1]) * scale,
                )
                .build_ui_state(
                    move |ui, width: &mut f32| {
                        if !styled {
                            mrtklib_egui_common::setup(ui.ctx());
                            ui.ctx().all_styles_mut(|style| {
                                for font in style.text_styles.values_mut() {
                                    font.size *= scale;
                                }
                            });
                            styled = true;
                        }
                        *width = layout::edit_width(ui, &["Provider attribution and terms"]);
                        ui.set_width(*width);
                        note_link(ui, &label, map_presets::GSI_TERMS);
                    },
                    0.0,
                );
            h.run();
            let link = h.get(By::new().role(egui::accesskit::Role::Link).label(&text));
            let tolerance = 1.0 / h.ctx.pixels_per_point();
            assert!(link.rect().width() <= *h.state() + tolerance);
            assert!(
                link.rect().height()
                    > h.ctx.global_style().text_styles[&egui::TextStyle::Body].size * 2.0
            );
            link.click();
            h.step();
            assert!(h.output().platform_output.commands.iter().any(|command| matches!(command,egui::OutputCommand::OpenUrl(url) if url.url == map_presets::GSI_TERMS)));
        }
    }

    #[test]
    fn section_errors_wrap_and_fixed_format_fields_keep_their_width() {
        let error = "The configured cache directory cannot be opened or written. ".repeat(25);
        for scale in [1.0, 1.6] {
            let mut styled = false;
            let message = error.clone();
            let mut h = Harness::builder()
                .with_size(
                    egui::vec2(crate::ui::INITIAL_SIZE[0], crate::ui::INITIAL_SIZE[1])
                        * (2.0 * scale),
                )
                .build_ui_state(
                    move |ui, state: &mut (MapSection, Options, f32)| {
                        if !styled {
                            mrtklib_egui_common::setup(ui.ctx());
                            ui.ctx().all_styles_mut(|style| {
                                for font in style.text_styles.values_mut() {
                                    font.size *= scale;
                                }
                            });
                            styled = true;
                        }
                        state.2 =
                            layout::text_width(ui, DIRECTORY_LABEL, egui::TextStyle::Body) * 3.0;
                        state
                            .0
                            .show(ui, &mut state.1, state.2, Err(message.clone()), None);
                    },
                    (
                        MapSection::default(),
                        Options {
                            tile_preset: Preset::Custom,
                            tile_url: format!(
                                "http://localhost/{{z}}/{{x}}/{{y}}?key={}",
                                "long-key".repeat(100)
                            ),
                            tile_attribution: "Provider attribution text. ".repeat(40),
                            cache_directory: "cache directory/".repeat(100),
                            ..Default::default()
                        },
                        0.0,
                    ),
                );
            h.run();
            let tolerance = 1.0 / h.ctx.pixels_per_point();
            let width = h.state().2;
            let message = h
                .get(By::new().role(egui::accesskit::Role::Label).label(&error))
                .rect();
            assert!(message.width() <= width + tolerance);
            assert!(
                message.height()
                    > h.ctx.global_style().text_styles[&egui::TextStyle::Body].size * 2.0
            );
            for label in ["Tile URL ({z}/{x}/{y})", "Tile attribution"] {
                assert!((h.get_by_label(label).rect().width() - width).abs() <= tolerance);
            }
            let directory = h.get_by_label(DIRECTORY_LABEL).rect();
            let browse = h.get_by_label("Browse...").rect();
            assert!((browse.right() - directory.left() - width).abs() <= tolerance);
            assert!(
                directory.height()
                    <= h.get_by_label("Tile attribution").rect().height() + tolerance
            );
        }
    }
}
