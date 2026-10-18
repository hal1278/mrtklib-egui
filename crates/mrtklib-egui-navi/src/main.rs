//! RTKNAVI-like first vertical slice, controlled through the backend RPC.

mod controller;
mod program;
mod time;
mod view;

use controller::Controller;
use eframe::egui::{self, Color32, RichText};
use mrtklib_egui_common::layout;

const INITIAL_SIZE: [f32; 2] = [430.0, 300.0];

fn main() -> eframe::Result {
    mrtklib_egui_common::run_with_context("mrtklib-egui-navi", INITIAL_SIZE, |ctx| {
        let ctx = ctx.clone();
        Navi {
            controller: Controller::launch(move || ctx.request_repaint()),
        }
    })
}

struct Navi {
    controller: Controller,
}

fn color(rgb: view::Color) -> Color32 {
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

impl eframe::App for Navi {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.controller.tick();
        if ctx.input(|input| input.viewport().close_requested()) {
            self.controller.begin_exit();
            if !self.controller.exit_done() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
        if self.controller.closing() && self.controller.exit_done() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }

    fn on_exit(&mut self) {
        self.controller.begin_exit();
    }
}

impl Navi {
    fn draw(&mut self, ui: &mut egui::Ui) {
        let view = self.controller.view();
        egui::CentralPanel::default().show(ui, |ui| {
            let top = ui.cursor().top();
            for time in &view.times {
                ui.add(
                    egui::Label::new(
                        RichText::new(time)
                            .monospace()
                            .color(color(view.time_color)),
                    )
                    .extend(),
                );
            }
            ui.separator();
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(
                    egui::Vec2::splat(ui.text_style_height(&egui::TextStyle::Body) * 0.75),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(rect, 0.0, color(view.indicator));
                ui.label(&view.solution_label);
                ui.label(RichText::new(&view.solution).color(color(view.solution_color)));
            });
            position_rows(ui, &view.rows);
            ui.add(egui::Label::new(RichText::new(&view.quality).monospace()).extend());
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        view.action_enabled,
                        egui::Button::new(&view.action_label)
                            .min_size(layout::button_size(ui, &["Start", "Stop"])),
                    )
                    .clicked()
                {
                    self.controller.request(view.action);
                }
                ui.add_enabled(false, egui::Button::new(&view.options_label))
                    .on_disabled_hover_text(&view.options_hint);
                if ui.button(&view.exit_label).clicked() {
                    self.controller.begin_exit();
                    ui.ctx().request_repaint();
                }
            });
            ui.separator();
            // The fixed display and action rows plus three status lines remain usable.
            layout::minimum_window_size(
                ui,
                egui::vec2(
                    main_width(ui, &view),
                    ui.cursor().top() - top + ui.text_style_height(&egui::TextStyle::Body) * 3.0,
                ) + egui::Frame::central_panel(ui.style()).total_margin().sum(),
            );
            egui::ScrollArea::both()
                .min_scrolled_width(0.0)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(&view.status).extend());
                });
        });
        self.overwrite_dialog(ui.ctx());
    }

    fn overwrite_dialog(&mut self, ctx: &egui::Context) {
        let directory = self.controller.working_directory();
        let labels: Vec<_> =
            self.controller
                .overwrite_dialog
                .as_ref()
                .map_or_else(Vec::new, |dialog| {
                    dialog
                        .paths
                        .iter()
                        .map(|row| self.controller.display(&row.path))
                        .collect()
                });
        let mut confirm = false;
        let mut cancel = false;
        if let Some(dialog) = &mut self.controller.overwrite_dialog {
            // The modal is drawn inside the compact navi window: bound it by the window,
            // scroll long paths on both axes, so the layout and buttons stay in place.
            layout::modal(ctx, egui::Id::new("overwrite outputs")).show(ctx, |ui| {
                let width = labels
                    .iter()
                    .map(|label| {
                        layout::text_width(ui, label, egui::TextStyle::Body)
                            + egui::Frame::group(ui.style()).total_margin().sum().x
                    })
                    .fold(
                        layout::text_width(ui, "Existing output files", egui::TextStyle::Heading),
                        f32::max,
                    )
                    .max(layout::text_width(
                        ui,
                        &format!("Working directory: {directory}"),
                        egui::TextStyle::Body,
                    ));
                ui.set_width(width.min(layout::modal_size(ui).x));
                ui.heading("Existing output files");
                layout::modal_body(ui, width, |ui| {
                    ui.label(format!("Working directory: {directory}"));
                    for (row, label) in dialog.paths.iter_mut().zip(labels) {
                        ui.group(|ui| {
                            ui.label(label);
                            ui.checkbox(&mut row.overwrite, "Overwrite");
                        });
                    }
                });
                ui.horizontal(|ui| {
                    confirm = ui
                        .add_enabled(dialog.all_checked(), egui::Button::new("Start"))
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        }
        if cancel {
            self.controller.cancel_start();
        } else if confirm {
            self.controller.confirm_overwrite();
        }
    }
}

fn main_width(ui: &egui::Ui, view: &view::View) -> f32 {
    let label = view
        .rows
        .iter()
        .map(|(label, _)| layout::text_width(ui, label, egui::TextStyle::Body))
        .fold(0.0, f32::max);
    let value = view
        .rows
        .iter()
        .map(|(_, value)| layout::text_width(ui, value, egui::TextStyle::Monospace))
        .fold(0.0, f32::max);
    let positions = label + ui.spacing().item_spacing.x + value;
    let solution = layout::row_width(
        ui,
        &[
            ui.text_style_height(&egui::TextStyle::Body) * 0.75,
            layout::text_width(ui, &view.solution_label, egui::TextStyle::Body),
            layout::text_width(ui, &view.solution, egui::TextStyle::Body),
        ],
    );
    let actions = layout::row_width(
        ui,
        &[
            layout::button_size(ui, &["Start", "Stop"]).x,
            layout::button_size(ui, &[&view.options_label]).x,
            layout::button_size(ui, &[&view.exit_label]).x,
        ],
    );
    view.times
        .iter()
        .map(|time| layout::text_width(ui, time, egui::TextStyle::Monospace))
        .chain([
            positions,
            solution,
            actions,
            layout::text_width(ui, &view.quality, egui::TextStyle::Monospace),
        ])
        .fold(0.0, f32::max)
}

fn position_rows(ui: &mut egui::Ui, rows: &[(String, String); 4]) -> [(egui::Rect, egui::Rect); 4] {
    let label_width = rows
        .iter()
        .map(|(label, _)| layout::text_width(ui, label, egui::TextStyle::Body))
        .fold(0.0, f32::max);
    let value_width = rows
        .iter()
        .map(|(_, value)| layout::text_width(ui, value, egui::TextStyle::Monospace))
        .fold(0.0, f32::max);
    let height = ui
        .text_style_height(&egui::TextStyle::Body)
        .max(ui.text_style_height(&egui::TextStyle::Monospace));
    let row_width = label_width + ui.spacing().item_spacing.x + value_width;
    egui::Grid::new("position")
        .num_columns(1)
        .min_col_width(row_width)
        .show(ui, |ui| {
            rows.each_ref().map(|(label, value)| {
                let rects = ui
                    .allocate_ui_with_layout(
                        egui::vec2(row_width, height),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let label = ui
                                .allocate_ui_with_layout(
                                    egui::vec2(label_width, height),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| ui.add(egui::Label::new(label).extend()),
                                )
                                .inner;
                            let value = ui
                                .add(egui::Label::new(RichText::new(value).monospace()).extend())
                                .labelled_by(label.id);
                            (label.rect, value.rect)
                        },
                    )
                    .inner;
                ui.end_row();
                rects
            })
        })
        .inner
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    include!("../../mrtklib-egui-common/src/layout_test_support.rs");
    #[test]
    fn measured_main_minimum_is_published_and_enforced() {
        let mut app = Navi {
            controller: Controller::for_ui_tests(),
        };
        assert_minimum_commands(|ui| app.draw(ui));
        for scale in [1.0, 1.6] {
            let mut styled = false;
            let mut h = egui_kittest::Harness::builder()
                .with_pixels_per_point(1.5)
                .build_ui_state(
                    move |ui, app: &mut Navi| {
                        if !styled {
                            mrtklib_egui_common::setup(ui.ctx());
                            ui.ctx().all_styles_mut(|style| {
                                for font in style.text_styles.values_mut() {
                                    font.size *= scale;
                                }
                            });
                            styled = true;
                        }
                        app.draw(&mut native_ui(ui));
                    },
                    Navi {
                        controller: Controller::for_ui_tests(),
                    },
                );
            assert_minimum_respected(&mut h);
            let start = h.get_by_label("Start").rect();
            let options = h.get_by_label("Options...").rect();
            let exit = h.get_by_label("Exit").rect();
            assert!(start.right() <= options.left() && options.right() <= exit.left());
            assert!(start.center().y == exit.center().y);
            let view = h.state().controller.view();
            let rows = [
                &*view.times[0],
                &*view.times[1],
                &*view.solution_label,
                "Lat:",
                "Lon:",
                "He:",
                "σ",
                &*view.quality,
                "Start",
                &*view.status,
            ]
            .map(|label| h.get_by_label(label).rect());
            assert!(
                rows.windows(2)
                    .all(|pair| pair[0].bottom() <= pair[1].top())
            );
        }
    }

    #[test]
    fn overwrite_dialog_scrolls_paths_without_reflow() {
        for scale in [1.0, 1.6] {
            let mut styled = false;
            let mut app = Navi {
                controller: Controller::for_ui_tests(),
            };
            app.controller.overwrite_dialog = Some(controller::OverwriteDialog {
                paths: (0..12)
                    .map(|i| controller::OutputChoice {
                        path: format!("/output/receiver_observation_solution_{i}.pos"),
                        overwrite: false,
                    })
                    .collect(),
            });
            let mut h = egui_kittest::Harness::builder()
                .with_size(egui::vec2(INITIAL_SIZE[0], INITIAL_SIZE[1]) * (3.0 * scale))
                .with_pixels_per_point(1.5)
                .build_ui_state(
                    move |ui, app: &mut Navi| {
                        if !styled {
                            mrtklib_egui_common::setup(ui.ctx());
                            ui.ctx().all_styles_mut(|style| {
                                for font in style.text_styles.values_mut() {
                                    font.size *= scale;
                                }
                            });
                            styled = true;
                        }
                        app.overwrite_dialog(ui.ctx());
                    },
                    app,
                );
            h.run();
            let full = modal_layout(&h, "overwrite outputs");
            assert_modal_contained(&h, &full);
            assert!(full.outer.width() < h.ctx.content_rect().width());
            h.set_size(full.outer.size() * 0.75);
            h.run();
            let capped = modal_layout(&h, "overwrite outputs");
            assert_modal_contained(&h, &capped);
            assert!(capped.extent.x > 0.0 && capped.extent.y > 0.0);
            assert_no_modal_reflow(&full, &capped, 2.0 / h.ctx.pixels_per_point());
            for label in ["Start", "Cancel"] {
                assert!(capped.outer.contains_rect(h.get_by_label(label).rect()));
            }
        }
    }

    #[test]
    fn window_layout_at_text_and_pixel_scales() {
        for scale in [1.0, 1.6] {
            for pixels in [1.0, 1.5] {
                let mut styled = false;
                let mut h = egui_kittest::Harness::builder()
                    .with_size(egui::vec2(INITIAL_SIZE[0], INITIAL_SIZE[1]))
                    .with_pixels_per_point(pixels)
                    .build_ui_state(
                        move |ui, app: &mut Navi| {
                            if !styled {
                                mrtklib_egui_common::setup(ui.ctx());
                                ui.ctx().all_styles_mut(|style| {
                                    for font in style.text_styles.values_mut() {
                                        font.size *= scale;
                                    }
                                });
                                styled = true;
                            }
                            app.draw(&mut native_ui(ui));
                        },
                        Navi {
                            controller: Controller::for_ui_tests(),
                        },
                    );
                h.step();
                assert_widget_layout(&h, h.ctx.content_rect());
                h.run();
                assert_widget_layout(&h, h.ctx.content_rect());
                h.state_mut().controller.overwrite_dialog = Some(controller::OverwriteDialog {
                    paths: vec![controller::OutputChoice {
                        path: "solution.pos".into(),
                        overwrite: false,
                    }],
                });
                h.run();
                let dialog = h
                    .ctx
                    .memory(|memory| memory.area_rect(egui::Id::new("overwrite outputs")))
                    .unwrap();
                let tolerance = 2.0 / h.ctx.pixels_per_point();
                assert!(h.ctx.content_rect().expand(tolerance).contains_rect(dialog));
                assert!(
                    (dialog.center() - h.ctx.content_rect().center())
                        .abs()
                        .max_elem()
                        <= tolerance
                );
                assert_widget_layout(&h, h.ctx.content_rect());
            }
        }
    }
    #[test]
    fn position_cells_do_not_overlap_on_any_drawing_pass() {
        let ctx = egui::Context::default();
        mrtklib_egui_common::setup(&ctx);
        let fonts = ctx.global_style().text_styles.clone();
        let rows = Controller::for_ui_tests().view().rows;
        let mut draws = 0;
        for scale in [1.0, 1.6, 1.0, 2.0] {
            ctx.all_styles_mut(|style| {
                style.text_styles = fonts.clone();
                for font in style.text_styles.values_mut() {
                    font.size *= scale;
                }
            });
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(INITIAL_SIZE[0], INITIAL_SIZE[1]),
                    )),
                    ..Default::default()
                },
                |ui| {
                    // Inspect the actual drawing pass, including the first call and
                    // the first pass after changing text sizes, before any settling.
                    let rects = position_rows(ui, &rows);
                    let tolerance = 1.0 / ui.ctx().pixels_per_point();
                    for (label, value) in rects {
                        assert!(
                            label.right() <= value.left() + tolerance,
                            "{label:?} overlaps {value:?}"
                        );
                        assert!(
                            ui.clip_rect().contains_rect(label)
                                && ui.clip_rect().contains_rect(value)
                        );
                    }
                    for pair in rects.windows(2) {
                        assert!(
                            pair[0].0.union(pair[0].1).bottom()
                                <= pair[1].0.union(pair[1].1).top() + tolerance
                        );
                    }
                    draws += 1;
                },
            );
            output.textures_delta.clear();
        }
        assert!(draws >= 4);
    }
}
