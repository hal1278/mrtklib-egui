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

#[derive(Default)]
pub(crate) struct MapSection {
    pub cache_required_note: bool,
    picker: Option<FileDialog>,
}
impl MapSection {
    pub fn measured_width(
        ui: &egui::Ui,
        draft: &Options,
        cache_path: &Result<PathBuf, String>,
        size: Option<u64>,
    ) -> f32 {
        let text = |text: &str| layout::text_width(ui, text, egui::TextStyle::Body);
        let mut lines = vec![
            DIRECTORY_LABEL.to_owned(),
            NOTICE_LABEL.to_owned(),
            draft.map_attribution().to_owned(),
            match cache_path {
                Ok(path) => mask(&format!("Cache: {}", path.display()), &[]),
                Err(error) => mask(error, &[]),
            },
        ];
        if draft.tile_preset == Preset::OpenStreetMap {
            lines.extend([OSM_NOTE.into(), ENABLED_NOTE.into()]);
        }
        for (range, credit) in draft.tile_preset.attribution_rule().extras {
            lines.push(format!("Zoom {}–{}: {credit}", range.start(), range.end()));
        }
        let labels: Vec<_> = Preset::ALL.iter().map(|preset| preset.label()).collect();
        let text_width = lines.iter().map(|line| text(line)).fold(0.0, f32::max);
        text_width
            .max(layout::row_width(
                ui,
                &[text("Preset"), layout::combo_width(ui, &labels)],
            ))
            .max(layout::row_width(
                ui,
                &[
                    text(FRESHNESS_LABEL),
                    layout::edit_width(ui, &[&format!("{} days", draft.cache_fallback_days)]),
                ],
            ))
            .max(layout::row_width(
                ui,
                &[
                    text("Size cap"),
                    layout::edit_width(ui, &[&format!("{} MB", draft.cache_size_mb)]),
                    text(&size_text(size)),
                    layout::button_size(ui, &["Clear cache"]).x,
                ],
            ))
            + ui.spacing().icon_width
            + ui.spacing().icon_spacing
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        draft: &mut Options,
        width: f32,
        cache_path: Result<PathBuf, String>,
        size: Option<u64>,
    ) -> bool {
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
                    ui.colored_label(Color32::RED, mask(&error, &[]));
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
                ui.hyperlink_to(draft.map_attribution(), link);
            } else {
                ui.label(format!("Attribution: {}", draft.map_attribution()));
            }
            for (range, credit) in draft.tile_preset.attribution_rule().extras {
                ui.label(format!("Zoom {}–{}: {credit}", range.start(), range.end()));
            }
            let (min, max) = draft.tile_preset.zooms();
            ui.horizontal(|ui| {
                ui.label(format!("Zoom {min}–{max}"));
                if !matches!(draft.tile_preset, Preset::OpenStreetMap | Preset::Custom) {
                    ui.label("Japan and surrounding area");
                }
                if let Some(link) = draft.tile_preset.terms() {
                    ui.hyperlink_to("Provider terms", link);
                } else {
                    ui.label("Follow your provider's terms, including attribution.");
                }
            });
            if osm {
                ui.label(OSM_NOTE);
            }
            ui.add_enabled(
                !osm,
                egui::Checkbox::new(&mut draft.disk_cache, "Disk cache"),
            )
            .on_disabled_hover_text(map_presets::CACHE_REASON);
            if osm && self.cache_required_note {
                ui.label(ENABLED_NOTE);
            }
            ui.label(DIRECTORY_LABEL);
            ui.horizontal(|ui| {
                let browse_width = layout::button_size(ui, &["Browse..."]).x;
                let edit_width = (width - browse_width - ui.spacing().item_spacing.x).max(0.0);
                ui.add(layout::text_edit(ui, &mut draft.cache_directory).desired_width(edit_width));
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
                            ui.colored_label(Color32::RED, mask(&error, &[]));
                        }
                    }
                }
            });
            match cache_path {
                Ok(path) => {
                    ui.label(mask(&format!("Cache: {}", path.display()), &[]));
                }
                Err(error) => {
                    ui.colored_label(Color32::RED, mask(&error, &[]));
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
        });
        clear
    }
}
