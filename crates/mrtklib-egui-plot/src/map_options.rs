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
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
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
                        for preset in Preset::ALL { ui.selectable_value(&mut draft.tile_preset, preset, preset.label()); }
                    });
            });
            if draft.tile_preset == Preset::Custom {
                let label = ui.label("Tile URL ({z}/{x}/{y})");
                ui.add(layout::text_edit(ui, &mut draft.tile_url).desired_width(width)).labelled_by(label.id);
                let label = ui.label("Tile attribution");
                ui.add(layout::text_edit(ui, &mut draft.tile_attribution).desired_width(width)).labelled_by(label.id);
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
            let (min, max) = draft.tile_preset.zooms();
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Zoom {min}–{max}"));
                if !matches!(draft.tile_preset, Preset::OpenStreetMap | Preset::Custom) { ui.label("Japan and surrounding area"); }
                if let Some(link) = draft.tile_preset.terms() { ui.hyperlink_to("Provider terms", link); }
                else { ui.label("Follow your provider's terms, including attribution."); }
            });
            if osm {
                ui.label("OpenStreetMap access is best effort and may be blocked without notice. Providers needing an API key can be used through Custom.");
            }
            ui.add_enabled(!osm, egui::Checkbox::new(&mut draft.disk_cache, "Disk cache"))
                .on_disabled_hover_text(map_presets::CACHE_REASON);
            if osm && self.cache_required_note { ui.label("Disk cache was turned on because OpenStreetMap requires it."); }
            ui.label("Cache directory (empty = default)");
            ui.horizontal(|ui| {
                let browse_width = layout::button_size(ui, &["Browse..."]).x;
                let edit_width = (width - browse_width - ui.spacing().item_spacing.x).max(0.0);
                ui.add(layout::text_edit(ui, &mut draft.cache_directory).desired_width(edit_width));
                if ui.add_enabled(self.picker.is_none(), egui::Button::new("Browse...")).clicked() {
                    let ctx = ui.ctx().clone();
                    match FileDialog::open(Target::Directory, cache_path.as_ref().ok().cloned(), move || ctx.request_repaint()) {
                        Ok(picker) => self.picker = Some(picker),
                        Err(error) => { ui.colored_label(Color32::RED, mask(&error, &[])); }
                    }
                }
            });
            match cache_path {
                Ok(path) => { ui.label(mask(&format!("Cache: {}", path.display()), &[])); }
                Err(error) => { ui.colored_label(Color32::RED, mask(&error, &[])); }
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("Size cap");
                ui.add(egui::DragValue::new(&mut draft.cache_size_mb).suffix(" MB"));
                ui.label(match size {
                    Some(size) => format!("Current size: {:.2} MB", size as f64 / 1_000_000.0),
                    None => "Current size: available when Map is on".into(),
                });
                clear = ui.button("Clear cache").clicked();
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Freshness when the server gives none");
                ui.add(egui::DragValue::new(&mut draft.cache_fallback_days).suffix(" days"));
            });
            ui.checkbox(&mut draft.show_map_notice, "Show this notice when turning Map on");
        });
        clear
    }
}
