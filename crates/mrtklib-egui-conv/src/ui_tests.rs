//! The native app and these tests share Conv::draw/update_logic. No visible window.

use super::*;
use crate::settings::Settings;
use egui_kittest::{Harness, kittest::Queryable};
use std::path::PathBuf;

struct Fixture {
    directory: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "conv-ui-{}",
            mrtklib_egui_supervisor::generate_token()
        ));
        std::fs::create_dir(&directory).unwrap();
        Self { directory }
    }
    fn harness(&self) -> Harness<'static, Conv> {
        self.scaled_harness(1.0, 1.0)
    }
    fn scaled_harness(&self, scale: f32, pixels: f32) -> Harness<'static, Conv> {
        let mut h = self.raw_harness(scale, pixels);
        h.run();
        h
    }
    fn raw_harness(&self, scale: f32, pixels: f32) -> Harness<'static, Conv> {
        self.build_harness(scale, pixels, false)
    }
    fn build_harness(&self, scale: f32, pixels: f32, dialogs_only: bool) -> Harness<'static, Conv> {
        let settings = Settings {
            input: self
                .directory
                .join("receiver_20080526.ubx")
                .to_str()
                .unwrap()
                .into(),
            ..Default::default()
        };
        let app = Conv::with_controller(Controller::for_ui_tests(settings, self.directory.clone()));
        let mut styled = false;
        Harness::builder()
            .with_max_steps(20)
            .with_pixels_per_point(pixels)
            .with_size(egui::vec2(INITIAL_SIZE[0], INITIAL_SIZE[1]))
            .build_ui_state(
                move |ui, app: &mut Conv| {
                    if !styled {
                        mrtklib_egui_common::setup(ui.ctx());
                        ui.ctx().all_styles_mut(|style| {
                            for font in style.text_styles.values_mut() {
                                font.size *= scale;
                            }
                        });
                        styled = true;
                    }
                    app.update_logic(ui.ctx());
                    if dialogs_only {
                        app.dialogs(ui.ctx());
                    } else {
                        app.draw(&mut layout_contract::native_ui(ui));
                    }
                },
                app,
            )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.directory).unwrap();
    }
}

fn click(harness: &mut Harness<'_, Conv>, label: &str) {
    harness.get_by_label(label).click();
    harness.run();
}

fn click_combo(harness: &mut Harness<'_, Conv>, value: &str) {
    harness
        .get(
            egui_kittest::kittest::By::new()
                .role(egui::accesskit::Role::ComboBox)
                .value(value),
        )
        .click();
    harness.run();
}

fn snapshot_path(name: &str) -> PathBuf {
    let directory = std::env::var_os("MRTKLIB_EGUI_SNAPSHOT_DIR")
        .filter(|v| !v.is_empty())
        .expect("MRTKLIB_EGUI_SNAPSHOT_DIR must be set for snapshot_ tests");
    let directory = PathBuf::from(directory);
    std::fs::create_dir_all(&directory).unwrap_or_else(|e| {
        panic!(
            "cannot create snapshot directory {}: {e}",
            directory.display()
        )
    });
    directory.join(format!("{name}.png"))
}
fn save(harness: &mut Harness<'_, Conv>, path: PathBuf) {
    let image: image::RgbaImage = harness
        .render()
        .expect("snapshot rendering requires a GPU adapter and its runtime libraries");
    assert_eq!(
        image.dimensions(),
        (INITIAL_SIZE[0] as u32, INITIAL_SIZE[1] as u32)
    );
    image
        .save(&path)
        .unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
}

#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and a GPU adapter"]
fn snapshot_main() {
    let path = snapshot_path("snapshot_main");
    let fixture = Fixture::new();
    let mut harness = fixture.harness();
    save(&mut harness, path);
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and a GPU adapter"]
fn snapshot_options() {
    let path = snapshot_path("snapshot_options");
    let fixture = Fixture::new();
    let mut harness = fixture.harness();
    click(&mut harness, "Options...");
    save(&mut harness, path);
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and a GPU adapter"]
fn snapshot_mask() {
    let path = snapshot_path("snapshot_mask");
    let fixture = Fixture::new();
    let mut harness = fixture.harness();
    click(&mut harness, "Options...");
    click(&mut harness, "Mask...");
    save(&mut harness, path);
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and a GPU adapter"]
fn snapshot_overwrite() {
    let path = snapshot_path("snapshot_overwrite");
    let fixture = Fixture::new();
    let mut harness = fixture.harness();
    std::fs::write(
        fixture.directory.join("receiver_20080526.obs"),
        b"existing output",
    )
    .unwrap();
    click(&mut harness, "Convert");
    assert!(harness.state().controller.overwrite.is_some());
    save(&mut harness, path);
}

#[test]
fn mask_cancel_empty_rejection_and_options_cancel_keep_their_drafts_separate() {
    let fixture = Fixture::new();
    let mut h = fixture.harness();
    click(&mut h, "Options...");
    click(&mut h, "Mask...");
    click(&mut h, "Unset All");
    assert!(
        h.state()
            .mask
            .as_ref()
            .unwrap()
            .exclude_list()
            .unwrap_err()
            .contains("at least one")
    );
    click(&mut h, "OK");
    assert!(h.state().mask.is_some());
    assert!(
        h.state()
            .mask_error
            .as_ref()
            .unwrap()
            .contains("at least one")
    );
    click(&mut h, "Cancel");
    assert_eq!(
        h.state().options.as_ref().unwrap().signal_mask,
        SignalMask::default()
    );
    click(&mut h, "Mask...");
    h.get_by_label("8I").scroll_to_me();
    h.run();
    click(&mut h, "8I");
    click(&mut h, "OK");
    assert!(
        !h.state()
            .options
            .as_ref()
            .unwrap()
            .signal_mask
            .checked(&GROUPS[2], "8I")
    );
    click(&mut h, "Cancel");
    assert_eq!(
        h.state().controller.settings.options.signal_mask,
        SignalMask::default()
    );
    click(&mut h, "Options...");
    click(&mut h, "Mask...");
    h.state_mut()
        .mask
        .as_mut()
        .unwrap()
        .set_checked(&GROUPS[0], "1C", false);
    click(&mut h, "OK");
    click(&mut h, "OK");
    assert!(
        !h.state()
            .controller
            .settings
            .options
            .signal_mask
            .checked(&GROUPS[0], "1C")
    );
}

#[test]
fn every_combo_can_select_its_last_item_without_scrolling() {
    let fixture = Fixture::new();
    let mut h = fixture.harness();
    click_combo(&mut h, "Auto");
    click(&mut h, "RINEX");
    assert_eq!(h.state().controller.settings.format, 14);
    click(&mut h, "Interval");
    click_combo(&mut h, "s");
    click(&mut h, "60");
    assert_eq!(h.state().controller.settings.interval, "60");
    click(&mut h, "Options...");
    click_combo(&mut h, "3.04");
    click(&mut h, "2.10");
    click_combo(&mut h, "2.10");
    click(&mut h, "3.04");
    assert_eq!(h.state().options.as_ref().unwrap().version, "3.04");
    click_combo(&mut h, "5");
    click(&mut h, "1");
    click_combo(&mut h, "1");
    click(&mut h, "5");
    assert_eq!(h.state().options.as_ref().unwrap().frequencies, 5);
}

mod layout_contract {
    use super::*;
    include!("../../mrtklib-egui-common/src/layout_test_support.rs");

    #[test]
    fn main_and_dialogs_at_text_and_pixel_scales() {
        for scale in [1.0, 1.6] {
            for pixels in [1.0, 1.5] {
                for dialog in [0, 1, 2, 3, 4] {
                    let fixture = Fixture::new();
                    let mut h = fixture.raw_harness(scale, pixels);
                    match dialog {
                        1 => h.state_mut().options = Some(ConvertOptions::default()),
                        2 => h.state_mut().mask = Some(SignalMask::default()),
                        3 => h.state_mut().controller.close_dialog = true,
                        4 => {
                            std::fs::write(
                                fixture.directory.join("receiver_20080526.obs"),
                                b"exists",
                            )
                            .unwrap();
                            h.state_mut().controller.convert();
                        }
                        _ => {}
                    }
                    h.step();
                    assert_widget_layout(&h, h.ctx.content_rect());
                    h.run();
                    assert_widget_layout(&h, h.ctx.content_rect());
                    if dialog != 0 {
                        let name = [
                            "",
                            "conversion options",
                            "signal mask",
                            "close conversion",
                            "overwrite conversion outputs",
                        ][dialog];
                        let rect = h.ctx.memory(|m| m.area_rect(egui::Id::new(name))).unwrap();
                        assert!(
                            (rect.center() - h.ctx.content_rect().center())
                                .abs()
                                .max_elem()
                                <= 2.0 / h.ctx.pixels_per_point(),
                            "{name}: {rect:?}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn options_remeasure_after_text_changes() {
        let fixture = Fixture::new();
        let mut h = fixture.harness();
        h.state_mut().options = Some(ConvertOptions::default());
        h.step();
        h.run();
        let original = h.ctx.global_style().text_styles.clone();
        for scale in [1.6, 1.0] {
            h.ctx.all_styles_mut(|style| {
                style.text_styles = original.clone();
                for font in style.text_styles.values_mut() {
                    font.size *= scale;
                }
            });
            h.step();
            assert_widget_layout(&h, h.ctx.content_rect());
            h.run();
            assert_widget_layout(&h, h.ctx.content_rect());
        }
    }
    #[test]
    fn long_short_fields_keep_their_siblings_inside_options() {
        use egui_kittest::kittest::By;
        for scale in [1.0, 1.6] {
            let fixture = Fixture::new();
            let mut h = fixture.scaled_harness(scale, 1.5);
            let station = "station".repeat(100);
            let tolerance = "0.123456789".repeat(100);
            h.state_mut().options = Some(ConvertOptions {
                rinex2_name: true,
                station: station.clone(),
                tolerance: tolerance.clone(),
                ..Default::default()
            });
            for settle in [false, true] {
                if settle {
                    h.run();
                } else {
                    h.step();
                }
                let field = |value: &str| {
                    h.get(
                        By::new()
                            .role(egui::accesskit::Role::TextInput)
                            .value(value),
                    )
                    .rect()
                };
                let station = field(&station);
                let tolerance = field(&tolerance);
                let name = h.get_by_label("RINEX2 Name").rect();
                let debug = h.get_by_label("Debug: OFF").rect();
                let fcn = h.get_by_label("FCN...").rect();
                assert!(station.right() <= name.left());
                assert!(tolerance.right() <= debug.left() && debug.right() <= fcn.left());
                let dialog = h
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::new("conversion options")))
                    .unwrap();
                for rect in [station, tolerance, name, debug, fcn] {
                    assert!(dialog.contains_rect(rect), "{rect:?} outside {dialog:?}");
                }
            }
        }
    }

    #[test]
    fn validation_error_scrolls_without_reflow_and_leaves_actions_visible() {
        use egui_kittest::kittest::By;
        let fixture = Fixture::new();
        let mut h = fixture.scaled_harness(1.6, 1.5);
        h.state_mut().options = Some(ConvertOptions::default());
        let error = "Receiver #/type/version: an empty field before a nonempty field cannot be represented by mrtk convert. ".repeat(5);
        h.state_mut().options_error = Some(error.clone());
        for settle in [false, true] {
            if settle {
                h.run();
            } else {
                h.step();
            }
            let error = h
                .get(By::new().role(egui::accesskit::Role::Label).label(&error))
                .rect();
            assert!(
                error.height()
                    < h.ctx.global_style().text_styles[&egui::TextStyle::Body].size * 2.0
            );
            let body = modal_layout(&h, "conversion options");
            assert!(body.extent.x > 0.0);
            for label in ["OK", "Cancel"] {
                let button = h.get_by_label(label).rect();
                assert!(h.ctx.content_rect().contains_rect(button));
            }
        }
    }

    #[test]
    fn action_row_stays_below_the_form_viewport_and_visible_while_scrolling() {
        use egui_kittest::kittest::By;
        for scale in [1.0, 1.6] {
            let fixture = Fixture::new();
            let mut h = fixture.scaled_harness(scale, 1.5);
            h.ctx.all_styles_mut(|style| {
                style.spacing.extra_text_line_spacing = 4.0;
            });
            for settle in [false, true] {
                if settle {
                    h.run();
                } else {
                    h.step();
                }
                let last = h.get_by_label("SBS").rect();
                let action = h.get_by_label("Convert").rect();
                let viewport = h
                    .get(
                        By::new()
                            .role(egui::accesskit::Role::ScrollView)
                            .label("Conversion form"),
                    )
                    .rect();
                assert!(viewport.bottom() <= action.top());
                if settle {
                    assert!(
                        last.bottom() <= action.top(),
                        "{last:?} overlaps {action:?}"
                    );
                }
                // Before native growth is applied, only the form viewport is visible.
                assert!(!last.intersect(viewport).intersects(action));
                assert_widget_layout(&h, h.ctx.content_rect());
            }
            // Simulate a compositor retaining a window below the published minimum.
            let full = h.ctx.content_rect().size();
            h.set_size(egui::vec2(full.x, full.y * 0.75));
            h.run();
            let body = h.get(
                By::new()
                    .role(egui::accesskit::Role::ScrollView)
                    .label("Conversion form"),
            );
            let viewport = body.rect();
            assert!(body.accesskit_node().data().scroll_y_max().unwrap() > 0.0);
            let actions = ACTIONS.map(|label| h.get_by_label(label).rect());
            for rect in actions {
                assert!(viewport.bottom() <= rect.top());
                assert!(h.ctx.content_rect().contains_rect(rect));
            }
            h.get_by_label("SBS").scroll_to_me();
            h.run();
            assert_widget_layout(&h, h.ctx.content_rect());
            let last = h.get_by_label("SBS").rect();
            assert!(
                viewport
                    .expand(1.0 / h.ctx.pixels_per_point())
                    .contains_rect(last)
            );
            for (label, rect) in ACTIONS.into_iter().zip(actions) {
                assert_eq!(h.get_by_label(label).rect(), rect);
            }
        }
    }

    fn preview_galley(h: &Harness<'_, Conv>) -> std::sync::Arc<egui::Galley> {
        h.output()
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == h.state().controller.preview() => {
                    Some(text.galley.clone())
                }
                _ => None,
            })
            .expect("the command preview must be drawn")
    }

    fn assert_preview_layout(h: &Harness<'_, Conv>, scrolling: bool) {
        let tolerance = 1.0 / h.ctx.pixels_per_point();
        let form = h.get(
            By::new()
                .role(egui::accesskit::Role::ScrollView)
                .label("Conversion form"),
        );
        let log = h.get(
            By::new()
                .role(egui::accesskit::Role::ScrollView)
                .label("Conversion log"),
        );
        let preview = h.get(
            By::new()
                .role(egui::accesskit::Role::ScrollView)
                .label("Command preview"),
        );
        let text = h.get_by_label(h.state().controller.preview()).rect();
        let galley = preview_galley(h);
        let style = h.ctx.global_style();
        let four_lines = galley.rows[0].height() * 4.0 + style.spacing.item_spacing.y * 3.0;
        assert!(
            log.rect().height() + tolerance >= four_lines,
            "log {:?} needs {four_lines}",
            log.rect()
        );
        assert_eq!(preview.accesskit_node().data().scroll_x_max(), Some(0.0));
        assert_eq!(preview.accesskit_node().data().scroll_x(), Some(0.0));
        let overflow = preview.accesskit_node().data().scroll_y_max().unwrap();
        if scrolling {
            assert!(overflow > f64::from(tolerance));
            assert!(text.height() > preview.rect().height() + tolerance);
        } else {
            assert!(overflow <= f64::from(tolerance));
            assert!(preview.rect().expand(tolerance).contains_rect(text));
        }
        assert!(text.left() >= preview.rect().left() - tolerance);
        assert!(text.right() <= preview.rect().right() + tolerance);
        assert!(
            h.ctx
                .content_rect()
                .expand(tolerance)
                .contains_rect(preview.rect())
        );
        assert!(form.rect().bottom() <= h.get_by_label("Convert").rect().top());
        let message = h.get_by_label(&h.state().controller.view().message).rect();
        assert!(h.get_by_label("Convert").rect().bottom() <= message.top());
        assert!(message.bottom() <= log.rect().top());
        assert!(
            h.ctx
                .content_rect()
                .expand(tolerance)
                .contains_rect(log.rect())
        );
        assert!(log.rect().bottom() <= preview.rect().top());
        assert_widget_layout(h, h.ctx.content_rect());
    }

    #[test]
    fn command_preview_wraps_paths_preserves_the_log_budget_and_caps_only_when_needed() {
        for scale in [1.0, 1.6] {
            let fixture = Fixture::new();
            let mut h = fixture.scaled_harness(scale, 1.5);
            let style = h.ctx.global_style();
            let char_width = h.ctx.fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap(
                        "x".into(),
                        style.text_styles[&egui::TextStyle::Monospace].clone(),
                        egui::Color32::BLACK,
                    )
                    .size()
                    .x
            });
            let chars_per_line = (h.ctx.content_rect().width() / char_width).ceil() as usize;
            // One unbroken path must span multiple visual rows even on another platform font.
            let path = fixture
                .directory
                .join(format!("{}.obs", "x".repeat(chars_per_line * 3)));
            let settings = &mut h.state_mut().controller.settings;
            settings.outputs[0].path = path.to_string_lossy().into();
            settings.outputs[0].edited = true;
            h.state_mut().controller.error = Some("Conversion status message".into());
            h.step();
            h.run();
            let original = h.state().controller.preview().to_owned();
            assert!(!original.contains('\n'));
            let prepared = crate::command::build(
                &h.state().controller.settings,
                &fixture.directory.join("mrtk"),
                None,
            )
            .unwrap();
            assert_eq!(original, prepared.command.preview());
            let measured = preview_galley(&h);
            assert!(measured.rows.len() > 3);
            // Give the entire wrapped value enough room, using its rendered height.
            let size = h.ctx.content_rect().size();
            h.set_size(egui::vec2(size.x, size.y + measured.size().y * 2.0));
            h.run();
            assert_preview_layout(&h, false);
            let full = preview_galley(&h);
            let row_texts: Vec<String> = full
                .rows
                .iter()
                .map(|row| row.glyphs.iter().map(|g| g.chr).collect())
                .collect();
            assert!(
                row_texts
                    .iter()
                    .filter(|row| row.contains("xxxxxxxx"))
                    .count()
                    >= 3
            );

            // Native label selection copies original characters, with no visual wrap breaks.
            h.get_by_label(&original).click();
            h.run();
            h.input_mut().events.extend([
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers {
                        ctrl: true,
                        command: true,
                        ..Default::default()
                    },
                },
                egui::Event::Copy,
            ]);
            h.step();
            assert!(h.output().platform_output.commands.iter().any(|command|
                matches!(command, egui::OutputCommand::CopyText(text) if text == &original)),
                "copying the wrapped label changed the command");
            h.run();

            let log = h
                .get(
                    By::new()
                        .role(egui::accesskit::Role::ScrollView)
                        .label("Conversion log"),
                )
                .rect();
            let preview = h
                .get(
                    By::new()
                        .role(egui::accesskit::Role::ScrollView)
                        .label("Command preview"),
                )
                .rect();
            let four_lines = full.rows[0].height() * 4.0
                + style.spacing.item_spacing.y * 3.0
                + style.spacing.scroll.content_margin.sum().y
                + style.spacing.scroll.allocated_width();
            let height_without_log_or_preview =
                h.ctx.content_rect().height() - log.height() - preview.height();
            // At the boundary there is space for all preview rows and four log lines.
            let fitting =
                height_without_log_or_preview + four_lines + full.size().y + full.rows[0].height();
            h.set_size(egui::vec2(size.x, fitting));
            h.step();
            assert_preview_layout(&h, false);
            h.run();
            assert_preview_layout(&h, false);
            // Below that boundary only the preview scrolls vertically; the log keeps its budget.
            h.set_size(egui::vec2(
                size.x,
                height_without_log_or_preview + four_lines + full.size().y * 0.5,
            ));
            h.step();
            assert_preview_layout(&h, true);
            h.run();
            assert_preview_layout(&h, true);
            assert_eq!(h.state().controller.preview(), original);
            // Remeasure after a width change, and drop the vertical scroll when everything fits again.
            h.set_size(egui::vec2(size.x * 1.5, fitting + full.size().y));
            h.run();
            assert_preview_layout(&h, false);
            assert!(preview_galley(&h).rows.len() < full.rows.len());
        }
    }

    #[test]
    fn options_systems_follow_rtkconv_order_and_toggle_their_own_letters() {
        for scale in [1.0, 1.6] {
            let fixture = Fixture::new();
            let mut h = fixture.build_harness(scale, 1.5, true);
            h.set_size(egui::vec2(INITIAL_SIZE[0], INITIAL_SIZE[1]) * (3.0 * scale));
            h.state_mut().options = Some(ConvertOptions::default());
            h.run();
            let display = [
                ("GPS", "G"),
                ("GLO", "R"),
                ("GAL", "E"),
                ("QZS", "J"),
                ("BDS", "C"),
                ("NavIC", "I"),
                ("SBS", "S"),
            ];
            let rects = display.map(|(label, _)| h.get_by_label(label).rect());
            let tolerance = 1.0 / h.ctx.pixels_per_point();
            assert!(
                rects
                    .windows(2)
                    .all(|pair| pair[0].right() <= pair[1].left()
                        && (pair[0].center().y - pair[1].center().y).abs() <= tolerance)
            );
            let mut expected =
                serde_json::json!({"G":true,"R":true,"E":true,"J":true,"C":true,"I":true,"S":true});
            for (label, code) in display {
                click(&mut h, label);
                expected[code] = false.into();
                let saved = serde_json::to_value(h.state().options.as_ref().unwrap()).unwrap();
                assert_eq!(saved["systems"], expected, "toggling {label}");
            }
        }
    }

    #[test]
    fn signal_mask_matches_options_width_and_uses_aligned_frequency_rows() {
        use egui_kittest::kittest::By;
        for scale in [1.0, 1.6] {
            let fixture = Fixture::new();
            let mut h = fixture.build_harness(scale, 1.5, true);
            h.set_size(egui::vec2(INITIAL_SIZE[0], INITIAL_SIZE[1]) * (3.0 * scale));
            h.state_mut().options = Some(ConvertOptions::default());
            h.run();
            let options = modal_layout(&h, "conversion options");
            h.state_mut().options = None;
            h.state_mut().mask = Some(SignalMask::default());
            h.run();
            let mask = modal_layout(&h, "signal mask");
            let tolerance = 2.0 / h.ctx.pixels_per_point();
            // Options sets the width unless a frequency row is wider with this
            // platform's font; then the widest row sets it, with no surplus.
            assert!(
                mask.outer.width() + tolerance >= options.outer.width(),
                "mask {:?}, Options {:?}",
                mask.outer,
                options.outer
            );
            let area =
                h.get(By::new().predicate(|node| {
                    node.locate().0 == egui::Id::new("signal mask").accesskit_id()
                }));
            let headings = ["GPS", "GLONASS", "Galileo", "QZSS", "BDS", "NavIC", "SBAS"]
                .map(|name| area.get_by_label(name).rect());
            assert!(
                headings
                    .windows(2)
                    .all(|pair| pair[0].bottom() < pair[1].top())
            );
            let checks: Vec<_> = area
                .query_all(By::new().role(egui::accesskit::Role::CheckBox))
                .collect();
            let mut index = 0;
            let mut columns = Vec::new();
            let mut previous_bottom = f32::NEG_INFINITY;
            for group in &GROUPS {
                for row in group.rows {
                    let top = checks[index].rect().top();
                    assert!(top > previous_bottom);
                    for (column, code) in row.iter().enumerate() {
                        let check = checks[index];
                        assert_eq!(check.accesskit_node().label().as_deref(), Some(*code));
                        let rect = check.rect();
                        assert!((rect.top() - top).abs() <= tolerance);
                        if column >= columns.len() {
                            columns.push(rect.left());
                        }
                        assert!(
                            (rect.left() - columns[column]).abs() <= tolerance,
                            "{} {code}: column {column}: {} vs {}",
                            group.name,
                            rect.left(),
                            columns[column]
                        );
                        index += 1;
                    }
                    previous_bottom = checks[index - 1].rect().bottom();
                }
            }
            assert_eq!(index, checks.len());
            if mask.outer.width() > options.outer.width() + tolerance {
                let style = h.ctx.global_style();
                let inset = egui::Frame::group(&style).total_margin().right
                    + egui::Frame::popup(&style).total_margin().right;
                let widest = checks
                    .iter()
                    .map(|check| check.rect().right())
                    .fold(f32::NEG_INFINITY, f32::max);
                assert!(
                    (mask.outer.right() - inset - widest).abs() <= tolerance,
                    "mask {:?} wider than its widest row ending at {widest}",
                    mask.outer
                );
            }
        }
    }
    #[test]
    fn options_are_content_sized_centred_and_capped_to_the_parent() {
        for scale in [1.0, 1.6] {
            let fixture = Fixture::new();
            let mut h = fixture.scaled_harness(scale, 1.5);
            h.state_mut().options = Some(ConvertOptions::default());
            h.run();
            let parent = h.ctx.content_rect();
            let dialog = h
                .ctx
                .memory(|m| m.area_rect(egui::Id::new("conversion options")))
                .unwrap();
            let tolerance = 2.0 / h.ctx.pixels_per_point();
            assert!(
                (dialog.center() - parent.center()).abs().max_elem() <= tolerance,
                "{dialog:?} is not centred in {parent:?}"
            );
            assert!(parent.contains_rect(dialog));
            if scale == 1.0 {
                assert!(
                    dialog.width()
                        < parent.width() - h.ctx.global_style().spacing.item_spacing.x * 2.0
                );
            }
        }
    }

    #[test]
    fn dialogs_keep_their_content_geometry_when_capped() {
        for scale in [1.0, 1.6] {
            for dialog in 0..4 {
                let fixture = Fixture::new();
                let mut h = fixture.build_harness(scale, 1.5, true);
                match dialog {
                    0 => h.state_mut().options = Some(ConvertOptions::default()),
                    1 => h.state_mut().mask = Some(SignalMask::default()),
                    2 => h.state_mut().controller.close_dialog = true,
                    3 => {
                        std::fs::write(fixture.directory.join("receiver_20080526.obs"), b"exists")
                            .unwrap();
                        h.state_mut().controller.convert();
                    }
                    _ => unreachable!(),
                }
                let name = [
                    "conversion options",
                    "signal mask",
                    "close conversion",
                    "overwrite conversion outputs",
                ][dialog];
                h.set_size(egui::vec2(INITIAL_SIZE[0], INITIAL_SIZE[1]) * (3.0 * scale));
                h.run();
                let full = modal_layout(&h, name);
                assert_modal_contained(&h, &full);
                assert!(full.outer.width() < h.ctx.content_rect().width());
                assert!(
                    full.extent.max_elem() <= 1.0 / h.ctx.pixels_per_point(),
                    "{name} at {scale}: extent {:?}, viewport {:?}",
                    full.extent,
                    full.viewport
                );
                let mut small = full.outer.size() * 0.75;
                // The parent must still fit the heading and footer themselves.
                // Short confirmations have only a single line of scrollable body.
                small.y = small.y.max(
                    full.outer.height() - full.viewport.height()
                        + h.ctx.global_style().spacing.item_spacing.y * 2.0
                        + full.viewport.height() * 0.25,
                );
                h.set_size(small);
                h.run();
                let capped = modal_layout(&h, name);
                assert_modal_contained(&h, &capped);
                assert!(
                    capped.extent.x > 0.0 && capped.extent.y > 0.0,
                    "{name} must scroll on both axes"
                );
                assert_no_modal_reflow(&full, &capped, 2.0 / h.ctx.pixels_per_point());
                let target = [
                    "FCN...",
                    "",
                    "Killing the conversion may leave output files incomplete.",
                    "",
                ][dialog];
                if dialog < 2 {
                    // Reveal the final body control, including SBAS's final 5X.
                    let target = if dialog == 1 {
                        h.query_all(By::new().role(egui::accesskit::Role::CheckBox))
                            .last()
                            .unwrap()
                    } else {
                        h.get_by_label(target)
                    };
                    target.scroll_to_me();
                    h.run();
                    let target = if dialog == 1 {
                        h.query_all(By::new().role(egui::accesskit::Role::CheckBox))
                            .last()
                            .unwrap()
                    } else {
                        h.get_by_label("FCN...")
                    };
                    assert!(h.ctx.content_rect().contains_rect(target.rect()));
                }
                let footer = if dialog == 2 {
                    "Wait"
                } else if dialog == 3 {
                    "Overwrite"
                } else {
                    "OK"
                };
                assert!(capped.outer.contains_rect(h.get_by_label(footer).rect()));
            }
        }
    }

    #[test]
    fn measured_main_minimum_is_published_and_enforced() {
        let fixture = Fixture::new();
        let settings = Settings {
            input: fixture
                .directory
                .join("receiver.ubx")
                .to_string_lossy()
                .into(),
            ..Default::default()
        };
        let mut app = Conv::with_controller(Controller::for_ui_tests(
            settings,
            fixture.directory.clone(),
        ));
        assert_minimum_commands(|ui| app.draw(ui));
        for scale in [1.0, 1.6] {
            let mut h = fixture.scaled_harness(scale, 1.5);
            assert_minimum_respected(&mut h);
            let start = h.get_by_label("Time Start (GPST)").rect();
            let end = h.get_by_label("Time End (GPST)").rect();
            assert!(start.right() <= end.left() && start.center().y == end.center().y);
            let rows = [
                "Time Start (GPST)",
                "Interval",
                "RTCM, RCV RAW or RINEX OBS",
                "Format",
                "Output Directory",
                "RINEX OBS/NAV/GNAV/HNAV/QNAV/LNAV/CNAV/INAV and SBS",
                "OBS",
                "NAV",
                "GNAV",
                "HNAV",
                "QNAV",
                "LNAV",
                "CNAV",
                "INAV",
                "SBS",
                "Convert",
            ]
            .map(|label| h.get_by_label(label).rect());
            assert!(
                rows.windows(2)
                    .all(|pair| pair[0].bottom() <= pair[1].top())
            );
            let bottom = h.get_by_label("SBS").rect();
            let actions: Vec<_> = [
                "Convert",
                "Abort",
                "Options...",
                "Plot...",
                "Process...",
                "Exit",
            ]
            .map(|label| h.get_by_label(label).rect())
            .into();
            assert!(bottom.bottom() <= actions[0].top());
            assert!(
                actions
                    .windows(2)
                    .all(|pair| pair[0].right() <= pair[1].left()
                        && pair[0].center().y == pair[1].center().y)
            );
            assert!(
                actions[0].bottom() <= h.get_by_label(h.state().controller.preview()).rect().top()
            );
        }
    }
}
