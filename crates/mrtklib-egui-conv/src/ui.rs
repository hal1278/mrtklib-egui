//! Draw controls and forward actions. Process ownership stays in Controller.

use crate::{
    controller::Controller,
    file_dialog::{FileDialog, Target},
    settings::{ConvertOptions, FORMATS, OUTPUTS, SYSTEMS, TimeField, VERSIONS},
    signal_mask::{GROUPS, SignalMask},
};
use eframe::egui;
use mrtklib_egui_common::layout::{
    self, button_size, edit_width, row_height, text_edit, text_width,
};

pub(crate) const INITIAL_SIZE: [f32; 2] = [760.0, 700.0];
const ACTIONS: [&str; 6] = [
    "Convert",
    "Abort",
    "Options...",
    "Plot...",
    "Process...",
    "Exit",
];
const INTERVALS: [&str; 12] = [
    "0", "0.05", "0.1", "0.2", "0.25", "0.5", "1", "5", "10", "15", "30", "60",
];
const FREQUENCY_HELP: &str = "-f N takes the first N MRTKLIB frequency slots per system:\nGPS L1 L2 L5; GLONASS G1 G2; Galileo E1 E5a E5b E6 E5ab; QZSS L1 L5 L2 L6; SBAS L1 L5; BeiDou B1I B3 B2I/B2b B1C B2a; NavIC L5 S";
const HEADER_HELP: &str =
    "Slash-joined fields cannot contain '/' or empty fields before nonempty fields.";

pub(crate) struct Conv {
    controller: Controller,
    options: Option<ConvertOptions>,
    options_error: Option<String>,
    mask: Option<SignalMask>,
    mask_error: Option<String>,
    file_dialog: Option<FileDialog>,
    close_focused: bool,
}
impl Conv {
    pub fn new(ctx: &egui::Context) -> Self {
        let ctx = ctx.clone();
        Self::with_controller(Controller::new(move || ctx.request_repaint()))
    }
    fn with_controller(controller: Controller) -> Self {
        Self {
            controller,
            options: None,
            options_error: None,
            mask: None,
            mask_error: None,
            file_dialog: None,
            close_focused: false,
        }
    }

    fn main_controls(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.controller.settings;
        let before_input = s.input.clone();
        let before_naming = (s.directory_enabled, s.directory.clone());
        let mut browse = None;
        ui.horizontal(|ui| {
            time(ui, "Time Start (GPST)", &mut s.start);
            time(ui, "Time End (GPST)", &mut s.end);
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut s.interval_enabled, "Interval");
            ui.add_enabled_ui(s.interval_enabled, |ui| {
                ui.add(text_edit(ui, &mut s.interval).desired_width(edit_width(ui, &INTERVALS)));
                egui::ComboBox::from_id_salt("interval choices")
                    .selected_text("s")
                    .width(layout::combo_width(ui, &INTERVALS))
                    .height(layout::choice_height(ui, INTERVALS.len()))
                    .show_ui(ui, |ui| {
                        for choice in INTERVALS {
                            ui.selectable_value(&mut s.interval, choice.into(), choice);
                        }
                    });
            });
            ui.add_enabled_ui(false, |ui| {
                ui.checkbox(&mut false, "Unit");
                ui.add(text_edit(ui, &mut "24".to_owned()).desired_width(edit_width(ui, &["24"])));
                ui.label("H");
            })
            .response
            .on_disabled_hover_text("mrtk convert cannot split sessions into units");
        });
        ui.separator();
        ui.label("RTCM, RCV RAW or RINEX OBS");
        ui.horizontal(|ui| {
            ui.add(
                text_edit(ui, &mut s.input).desired_width(
                    (ui.available_width()
                        - button_size(ui, &["..."]).x
                        - text_width(ui, "Format", egui::TextStyle::Body)
                        - layout::combo_width(ui, &FORMATS.map(|f| f.0))
                        - ui.spacing().item_spacing.x * 3.0)
                        .max(0.0),
                ),
            );
            if ui.button("...").clicked() {
                browse = Some((Target::Input, s.input.clone()));
            }
            ui.label("Format");
            egui::ComboBox::from_id_salt("input format")
                .selected_text(FORMATS[s.format].0)
                .width(layout::combo_width(ui, &FORMATS.map(|f| f.0)))
                .height(layout::choice_height(ui, FORMATS.len()))
                .show_ui(ui, |ui| {
                    for (index, (label, _)) in FORMATS.iter().enumerate() {
                        ui.selectable_value(&mut s.format, index, *label);
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut s.directory_enabled, "Output Directory");
            ui.add_enabled_ui(s.directory_enabled, |ui| {
                ui.add(
                    text_edit(ui, &mut s.directory).desired_width(
                        (ui.available_width()
                            - button_size(ui, &["..."]).x
                            - ui.spacing().item_spacing.x)
                            .max(0.0),
                    ),
                );
                if ui.button("...").clicked() {
                    browse = Some((Target::Directory, s.directory.clone()));
                }
            });
        });
        if before_input != s.input {
            self.controller.refresh_outputs(true);
        } else if before_naming != (s.directory_enabled, s.directory.clone()) {
            self.controller.refresh_outputs(false);
        }
        let s = &mut self.controller.settings;
        ui.label("RINEX OBS/NAV/GNAV/HNAV/QNAV/LNAV/CNAV/INAV and SBS");
        for (row, (label, _, _)) in OUTPUTS.iter().enumerate() {
            ui.push_id(row, |ui| {
                ui.horizontal(|ui| {
                    let available = s.row_available(row);
                    ui.add_enabled_ui(available, |ui| {
                        ui.add_sized(
                            egui::vec2(output_label_width(ui), row_height(ui)),
                            egui::Checkbox::new(&mut s.outputs[row].enabled, *label),
                        )
                    })
                    .response
                    .on_disabled_hover_text(if row == 8 {
                        "SBS is unavailable for RINEX input"
                    } else {
                        "Separate navigation outputs require RINEX 2.x; Sep NAV is unavailable"
                    });
                    let enabled = s.output_enabled(row);
                    let width = (ui.available_width()
                        - button_size(ui, &["..."]).x
                        - ui.spacing().item_spacing.x)
                        .max(0.0);
                    if ui
                        .add_enabled(
                            enabled,
                            text_edit(ui, &mut s.outputs[row].path).desired_width(width),
                        )
                        .changed()
                    {
                        s.outputs[row].edited = true;
                    }
                    if ui.add_enabled(enabled, egui::Button::new("...")).clicked() {
                        browse = Some((Target::Output(row), s.outputs[row].path.clone()));
                    }
                })
            });
        }
        if let Some((target, path)) = browse {
            let ctx = ui.ctx().clone();
            match self
                .controller
                .dialog_hint(target, &path)
                .and_then(|hint| FileDialog::open(target, hint, move || ctx.request_repaint()))
            {
                Ok(dialog) => self.file_dialog = Some(dialog),
                Err(error) => self.controller.error = Some(error),
            }
        }
    }

    fn options_dialog(&mut self, ctx: &egui::Context) {
        let Some(draft) = &mut self.options else {
            return;
        };
        let mut ok = false;
        let mut cancel = false;
        let mut open_mask = false;
        let error = self
            .options_error
            .as_ref()
            .map(|error| mrtklib_egui_supervisor::mask::mask(error, &[]));
        layout::modal(ctx, egui::Id::new("conversion options")).show(ctx, |ui| {
            let width = options_width(ui);
            ui.set_width(width.min(layout::modal_size(ui).x));
            ui.set_max_height(layout::modal_size(ui).y);
            ui.heading("Options");
            layout::modal_body(ui, width, |ui| {
                ui.vertical(|ui| {
                    option_row(ui, "RINEX Ver", |ui| {
                        egui::ComboBox::from_id_salt("rinex version").selected_text(&draft.version).width(layout::combo_width(ui, &VERSIONS)).height(layout::choice_height(ui, VERSIONS.len())).show_ui(ui, |ui| {
                            for version in VERSIONS { ui.selectable_value(&mut draft.version, version.into(), version); }
                        });
                        disabled_check(ui, "Sep NAV", false, "mrtk convert cannot separate RINEX 3 navigation");
                    });
                    option_row(ui, "Station ID", |ui| {
                        ui.add_enabled(draft.rinex2_name, {
                            let sibling_width = text_width(ui, "RINEX2 Name", egui::TextStyle::Body) + ui.spacing().icon_width + ui.spacing().icon_spacing;
                            let width = short_edit_width(ui, "0000", &[sibling_width]);
                            text_edit(ui, &mut draft.station).desired_width(width)
                        }).on_disabled_hover_text("Station ID is passed only with RINEX2 Name");
                        ui.checkbox(&mut draft.rinex2_name, "RINEX2 Name");
                    });
                });
                ui.separator();
                let field_width = ((ui.available_width() - label_width(ui) - ui.spacing().item_spacing.x * 3.0) / 3.0).max(0.0);
                ui.vertical(|ui| {
                    option_row(ui, "RunBy/Obsrv/Agency", |ui| {
                        ui.add_enabled(false, text_edit(ui, &mut String::new()).desired_width(field_width)).on_disabled_hover_text("mrtk convert has no RunBy argument");
                        edits(ui, &mut draft.observer, field_width);
                    });
                    fields(ui, "Comment 1", std::slice::from_mut(&mut draft.comments[0]), 3.0 * field_width + ui.spacing().item_spacing.x * 2.0);
                    fields(ui, "Comment 2", std::slice::from_mut(&mut draft.comments[1]), 3.0 * field_width + ui.spacing().item_spacing.x * 2.0);
                    fields(ui, "Marker Name/#/Type", &mut draft.marker, field_width);
                    fields(ui, "Rec #/Type/Vers", &mut draft.receiver, field_width);
                    fields(ui, "Ant #/Type", &mut draft.antenna, field_width);
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(egui::vec2(label_width(ui), row_height(ui)), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add_enabled(false, egui::Checkbox::new(&mut false, "Approx Pos XYZ")).on_disabled_hover_text("Fixed position is unavailable: decoded station position may replace XYZ");
                        });
                        edits(ui, &mut draft.position, field_width);
                    }); ui.end_row();
                    fields(ui, "Antenna Delta H/E/N", &mut draft.delta, field_width);
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut draft.iono, "Iono Corr"); ui.checkbox(&mut draft.time_corr, "Time Corr"); ui.checkbox(&mut draft.leap_sec, "Leap Sec");
                    disabled_check(ui, "Phase Shift", false, "mrtk convert has no phase shift argument"); ui.checkbox(&mut draft.half_cycle, "Half Cyc Corr");
                });
                ui.label(HEADER_HELP);
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Observation Types");
                    for label in ["C", "L", "D", "S"] { disabled_check(ui, label, true, "All four observation types are always on in mrtk convert"); }
                    ui.label("Frequencies");
                    egui::ComboBox::from_id_salt("frequencies").selected_text(draft.frequencies.to_string()).width(layout::combo_width(ui, &["1", "2", "3", "4", "5"])).height(layout::choice_height(ui, 5)).show_ui(ui, |ui| {
                        for count in 1..=5 { ui.selectable_value(&mut draft.frequencies, count, count.to_string()); }
                    }).response.on_hover_text(FREQUENCY_HELP);
                    open_mask = ui.button("Mask...").clicked();
                });
                ui.group(|ui| {
                    ui.label("Satellite Systems");
                    ui.horizontal(|ui| { for (label, code) in SYSTEMS { ui.checkbox(draft.system_mut(code), label); } });
                });
                ui.vertical(|ui| {
                    fields(ui, "Excluded Satellites", std::slice::from_mut(&mut draft.excluded), 3.0 * field_width + ui.spacing().item_spacing.x * 2.0);
                    fields(ui, "Receiver Options", std::slice::from_mut(&mut draft.receiver_options), 3.0 * field_width + ui.spacing().item_spacing.x * 2.0);
                    option_row(ui, "Time Tolerance (s)", |ui| {
                        let width = short_edit_width(ui, "0.005", &[button_size(ui, &["Debug: OFF"]).x, button_size(ui, &["FCN..."]).x]);
                        ui.add(text_edit(ui, &mut draft.tolerance).desired_width(width));
                        ui.add_enabled(false, egui::Button::new("Debug: OFF")).on_disabled_hover_text("mrtk convert writes no trace file");
                        ui.add_enabled(false, egui::Button::new("FCN...")).on_disabled_hover_text("mrtk convert has no FCN argument");
                    });
                });
                if let Some(error) = &error { ui.colored_label(egui::Color32::DARK_RED, error); }
            });
            ui.horizontal(|ui| { ok = ui.button("OK").clicked(); cancel = ui.button("Cancel").clicked(); });
        });
        if open_mask {
            self.mask = Some(draft.signal_mask.clone());
            self.mask_error = None;
        } else if ok {
            match draft.validate() {
                Ok(()) => {
                    self.controller.settings.options = draft.clone();
                    self.controller.refresh_outputs(false);
                    self.options = None;
                    self.options_error = None;
                }
                Err(error) => self.options_error = Some(error),
            }
        } else if cancel {
            self.options = None;
            self.options_error = None;
        }
    }

    fn mask_dialog(&mut self, ctx: &egui::Context) {
        let Some(mask) = &mut self.mask else {
            return;
        };
        let mut ok = false;
        let mut cancel = false;
        layout::modal(ctx, egui::Id::new("signal mask")).show(ctx, |ui| {
            let cell_width = mask_cell_width(ui);
            let width = mask_width(ui);
            ui.set_width(width.min(layout::modal_size(ui).x));
            ui.set_max_height(layout::modal_size(ui).y);
            ui.heading("Signal Mask");
            layout::modal_body(ui, width, |ui| {
                for group in &GROUPS {
                    ui.group(|ui| {
                        ui.label(group.name);
                        for row in group.rows {
                            ui.horizontal(|ui| {
                                for code in *row {
                                    let mut checked = mask.checked(group, code);
                                    if ui
                                        .add_sized(
                                            egui::vec2(cell_width, row_height(ui)),
                                            egui::Checkbox::new(&mut checked, *code),
                                        )
                                        .changed()
                                    {
                                        mask.set_checked(group, code, checked);
                                    }
                                }
                            });
                        }
                    });
                }
                if let Some(error) = &self.mask_error {
                    ui.colored_label(egui::Color32::DARK_RED, error);
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Set All").clicked() {
                    mask.set_all(true);
                }
                if ui.button("Unset All").clicked() {
                    mask.set_all(false);
                }
                ok = ui.button("OK").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if ok {
            match mask.exclude_list() {
                Ok(_) => {
                    if let Some(options) = &mut self.options {
                        options.signal_mask = mask.clone();
                    }
                    self.mask = None;
                    self.mask_error = None;
                }
                Err(error) => self.mask_error = Some(error),
            }
        } else if cancel {
            self.mask = None;
            self.mask_error = None;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        // Close confirmation takes precedence; a native close request can arrive
        // while a different dialog is open.
        if self.controller.close_dialog {
            let mut wait = false;
            let mut kill = false;
            layout::modal(ctx, egui::Id::new("close conversion")).show(ctx, |ui| {
                let width = text_width(
                    ui,
                    "Killing the conversion may leave output files incomplete.",
                    egui::TextStyle::Body,
                )
                .max(text_width(
                    ui,
                    "Conversion is running",
                    egui::TextStyle::Heading,
                ))
                .max(
                    button_size(ui, &["Wait"]).x
                        + button_size(ui, &["Kill and close"]).x
                        + ui.spacing().item_spacing.x,
                );
                ui.set_width(width.min(layout::modal_size(ui).x));
                ui.heading("Conversion is running");
                layout::modal_body(ui, width, |ui| {
                    ui.label("Killing the conversion may leave output files incomplete.");
                });
                ui.horizontal(|ui| {
                    let button = ui.button("Wait");
                    if !self.close_focused {
                        button.request_focus();
                        self.close_focused = true;
                    }
                    wait = button.clicked();
                    kill = ui.button("Kill and close").clicked();
                });
            });
            if wait {
                self.controller.close_dialog = false;
                self.close_focused = false;
            }
            if kill {
                self.controller.kill_and_close();
            }
            return;
        }
        self.close_focused = false;
        if let Some(pending) = &self.controller.overwrite {
            let mut overwrite = false;
            let mut cancel = false;
            layout::modal(ctx, egui::Id::new("overwrite conversion outputs")).show(ctx, |ui| {
                let width = pending
                    .paths
                    .iter()
                    .map(|path| {
                        text_width(
                            ui,
                            &mrtklib_egui_supervisor::mask::mask(&path.to_string_lossy(), &[]),
                            egui::TextStyle::Body,
                        )
                    })
                    .fold(
                        text_width(ui, "Existing output files", egui::TextStyle::Heading),
                        f32::max,
                    );
                ui.set_width(width.min(layout::modal_size(ui).x));
                ui.heading("Existing output files");
                layout::modal_body(ui, width, |ui| {
                    for path in &pending.paths {
                        ui.label(mrtklib_egui_supervisor::mask::mask(
                            &path.to_string_lossy(),
                            &[],
                        ));
                    }
                });
                ui.horizontal(|ui| {
                    overwrite = ui.button("Overwrite").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
            if overwrite {
                self.controller.confirm_overwrite();
            } else if cancel {
                self.controller.overwrite = None;
            }
            return;
        }
        if self.mask.is_some() {
            self.mask_dialog(ctx);
        } else {
            self.options_dialog(ctx);
        }
    }

    pub fn update_logic(&mut self, ctx: &egui::Context) {
        if let Some(dialog) = &self.file_dialog {
            match dialog.poll() {
                Ok(None) => {}
                result => {
                    self.file_dialog = None;
                    match result {
                        Ok(Some(selection)) => {
                            if let Some(path) = selection.path {
                                match crate::file_dialog::selected_text(&path) {
                                    Ok(value) => match selection.target {
                                        Target::Input => {
                                            if self.controller.settings.input != value {
                                                self.controller.settings.input = value;
                                                self.controller.refresh_outputs(true);
                                            }
                                        }
                                        Target::Directory => {
                                            self.controller.settings.directory = value;
                                            self.controller.refresh_outputs(false);
                                        }
                                        Target::Output(row) => {
                                            self.controller.settings.outputs[row].path = value;
                                            self.controller.settings.outputs[row].edited = true;
                                        }
                                    },
                                    Err(error) => self.controller.error = Some(error),
                                }
                            }
                        }
                        Err(error) => self.controller.error = Some(error),
                        Ok(None) => unreachable!(),
                    }
                }
            }
        }
        self.controller.tick();
        if ctx.input(|input| input.viewport().close_requested()) {
            self.controller.request_close();
            if !self.controller.exit_done() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
        if self.controller.exit_done() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let minimum_width = self.minimum_width(ui);
        let locked = self.controller.busy()
            || self.controller.closing
            || self.controller.overwrite.is_some()
            || self.file_dialog.is_some();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let form = layout::scroll_area(
                ui,
                egui::ScrollArea::vertical()
                    .id_salt("main form")
                    .min_scrolled_height(0.0)
                    .max_height((ui.available_height() - footer_height(ui)).max(0.0)),
                [true, true],
                |ui| {
                    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                        node.set_label("Conversion form")
                    });
                    ui.add_enabled_ui(!locked, |ui| self.main_controls(ui));
                },
            );
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!locked, egui::Button::new("Convert"))
                    .clicked()
                {
                    self.controller.convert();
                }
                ui.add_enabled(false, egui::Button::new("Abort"))
                    .on_disabled_hover_text("cancel needs a progress mode in MRTKLIB");
                if ui
                    .add_enabled(!locked, egui::Button::new("Options..."))
                    .clicked()
                {
                    self.options = Some(self.controller.settings.options.clone());
                    self.options_error = None;
                }
                for label in ["Plot...", "Process..."] {
                    ui.add_enabled(false, egui::Button::new(label))
                        .on_disabled_hover_text("later");
                }
                if ui
                    .add_enabled(!self.controller.closing, egui::Button::new("Exit"))
                    .clicked()
                {
                    self.controller.request_close();
                    ctx.request_repaint();
                }
            });
            layout::minimum_window_size(
                ui,
                egui::vec2(minimum_width, form.content_size.y + footer_height(ui))
                    + egui::Frame::central_panel(ui.style()).total_margin().sum(),
            );
            let view = self.controller.view();
            ui.separator();
            ui.add(egui::Label::new(&view.message).truncate())
                .on_hover_text(&view.message);
            // Measure the displayed command before laying out either bottom area.
            // Long words fall back to character boundaries.
            let margin = ui.spacing().scroll.content_margin.sum();
            let width = (ui.available_width() - margin.x).max(0.0);
            let full = wrapped_preview(ui, self.controller.preview(), width);
            let between = separator_height(ui) + ui.spacing().item_spacing.y * 2.0;
            let preview_budget = (ui.available_height() - log_height(ui) - between).max(0.0);
            let scrolling = full.size().y + margin.y > preview_budget;
            let galley = if scrolling {
                wrapped_preview(
                    ui,
                    self.controller.preview(),
                    (width - ui.spacing().scroll.allocated_width()).max(0.0),
                )
            } else {
                full
            };
            let preview_height = (galley.size().y + margin.y).min(preview_budget);
            let log_height = (ui.available_height() - between - preview_height).max(log_height(ui));
            layout::scroll_area(
                ui,
                egui::ScrollArea::both()
                    .id_salt("stderr")
                    .min_scrolled_height(0.0)
                    .max_height(log_height)
                    .stick_to_bottom(true),
                [false, false],
                |ui| {
                    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                        node.set_label("Conversion log")
                    });
                    if view.dropped > 0 {
                        ui.label(format!("{} older output lines dropped", view.dropped));
                    }
                    for line in view.lines {
                        ui.monospace(line);
                    }
                },
            );
            ui.separator();
            layout::scroll_area(
                ui,
                egui::ScrollArea::vertical()
                    .id_salt("command preview")
                    .horizontal_scroll_offset(0.0)
                    .min_scrolled_height(0.0)
                    .max_height(preview_height)
                    .scroll_bar_visibility(if scrolling {
                        egui::scroll_area::ScrollBarVisibility::AlwaysVisible
                    } else {
                        egui::scroll_area::ScrollBarVisibility::AlwaysHidden
                    }),
                [false, true],
                |ui| {
                    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                        node.set_label("Command preview")
                    });
                    ui.add(egui::Label::new(galley).selectable(true));
                },
            );
        });
        self.dialogs(&ctx);
    }

    fn minimum_width(&self, ui: &egui::Ui) -> f32 {
        let s = &self.controller.settings;
        let gap = ui.spacing().item_spacing.x;
        let times =
            [("Time Start (GPST)", &s.start), ("Time End (GPST)", &s.end)].map(|(label, field)| {
                checkbox_width(ui, label).max(layout::row_width(
                    ui,
                    &[
                        edit_width(ui, &["2000/00/00", &field.date]),
                        edit_width(ui, &["00:00:00", &field.clock]),
                    ],
                ))
            });
        let interval = layout::row_width(
            ui,
            &[
                checkbox_width(ui, "Interval"),
                edit_width(ui, &INTERVALS),
                layout::combo_width(ui, &INTERVALS),
                checkbox_width(ui, "Unit"),
                edit_width(ui, &["24"]),
                text_width(ui, "H", egui::TextStyle::Body),
            ],
        );
        let path = edit_width(ui, &[""]);
        let browse = button_size(ui, &["..."]).x;
        let input = layout::row_width(
            ui,
            &[
                path,
                browse,
                text_width(ui, "Format", egui::TextStyle::Body),
                layout::combo_width(ui, &FORMATS.map(|f| f.0)),
            ],
        );
        let directory =
            layout::row_width(ui, &[checkbox_width(ui, "Output Directory"), path, browse]);
        let output = layout::row_width(ui, &[output_label_width(ui), path, browse]);
        let actions = ACTIONS.map(|label| button_size(ui, &[label]).x);
        [
            times.iter().sum::<f32>() + gap,
            interval,
            input,
            directory,
            output,
            layout::row_width(ui, &actions),
            text_width(ui, "RTCM, RCV RAW or RINEX OBS", egui::TextStyle::Body),
            text_width(
                ui,
                "RINEX OBS/NAV/GNAV/HNAV/QNAV/LNAV/CNAV/INAV and SBS",
                egui::TextStyle::Body,
            ),
        ]
        .into_iter()
        .fold(0.0, f32::max)
    }
}

impl eframe::App for Conv {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_logic(ctx);
    }
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
    fn on_exit(&mut self) {
        self.controller.save();
    }
}

fn time(ui: &mut egui::Ui, label: &str, field: &mut TimeField) {
    ui.vertical(|ui| {
        ui.checkbox(&mut field.enabled, label);
        ui.add_enabled_ui(field.enabled, |ui| {
            ui.horizontal(|ui| {
                let date_width = edit_width(ui, &["2000/00/00", &field.date]);
                let clock_width = edit_width(ui, &["00:00:00", &field.clock]);
                ui.add(
                    text_edit(ui, &mut field.date)
                        .hint_text("Y/M/D")
                        .desired_width(date_width),
                );
                ui.add(
                    text_edit(ui, &mut field.clock)
                        .hint_text("H:M:S")
                        .desired_width(clock_width),
                );
            })
        });
    });
}
fn left_label(ui: &mut egui::Ui, label: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(label_width(ui), row_height(ui)),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(label_width(ui));
            ui.label(label);
        },
    );
}

fn edits(ui: &mut egui::Ui, values: &mut [String], width: f32) {
    for value in values {
        ui.add(text_edit(ui, value).desired_width(width));
    }
}
fn fields(ui: &mut egui::Ui, label: &str, values: &mut [String], width: f32) {
    option_row(ui, label, |ui| edits(ui, values, width));
}
fn disabled_check(ui: &mut egui::Ui, label: &str, mut value: bool, reason: &str) {
    ui.add_enabled(false, egui::Checkbox::new(&mut value, label))
        .on_disabled_hover_text(reason);
}

#[cfg(test)]
#[path = "ui_tests.rs"]
mod tests;

fn label_width(ui: &egui::Ui) -> f32 {
    [
        "RINEX Ver",
        "Station ID",
        "RunBy/Obsrv/Agency",
        "Comment 1",
        "Comment 2",
        "Marker Name/#/Type",
        "Rec #/Type/Vers",
        "Ant #/Type",
        "Approx Pos XYZ",
        "Antenna Delta H/E/N",
        "Excluded Satellites",
        "Receiver Options",
        "Time Tolerance (s)",
    ]
    .iter()
    .map(|s| text_width(ui, s, egui::TextStyle::Body))
    .fold(0.0, f32::max)
        + ui.spacing().icon_width
        + ui.spacing().icon_spacing
}
fn output_label_width(ui: &egui::Ui) -> f32 {
    OUTPUTS
        .iter()
        .map(|(label, _, _)| text_width(ui, label, egui::TextStyle::Body))
        .fold(0.0, f32::max)
        + ui.spacing().icon_width
        + ui.spacing().icon_spacing
}
fn line_height(ui: &egui::Ui, text: &str, style: egui::TextStyle) -> f32 {
    egui::WidgetText::from(text)
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, style)
        .size()
        .y
}

fn separator_height(ui: &egui::Ui) -> f32 {
    ui.style()
        .separator_style(&Default::default(), Default::default())
        .spacing
}

fn wrapped_preview(ui: &egui::Ui, text: &str, width: f32) -> std::sync::Arc<egui::Galley> {
    egui::WidgetText::from(egui::RichText::new(text).monospace()).into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        width,
        egui::TextStyle::Monospace,
    )
}

fn preview_height(ui: &egui::Ui) -> f32 {
    // A single visible preview line is part of the native minimum. The complete
    // wrapped value uses the remaining space, then scrolls rather than growing it.
    line_height(ui, "Ag", egui::TextStyle::Monospace) + ui.spacing().scroll.content_margin.sum().y
}

fn log_height(ui: &egui::Ui) -> f32 {
    line_height(ui, "Ag", egui::TextStyle::Monospace) * 4.0
        + ui.spacing().item_spacing.y * 3.0
        + ui.spacing().scroll.content_margin.sum().y
        + ui.spacing().scroll.allocated_width()
}

fn footer_height(ui: &egui::Ui) -> f32 {
    let actions = ACTIONS
        .iter()
        .map(|label| line_height(ui, label, egui::TextStyle::Button))
        .fold(0.0, f32::max)
        + ui.spacing().button_padding.y * 2.0;
    // Fixed actions, message, four log lines and preview; three separators.
    // Eight top-level items have seven gaps, and four log lines have three.
    actions.max(ui.spacing().interact_size.y)
        + line_height(ui, "Ag", egui::TextStyle::Body)
        + log_height(ui)
        + preview_height(ui)
        + separator_height(ui) * 3.0
        + ui.spacing().item_spacing.y * 7.0
}

fn mask_cell_width(ui: &egui::Ui) -> f32 {
    GROUPS
        .iter()
        .flat_map(|group| group.rows)
        .flat_map(|row| row.iter())
        .map(|code| checkbox_width(ui, code))
        .fold(ui.spacing().interact_size.x, f32::max)
}

fn mask_width(ui: &egui::Ui) -> f32 {
    let cell = mask_cell_width(ui);
    let widest = GROUPS
        .iter()
        .flat_map(|group| group.rows)
        .map(|row| {
            cell * row.len() as f32
                + ui.spacing().item_spacing.x * row.len().saturating_sub(1) as f32
        })
        .fold(0.0, f32::max)
        + egui::Frame::group(ui.style()).total_margin().sum().x;
    options_width(ui).max(widest)
}

fn short_edit_width(ui: &egui::Ui, typical: &str, siblings: &[f32]) -> f32 {
    let remaining = ui.available_width()
        - siblings.iter().sum::<f32>()
        - ui.spacing().item_spacing.x * siblings.len() as f32;
    edit_width(ui, &[typical]).min(remaining.max(0.0))
}

fn option_row(ui: &mut egui::Ui, label: &str, fields: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        left_label(ui, label);
        fields(ui);
    });
}

fn checkbox_width(ui: &egui::Ui, text: &str) -> f32 {
    text_width(ui, text, egui::TextStyle::Body)
        + ui.spacing().icon_width
        + ui.spacing().icon_spacing
}

fn options_width(ui: &egui::Ui) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    let fields = label_width(ui) + 3.0 * edit_width(ui, &["-0000000.0000"]) + gap * 3.0;
    let corrections = [
        "Iono Corr",
        "Time Corr",
        "Leap Sec",
        "Phase Shift",
        "Half Cyc Corr",
    ]
    .iter()
    .map(|label| checkbox_width(ui, label))
    .sum::<f32>()
        + gap * 4.0;
    let observations = text_width(ui, "Observation Types", egui::TextStyle::Body)
        + ["C", "L", "D", "S"]
            .iter()
            .map(|label| checkbox_width(ui, label))
            .sum::<f32>()
        + text_width(ui, "Frequencies", egui::TextStyle::Body)
        + layout::combo_width(ui, &["1", "2", "3", "4", "5"])
        + button_size(ui, &["Mask..."]).x
        + gap * 7.0;
    let systems = SYSTEMS
        .iter()
        .map(|(label, _)| checkbox_width(ui, label))
        .sum::<f32>()
        + gap * (SYSTEMS.len() - 1) as f32
        + egui::Frame::group(ui.style()).total_margin().sum().x;
    fields
        .max(corrections)
        .max(observations)
        .max(systems)
        .max(text_width(ui, HEADER_HELP, egui::TextStyle::Body))
}
