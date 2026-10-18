//! RTKPOST equivalent. Skeleton: an empty window.

use eframe::egui;
use mrtklib_egui_common::layout;

const INITIAL_SIZE: [f32; 2] = [360.0, 120.0];

fn main() -> eframe::Result {
    mrtklib_egui_common::run("mrtklib-egui-post", INITIAL_SIZE, || App)
}

struct App;

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl App {
    fn draw(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            let text = "RTKPOST equivalent: not implemented yet.";
            let button = layout::button_size(ui, &["Exit"]);
            layout::minimum_window_size(
                ui,
                egui::vec2(
                    layout::text_width(ui, text, egui::TextStyle::Body).max(button.x),
                    ui.text_style_height(&egui::TextStyle::Body)
                        + ui.spacing().item_spacing.y
                        + button.y,
                ) + egui::Frame::central_panel(ui.style()).total_margin().sum(),
            );
            ui.add(egui::Label::new(text).extend());
            if ui.button("Exit").clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    include!("../../mrtklib-egui-common/src/layout_test_support.rs");
    #[test]
    fn measured_main_minimum_is_published_and_enforced() {
        assert_minimum_commands(|ui| App.draw(ui));
        for scale in [1.0, 1.6] {
            let mut styled = false;
            let mut h = egui_kittest::Harness::builder()
                .with_pixels_per_point(1.5)
                .build_ui(move |ui| {
                    if !styled {
                        mrtklib_egui_common::setup(ui.ctx());
                        ui.ctx().all_styles_mut(|style| {
                            for font in style.text_styles.values_mut() {
                                font.size *= scale;
                            }
                        });
                        styled = true;
                    }
                    App.draw(&mut native_ui(ui));
                });
            assert_minimum_respected(&mut h);
            assert!(
                h.get_by_label("RTKPOST equivalent: not implemented yet.")
                    .rect()
                    .bottom()
                    <= h.get_by_label("Exit").rect().top()
            );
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
                        move |ui, app: &mut App| {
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
                        App,
                    );
                h.step();
                assert_widget_layout(&h, h.ctx.content_rect());
                h.run();
                assert_widget_layout(&h, h.ctx.content_rect());
            }
        }
    }
}
