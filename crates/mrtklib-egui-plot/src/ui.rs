//! RTKPLOT-like controls; file loading and data transformations stay in Controller.
use crate::{
    controller::Controller,
    data::{self, Sample},
    grid, map,
    map_options::MapSection,
    navigation::{self, Area, Bounds, DragMode, Range, Target as ViewTarget, Viewport},
    playback::{Fixes, Playback},
    settings::{GRID_FORMATS, ORIGIN_RANGES, ORIGINS, Options, PLOTS, SIZES, TEXT_SIZE_RANGE},
    summary, time,
};
use eframe::egui::{self, Color32};
use egui_plot::{AxisHints, Line, LineStyle, Plot, PlotBounds, PlotPoint, Points};
use mrtklib_egui_common::file_dialog::{FileDialog, Target};
use mrtklib_egui_common::layout::{self, button_size, row_height, text_width};
use mrtklib_egui_plotkit::{ecef_to_llh, enu_to_ecef, horizontal_rms, solution_style, statistics};
use mrtklib_egui_supervisor::mask::mask;

pub(crate) const INITIAL_SIZE: [f32; 2] = [1000.0, 760.0];
pub(crate) struct PlotApp {
    controller: Controller,
    dialog: Option<(usize, FileDialog)>,
    discard_dialog: bool,
    options: Option<Options>,
    options_error: Option<String>,
    #[cfg(test)]
    options_body: egui::Rect,
    map_notice: Option<Options>,
    map_section: MapSection,
    viewport: Viewport,
    geometry: Option<Geometry>,
    drag: Option<Drag>,
    load_revision: u64,
    revision: u64,
    selected: Option<(usize, usize)>,
    playback: Playback,
    cursor_drag: bool,
    scroll_drag_offset: Option<f32>,
    hovered: Option<(usize, usize)>,
    cursor: Option<(usize, [f64; 2])>,
    status_width: f32,
    /// Last LLH/ENU fit decision with the width and sample revision it was made for.
    coordinate_fit: Option<(f32, u64, bool)>,
    status_measure: Option<(egui::Painter, egui::FontId)>,
    info_open: bool,
    errors: Vec<String>,
    rate_drafts: [String; 2],
    tiles: map::TileLayer,
}
#[derive(Clone, Copy)]
struct Geometry {
    kind: usize,
    canvas: egui::Rect,
    frames: [Option<egui::Rect>; 3],
}
impl Geometry {
    fn wheel_area(self, point: egui::Pos2) -> Area {
        let area = self.area(point);
        if area != Area::Outside || !self.canvas.contains(point) {
            return area;
        }
        // Each panel has time labels below its frame. Extend only the wheel
        // mapping to these bands; RTKPLOT's drag/double-click areas stay intact.
        if let Some(frame) = self
            .frames
            .iter()
            .flatten()
            .rev()
            .find(|frame| point.y > frame.bottom())
            && (frame.left()..=frame.right()).contains(&point.x)
        {
            Area::Time
        } else {
            Area::Outside
        }
    }
    fn area(self, point: egui::Pos2) -> Area {
        if !self.canvas.contains(point) {
            return Area::Outside;
        }
        if self.kind == 0 {
            return Area::Graph(0);
        }
        for (i, frame) in self.frames.iter().enumerate() {
            let Some(frame) = frame else {
                continue;
            };
            if (frame.top()..=frame.bottom()).contains(&point.y) {
                return if point.x < frame.left() {
                    Area::Left(i)
                } else if point.x > frame.right() {
                    Area::Right(i)
                } else {
                    Area::Graph(i)
                };
            }
        }
        if let Some(frame) = self.frames.iter().rev().flatten().next()
            && point.y > frame.bottom()
            && (frame.left()..=frame.right()).contains(&point.x)
        {
            Area::Time
        } else {
            Area::Outside
        }
    }
    fn frame(self, target: ViewTarget) -> egui::Rect {
        let component = match target {
            ViewTarget::Both(i) | ViewTarget::Vertical(i) => i,
            _ => self.frames.iter().position(Option::is_some).unwrap_or(0),
        };
        self.frames[component].unwrap_or(self.canvas)
    }
}
struct Drag {
    target: ViewTarget,
    mode: DragMode,
    start: egui::Pos2,
    bounds: Bounds,
    pixels: [f64; 2],
    button: egui::PointerButton,
    horizontal_offset: f64,
}
impl PlotApp {
    pub fn new(ctx: &egui::Context) -> Self {
        let ctx = ctx.clone();
        Self::with_controller(Controller::new(move || ctx.request_repaint()))
    }
    fn with_controller(controller: Controller) -> Self {
        Self {
            controller,
            dialog: None,
            discard_dialog: false,
            options: None,
            options_error: None,
            #[cfg(test)]
            options_body: egui::Rect::NOTHING,
            map_notice: None,
            map_section: MapSection::default(),
            viewport: Viewport::default(),
            geometry: None,
            drag: None,
            load_revision: 0,
            revision: 0,
            selected: None,
            playback: Playback::default(),
            cursor_drag: false,
            scroll_drag_offset: None,
            hovered: None,
            cursor: None,
            status_width: INITIAL_SIZE[0],
            coordinate_fit: None,
            status_measure: None,
            info_open: false,
            errors: Vec::new(),
            rate_drafts: Default::default(),
            tiles: Default::default(),
        }
    }
    fn update_logic(&mut self, ctx: &egui::Context) {
        self.remember_error();
        self.tiles.configure_options(
            &self.controller.settings.options,
            self.controller
                .cache_path(&self.controller.settings.options),
        );
        if !self.controller.settings.map
            || self.controller.settings.plot != 0
            || self.map_disabled_reason().is_some()
        {
            self.tiles.pause();
        }
        self.tiles.poll(ctx);
        self.controller.poll();
        if let Some((slot, dialog)) = &self.dialog {
            let slot = *slot;
            match dialog.poll() {
                Ok(Some(selection)) => {
                    self.dialog = None;
                    if !std::mem::take(&mut self.discard_dialog)
                        && let Some(path) = selection.path
                    {
                        self.controller.open(slot, path);
                    }
                }
                Err(e) => {
                    self.dialog = None;
                    self.controller.error = Some(e);
                }
                Ok(None) => {}
            }
        }
        let paths: Vec<_> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if paths.len() == 1 {
            self.controller
                .open(self.controller.selection.primary(), paths[0].clone());
        } else if paths.len() > 1 {
            self.controller.error = Some("Open one solution file at a time".into());
        }
        if self.load_revision != self.controller.load_revision {
            self.load_revision = self.controller.load_revision;
            self.playback.indices = [0; 2];
            if self.controller.settings.options.auto_fit && self.controller.settings.plot <= 1 {
                self.playback.fix_horizontal = false;
            }
            self.viewport.loaded(
                self.controller.settings.plot,
                self.controller.settings.options.auto_fit,
                self.controller.settings.options.y_range,
                self.time_extent(),
                &self.controller.samples,
            );
        }
        if self.revision != self.controller.revision {
            self.revision = self.controller.revision;
            self.hovered = None;
        }
        let slot = self.controller.selection.primary();
        self.playback.tick(
            ctx.input(|i| i.time),
            &self.controller.settings.options,
            slot,
            self.playback_count(),
        );
        self.sync_selection();
        if self.playback.animating && self.controller.settings.options.ref_cycle > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(u64::from(
                self.controller.settings.options.ref_cycle,
            )));
        }
    }
    fn data_selected(&self) -> bool {
        self.controller.selection.difference || self.controller.selection.data.iter().any(|on| *on)
    }
    fn cursor_time(&self) -> Option<f64> {
        if !self.playback.show_track
            || !self.data_selected()
            || (self.controller.settings.plot == 2 && self.controller.selection.difference)
        {
            return None;
        }
        self.current_sample().map(|s| s.time)
    }
    fn playback_count(&self) -> usize {
        self.controller
            .dataset_at(self.controller.selection.primary())
            .map_or(0, |d| d.points.len())
    }
    fn sync_selection(&mut self) {
        let slot = self.controller.selection.primary();
        let count = self.playback_count();
        self.playback.indices[slot] = self.playback.indices[slot].min(count.saturating_sub(1));
        self.selected = (count > 0).then_some((
            if self.controller.selection.difference {
                2
            } else {
                slot
            },
            self.playback.indices[slot],
        ));
    }
    fn playback_marks(&self) -> Vec<Sample> {
        if self.playback.show_track
            && !(self.controller.settings.plot != 0 && self.controller.selection.difference)
        {
            let unfiltered = if self.controller.selection.difference {
                data::difference(
                    &self.controller.all_samples[0],
                    &self.controller.all_samples[1],
                    0,
                )
            } else {
                self.controller
                    .all_samples
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| self.controller.selection.data[*i])
                    .flat_map(|(_, v)| v.iter().cloned())
                    .collect()
            };
            selected_marks(&unfiltered, self.selected)
                .into_iter()
                .map(|i| unfiltered[i].clone())
                .collect::<Vec<_>>()
        } else {
            vec![]
        }
    }
    fn current_sample(&self) -> Option<Sample> {
        let (source, index) = self.selected?;
        // In difference mode Gnd Trk and Position follow the displayed difference. RTKPLOT
        // follows solution 1 on Position (`plotdraw.cpp:609-620`), which leaves the difference
        // out of view for moving data.
        if source == 2 && self.controller.settings.plot != 2 {
            data::difference(
                &self.controller.all_samples[0],
                &self.controller.all_samples[1],
                0,
            )
            .into_iter()
            .find(|s| s.index == index)
        } else {
            self.controller.all_samples[self.controller.selection.primary()]
                .iter()
                .find(|s| s.index == index)
                .cloned()
        }
    }
    /// With Show Track, one line per shown dataset for the current epoch, so the status keeps
    /// the line count of the summaries: Data 2 at the Data 1 time within 2*DTTOL (the mark
    /// rule), or the matched difference. RTKPLOT shows only the selected solution
    /// (`plotinfo.cpp:18-23`).
    fn current_epoch_lines(&self) -> Vec<String> {
        let Some((_, index)) = self.selected.filter(|_| self.data_selected()) else {
            return vec![];
        };
        let c = &self.controller;
        if c.selection.difference {
            let line = data::difference(&c.all_samples[0], &c.all_samples[1], 0)
                .into_iter()
                .find(|s| s.index == index)
                .map_or_else(
                    || "[1-2] no matched epoch".to_owned(),
                    |s| self.sample_status(&s).0,
                );
            return vec![line];
        }
        let primary = c.selection.primary();
        let Some(current) = c.all_samples[primary].iter().find(|s| s.index == index) else {
            return vec![];
        };
        let mut lines = vec![self.sample_status(current).0];
        if primary == 0 && c.selection.data[1] {
            let companion = c.all_samples[1]
                .iter()
                .filter(|s| (s.time_ns - current.time_ns).abs() < 50_000_000)
                .min_by_key(|s| (s.time_ns - current.time_ns).abs());
            lines.push(companion.map_or_else(
                || "[2] no epoch within 0.05 s".to_owned(),
                |s| self.sample_status(s).0,
            ));
        }
        lines
    }
    fn fixes(&self) -> Fixes {
        self.playback.fixes(
            self.controller.settings.plot,
            self.data_selected() && self.playback_count() > 0,
        )
    }
    fn follow_epoch(&mut self) {
        if let Some(s) = self.current_sample() {
            self.fixes().follow(
                &mut self.viewport,
                s.time,
                std::array::from_fn(|i| s.component(i)),
            );
        }
    }
    fn playback_controls(&mut self, ui: &mut egui::Ui) {
        let data = self.data_selected() && self.playback_count() > 0;
        if enabled_icon(ui, "Show Track", 3, self.playback.show_track, data).clicked() {
            self.playback.set_show_track(!self.playback.show_track);
        }
        let kind = self.controller.settings.plot;
        let fixed = data && self.playback.show_track;
        if kind == 0 {
            if enabled_icon(ui, "Fix Center", 4, self.playback.fix_center, fixed).clicked() {
                self.playback.fix_center = !self.playback.fix_center;
            }
        } else {
            if enabled_icon(ui, "Fix Horiz", 5, self.playback.fix_horizontal, fixed).clicked() {
                self.playback.fix_horizontal = !self.playback.fix_horizontal;
                self.playback.horizontal_offset = 0.0;
            }
            if kind == 1
                && enabled_icon(ui, "Fix Vert", 6, self.playback.fix_vertical, fixed).clicked()
            {
                self.playback.fix_vertical = !self.playback.fix_vertical;
            }
        }
        if data
            && self.playback.show_track
            && toggle_icon(ui, "Animate", 7, self.playback.animating).clicked()
        {
            self.playback
                .set_animating(!self.playback.animating, ui.input(|i| i.time));
        }
    }
    fn time_scroll(&mut self, ui: &mut egui::Ui) {
        let count = self.playback_count();
        if !self.playback.show_track || count == 0 || !self.data_selected() {
            return;
        }
        // Below the toolbar, as RTKPLOT keeps it in the toolbar panel (`plotmain.dfm:1575-1697`).
        egui::Panel::top("time scroll")
            .exact_size(row_height(ui) + panel_margin(ui).y)
            .show(ui, |ui| {
                let slot = self.controller.selection.primary();
                ui.horizontal(|ui| {
                    if ui
                        .small_button("◀")
                        .on_hover_text("Previous epoch")
                        .clicked()
                    {
                        self.playback.indices[slot] = self.playback.indices[slot].saturating_sub(1);
                    }
                    let width = (ui.available_width()
                        - button_size(ui, &["▶"]).x
                        - ui.spacing().item_spacing.x)
                        .max(0.0);
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(width, row_height(ui)),
                        egui::Sense::click_and_drag(),
                    );
                    let thumb_width = rect.height().min(width);
                    let travel = width - thumb_width;
                    let fraction =
                        self.playback.indices[slot] as f32 / count.saturating_sub(1).max(1) as f32;
                    let thumb = egui::Rect::from_min_size(
                        rect.min + egui::vec2(fraction * travel, 0.0),
                        egui::vec2(thumb_width, rect.height()),
                    );
                    let painter = ui.painter();
                    painter.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
                    painter.rect_filled(
                        thumb,
                        ui.visuals().widgets.inactive.corner_radius,
                        ui.visuals().widgets.inactive.bg_fill,
                    );
                    painter.rect_stroke(
                        thumb,
                        1.0,
                        ui.visuals().widgets.inactive.bg_stroke,
                        egui::StrokeKind::Inside,
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::slider(
                            ui.is_enabled(),
                            self.playback.indices[slot] as f64,
                            "Time Scroll",
                        )
                    });
                    if ui.input(|i| i.pointer.primary_pressed())
                        && response.contains_pointer()
                        && let Some(pos) = response.interact_pointer_pos()
                        && thumb.contains(pos)
                    {
                        self.scroll_drag_offset = Some(pos.x - thumb.left());
                    }
                    if response.dragged()
                        && let Some(offset) = self.scroll_drag_offset
                        && let Some(pos) = response.interact_pointer_pos()
                    {
                        self.playback.indices[slot] =
                            (((pos.x - rect.left() - offset) / travel.max(1.0)).clamp(0.0, 1.0)
                                * count.saturating_sub(1) as f32)
                                .round() as usize;
                    } else if response.clicked()
                        && let Some(pos) = response.interact_pointer_pos()
                    {
                        if pos.x < thumb.left() {
                            self.playback.indices[slot] =
                                self.playback.indices[slot].saturating_sub(10);
                        } else if pos.x > thumb.right() {
                            self.playback.indices[slot] = self.playback.indices[slot]
                                .saturating_add(10)
                                .min(count - 1);
                        }
                    }
                    if !ui.input(|i| i.pointer.primary_down()) {
                        self.scroll_drag_offset = None;
                    }
                    if ui.small_button("▶").on_hover_text("Next epoch").clicked() {
                        self.playback.indices[slot] =
                            (self.playback.indices[slot] + 1).min(count - 1);
                    }
                });
            });
        self.sync_selection();
    }
    fn time_extent(&self) -> Option<Range> {
        let data = self
            .controller
            .dataset_at(self.controller.selection.primary())?;
        let o = &self.controller.settings.options;
        Some(Range::new(
            crate::controller::display_time(data.points.first()?.time, o),
            crate::controller::display_time(data.points.last()?.time, o),
        ))
    }
    fn mouse(&mut self, ui: &egui::Ui) {
        let Some(geometry) = self
            .geometry
            .filter(|g| g.kind == self.controller.settings.plot)
        else {
            return;
        };
        if self.options.is_some() || !ui.is_enabled() {
            self.drag = None;
            self.cursor_drag = false;
            return;
        }
        let (pointer, events) = ui.input(|i| (i.pointer.clone(), i.raw.events.clone()));
        let Some(point) = pointer.latest_pos() else {
            self.drag = None;
            return;
        };
        let active_layer = ui.ctx().layer_id_at(point) == Some(ui.layer_id());
        let area = if active_layer {
            geometry.area(point)
        } else {
            Area::Outside
        };
        let track = geometry.kind == 0;
        let fixes = self.fixes();
        let wheel_area = if active_layer {
            geometry.wheel_area(point)
        } else {
            Area::Outside
        };
        let line_speed = ui
            .ctx()
            .options(|o| o.input_options.line_scroll_speed.max(1.0));
        let moved = events
            .iter()
            .any(|event| matches!(event, egui::Event::PointerMoved(_)));
        if !ui.ctx().egui_wants_keyboard_input() {
            for event in &events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                {
                    if modifiers.alt {
                        continue;
                    }
                    let direction = match key {
                        egui::Key::ArrowUp => 1,
                        egui::Key::ArrowDown => 2,
                        egui::Key::ArrowLeft => 3,
                        egui::Key::ArrowRight => 4,
                        _ => continue,
                    };
                    let pixels = geometry.frame(if track {
                        ViewTarget::Track
                    } else {
                        ViewTarget::Both(0)
                    });
                    let fact = if modifiers.shift { 1.0 } else { 10.0 };
                    if track {
                        let mut b = self.viewport.track;
                        if modifiers.ctrl && direction <= 2 {
                            let factor = if direction == 1 { 1.0 / 1.05 } else { 1.05 };
                            b.x = b.x.scaled(b.x.center(), factor, f64::from(pixels.width()));
                            b.y = b.y.scaled(b.y.center(), factor, f64::from(pixels.height()));
                        } else if !modifiers.ctrl && !fixes.horizontal {
                            if direction <= 2 {
                                b.y = b.y.translated(
                                    if direction == 1 { fact } else { -fact } * b.y.span()
                                        / f64::from(pixels.height()),
                                );
                            } else {
                                b.x = b.x.translated(
                                    if direction == 3 { -fact } else { fact } * b.x.span()
                                        / f64::from(pixels.width()),
                                );
                            }
                        }
                        self.viewport.set_bounds(ViewTarget::Track, b);
                    } else if direction >= 3 {
                        let r = self.viewport.time;
                        if modifiers.ctrl {
                            self.viewport.time = r.scaled(
                                r.center(),
                                if direction == 3 { 1.05 } else { 1.0 / 1.05 },
                                f64::from(pixels.width()),
                            );
                        } else if !fixes.horizontal {
                            self.viewport.time = r.translated(
                                if direction == 3 { -fact } else { fact } * r.span()
                                    / f64::from(pixels.width()),
                            );
                        }
                    } else {
                        for (i, range) in self.viewport.vertical.iter_mut().enumerate() {
                            if modifiers.ctrl {
                                *range = range.scaled(
                                    range.center(),
                                    if direction == 1 { 1.0 / 1.05 } else { 1.05 },
                                    f64::from(pixels.height()),
                                );
                            } else if i != 0 || !fixes.vertical {
                                *range = range.translated(
                                    if direction == 1 { fact } else { -fact } * range.span()
                                        / f64::from(pixels.height()),
                                );
                            }
                        }
                    }
                }
            }
        }
        for event in events {
            if let egui::Event::MouseWheel { unit, delta, .. } = event
                && let Some(target) = navigation::wheel_target(track, wheel_area)
            {
                let rect = geometry.frame(target);
                let pixels = [
                    f64::from(rect.width().max(1.0)),
                    f64::from(rect.height().max(1.0)),
                ];
                let notches = f64::from(match unit {
                    egui::MouseWheelUnit::Line => delta.y,
                    egui::MouseWheelUnit::Point => delta.y / line_speed,
                    egui::MouseWheelUnit::Page => delta.y * geometry.canvas.height() / line_speed,
                });
                self.viewport.wheel(target, notches, pixels);
            }
        }
        if pointer.button_pressed(egui::PointerButton::Primary)
            && area != Area::Outside
            && self.playback.show_track
        {
            if track && !self.controller.selection.difference {
                let rect = geometry.frame(ViewTarget::Track);
                let bounds = self.viewport.track;
                let slot = self.controller.selection.primary();
                let radius = (self.controller.settings.options.mark_size / 2 + 2) as f32;
                let hit = self.controller.all_samples[slot]
                    .iter()
                    .filter(|s| self.controller.settings.qualities.visible(s.quality))
                    .find(|s| {
                        let pos = egui::pos2(
                            rect.left()
                                + ((s.enu[0] - bounds.x.min) / bounds.x.span()) as f32
                                    * rect.width(),
                            rect.bottom()
                                - ((s.enu[1] - bounds.y.min) / bounds.y.span()) as f32
                                    * rect.height(),
                        );
                        pos.distance_sq(point) <= radius * radius
                    });
                if let Some(s) = hit {
                    self.playback.indices[slot] = s.index;
                    self.sync_selection();
                    self.drag = None;
                    return;
                }
            } else if !track
                && !fixes.horizontal
                && let Some(sample) = self.current_sample()
                && let Some(frame) = geometry.frames.iter().flatten().next()
            {
                // Anywhere on the time cursor line of any panel, within five pixels; RTKPLOT
                // uses a handle at the top of the first panel only (`plotmain.cpp:1509-1523`).
                let x = frame.left()
                    + ((sample.time - self.viewport.time.min) / self.viewport.time.span()) as f32
                        * frame.width();
                self.cursor_drag = (point.x - x).abs() < 5.0
                    && geometry
                        .frames
                        .iter()
                        .flatten()
                        .any(|f| (f.top()..=f.bottom()).contains(&point.y));
            }
        }
        if self.cursor_drag {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            if let Some(frame) = geometry.frames.iter().flatten().next() {
                let time = self.viewport.time.min
                    + f64::from((point.x - frame.left()) / frame.width())
                        * self.viewport.time.span();
                let slot = self.controller.selection.primary();
                if let Some(data) = self.controller.dataset_at(slot) {
                    self.playback.indices[slot] = data
                        .points
                        .partition_point(|p| {
                            crate::controller::display_time(
                                p.time,
                                &self.controller.settings.options,
                            ) < time
                        })
                        .min(data.points.len().saturating_sub(1));
                }
                self.sync_selection();
            }
            self.drag = None;
            if !pointer.primary_down() {
                self.cursor_drag = false;
            }
            return;
        }
        for (button, mode) in [
            (egui::PointerButton::Primary, DragMode::Pan),
            (egui::PointerButton::Secondary, DragMode::Scale),
        ] {
            let start = pointer.press_origin().unwrap_or(point);
            let start_area = if ui.ctx().layer_id_at(start) == Some(ui.layer_id()) {
                geometry.area(start)
            } else {
                Area::Outside
            };
            if pointer.button_pressed(button)
                && let Some(target) = navigation::drag_target(track, start_area, mode)
            {
                let rect = geometry.frame(target);
                self.drag = Some(Drag {
                    target,
                    mode,
                    start,
                    bounds: self.viewport.bounds(target),
                    pixels: [
                        f64::from(rect.width().max(1.0)),
                        f64::from(rect.height().max(1.0)),
                    ],
                    button,
                    horizontal_offset: self.playback.horizontal_offset,
                });
            }
        }
        if let Some(drag) = &self.drag {
            if moved || pointer.button_released(drag.button) {
                let delta = [
                    f64::from(point.x - drag.start.x),
                    f64::from(point.y - drag.start.y),
                ];
                let mut bounds = navigation::drag_bounds(
                    drag.bounds,
                    drag.target,
                    drag.mode,
                    delta,
                    drag.pixels,
                );
                if drag.mode == DragMode::Pan {
                    if track && fixes.horizontal {
                        bounds = drag.bounds;
                    } else if !track {
                        if fixes.horizontal {
                            bounds.x = drag.bounds.x;
                            if matches!(drag.target, ViewTarget::Both(_)) {
                                self.playback.horizontal_offset = (drag.horizontal_offset
                                    + 2.0 * delta[0] / drag.pixels[0])
                                    .clamp(-1.0, 1.0);
                            }
                        }
                        if fixes.vertical && geometry.kind == 1 {
                            bounds.y = drag.bounds.y;
                        }
                    }
                }
                self.viewport.set_bounds(drag.target, bounds);
            }
            if pointer.button_released(drag.button) || !pointer.button_down(drag.button) {
                self.drag = None;
            }
        }
        if pointer.button_double_clicked(egui::PointerButton::Primary)
            && area != Area::Outside
            && !fixes.horizontal
        {
            let rect = geometry.frame(if track {
                ViewTarget::Track
            } else {
                ViewTarget::Time
            });
            let bounds = self.viewport.bounds(if track {
                ViewTarget::Track
            } else {
                ViewTarget::Time
            });
            let x =
                bounds.x.min + f64::from((point.x - rect.left()) / rect.width()) * bounds.x.span();
            let y = bounds.y.min
                + f64::from((rect.bottom() - point.y) / rect.height()) * bounds.y.span();
            self.viewport.double_click(track, [x, y]);
            self.drag = None;
        }
    }
    fn control_widths(&self, ui: &egui::Ui) -> Vec<f32> {
        let kind = self.controller.settings.plot;
        let mut widths = vec![layout::combo_width(ui, &[PLOTS[kind]])];
        widths.extend(["1", "2", "1-2"].map(|s| button_size(ui, &[s]).x));
        if kind != 0 {
            widths.extend(["Plot1", "Plot2", "Plot3"].map(|s| button_size(ui, &[s]).x));
        }
        if kind == 1 {
            widths.push(button_size(ui, &["U", "Height"]).x);
        }
        widths.push(button_size(ui, &["All"]).x);
        for (i, label) in ["FIX", "FLOAT", "SBAS", "DGPS", "SINGLE", "PPP"]
            .iter()
            .enumerate()
        {
            if self
                .controller
                .samples
                .iter()
                .any(|s| usize::from(s.quality) == i + 1)
                || self.present_quality(i + 1)
            {
                widths.push(button_size(ui, &[label]).x);
            }
        }
        if kind == 0 {
            widths.push(row_height(ui)); // Show Grid
            widths.push(button_size(ui, &["Map"]).x);
        }
        widths.push(row_height(ui)); // Show Track
        widths.push(row_height(ui)); // Fix Center or Horiz
        if kind == 1 {
            widths.push(row_height(ui));
        } // Fix Vert
        if self.data_selected() && self.playback_count() > 0 && self.playback.show_track {
            widths.push(row_height(ui)); // Animate
        }
        widths.push(row_height(ui)); // Fit Horizontal
        if kind != 2 {
            widths.push(row_height(ui));
        } // Fit Vertical
        widths.push(row_height(ui)); // Center Origin
        widths.push(
            button_size(
                ui,
                &[&format!(
                    "{}...",
                    origin_range_label(self.controller.settings.options.y_range)
                )],
            )
            .x,
        );
        widths
    }
    fn controls_height(&self, ui: &egui::Ui, width: f32) -> f32 {
        let available = width - panel_margin(ui).x;
        let mut rows = 1;
        let mut used = 0.0;
        for width in self.control_widths(ui) {
            if used > 0.0 && used + width > available {
                rows += 1;
                used = 0.0;
            }
            used += width + ui.spacing().item_spacing.x;
        }
        // Menu/path row followed by the wrapped control rows.
        (rows + 1) as f32 * row_height(ui)
            + rows as f32 * ui.spacing().item_spacing.y
            + panel_margin(ui).y
    }
    fn controls(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                let available = !self.controller.loading && self.dialog.is_none();
                for slot in 0..2 {
                    if ui
                        .add_enabled(
                            available,
                            egui::Button::new(format!("Open Solution-{}...", slot + 1)),
                        )
                        .clicked()
                    {
                        let ctx = ui.ctx().clone();
                        match FileDialog::open(
                            Target::Input,
                            self.controller.last_file(slot),
                            move || ctx.request_repaint(),
                        ) {
                            Ok(dialog) => {
                                self.dialog = Some((slot, dialog));
                                self.discard_dialog = false;
                            }
                            Err(e) => self.controller.error = Some(e),
                        }
                        ui.close();
                    }
                }
                if ui
                    .add_enabled(
                        available && (0..2).any(|slot| self.controller.last_file(slot).is_some()),
                        egui::Button::new("Reload"),
                    )
                    .clicked()
                {
                    self.tiles.reset();
                    self.controller.reload();
                    ui.close();
                }
                if ui.button("Clear").clicked() {
                    self.discard_dialog = self.dialog.is_some();
                    self.tiles.reset();
                    self.tiles.errors.clear();
                    self.controller.clear();
                    self.errors.clear();
                    ui.close();
                }
            });
            ui.menu_button("Options", |ui| {
                if ui
                    .checkbox(
                        &mut self.controller.settings.options.statistics,
                        "Show Statistics",
                    )
                    .changed()
                {
                    self.controller.persist();
                }
                if ui.button("Options...").clicked() {
                    self.options = Some(self.controller.settings.options.clone());
                    self.map_section = MapSection::default();
                    self.options_error = None;
                    ui.close();
                }
            });
            let paths: Vec<_> = (0..2)
                .filter_map(|slot| self.controller.last_file(slot).map(|p| (slot, p)))
                .collect();
            if !paths.is_empty() {
                let width = ((ui.available_width()
                    - ui.spacing().item_spacing.x * (paths.len() - 1) as f32)
                    / paths.len() as f32)
                    .max(0.0);
                ui.horizontal(|ui| {
                    for (slot, path) in paths {
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, row_height(ui)),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                self.rate_control(ui, slot);
                                let full = mask(&path.to_string_lossy(), &[]);
                                let font = egui::TextStyle::Body.resolve(ui.style());
                                let measure = |text: &str| {
                                    ui.painter()
                                        .layout_no_wrap(text.into(), font.clone(), Color32::BLACK)
                                        .size()
                                        .x
                                };
                                let text = summary::elide_path(
                                    &full,
                                    ui.available_width() - measure(&format!("[{}] ", slot + 1)),
                                    measure,
                                );
                                egui::ScrollArea::horizontal()
                                    .id_salt(("file path", slot))
                                    .min_scrolled_width(0.0)
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Label::new(format!("[{}] {text}", slot + 1))
                                                .extend(),
                                        )
                                        .on_hover_text(full);
                                    });
                            },
                        );
                    }
                });
            }
        });
        ui.horizontal_wrapped(|ui| {
            let before = self.controller.settings.clone();
            combo(ui, "plot type", &mut self.controller.settings.plot, &PLOTS);
            for (button, label) in ["1", "2", "1-2"].iter().enumerate() {
                let selected = if button == 2 {
                    self.controller.selection.difference
                } else {
                    self.controller.selection.data[button]
                };
                if ui
                    .add_enabled(
                        button != 2 || self.controller.difference_available(),
                        egui::Button::new(*label).selected(selected),
                    )
                    .clicked()
                {
                    self.controller.toggle(button);
                }
            }
            // RTKPLOT shares the Plot1-3 buttons between the time plots (`BtnOn1-3`).
            if self.controller.settings.plot != 0 {
                for i in 0..3 {
                    ui.toggle_value(
                        &mut self.controller.settings.components[i],
                        format!("Plot{}", i + 1),
                    );
                }
            }
            if self.controller.settings.plot == 1
                && ui
                    .add_sized(
                        button_size(ui, &["U", "Height"]),
                        egui::Button::new(if self.controller.settings.height {
                            "Height"
                        } else {
                            "U"
                        }),
                    )
                    .on_hover_text("Third component: Up / ellipsoidal height")
                    .clicked()
            {
                self.controller.settings.height = !self.controller.settings.height;
            }
            if ui
                .button("All")
                .on_hover_text("Toggle all qualities")
                .clicked()
            {
                self.controller.settings.qualities.toggle_all();
            }
            for (i, label) in ["FIX", "FLOAT", "SBAS", "DGPS", "SINGLE", "PPP"]
                .into_iter()
                .enumerate()
            {
                let q = i + 1;
                // Only qualities present in the shown data get a button.
                if !self
                    .controller
                    .samples
                    .iter()
                    .any(|s| usize::from(s.quality) == q)
                    && !self.present_quality(q)
                {
                    continue;
                }
                let visible = self.controller.settings.qualities.0[q];
                let [r, g, b] = QUALITY_COLORS[q];
                let color = if visible {
                    Color32::from_rgb(r, g, b)
                } else {
                    Color32::from_gray(51)
                };
                if ui
                    .add(
                        egui::Button::new(egui::RichText::new(label).color(Color32::WHITE))
                            .selected(visible)
                            .fill(color),
                    )
                    .on_hover_text(format!(
                        "Q{q}: {}",
                        if visible { "shown" } else { "hidden" }
                    ))
                    .clicked()
                {
                    self.controller.settings.qualities.0[q] = !visible;
                }
            }
            if self.controller.settings.plot == 0 {
                if toggle_icon(ui, "Show Grid", 8, self.controller.settings.show_grid).clicked() {
                    self.controller.settings.show_grid = !self.controller.settings.show_grid;
                }
                let reason = self.map_disabled_reason();
                let response = ui.add_enabled(
                    reason.is_none(),
                    egui::Button::new("Map").selected(self.controller.settings.map),
                );
                if response.clicked() {
                    if self.controller.settings.map {
                        self.controller.settings.map = false;
                    } else if !self.controller.settings.options.map_notice_seen
                        || self.controller.settings.options.show_map_notice
                    {
                        self.map_notice = Some(self.controller.settings.options.clone());
                        self.map_section = MapSection::default();
                    } else {
                        self.controller.settings.map = true;
                    }
                }
                response.on_disabled_hover_text(reason.unwrap_or_default());
            }
            self.playback_controls(ui);
            if icon_button(ui, "Fit Horizontal", 0).clicked() {
                if self.controller.settings.plot == 0 {
                    self.playback.fix_horizontal = false;
                }
                self.viewport.fit_horizontal(
                    self.controller.settings.plot,
                    self.time_extent(),
                    &self.controller.samples,
                );
            }
            if self.controller.settings.plot != 2 && icon_button(ui, "Fit Vertical", 1).clicked() {
                self.playback.fix_horizontal = false;
                self.viewport
                    .fit_range(self.controller.settings.plot, &self.controller.samples);
            }
            if enabled_icon(
                ui,
                "Center Origin",
                2,
                false,
                self.controller.settings.plot != 2,
            )
            .clicked()
            {
                self.viewport.center_origin(
                    self.controller.settings.plot,
                    self.controller.settings.options.y_range,
                );
            }
            {
                let range = self.controller.settings.options.y_range;
                let text = origin_range_label(range);
                let button = ui
                    .add_enabled(
                        self.controller.settings.plot != 2,
                        egui::Button::new(format!("{text}...")),
                    )
                    .on_hover_text("Center Origin range");
                // A plain popup has no ScrollArea: RTKPLOT shows the entire list.
                egui::Popup::menu(&button)
                    .width(button.rect.width())
                    .show(|ui| {
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            for (label, metres) in ORIGIN_RANGES {
                                if ui.selectable_label(range == metres, label).clicked() {
                                    self.controller.settings.options.y_range = metres;
                                    self.viewport
                                        .center_origin(self.controller.settings.plot, metres);
                                }
                            }
                        });
                    });
            }
            if before != self.controller.settings {
                if before.qualities != self.controller.settings.qualities
                    || before.height != self.controller.settings.height
                {
                    self.controller.rebuild();
                    if before.height != self.controller.settings.height
                        && let Some(range) = navigation::fit_component(
                            self.controller
                                .samples
                                .iter()
                                .filter_map(|s| s.component(2)),
                        )
                    {
                        self.viewport.vertical[2] = range;
                    }
                }
                if before.plot != self.controller.settings.plot {
                    if self.controller.settings.options.auto_fit
                        && self.controller.settings.plot <= 1
                    {
                        self.playback.fix_horizontal = false;
                    }
                    self.controller.rebuild();
                    self.viewport.plot_type_changed(
                        self.controller.settings.plot,
                        self.controller.settings.options.auto_fit,
                        self.controller.settings.options.y_range,
                        &self.controller.samples,
                    );
                    self.drag = None;
                }
                self.controller.persist();
            }
        });
    }

    fn rate_control(&mut self, ui: &mut egui::Ui, slot: usize) {
        let text = self.controller.rate_text(slot);
        let button = ui
            .add_enabled(!self.controller.loading, egui::Button::new(&text))
            .on_hover_text("Sample rate: click to override or use estimated");
        button.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                ui.is_enabled(),
                format!("Rate {}: {text}", slot + 1),
            )
        });
        if button.clicked() {
            self.rate_drafts[slot] = self
                .controller
                .settings
                .manual_rates
                .iter()
                .find(|rate| Some(rate.path.clone()) == self.controller.last_file(slot))
                .map(|rate| rate.entered.clone().unwrap_or_else(|| rate.hz.to_string()))
                .or_else(|| self.controller.rate(slot).map(|hz| hz.to_string()))
                .unwrap_or_default();
        }
        egui::Popup::menu(&button).show(|ui| {
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.label(format!("Solution-{} sample rate", slot + 1));
                ui.horizontal(|ui| {
                    let label = ui.label("Hz");
                    let width = layout::edit_width(ui, &["100.000", &self.rate_drafts[slot]]);
                    ui.add(layout::text_edit(ui, &mut self.rate_drafts[slot]).desired_width(width))
                        .labelled_by(label.id);
                });
                let hz = self.rate_drafts[slot]
                    .parse::<f64>()
                    .ok()
                    .filter(|hz| hz.is_finite() && *hz > 0.0);
                if hz.is_none() && !self.rate_drafts[slot].is_empty() {
                    ui.colored_label(Color32::RED, "Rate must be positive and finite");
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(hz.is_some(), egui::Button::new("Apply override"))
                        .clicked()
                    {
                        if let Err(error) = self
                            .controller
                            .set_override_hz(slot, Some(&self.rate_drafts[slot]))
                        {
                            self.controller.error = Some(error);
                        }
                        ui.close();
                    }
                    if ui.button("Use estimated").clicked() {
                        if let Err(error) = self.controller.set_override_hz(slot, None) {
                            self.controller.error = Some(error);
                        }
                        ui.close();
                    }
                });
            });
        });
    }
    fn options_dialog(&mut self, ctx: &egui::Context) {
        let cache_path = self.options.as_ref().map(|o| self.controller.cache_path(o));
        let Some(draft) = &mut self.options else {
            return;
        };
        let mut ok = false;
        let mut cancel = false;
        layout::modal(ctx, egui::Id::new("plot options")).show(ctx, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let text_height = ui
                .text_style_height(&egui::TextStyle::Body)
                .max(ui.text_style_height(&egui::TextStyle::Button))
                .max(ui.text_style_height(&ui.style().drag_value_text_style));
            ui.spacing_mut().interact_size.y = ui
                .spacing()
                .interact_size
                .y
                .max(text_height + ui.spacing().button_padding.y * 2.0);
            let mark_labels: Vec<_> = SIZES.iter().map(u32::to_string).collect();
            let mark_choices: Vec<_> = mark_labels.iter().map(String::as_str).collect();
            let cells = OptionCells::measure(ui, draft, &mark_choices);
<<<<<<< HEAD
            let width = cells.row_width(ui) * 3.0 + ui.spacing().item_spacing.x * 2.0;
            ui.set_width(width.min(layout::modal_size(ui).x));
            let body_height = layout::modal_body_height(ui, self.options_error.as_deref());
            let body = egui::ScrollArea::both()
                .max_height(body_height)
                .show(ui, |ui| {
                    let columns: [egui::Rect; 3] = ui
                        .horizontal_top(|ui| {
                            std::array::from_fn(|column| {
                                egui::Grid::new(("plot options column", column))
                                    .min_col_width(cells.row_width(ui))
                                    .min_row_height(ui.spacing().interact_size.y)
                                    .show(ui, |ui| match column {
                                        0 => {
                                            cells.row(ui, "Time Format", |ui| {
                                                let mut value = if draft.week_time {
                                                    0
                                                } else if draft.utc {
                                                    2
                                                } else {
                                                    1
                                                };
                                                let response = option_combo(
                                                    ui,
                                                    "time format",
                                                    &mut value,
                                                    &TIME_FORMATS,
                                                );
                                                draft.week_time = value == 0;
                                                draft.utc = value == 2;
                                                response
                                            });
                                            cells.row(ui, "Lat/Lon Format", |ui| {
                                                let mut value = usize::from(draft.dms);
                                                let response = option_combo(
                                                    ui,
                                                    "lat lon format",
                                                    &mut value,
                                                    &LAT_LON_FORMATS,
                                                );
                                                draft.dms = value == 1;
                                                response
                                            });
                                            cells.row(ui, "Show Statistics", |ui| {
                                                ui.checkbox(&mut draft.statistics, "")
                                            });
                                        }
                                        1 => {
                                            cells.row(ui, "Grid/Grid Label", |ui| {
                                                option_combo(
                                                    ui,
                                                    "grid format",
                                                    &mut draft.show_g_label,
                                                    &GRID_FORMATS,
                                                )
                                            });
                                            cells.row(ui, "Auto Fit", |ui| {
                                                let mut value = usize::from(draft.auto_fit);
                                                let response = option_combo(
                                                    ui,
                                                    "auto fit",
                                                    &mut value,
                                                    &AUTO_FIT_CHOICES,
                                                );
                                                draft.auto_fit = value == 1;
                                                response
                                            });
                                            cells.row(ui, "Y-Range (± m)", |ui| {
                                                ui.add(
                                                    egui::DragValue::new(&mut draft.y_range)
                                                        .speed(0.1),
                                                )
                                            });
                                            cells.row(ui, "Coordinate Origin", |ui| {
                                                option_combo(
                                                    ui,
                                                    "coordinate origin",
                                                    &mut draft.origin,
                                                    &ORIGINS,
                                                )
                                            });
                                        }
                                        _ => {
                                            cells.row(ui, "Plot Style", |ui| {
                                                option_combo(
                                                    ui,
                                                    "plot style",
                                                    &mut draft.style,
                                                    &PLOT_STYLES,
                                                )
                                            });
                                            cells.row(ui, "Mark Size", |ui| {
                                                let mut index = SIZES
                                                    .iter()
                                                    .position(|size| *size == draft.mark_size)
                                                    .expect("validated mark size");
                                                let response = option_combo(
                                                    ui,
                                                    "mark size",
                                                    &mut index,
                                                    &mark_choices,
                                                );
                                                draft.mark_size = SIZES[index];
                                                response
                                            });
                                            for (label, value) in [
                                                ("Grid label size", &mut draft.grid_label_size),
                                                ("Statistics size", &mut draft.statistics_size),
                                            ] {
                                                cells.row(ui, label, |ui| {
                                                    ui.add(
                                                        egui::DragValue::new(value)
                                                            .range(TEXT_SIZE_RANGE)
                                                            .clamp_existing_to_range(false)
                                                            .speed(0.5)
                                                            .suffix(" pt"),
                                                    )
                                                });
                                            }
                                            cells
                                        .row(ui, "Animation step", |ui| {
                                            ui.add(egui::DragValue::new(&mut draft.anim_cycle))
                                        })
                                        .on_hover_text(
                                            "Epochs per tick; nonpositive values act as one",
                                        );
                                            cells
                                                .row(ui, "Update cycle (ms)", |ui| {
                                                    ui.add(egui::DragValue::new(
                                                        &mut draft.ref_cycle,
                                                    ))
                                                })
                                                .on_hover_text("Zero disables animation ticks");
                                        }
                                    })
                                    .response
                                    .rect
                            })
                        })
                        .inner;
                    let block = columns.into_iter().reduce(egui::Rect::union).unwrap();
                    // The shared LLH row starts at the actual middle label column and
                    // uses the remaining span up to the actual right column's edge.
                    let row_height = ui.spacing().interact_size.y.max(
                        ui.text_style_height(&ui.style().drag_value_text_style)
                            .max(ui.text_style_height(&egui::TextStyle::Body))
                            + ui.spacing().button_padding.y * 2.0,
                    );
                    let row = egui::Rect::from_min_size(
                        egui::pos2(columns[1].left(), ui.cursor().top()),
                        egui::vec2(columns[2].right() - columns[1].left(), row_height),
                    );
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(row)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        |ui| {
                            cells.label(ui, "Lat/Lon/Hgt");
                            let count = draft.llh.len();
                            for (i, label) in ["Latitude (deg)", "Longitude (deg)", "Height (m)"]
                                .iter()
                                .enumerate()
                            {
                                let remaining = (count - i) as f32;
                                let width = (ui.available_width()
                                    - ui.spacing().item_spacing.x * (remaining - 1.0))
                                    / remaining;
                                ui.add_enabled_ui(draft.origin == 5, |ui| {
                                    ui.add_sized(
                                        egui::vec2(width, row_height),
                                        egui::DragValue::new(&mut draft.llh[i])
                                            .speed(if i < 2 { 0.000001 } else { 0.1 })
                                            .max_decimals(if i < 2 { 9 } else { 4 }),
                                    )
                                })
                                .inner
                                .on_hover_text(*label);
                            }
                        },
                    );
                    ui.separator();
                    if self.map_section.show(
                        ui,
                        draft,
                        block.width(),
                        cache_path.clone().unwrap(),
                        self.tiles.disk_size_at(cache_path.as_ref().unwrap()),
                    ) {
                        self.tiles.clear_disk(cache_path.clone().unwrap(), ctx);
                    }
                });
            #[cfg(test)]
            {
                self.options_body = body.inner_rect;
            }
            #[cfg(not(test))]
            let _ = body;
            if let Some(e) = &self.options_error {
                ui.colored_label(Color32::RED, mask(e, &[]));
            }
=======
            let width = 3.0 * cells.row_width(ui) + ui.spacing().item_spacing.x * 2.0;
            ui.set_width(width.min(layout::modal_size(ui).x));
            ui.heading("Options");
            let error = self.options_error.as_ref().map(|e| mask(e, &[]));
            layout::modal_body(ui, width, |ui| {
                ui.set_min_width(width);
                let columns: [egui::Rect; 3] = ui
                    .horizontal_top(|ui| {
                        std::array::from_fn(|column| {
                            egui::Grid::new(("plot options column", column))
                                .min_col_width(cells.row_width(ui))
                                .min_row_height(ui.spacing().interact_size.y)
                                .show(ui, |ui| match column {
                                    0 => {
                                        cells.row(ui, "Time Format", |ui| {
                                            let mut value = if draft.week_time {
                                                0
                                            } else if draft.utc {
                                                2
                                            } else {
                                                1
                                            };
                                            let response = option_combo(
                                                ui,
                                                "time format",
                                                &mut value,
                                                &TIME_FORMATS,
                                            );
                                            draft.week_time = value == 0;
                                            draft.utc = value == 2;
                                            response
                                        });
                                        cells.row(ui, "Lat/Lon Format", |ui| {
                                            let mut value = usize::from(draft.dms);
                                            let response = option_combo(
                                                ui,
                                                "lat lon format",
                                                &mut value,
                                                &LAT_LON_FORMATS,
                                            );
                                            draft.dms = value == 1;
                                            response
                                        });
                                        cells.row(ui, "Show Statistics", |ui| {
                                            ui.checkbox(&mut draft.statistics, "")
                                        });
                                    }
                                    1 => {
                                        cells.row(ui, "Grid/Grid Label", |ui| {
                                            option_combo(
                                                ui,
                                                "grid format",
                                                &mut draft.show_g_label,
                                                &GRID_FORMATS,
                                            )
                                        });
                                        cells.row(ui, "Auto Fit", |ui| {
                                            let mut value = usize::from(draft.auto_fit);
                                            let response = option_combo(
                                                ui,
                                                "auto fit",
                                                &mut value,
                                                &AUTO_FIT_CHOICES,
                                            );
                                            draft.auto_fit = value == 1;
                                            response
                                        });
                                        cells.row(ui, "Y-Range (± m)", |ui| {
                                            ui.add(
                                                egui::DragValue::new(&mut draft.y_range).speed(0.1),
                                            )
                                        });
                                        cells.row(ui, "Coordinate Origin", |ui| {
                                            option_combo(
                                                ui,
                                                "coordinate origin",
                                                &mut draft.origin,
                                                &ORIGINS,
                                            )
                                        });
                                    }
                                    _ => {
                                        cells.row(ui, "Plot Style", |ui| {
                                            option_combo(
                                                ui,
                                                "plot style",
                                                &mut draft.style,
                                                &PLOT_STYLES,
                                            )
                                        });
                                        cells.row(ui, "Mark Size", |ui| {
                                            let mut index = SIZES
                                                .iter()
                                                .position(|size| *size == draft.mark_size)
                                                .expect("validated mark size");
                                            let response = option_combo(
                                                ui,
                                                "mark size",
                                                &mut index,
                                                &mark_choices,
                                            );
                                            draft.mark_size = SIZES[index];
                                            response
                                        });
                                        for (label, value) in [
                                            ("Grid label size", &mut draft.grid_label_size),
                                            ("Statistics size", &mut draft.statistics_size),
                                        ] {
                                            cells.row(ui, label, |ui| {
                                                ui.add(
                                                    egui::DragValue::new(value)
                                                        .range(TEXT_SIZE_RANGE)
                                                        .clamp_existing_to_range(false)
                                                        .speed(0.5)
                                                        .suffix(" pt"),
                                                )
                                            });
                                        }
                                        cells
                                            .row(ui, "Animation step", |ui| {
                                                ui.add(egui::DragValue::new(&mut draft.anim_cycle))
                                            })
                                            .on_hover_text(
                                                "Epochs per tick; nonpositive values act as one",
                                            );
                                        cells
                                            .row(ui, "Update cycle (ms)", |ui| {
                                                ui.add(egui::DragValue::new(&mut draft.ref_cycle))
                                            })
                                            .on_hover_text("Zero disables animation ticks");
                                    }
                                })
                                .response
                                .rect
                        })
                    })
                    .inner;
                let block = columns.into_iter().reduce(egui::Rect::union).unwrap();
                // The shared LLH row starts at the actual middle label column and
                // uses the remaining span up to the actual right column's edge.
                let row_height = ui.spacing().interact_size.y.max(
                    ui.text_style_height(&ui.style().drag_value_text_style)
                        .max(ui.text_style_height(&egui::TextStyle::Body))
                        + ui.spacing().button_padding.y * 2.0,
                );
                let row = egui::Rect::from_min_size(
                    egui::pos2(columns[1].left(), ui.cursor().top()),
                    egui::vec2(columns[2].right() - columns[1].left(), row_height),
                );
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(row)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| {
                        cells.label(ui, "Lat/Lon/Hgt");
                        let count = draft.llh.len();
                        for (i, label) in ["Latitude (deg)", "Longitude (deg)", "Height (m)"]
                            .iter()
                            .enumerate()
                        {
                            let remaining = (count - i) as f32;
                            let width = (ui.available_width()
                                - ui.spacing().item_spacing.x * (remaining - 1.0))
                                / remaining;
                            ui.add_enabled_ui(draft.origin == 5, |ui| {
                                ui.add_sized(
                                    egui::vec2(width, row_height),
                                    egui::DragValue::new(&mut draft.llh[i])
                                        .speed(if i < 2 { 0.000001 } else { 0.1 })
                                        .max_decimals(if i < 2 { 9 } else { 4 }),
                                )
                            })
                            .inner
                            .on_hover_text(*label);
                        }
                    },
                );
                ui.separator();
                ui.heading("Map");
                ui.label("Tile URL ({z}/{x}/{y})");
                ui.add(
                    egui::TextEdit::singleline(&mut draft.tile_url).desired_width(block.width()),
                );
                ui.label("Tile attribution");
                ui.add(
                    egui::TextEdit::singleline(&mut draft.tile_attribution)
                        .desired_width(block.width()),
                );
                if let Some(error) = &error {
                    ui.colored_label(Color32::RED, error);
                }
            });
>>>>>>> unit/g9-layout-rule
            ui.horizontal(|ui| {
                ok = ui.button("OK").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel {
            self.options = None;
            self.options_error = None;
        } else if ok {
            match self
                .controller
                .apply_options(self.options.as_ref().unwrap().clone())
            {
                Ok(()) => {
                    self.options = None;
                    self.options_error = None;
                }
                Err(e) => self.options_error = Some(e),
            }
        }
    }
    fn map_notice_dialog(&mut self, ctx: &egui::Context) {
        let cache_path = self
            .map_notice
            .as_ref()
            .map(|o| self.controller.cache_path(o));
        let Some(draft) = &mut self.map_notice else {
            return;
        };
        let mut ok = false;
        let mut cancel = false;
        layout::modal(ctx, egui::Id::new("map notice")).show(ctx, |ui| {
            ui.heading("Enable Map");
            let width = layout::modal_size(ui).x.min(
                text_width(
                    ui,
                    "Freshness when the server gives none  100000 days",
                    egui::TextStyle::Body,
                ) + ui.spacing().button_padding.x * 2.0,
            );
            ui.set_width(width);
            let height = layout::modal_body_height(ui, self.options_error.as_deref());
            egui::ScrollArea::vertical()
                .max_height(height)
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(crate::map_presets::MAP_NOTES));
                    if self.map_section.show(
                        ui,
                        draft,
                        width,
                        cache_path.clone().unwrap(),
                        self.tiles.disk_size_at(cache_path.as_ref().unwrap()),
                    ) {
                        self.tiles.clear_disk(cache_path.clone().unwrap(), ctx);
                    }
                });
            if let Some(error) = &self.options_error {
                ui.colored_label(Color32::RED, mask(error, &[]));
            }
            ui.horizontal(|ui| {
                ok = ui.button("OK").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel {
            self.map_notice = None;
            self.map_section = MapSection::default();
            self.options_error = None;
        } else if ok {
            let mut draft = self.map_notice.as_ref().unwrap().clone();
            draft.map_notice_seen = true;
            match self.controller.apply_options(draft) {
                Ok(()) => {
                    self.controller.settings.map = true;
                    self.controller.persist();
                    self.map_notice = None;
                    self.map_section = MapSection::default();
                    self.options_error = None;
                }
                Err(error) => self.options_error = Some(error),
            }
        }
    }
    #[cfg(test)]
    fn epoch_text(&self) -> String {
        self.cursor_status(self.hovered).0
    }
    /// A quality occurs in the shown data (hidden qualities included, so their buttons stay).
    fn present_quality(&self, q: usize) -> bool {
        self.controller
            .present_qualities
            .get(q)
            .copied()
            .unwrap_or(false)
    }
    fn cursor_status(&self, epoch: Option<(usize, usize)>) -> (String, bool) {
        if let Some((source, index)) = epoch
            && let Some(s) = self
                .controller
                .samples
                .iter()
                .chain(self.controller.all_samples.iter().flatten())
                .find(|s| (s.source, s.index) == (source, index))
        {
            return self.sample_status(s);
        }
        self.pointer_status()
    }
    /// Status text of one epoch: `[label] time  coordinates or NS/AGE/RATIO  Q=n`.
    fn sample_status(&self, s: &Sample) -> (String, bool) {
        let o = &self.controller.settings.options;
        let (source, index) = (s.source, s.index);
        {
            let label = source_label(source);
            let mut enu = format!("E={:.4} N={:.4} U={:.4} m", s.enu[0], s.enu[1], s.enu[2]);
            if source == 2
                && self.controller.settings.height
                && let Some(height) = s.height
            {
                enu.push_str(&format!("  dH={height:.4} m"));
            }
            let llh = (source < 2)
                .then(|| self.controller.dataset_at(source))
                .flatten()
                .filter(|d| !d.relative)
                .map(|d| llh_text(ecef_to_llh(d.points[index].position), o.dms));
            let prefix = format!(
                "[{label}] {} {}  ",
                time::format(s.time, o.week_time, true),
                time_label(o)
            );
            let suffix = format!("  Q={}", s.quality);
            let (values, both_shown) = if self.controller.settings.plot == 2 {
                let values = format!(
                    "NS={:.0} AGE={:.2} s RATIO={:.1}",
                    s.nsat[0], s.nsat[1], s.nsat[2]
                );
                (values, false)
            } else {
                self.coordinates(&prefix, llh, enu, &suffix)
            };
            (format!("{prefix}{values}{suffix}"), both_shown)
        }
    }
    /// Status text of the pointer position when it is not on an epoch.
    fn pointer_status(&self) -> (String, bool) {
        let o = &self.controller.settings.options;
        if let Some((panel, [x, y])) = self.cursor {
            let text = if self.controller.settings.plot == 0 {
                // Off the points RTKPLOT shows the cursor's latitude and longitude about the
                // origin (`plotinfo.cpp:388-392`); relative or difference data have no position.
                // Every shown dataset must be absolute; the origin itself comes from Solution 1.
                let llh = self.controller.absolute_origin().ok().map(|origin| {
                    let llh = ecef_to_llh(enu_to_ecef([x, y, 0.0], origin.position));
                    latlon_text(llh, o.dms)
                });
                return self.coordinates("", llh, format!("E={x:.4} N={y:.4} m"), "");
            } else {
                let (label, unit) = if self.controller.settings.plot == 1 {
                    (
                        [
                            "E",
                            "N",
                            if self.controller.settings.height {
                                "H"
                            } else {
                                "U"
                            },
                        ][panel],
                        " m",
                    )
                } else {
                    (
                        ["NS", "AGE", "RATIO"][panel],
                        if panel == 1 { " s" } else { "" },
                    )
                };
                format!(
                    "{} {}  {label}={y:.4}{unit}",
                    time::format(x, o.week_time, true),
                    time_label(o)
                )
            };
            return (text, false);
        }
        (String::new(), false)
    }
    /// Both LLH and ENU when they fit the status width, else the chosen one.
    fn coordinates(
        &self,
        prefix: &str,
        llh: Option<String>,
        enu: String,
        suffix: &str,
    ) -> (String, bool) {
        let Some(llh) = llh else {
            return (enu, false);
        };
        let both = format!("{llh}  {enu}");
        // Measure with the actual status font; no character-count width heuristic.
        if self.status_text_width(&format!("{prefix}{both}{suffix}")) <= self.status_width {
            (both, true)
        } else if self.controller.settings.cursor_llh {
            (llh, false)
        } else {
            (enu, false)
        }
    }
    fn status_text_width(&self, text: &str) -> f32 {
        // Filled from the same layout used by the status panel.
        self.status_measure
            .as_ref()
            .map_or(f32::INFINITY, |(painter, font)| {
                painter
                    .layout_no_wrap(text.into(), font.clone(), Color32::BLACK)
                    .size()
                    .x
            })
    }
    fn summary(&self) -> String {
        if self.playback.show_track {
            return self.current_epoch_lines().join("\n");
        }
        let c = &self.controller;
        let line = |label, samples: &[Sample], d, override_hz| {
            summary::line(
                label,
                samples,
                d,
                &c.settings.options,
                c.settings.interval_percentages,
                override_hz,
            )
        };
        if c.selection.difference {
            return c.dataset.as_ref().map_or_else(String::new, |d| {
                line(
                    "1-2",
                    &data::difference(&c.all_samples[0], &c.all_samples[1], 0),
                    d,
                    c.override_hz(0),
                )
            });
        }
        (0..2)
            .filter(|slot| c.selection.data[*slot])
            .filter_map(|slot| {
                c.dataset_at(slot).map(|d| {
                    // Counts and time range do not depend on coordinate-origin availability.
                    line(
                        source_label(slot),
                        &data::samples_with_origin(d, None, 0),
                        d,
                        c.override_hz(slot),
                    )
                })
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn remember_error(&mut self) {
        if let Some(error) = &self.controller.error
            && !self.errors.contains(error)
        {
            self.errors.push(error.clone());
        }
    }
    fn info_items(&self) -> Vec<(bool, String)> {
        let mut items = Vec::new();
        items.extend(self.tiles.status().into_iter().map(|s| (false, s)));
        items.extend(self.tiles.errors.iter().cloned().map(|e| (true, e)));
        for e in &self.errors {
            items.push((true, e.clone()));
        }
        if let Some(e) = &self.controller.error
            && !self.errors.contains(e)
        {
            items.push((true, e.clone()));
        }
        for slot in 0..2 {
            if let Some(error) = &self.controller.conversion_errors[slot] {
                items.push((true, format!("[{}] {error}", slot + 1)));
            }
            for e in &self.controller.file_errors[slot] {
                items.push((true, format!("[{}] {e}", slot + 1)));
            }
            if let Some(d) = self.controller.dataset_at(slot) {
                if d.duplicates_removed > 0 {
                    items.push((
                        false,
                        format!(
                            "[{}] Removed duplicate epochs={}",
                            slot + 1,
                            d.duplicates_removed
                        ),
                    ));
                }
                if d.malformed > 0 {
                    items.push((
                        false,
                        format!("[{}] Malformed lines={}", slot + 1, d.malformed),
                    ));
                }
                for warning in &d.warnings {
                    items.push((false, format!("[{}] {warning}", slot + 1)));
                }
                if d.relative
                    && self.controller.settings.height
                    && self.controller.settings.plot == 1
                {
                    items.push((false, format!("[{}] Ellipsoidal height unavailable: relative ENU file has no absolute position", slot + 1)));
                }
            }
        }
        items
    }
    fn info_window(&mut self, ui: &egui::Ui) {
        let ctx = ui.ctx();
        let items = self.info_items();
        let parent = ctx.content_rect().shrink2(ui.spacing().item_spacing);
        let heading = ui.text_style_height(&egui::TextStyle::Heading);
        let frame = egui::Frame::window(ui.style());
        // The title row has collapse, stretch, title, stretch and close atoms.
        // egui uses Heading-height button cells and margins in both title and body.
        let minimum = egui::vec2(
            layout::row_width(
                ui,
                &[
                    heading,
                    0.0,
                    text_width(ui, "Plot information", egui::TextStyle::Heading),
                    0.0,
                    heading,
                ],
            ),
            heading + ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y,
        ) + frame.total_margin().sum()
            + egui::vec2(0.0, frame.inner_margin.sum().y);
        egui::Window::new("Plot information")
            .open(&mut self.info_open)
            .constrain_to(parent)
            .default_width(ctx.content_rect().width() / 2.0)
            .min_size(minimum.min(parent.size()))
            .show(ctx, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                egui::ScrollArea::both()
                    .min_scrolled_width(0.0)
                    .min_scrolled_height(0.0)
                    .show(ui, |ui| {
                        if items.is_empty() {
                            ui.label("No information or errors");
                        }
                        for (error, item) in items {
                            ui.colored_label(
                                if error {
                                    Color32::RED
                                } else {
                                    ui.visuals().text_color()
                                },
                                mask(&item, &[]),
                            );
                        }
                    });
            });
    }
    fn map_disabled_reason(&self) -> Option<String> {
        if self.controller.settings.options.map_url().is_empty() {
            Some("Set a tile URL in Options to enable Map".into())
        } else {
            self.controller.absolute_origin().err()
        }
    }
    fn origin_text(&self) -> Option<String> {
        if self.controller.settings.plot == 2 {
            None
        } else if self
            .controller
            .dataset_at(self.controller.selection.primary())
            .is_some_and(|d| d.relative)
        {
            Some("Origin: file ENU baseline".into())
        } else {
            self.controller
                .origin(&self.controller.settings.options)
                .ok()
                .map(|origin| {
                    format!(
                        "Origin: {}   {}",
                        ORIGINS[self.controller.settings.options.origin],
                        llh_text(
                            ecef_to_llh(origin.position),
                            self.controller.settings.options.dms
                        ),
                    )
                })
        }
    }
    fn graphs(&mut self, ui: &mut egui::Ui) {
        if (0..2).all(|slot| {
            self.controller
                .dataset_at(slot)
                .is_none_or(|d| d.points.is_empty())
        }) {
            ui.centered_and_justified(|ui| {
                ui.label(if self.controller.loading {
                    "Loading solution..."
                } else {
                    "No solution epochs to plot"
                });
            });
            return;
        }
        let kind = self.controller.settings.plot;
        let enabled = if kind != 0 {
            self.controller.settings.components
        } else {
            [true; 3]
        };
        if let Some(origin) = self.origin_text() {
            egui::ScrollArea::horizontal()
                .id_salt("plot origin")
                .min_scrolled_width(0.0)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(origin).extend());
                });
        }

        let panels = if kind == 0 {
            vec![0]
        } else {
            (0..3).filter(|i| enabled[*i]).collect::<Vec<_>>()
        };
        if panels.is_empty() {
            ui.label("Enable Plot1, Plot2 or Plot3 to show a component");
            return;
        }
        let height = ((ui.available_height()
            - ui.spacing().item_spacing.y * panels.len().saturating_sub(1) as f32)
            / panels.len() as f32)
            .max(row_height(ui));
        self.mouse(ui);
        if kind != 0 {
            self.follow_epoch();
        }
        let canvas = ui.available_rect_before_wrap();
        let mut frames = [None; 3];
        for component in panels {
            frames[component] = Some(self.graph(ui, kind, component, height));
        }
        self.geometry = Some(Geometry {
            kind,
            canvas,
            frames,
        });
    }
    fn graph(
        &mut self,
        ui: &mut egui::Ui,
        kind: usize,
        component: usize,
        height: f32,
    ) -> egui::Rect {
        let visible: Vec<_> = self
            .controller
            .samples
            .iter()
            .filter(|s| kind != 1 || s.component(component).is_some())
            .cloned()
            .collect();
        let samples = &visible;
        let o = &self.controller.settings.options;
        let system = self
            .controller
            .dataset_at(self.controller.selection.primary())
            .map_or("", |_| time_label(o));
        let values: Vec<[f64; 2]> = samples
            .iter()
            .map(|s| coordinates(s, kind, component))
            .collect();
        let y_label = if kind == 0 {
            "North (m)"
        } else if kind == 1 {
            [
                "East (m)",
                "North (m)",
                if self.controller.settings.height {
                    "Height (m)"
                } else {
                    "Up (m)"
                },
            ][component]
        } else {
            ["NSat", "Age (s)", "AR ratio"][component]
        };
        let axis_spacing = ui.text_style_height(&egui::TextStyle::Small) * 3.0;
        let mut plot = Plot::new(("solution plot", kind, component))
            .height(height)
            .show_background(true)
            .show_grid(false)
            .allow_scroll(false)
            .allow_zoom(false)
            .allow_drag(false)
            .allow_axis_zoom_drag(false)
            .allow_boxed_zoom(false)
            .allow_double_click_reset(false)
            .auto_bounds(false)
            .grid_spacing(axis_spacing..=axis_spacing)
            .custom_x_axes(vec![AxisHints::new_x().label_spacing(0.0..=axis_spacing)])
            .custom_y_axes(vec![
                AxisHints::new_y()
                    .min_thickness(
                        text_width(ui, "-000.0", egui::TextStyle::Small)
                            + ui.text_style_height(&egui::TextStyle::Body)
                            + ui.spacing().item_spacing.x * 2.0,
                    )
                    .label_spacing(0.0..=axis_spacing),
            ])
            .x_grid_spacer(move |input| grid::axis_marks(input, kind != 0 && !o.week_time, true))
            .y_grid_spacer(move |input| grid::axis_marks(input, false, kind == 0))
            .y_axis_label(y_label)
            .y_axis_formatter(|mark, _| grid::number(mark.value, mark.step_size))
            .label_formatter(|_| None);
        if kind == 0 {
            plot = plot
                .show_axes(false)
                .x_axis_label("East (m)")
                .x_axis_formatter(|mark, _| grid::number(mark.value, mark.step_size));
        } else {
            let week = o.week_time;
            plot = plot
                .x_axis_label(format!("Time ({system})"))
                .x_axis_formatter(move |mark, _| {
                    grid::time_label(mark.value, mark.step_size, week)
                });
        }
        let ctx = ui.ctx().clone();
        let marks = self.playback_marks();
        let cursor_time = self.cursor_time();
        let fixes = self.fixes();
        let current = self.current_sample();
        let map_origin = (kind == 0 && self.controller.settings.map && !o.tile_url.is_empty())
            .then(|| self.controller.absolute_origin().ok())
            .flatten();
        let show_grid = kind != 0 || self.controller.settings.show_grid;
        let tiles = &mut self.tiles;
        let viewport = &mut self.viewport;
        let selected_radius = (o.mark_size as f32 / 2.0 + ui.spacing().item_spacing.y)
            .max(ui.spacing().item_spacing.x);
        let response = ui
            .scope(|ui| {
                if kind == 0 {
                    // Ground-track's box belongs to DrawAxis/DrawCircles and is
                    // absent for OFF or a released Show Grid button.
                    ui.visuals_mut().widgets.noninteractive.bg_stroke = egui::Stroke::NONE;
                }
                plot.show(ui, |pui| {
                    if kind == 0
                        && viewport.resize_track([
                            f64::from(pui.response().rect.width().max(1.0)),
                            f64::from(pui.response().rect.height().max(1.0)),
                        ])
                    {
                        ctx.request_repaint();
                    }
                    if kind == 0
                        && let Some(s) = &current
                    {
                        fixes.follow(viewport, s.time, std::array::from_fn(|i| s.component(i)));
                    }
                    let bounds = viewport.bounds(if kind == 0 {
                        ViewTarget::Track
                    } else {
                        ViewTarget::Both(component)
                    });
                    pui.set_plot_bounds(PlotBounds::from_min_max(
                        [bounds.x.min, bounds.y.min],
                        [bounds.x.max, bounds.y.max],
                    ));
                    if let Some(origin) = &map_origin {
                        for image in tiles.images(
                            &ctx,
                            origin.position,
                            bounds,
                            f64::from(pui.response().rect.width() * ctx.pixels_per_point()),
                        ) {
                            pui.add(image);
                        }
                    }
                    if kind == 0 {
                        pui.add(grid::Grid::ground(
                            o.show_g_label,
                            show_grid,
                            o.grid_label_size,
                        ));
                    } else {
                        pui.add(grid::Grid::new(!o.week_time));
                    }
                    for source in 0..3 {
                        let start = samples.partition_point(|s| s.source < source);
                        let end = samples.partition_point(|s| s.source <= source);
                        let series = &samples[start..end];
                        let series_values = &values[start..end];
                        if o.style != 1 {
                            for segment in data::segments(series, kind != 0) {
                                pui.line(
                                    Line::new(
                                        format!("trajectory {source}"),
                                        series_values[segment].to_vec(),
                                    )
                                    .width(1.0)
                                    .style(line_style(source))
                                    .color(Color32::from_gray(192)),
                                );
                            }
                        }
                        if o.style != 2 {
                            for quality in 0..=7 {
                                let points: Vec<_> = series
                                    .iter()
                                    .zip(series_values)
                                    .filter(|(s, _)| s.quality == quality)
                                    .map(|(_, v)| *v)
                                    .collect();
                                let [r, g, b] = data::mark_color(source, quality);
                                pui.points(
                                    Points::new(solution_style(quality).0, points)
                                        .radius(o.mark_size as f32 / 2.0)
                                        .color(Color32::from_rgb(r, g, b)),
                                );
                            }
                        }
                    }
                    if kind != 0
                        && let Some(time) = cursor_time
                    {
                        pui.line(
                            Line::new(
                                "time cursor",
                                vec![[time, bounds.y.min], [time, bounds.y.max]],
                            )
                            .color(Color32::BLACK),
                        );
                    }
                    for s in &marks {
                        if kind == 1 && s.component(component).is_none() {
                            continue;
                        }
                        pui.points(
                            Points::new("selected epoch", vec![coordinates(s, kind, component)])
                                .radius(selected_radius)
                                .filled(false)
                                .color(Color32::BLACK),
                        );
                    }
                })
            })
            .inner;
        if map_origin.is_some() && !o.map_attribution().is_empty() {
            let rect = *response.transform.frame();
            let attribution = mask(o.map_attribution(), &[]);
            let galley = ui.painter().layout_no_wrap(
                attribution.clone(),
                egui::TextStyle::Small.resolve(ui.style()),
                Color32::BLACK,
            );
            let rect = egui::Rect::from_min_size(
                rect.right_bottom() - galley.size() - ui.spacing().item_spacing * 2.0,
                galley.size() + ui.spacing().item_spacing,
            );
            ui.painter()
                .with_clip_rect(*response.transform.frame())
                .rect_filled(rect, 0.0, Color32::from_white_alpha(220));
            ui.scope(|ui| {
                ui.set_clip_rect(*response.transform.frame());
                let text = egui::RichText::new(attribution)
                    .small()
                    .color(Color32::BLACK);
                if let Some(link) = o.tile_preset.attribution_link() {
                    ui.put(rect, egui::Hyperlink::from_label_and_url(text, link));
                } else {
                    ui.put(rect, egui::Label::new(text).extend().selectable(false));
                }
            });
        }
        if response.response.hovered()
            && let Some(pointer) = response.response.hover_pos()
        {
            let distance = |p: &[f64; 2]| {
                response
                    .transform
                    .position_from_point(&PlotPoint::new(p[0], p[1]))
                    .distance_sq(pointer)
            };
            let nearest = values
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
                .filter(|(_, p)| distance(p) <= 36.0)
                .map(|(i, _)| (samples[i].source, samples[i].index));
            self.hovered = nearest;
            let point = response.transform.value_from_position(pointer);
            self.cursor = Some((component, [point.x, point.y]));
        }
        if o.statistics && kind != 2 {
            let mut overlays = Vec::new();
            for source in 0..3 {
                let enu: Vec<_> = samples
                    .iter()
                    .filter(|s| s.source == source)
                    .map(|s| {
                        let mut values = s.enu;
                        if kind == 1 {
                            values[component] = s
                                .component(component)
                                .expect("unavailable components are excluded before plotting");
                        }
                        values
                    })
                    .collect();
                if enu.is_empty() {
                    continue;
                }
                let label = if source == 2 {
                    "1-2"
                } else if source == 0 {
                    "1"
                } else {
                    "2"
                };
                let overlay = if kind == 0 {
                    let mut text = format!("[{label}] Horiz RMS={:.4} m", horizontal_rms(&enu));
                    for (i, label) in ["E", "N", "U"].iter().enumerate() {
                        let s = statistics(&enu.iter().map(|p| p[i]).collect::<Vec<_>>());
                        text.push_str(&format!(
                            "\n{label} AVE={:.4} STD={:.4} RMS={:.4} m",
                            s.average, s.std, s.rms
                        ));
                    }
                    text
                } else {
                    let values: Vec<_> = enu.iter().map(|p| p[component]).collect();
                    // The absolute height has no zero reference (the difference dH has one).
                    let absolute = component == 2 && self.controller.settings.height && source != 2;
                    component_statistics(label, &values, !absolute)
                };
                overlays.push(overlay);
            }
            let overlay = overlays.join("\n\n");
            let rect = response.transform.frame();
            ui.painter().text(
                rect.left_top() + ui.spacing().item_spacing * 2.0,
                egui::Align2::LEFT_TOP,
                overlay,
                egui::FontId::monospace(o.statistics_size),
                Color32::BLACK,
            );
        }
        *response.transform.frame()
    }
    fn status_height(&self, ui: &egui::Ui) -> f32 {
        let lines = self.summary().lines().count() + 1 + usize::from(self.controller.loading);
        let text = lines as f32
            * (ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y);
        text.max(row_height(ui) * 2.0 + ui.spacing().item_spacing.y)
            + panel_margin(ui).y
            + ui.spacing().scroll.floating_allocated_width
    }
    fn minimum_size(&self, ui: &egui::Ui) -> egui::Vec2 {
        let gap = ui.spacing().item_spacing;
        let panel = panel_margin(ui);
        let central = egui::Frame::central_panel(ui.style()).total_margin().sum();
        // Each equal path cell retains its slot prefix, an elision mark and its rate button.
        let paths: Vec<_> = (0..2)
            .filter(|slot| self.controller.last_file(*slot).is_some())
            .collect();
        let path_width = paths
            .iter()
            .map(|slot| {
                layout::row_width(
                    ui,
                    &[
                        text_width(ui, &format!("[{}] …", slot + 1), egui::TextStyle::Body),
                        button_size(ui, &[&self.controller.rate_text(*slot)]).x,
                    ],
                )
            })
            .fold(0.0, f32::max);
        let menus = layout::row_width(
            ui,
            &[
                button_size(ui, &["File"]).x,
                button_size(ui, &["Options"]).x,
            ],
        );
        let menu_row = menus + paths.len() as f32 * (path_width + gap.x);
        let status_row =
            status_controls_width(ui, self.info_items().len()) + ui.spacing().interact_size.x;
        let toolbar_item = self.control_widths(ui).into_iter().fold(0.0, f32::max);
        // Leave a timestamp and numeric-axis label across the canvas, and three Body
        // lines inside every panel. egui_plot uses Body for both tick and axis
        // labels, with a quarter-line gap between them, plus our shared gaps.
        let canvas_width = text_width(ui, "0000/00/00 00:00:00", egui::TextStyle::Body)
            + text_width(ui, "-000.0", egui::TextStyle::Body)
            + ui.text_style_height(&egui::TextStyle::Body) * 2.0;
        let width =
            (menu_row.max(status_row).max(toolbar_item) + panel.x).max(canvas_width + central.x);
        let count = if self.controller.settings.plot == 0 {
            1
        } else {
            self.controller
                .settings
                .components
                .iter()
                .filter(|enabled| **enabled)
                .count()
                .max(1)
        };
        let origin = if self.origin_text().is_some() {
            ui.text_style_height(&egui::TextStyle::Body)
                + gap.y
                + ui.spacing().scroll.floating_allocated_width
        } else {
            0.0
        };
        let axes = if self.controller.settings.plot == 0 {
            0.0
        } else {
            ui.text_style_height(&egui::TextStyle::Body) * 2.25 + gap.y * 2.0
        };
        let canvas_height = count as f32
            * (ui.text_style_height(&egui::TextStyle::Body) * 3.0 + axes)
            + count.saturating_sub(1) as f32 * gap.y
            + origin
            + central.y;
        let scroll =
            if self.playback.show_track && self.playback_count() > 0 && self.data_selected() {
                row_height(ui) + panel.y
            } else {
                0.0
            };
        egui::vec2(
            width,
            self.controls_height(ui, width) + scroll + self.status_height(ui) + canvas_height,
        )
    }
    fn draw(&mut self, ui: &mut egui::Ui) {
        layout::minimum_window_size(ui, self.minimum_size(ui));
        egui::Panel::top("plot controls")
            .exact_size(self.controls_height(ui, ui.available_width()))
            .show(ui, |ui| self.controls(ui));
        self.time_scroll(ui);
        self.remember_error();
        let status_height = self.status_height(ui);
        egui::Panel::bottom("plot status")
            .exact_size(status_height)
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let items = self.info_items();
                    let percent_size = button_size(ui, &["% Interval", "% Epochs"]);
                    let coordinate_size = button_size(ui, &["LLH", "ENU"]);
                    let controls = status_controls_width(ui, items.len());
                    self.status_width = (ui.available_width() - controls).max(1.0);
                    self.status_measure = Some((
                        ui.painter().clone(),
                        egui::TextStyle::Body.resolve(ui.style()),
                    ));
                    let (cursor_text, _) = self.cursor_status(self.hovered);
                    // The current epoch or ground-track coordinate line decides. Keep that
                    // decision outside the plot so the button stays reachable; otherwise
                    // a representative epoch handles start, resize and new samples.
                    let key = (self.status_width, self.revision);
                    if self.hovered.is_some()
                        || (self.controller.settings.plot == 0 && self.cursor.is_some())
                    {
                        let both = self.cursor_status(self.hovered).1;
                        self.coordinate_fit = Some((key.0, key.1, both));
                    } else if self.coordinate_fit.is_none_or(|(w, r, _)| (w, r) != key) {
                        let representative = self.selected.or_else(|| {
                            self.controller.samples.first().map(|s| (s.source, s.index))
                        });
                        let both = self.cursor_status(representative).1;
                        self.coordinate_fit = Some((key.0, key.1, both));
                    }
                    let both_shown = self.coordinate_fit.is_some_and(|(_, _, both)| both);
                    ui.allocate_ui_with_layout(
                        egui::vec2(self.status_width, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_width(self.status_width);
                            egui::ScrollArea::horizontal()
                                .id_salt("status text")
                                .min_scrolled_width(0.0)
                                .show(ui, |ui| {
                                    for line in self.summary().lines() {
                                        ui.add(egui::Label::new(line).extend());
                                    }
                                    ui.add(egui::Label::new(cursor_text).extend());
                                    if self.controller.loading {
                                        ui.label("Loading solution...");
                                    }
                                });
                        },
                    );
                    ui.vertical(|ui| {
                        let label = if self.controller.settings.interval_percentages {
                            "% Interval"
                        } else {
                            "% Epochs"
                        };
                        if ui
                            .add_sized(percent_size, egui::Button::new(label))
                            .on_hover_text(
                                "Quality percentages: whole data interval / epochs present",
                            )
                            .clicked()
                        {
                            self.controller.settings.interval_percentages =
                                !self.controller.settings.interval_percentages;
                            self.controller.persist();
                        }
                        ui.horizontal(|ui| {
                            // Hidden while both fit. The fit test uses the text column only,
                            // whose width this button column does not change.
                            if self.controller.settings.plot != 2
                                && !both_shown
                                && ui
                                    .add_sized(
                                        coordinate_size,
                                        egui::Button::new(if self.controller.settings.cursor_llh {
                                            "LLH"
                                        } else {
                                            "ENU"
                                        }),
                                    )
                                    .on_hover_text("Cursor coordinates when both do not fit")
                                    .clicked()
                            {
                                self.controller.settings.cursor_llh =
                                    !self.controller.settings.cursor_llh;
                                self.controller.persist();
                            }
                            let items = self.info_items();
                            if !items.is_empty()
                                && ui
                                    .button(
                                        egui::RichText::new(format!("⚠ {}", items.len())).color(
                                            if items.iter().any(|(e, _)| *e) {
                                                Color32::RED
                                            } else {
                                                ui.visuals().text_color()
                                            },
                                        ),
                                    )
                                    .on_hover_text("Plot information")
                                    .clicked()
                            {
                                self.info_open = true;
                            }
                        });
                    });
                });
            });
        let previous_hover = self.hovered;
        self.hovered = None;
        let previous_cursor = self.cursor;
        self.cursor = None;
        self.sync_selection();
        egui::CentralPanel::default().show(ui, |ui| self.graphs(ui));
        if previous_hover != self.hovered || previous_cursor != self.cursor {
            ui.ctx().request_repaint();
        }
        self.info_window(ui);
        self.options_dialog(ui.ctx());
        self.map_notice_dialog(ui.ctx());
    }
}
// rtktrace include/rtktrace/plot/batch.hpp:40–48 (Q0…Q6).
const QUALITY_COLORS: [[u8; 3]; 7] = [
    [192, 192, 192],
    [0, 128, 0],
    [255, 170, 0],
    [255, 0, 255],
    [0, 0, 255],
    [255, 0, 0],
    [0, 128, 128],
];
fn source_label(source: usize) -> &'static str {
    ["1", "2", "1-2"][source]
}
fn icon_button(ui: &mut egui::Ui, label: &str, kind: usize) -> egui::Response {
    toggle_icon(ui, label, kind, false)
}
fn toggle_icon(ui: &mut egui::Ui, label: &str, kind: usize, selected: bool) -> egui::Response {
    enabled_icon(ui, label, kind, selected, true)
}
fn enabled_icon(
    ui: &mut egui::Ui,
    label: &str,
    kind: usize,
    selected: bool,
    enabled: bool,
) -> egui::Response {
    let response = ui.add_enabled(
        enabled,
        egui::Button::new("")
            .selected(selected)
            .min_size(egui::Vec2::splat(row_height(ui))),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
    ui.painter().extend(icon_glyphs(
        response.rect,
        kind,
        selected,
        ui.visuals().text_color(),
    ));
    response.on_hover_text(label)
}

fn icon_glyphs(rect: egui::Rect, kind: usize, selected: bool, color: Color32) -> Vec<egui::Shape> {
    let mut shapes = Vec::new();
    let center = rect.center();
    let unit = rect.width().min(rect.height()) / 2.0;
    let glyph = |x: f32, y: f32| egui::vec2(x, y) * unit;
    let stroke = egui::Stroke::new(unit * 0.1, color);
    if kind >= 3 {
        match kind {
            3 | 4 => {
                shapes.push(egui::Shape::circle_stroke(center, unit * 0.36, stroke));
                if kind == 4 {
                    for axis in [glyph(0.65, 0.0), glyph(0.0, 0.65)] {
                        shapes.push(egui::Shape::line_segment(
                            [center - axis, center + axis],
                            stroke,
                        ));
                    }
                } else {
                    shapes.push(egui::Shape::circle_filled(
                        center,
                        unit * 0.14,
                        stroke.color,
                    ));
                }
            }
            5 | 6 => {
                let axis = if kind == 5 {
                    glyph(0.65, 0.0)
                } else {
                    glyph(0.0, 0.65)
                };
                shapes.push(egui::Shape::line_segment(
                    [center - axis, center + axis],
                    stroke,
                ));
                shapes.push(egui::Shape::rect_stroke(
                    egui::Rect::from_center_size(center, glyph(0.55, 0.55)),
                    0.0,
                    stroke,
                    egui::StrokeKind::Middle,
                ));
            }
            8 => {
                for offset in [-0.55, 0.0, 0.55] {
                    shapes.push(egui::Shape::line_segment(
                        [center + glyph(offset, -0.55), center + glyph(offset, 0.55)],
                        stroke,
                    ));
                    shapes.push(egui::Shape::line_segment(
                        [center + glyph(-0.55, offset), center + glyph(0.55, offset)],
                        stroke,
                    ));
                }
            }
            _ => {
                if selected {
                    shapes.push(egui::Shape::rect_filled(
                        egui::Rect::from_center_size(center, glyph(0.75, 0.75)),
                        0.0,
                        stroke.color,
                    ));
                } else {
                    shapes.push(egui::Shape::convex_polygon(
                        vec![
                            center + glyph(-0.36, -0.55),
                            center + glyph(-0.36, 0.55),
                            center + glyph(0.55, 0.0),
                        ],
                        stroke.color,
                        stroke,
                    ));
                }
            }
        }
        return shapes;
    }
    let axis = if kind == 1 {
        glyph(0.0, 0.65)
    } else {
        glyph(0.65, 0.0)
    };
    let side = egui::vec2(-axis.y, axis.x) * 0.45;
    shapes.push(egui::Shape::line_segment(
        [center - axis, center + axis],
        stroke,
    ));
    if kind == 2 {
        shapes.push(egui::Shape::line_segment(
            [center - glyph(0.0, 0.65), center + glyph(0.0, 0.65)],
            stroke,
        ));
        shapes.push(egui::Shape::circle_stroke(center, unit * 0.32, stroke));
    } else {
        for sign in [-1.0, 1.0] {
            let tip = center + axis * sign;
            shapes.push(egui::Shape::line_segment(
                [tip, tip - axis * sign * 0.45 + side],
                stroke,
            ));
            shapes.push(egui::Shape::line_segment(
                [tip, tip - axis * sign * 0.45 - side],
                stroke,
            ));
            shapes.push(egui::Shape::line_segment(
                [tip - side * 1.4, tip + side * 1.4],
                stroke,
            ));
        }
    }
    shapes
}
fn line_style(source: usize) -> LineStyle {
    if source == 1 {
        LineStyle::Dashed { length: 1.0 }
    } else {
        LineStyle::Solid
    }
}
fn origin_range_label(range: f64) -> String {
    ORIGIN_RANGES
        .iter()
        .find(|(_, metres)| *metres == range)
        .map_or_else(|| format!("{range}m"), |(label, _)| (*label).into())
}
impl eframe::App for PlotApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.update_logic(ui.ctx());
        self.draw(ui);
    }
    fn on_exit(&mut self) {
        self.controller.persist();
        if let Some(e) = &self.controller.error {
            eprintln!("{}", mask(e, &[]));
        }
    }
}
const TIME_FORMATS: [&str; 3] = ["www/ssss", "h:m:s GPST", "h:m:s UTC"];
const LAT_LON_FORMATS: [&str; 2] = ["Degrees", "DMS"];
const AUTO_FIT_CHOICES: [&str; 2] = ["OFF", "ON"];
const PLOT_STYLES: [&str; 3] = ["Mark/Line", "Mark", "Line"];

/// Measure all Options cells before layout, using only this frame's style/text.
struct OptionCells {
    label_width: f32,
    field_width: f32,
}
impl OptionCells {
    fn measure(ui: &egui::Ui, draft: &Options, mark_choices: &[&str]) -> Self {
        let label_width = [
            "Time Format",
            "Lat/Lon Format",
            "Show Statistics",
            "Grid/Grid Label",
            "Auto Fit",
            "Y-Range (± m)",
            "Coordinate Origin",
            "Lat/Lon/Hgt",
            "Plot Style",
            "Mark Size",
            "Grid label size",
            "Statistics size",
            "Animation step",
            "Update cycle (ms)",
        ]
        .into_iter()
        .map(|text| option_text_width(ui, text, egui::TextStyle::Body))
        .fold(ui.spacing().interact_size.x, f32::max);
        let combo_width = [
            TIME_FORMATS.as_slice(),
            LAT_LON_FORMATS.as_slice(),
            GRID_FORMATS.as_slice(),
            AUTO_FIT_CHOICES.as_slice(),
            ORIGINS.as_slice(),
            PLOT_STYLES.as_slice(),
            mark_choices,
        ]
        .into_iter()
        .flatten()
        .map(|text| option_text_width(ui, *text, egui::TextStyle::Button))
        .fold(0.0, f32::max)
            + ui.spacing().icon_width
            + ui.spacing().icon_spacing
            + ui.spacing().button_padding.x * 2.0;
        let field_width = [
            (draft.y_range, Some(0.1), ""),
            (f64::from(draft.grid_label_size), Some(0.5), " pt"),
            (f64::from(draft.statistics_size), Some(0.5), " pt"),
            (f64::from(draft.anim_cycle), None, ""),
            (f64::from(draft.ref_cycle), None, ""),
        ]
        .into_iter()
        .map(|(value, speed, suffix)| option_number_width(ui, value, speed, suffix))
        .fold(combo_width.max(ui.spacing().interact_size.x), f32::max);
        Self {
            label_width,
            field_width,
        }
    }

    fn row_width(&self, ui: &egui::Ui) -> f32 {
        self.label_width + ui.spacing().item_spacing.x + self.field_width
    }

    fn label(&self, ui: &mut egui::Ui, text: &str) -> egui::Response {
        ui.allocate_ui_with_layout(
            egui::vec2(self.label_width, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Center)
                .with_main_align(egui::Align::Min)
                .with_main_justify(true)
                .with_cross_justify(true),
            |ui| ui.label(text),
        )
        .inner
    }

    fn row(
        &self,
        ui: &mut egui::Ui,
        label: &str,
        field: impl FnOnce(&mut egui::Ui) -> egui::Response,
    ) -> egui::Response {
        let height = ui.spacing().interact_size.y;
        // Grid::advance uses the previous pass's column widths. Group each
        // label/field pair in one cell so that cache cannot place the field.
        let response = ui
            .allocate_ui_with_layout(
                egui::vec2(self.row_width(ui), height),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let label = self.label(ui, label);
                    let field = ui.add_sized(egui::vec2(self.field_width, height), field);
                    label | field
                },
            )
            .inner;
        ui.end_row();
        response
    }
}

fn option_text_width(
    ui: &egui::Ui,
    text: impl Into<egui::WidgetText>,
    style: egui::TextStyle,
) -> f32 {
    text.into()
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, style)
        .size()
        .x
}

fn option_number_width(ui: &egui::Ui, value: f64, speed: Option<f64>, suffix: &str) -> f32 {
    // Match DragValue's automatic decimal range (egui 0.36.2). Integers fix
    // the range at zero; Shift-drag can add one decimal to floating fields.
    let decimals = speed.map_or(0, |speed| {
        (ui.input(|i| i.aim_radius() as f64) / speed)
            .log10()
            .ceil()
            .clamp(0.0, f64::DIGITS as f64) as usize
    });
    let slow = usize::from(speed.is_some() && ui.input(|i| i.modifiers.shift_only()));
    (0..=slow)
        .map(|extra| {
            let min = decimals + extra;
            let max = min + if speed.is_some() { 2 } else { 0 };
            let text = ui.style().number_formatter.format(value, min..=max);
            option_text_width(
                ui,
                egui::RichText::new(text).text_style(ui.style().drag_value_text_style.clone()),
                egui::TextStyle::Button,
            ) + option_text_width(ui, suffix, egui::TextStyle::Button)
                + ui.spacing().button_padding.x * 2.0
        })
        .fold(ui.spacing().interact_size.x, f32::max)
}

fn combo(ui: &mut egui::Ui, id: &str, value: &mut usize, items: &[&str]) {
    combo_with_width(ui, id, value, items, 0.0);
}
fn option_combo(ui: &mut egui::Ui, id: &str, value: &mut usize, items: &[&str]) -> egui::Response {
    combo_with_width(ui, id, value, items, ui.available_width())
}
fn combo_with_width(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut usize,
    items: &[&str],
    width: f32,
) -> egui::Response {
    egui::ComboBox::from_id_salt(id)
        .selected_text(items[*value])
        .width(width)
        .height(choice_height(ui, items.len()))
        .show_ui(ui, |ui| {
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                for (i, label) in items.iter().enumerate() {
                    ui.selectable_value(value, i, *label);
                }
            });
        })
        .response
}
fn choice_height(ui: &egui::Ui, count: usize) -> f32 {
    count as f32
        * (ui
            .spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&egui::TextStyle::Button))
            + ui.spacing().item_spacing.y
            + ui.spacing().button_padding.y * 2.0)
}

fn coordinates(s: &Sample, kind: usize, component: usize) -> [f64; 2] {
    match kind {
        0 => [s.enu[0], s.enu[1]],
        1 => [
            s.time,
            s.component(component)
                .expect("unavailable components are excluded before plotting"),
        ],
        _ => [s.time, s.nsat[component]],
    }
}

/// Indices of the selected epoch and, when it belongs to Data 1, of the Data 2 epoch
/// within RTKPLOT's 2*DTTOL of its time (`plotdraw.cpp:186,675`). RTKPLOT synchronizes
/// both solution indices in UpdateTime (`plotmain.cpp:2068–2109`), called after a track
/// pick, cursor drag or animation tick (`plotmain.cpp:1480,1657,1959`).
fn selected_marks(samples: &[Sample], selected: Option<(usize, usize)>) -> Vec<usize> {
    let Some(i) =
        selected.and_then(|index| samples.iter().position(|s| (s.source, s.index) == index))
    else {
        return vec![];
    };
    let time_ns = samples[i].time_ns;
    let companion = (samples[i].source == 0)
        .then(|| {
            samples
                .iter()
                .enumerate()
                .filter(|(_, s)| s.source == 1 && (s.time_ns - time_ns).abs() < 50_000_000)
                .min_by_key(|(_, s)| (s.time_ns - time_ns).abs())
                .map(|(j, _)| j)
        })
        .flatten();
    std::iter::once(i).chain(companion).collect()
}
/// RTKPLOT's time-plot statistics (`DrawSolStat`); RMS is about zero.
fn component_statistics(label: &str, values: &[f64], rms: bool) -> String {
    let s = statistics(values);
    if rms {
        format!(
            "[{label}] AVE={:.4}  STD={:.4}  RMS={:.4} m",
            s.average, s.std, s.rms
        )
    } else {
        format!("[{label}] AVE={:.4}  STD={:.4} m", s.average, s.std)
    }
}
fn llh_text(llh: [f64; 3], dms: bool) -> String {
    format!("{} H={:.4} m", latlon_text(llh, dms), llh[2])
}
fn latlon_text(llh: [f64; 3], dms: bool) -> String {
    let angle = |value: f64| {
        if !dms {
            return format!("{value:.9}°");
        }
        let total = (value.abs() * 3600.0 * 100000.0).round() / 100000.0;
        format!(
            "{}{}°{:02}'{:08.5}\"",
            if value.is_sign_negative() { "-" } else { "" },
            (total / 3600.0) as u32,
            ((total % 3600.0) / 60.0) as u32,
            total % 60.0
        )
    };
    format!("{} {}", angle(llh[0]), angle(llh[1]))
}
#[cfg(test)]
#[path = "ui_tests.rs"]
mod tests;

/// Name of the displayed time system (data are held in GPST).
fn time_label(o: &crate::settings::Options) -> &'static str {
    if o.utc && !o.week_time { "UTC" } else { "GPST" }
}

fn status_controls_width(ui: &egui::Ui, info_count: usize) -> f32 {
    let coordinate = button_size(ui, &["LLH", "ENU"]).x;
    let info = if info_count == 0 {
        0.0
    } else {
        button_size(ui, &[&format!("⚠ {info_count}")]).x + ui.spacing().item_spacing.x
    };
    button_size(ui, &["% Interval", "% Epochs"])
        .x
        .max(coordinate + info)
        + ui.spacing().item_spacing.x
}

fn panel_margin(ui: &egui::Ui) -> egui::Vec2 {
    let mut margin = egui::Frame::side_top_panel(ui.style()).total_margin().sum();
    margin.y += ui.visuals().widgets.noninteractive.bg_stroke.width.round();
    margin
}
