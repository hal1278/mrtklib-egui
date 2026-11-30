//! Review images use the native drawing path, shared fonts and style; no processes.
use super::*;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use std::path::PathBuf;
fn harness(plot: usize) -> Harness<'static, PlotApp> {
    let dataset = std::env::var_os("MRTKLIB_EGUI_TEST_MRTKLIB_DIR")
        .map(PathBuf::from)
        .map(|root| root.join("tests/data/malib/MALIB_OSS_data_obsnav_240822-1100.pp.pos"))
        .filter(|p| p.is_file())
        .map(|p| crate::reader::read(&p).unwrap())
        .unwrap_or_else(crate::reader::synthetic);
    let mut controller = Controller::fixture(dataset);
    controller.settings.plot = plot;
    harness_with_controller(controller)
}
fn harness_with_controller(controller: Controller) -> Harness<'static, PlotApp> {
    scaled_harness(controller, 1.0, 1.0)
}
fn scaled_harness(controller: Controller, scale: f32, pixels: f32) -> Harness<'static, PlotApp> {
    let mut h = raw_harness(controller, scale, pixels);
    h.run();
    h
}
fn raw_harness(controller: Controller, scale: f32, pixels: f32) -> Harness<'static, PlotApp> {
    let mut styled = false;
    Harness::builder()
        .with_max_steps(20)
        .with_pixels_per_point(pixels)
        .with_size(egui::vec2(INITIAL_SIZE[0], INITIAL_SIZE[1]))
        .build_ui_state(
            move |ui, app: &mut PlotApp| {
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
                app.draw(&mut layout_contract::native_ui(ui));
            },
            PlotApp::with_controller(controller),
        )
}
fn save(h: &mut Harness<'_, PlotApp>, name: &str) {
    let directory = std::env::var_os("MRTKLIB_EGUI_SNAPSHOT_DIR")
        .filter(|v| !v.is_empty())
        .expect("MRTKLIB_EGUI_SNAPSHOT_DIR must be set for snapshot_ tests");
    let path = PathBuf::from(directory);
    std::fs::create_dir_all(&path).unwrap();
    let image: image::RgbaImage = h
        .render()
        .expect("snapshot rendering requires a GPU adapter and its runtime libraries");
    assert_eq!(
        image.dimensions(),
        (INITIAL_SIZE[0] as u32, INITIAL_SIZE[1] as u32)
    );
    image.save(path.join(format!("{name}.png"))).unwrap();
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_gnd_trk() {
    save(&mut harness(0), "snapshot_plot_gnd_trk");
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_position() {
    save(&mut harness(1), "snapshot_plot_position");
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_nsat() {
    save(&mut harness(2), "snapshot_plot_nsat");
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_options() {
    for (scale, name) in [
        (1.0, "snapshot_plot_options"),
        (1.6, "snapshot_plot_options_large_text"),
    ] {
        let mut h = options_at_text_scale(scale);
        options_layout(&h);
        save(&mut h, name);
    }
}

#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_origin_range_list() {
    let mut h = harness(0);
    h.get_by_label("5m...").click();
    h.run();
    save(&mut h, "snapshot_plot_origin_range_list");
}
#[test]
fn options_cancel_and_validation_preserve_settings() {
    let mut h = harness(0);
    h.get_by_label("Options").click();
    h.run();
    h.get_by_label("Options...").click();
    h.run();
    h.state_mut().options.as_mut().unwrap().y_range = 0.0;
    h.get_by_label("OK").click();
    h.run();
    assert!(h.state().options_error.is_some());
    assert_eq!(h.state().controller.settings.options.y_range, 5.0);
    h.get_by_label("Cancel").click();
    h.run();
    assert!(h.state().options.is_none());
}
#[test]
fn quality_components_and_epoch_selection() {
    let mut h = harness(1);
    h.get_by_label("Plot2").click();
    h.run();
    assert!(!h.state().controller.settings.components[1]);
    h.state_mut().controller.settings.qualities.0 =
        [false, false, false, false, false, false, true, false];
    h.state_mut().controller.rebuild();
    h.run();
    assert!(h.state().controller.samples.iter().all(|s| s.quality == 6));
    assert!(h.state().summary().contains("Q1="));
}

fn only_ppp(h: &mut Harness<'_, PlotApp>) {
    for label in ["FIX", "FLOAT", "SBAS", "DGPS", "SINGLE"] {
        h.get_by_label(label).click();
        h.run();
    }
}
fn hover_epoch(h: &mut Harness<'_, PlotApp>, source: usize) {
    let app = h.state();
    let sample = app
        .controller
        .samples
        .iter()
        .filter(|s| s.source == source)
        .nth(5)
        .unwrap();
    let frame = app.geometry.unwrap().frames[0].unwrap();
    let bounds = if app.controller.settings.plot == 0 {
        app.viewport.track
    } else {
        app.viewport.bounds(ViewTarget::Both(0))
    };
    let [x, y] = coordinates(sample, app.controller.settings.plot, 0);
    let point = egui::pos2(
        frame.left() + ((x - bounds.x.min) / bounds.x.span()) as f32 * frame.width(),
        frame.bottom() - ((y - bounds.y.min) / bounds.y.span()) as f32 * frame.height(),
    );
    h.event(egui::Event::PointerMoved(point));
    h.run();
}

fn select(h: &mut Harness<'_, PlotApp>, current: &str, next: &str) {
    h.get(
        egui_kittest::kittest::By::new()
            .role(egui::accesskit::Role::ComboBox)
            .value(current),
    )
    .click();
    h.run();
    h.get(
        egui_kittest::kittest::By::new()
            .role(egui::accesskit::Role::Button)
            .label(next),
    )
    .click();
    h.run();
}
#[test]
fn every_combo_exposes_its_last_choice_without_scrolling() {
    let mut h = harness(0);
    select(&mut h, "Gnd Trk", "NSat");
    assert_eq!(h.state().controller.settings.plot, 2);
    only_ppp(&mut h);
    assert!(h.state().controller.settings.qualities.visible(6));
    h.get_by_label("Options").click();
    h.run();
    h.get_by_label("Options...").click();
    h.run();
    select(&mut h, "h:m:s GPST", "www/ssss");
    select(&mut h, "www/ssss", "h:m:s UTC");
    select(&mut h, "Degrees", "DMS");
    select(&mut h, "Mark/Line", "Line");
    select(&mut h, "2", "20");
    select(&mut h, "Average Pos", "Lat/Lon/Hgt");
    let o = h.state().options.as_ref().unwrap();
    assert!(o.dms);
    assert_eq!(o.style, 2);
    assert_eq!(o.mark_size, 20);
    assert_eq!(o.origin, 5);
}

fn select_range(h: &mut Harness<'_, PlotApp>, current: &str, next: &str) {
    h.get_by_label(&format!("{current}...")).click();
    h.run();
    h.get_by_label(next).click();
    h.run();
}
#[test]
fn range_list_centres_immediately_and_shares_the_options_value() {
    for kind in [0, 1] {
        let mut h = harness(kind);
        let time = h.state().viewport.time;
        select_range(&mut h, "5m", "1000km");
        assert_eq!(h.state().controller.settings.options.y_range, 1_000_000.0);
        select_range(&mut h, "1000km", "5cm");
        assert_eq!(h.state().controller.settings.options.y_range, 0.05);
        assert_eq!(h.state().viewport.time, time);
        if kind == 0 {
            let bounds = h.state().viewport.track;
            let frame = h.state().geometry.unwrap().frames[0].unwrap();
            assert_eq!(bounds.x.center(), 0.0);
            assert_eq!(bounds.y.center(), 0.0);
            assert!((bounds.y.span() - 0.1).abs() < 1e-9);
            assert!(
                (bounds.x.span() / f64::from(frame.width())
                    - bounds.y.span() / f64::from(frame.height()))
                .abs()
                    < 1e-9
            );
        } else {
            assert_eq!(h.state().viewport.vertical, [Range::new(-0.05, 0.05); 3]);
        }
        h.get_by_label("Options").click();
        h.run();
        h.get_by_label("Options...").click();
        h.run();
        assert_eq!(h.state().options.as_ref().unwrap().y_range, 0.05);
        h.state_mut().options.as_mut().unwrap().y_range = 0.075;
        h.get_by_label("OK").click();
        h.run();
        // A custom Options value remains exact; the list doesn't snap it to a preset.
        select_range(&mut h, "0.075m", "2m");
        assert_eq!(h.state().controller.settings.options.y_range, 2.0);
        // Choosing the already-selected item still centres the view.
        if kind == 0 {
            h.state_mut().viewport.track.x = Range::new(10.0, 20.0);
        } else {
            h.state_mut().viewport.vertical = [Range::new(10.0, 20.0); 3];
        }
        select_range(&mut h, "2m", "2m");
        if kind == 0 {
            assert_eq!(h.state().viewport.track.x.center(), 0.0);
        } else {
            assert_eq!(h.state().viewport.vertical, [Range::new(-2.0, 2.0); 3]);
        }
    }
    let h = harness(2);
    assert!(h.get_by_label("5m...").accesskit_node().is_disabled());
}

#[test]
fn wheel_hit_testing_recognises_each_time_label_band() {
    let geometry = Geometry {
        kind: 1,
        canvas: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(300.0, 600.0)),
        frames: std::array::from_fn(|i| {
            let top = 20.0 + i as f32 * 200.0;
            Some(egui::Rect::from_min_max(
                egui::pos2(50.0, top),
                egui::pos2(290.0, top + 130.0),
            ))
        }),
    };
    for i in 0..3 {
        let frame = geometry.frames[i].unwrap();
        let label = egui::pos2(frame.center().x, frame.bottom() + 20.0);
        assert_eq!(geometry.wheel_area(label), Area::Time);
        assert_eq!(geometry.wheel_area(frame.center()), Area::Graph(i));
        assert_eq!(
            geometry.wheel_area(egui::pos2(10.0, frame.center().y)),
            Area::Left(i)
        );
        assert_eq!(
            geometry.wheel_area(egui::pos2(10.0, label.y)),
            Area::Outside
        );
        // The requested deviation concerns the wheel, not drag/double-click mapping.
        assert_eq!(
            geometry.area(label),
            if i == 2 { Area::Time } else { Area::Outside }
        );
    }
    assert_eq!(geometry.wheel_area(egui::pos2(150.0, 10.0)), Area::Outside);
    assert_eq!(geometry.wheel_area(egui::pos2(150.0, 610.0)), Area::Outside);
    let hidden_middle = Geometry {
        frames: [geometry.frames[0], None, geometry.frames[2]],
        ..geometry
    };
    assert_eq!(
        hidden_middle.wheel_area(egui::pos2(150.0, 170.0)),
        Area::Time
    );
    let track = Geometry {
        kind: 0,
        ..geometry
    };
    assert_eq!(track.wheel_area(egui::pos2(150.0, 170.0)), Area::Graph(0));
}

#[test]
fn quality_change_keeps_manual_range_for_each_plot() {
    for kind in 0..=2 {
        let mut h = harness(kind);
        {
            let app = h.state_mut();
            if kind == 0 {
                app.viewport.track = Bounds {
                    x: Range::new(100.0, 120.0),
                    y: Range::new(-10.0, 10.0),
                }
                .equal_aspect([
                    f64::from(app.geometry.unwrap().frames[0].unwrap().width()),
                    f64::from(app.geometry.unwrap().frames[0].unwrap().height()),
                ]);
            } else {
                app.viewport.time = Range::new(100.0, 200.0);
                app.viewport.vertical = [Range::new(7.0, 11.0); 3];
            }
        }
        h.run();
        let before = h.state().viewport.clone();
        only_ppp(&mut h);
        assert_eq!(
            h.state().viewport,
            before,
            "quality change fitted plot {kind}"
        );
        // An empty filter still retains its axes and range.
        for point in &mut h.state_mut().controller.dataset.as_mut().unwrap().points {
            point.quality = 1;
        }
        h.state_mut().controller.rebuild();
        h.run();
        assert!(h.state().controller.samples.is_empty());
        assert_eq!(h.state().viewport, before);
    }
}
fn wheel_at(h: &mut Harness<'_, PlotApp>, point: egui::Pos2, modifiers: egui::Modifiers) {
    h.event(egui::Event::PointerMoved(point));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move,
        modifiers,
    });
    h.run();
}
#[test]
fn wheel_zooms_track_about_its_centre_and_time_panels_by_area_with_shared_time() {
    let mut h = harness(0);
    let frame = h.state().geometry.unwrap().frames[0].unwrap();
    let point = frame.left_top() + egui::vec2(frame.width() * 0.25, frame.height() * 0.75);
    let before = h.state().viewport.track;
    wheel_at(&mut h, point, egui::Modifiers::NONE);
    let after = h.state().viewport.track;
    let factor = navigation::wheel_factor(1.0);
    assert!((after.x.span() / before.x.span() - factor).abs() < 1e-8);
    assert!((after.y.span() / before.y.span() - factor).abs() < 1e-8);
    // RTKPLOT keeps the track centre wherever the cursor is (`plotmain.cpp:1716-1718`).
    assert!((after.x.center() - before.x.center()).abs() < 1e-8);
    assert!((after.y.center() - before.y.center()).abs() < 1e-8);
    let mut h = harness(1);
    let frame = h.state().geometry.unwrap().frames[1].unwrap();
    let before = h.state().viewport.clone();
    wheel_at(&mut h, frame.center(), egui::Modifiers::CTRL);
    assert_eq!(h.state().viewport.time, before.time);
    assert_eq!(h.state().viewport.vertical[0], before.vertical[0]);
    assert!(
        (h.state().viewport.vertical[1].span() / before.vertical[1].span() - factor).abs() < 1e-8
    );
    for kind in [1, 2] {
        let mut h = harness(kind);
        for components in [[true; 3], [true, false, true], [false, true, false]] {
            h.state_mut().controller.settings.components = components;
            h.run();
            for i in 0..3 {
                let g = h.state().geometry.unwrap();
                let Some(frame) = g.frames[i] else { continue };
                let bottom = g.frames[i + 1..]
                    .iter()
                    .flatten()
                    .next()
                    .map_or(g.canvas.bottom(), |next| next.top());
                let point = egui::pos2(frame.center().x, (frame.bottom() + bottom) / 2.0);
                let before = h.state().viewport.clone();
                wheel_at(&mut h, point, egui::Modifiers::NONE);
                assert!(
                    (h.state().viewport.time.span() / before.time.span() - factor).abs() < 1e-8,
                    "time labels of panel {i} in plot {kind} did not zoom shared time"
                );
                assert!((h.state().viewport.time.center() - before.time.center()).abs() < 1e-8);
                assert_eq!(h.state().viewport.vertical, before.vertical);
            }
        }
    }
}

#[test]
fn fit_time_uses_all_epochs_and_fit_vertical_uses_filtered_components() {
    let mut h = harness(1);
    only_ppp(&mut h);
    let extent = h.state().time_extent().unwrap();
    h.state_mut().viewport.time = Range::new(1.0, 2.0);
    h.get_by_label("Fit Horizontal").click();
    h.run();
    assert_eq!(h.state().viewport.time, extent);
    h.state_mut().viewport.vertical = [Range::new(-99.0, 99.0); 3];
    h.get_by_label("Fit Vertical").click();
    h.run();
    for i in 0..3 {
        let expected =
            navigation::fit_component(h.state().controller.samples.iter().map(|s| s.enu[i]))
                .unwrap();
        assert_eq!(h.state().viewport.vertical[i], expected);
    }
}
#[test]
fn auto_fit_option_does_not_immediately_reset_the_view() {
    let mut h = harness(1);
    h.state_mut().viewport.time = Range::new(1.0, 2.0);
    h.state_mut().viewport.vertical = [Range::new(7.0, 8.0); 3];
    h.run();
    let before = h.state().viewport.clone();
    h.get_by_label("Options").click();
    h.run();
    h.get_by_label("Options...").click();
    h.run();
    select(&mut h, "ON", "OFF");
    h.get_by_label("OK").click();
    h.run();
    assert!(!h.state().controller.settings.options.auto_fit);
    assert_eq!(h.state().viewport, before);
    select(&mut h, "Position", "NSat");
    select(&mut h, "NSat", "Position");
    assert_eq!(h.state().viewport.time, before.time);
    assert_eq!(h.state().viewport.vertical, [Range::new(-5.0, 5.0); 3]);
}
fn drag(
    h: &mut Harness<'_, PlotApp>,
    start: egui::Pos2,
    delta: egui::Vec2,
    button: egui::PointerButton,
) {
    h.event(egui::Event::PointerMoved(start));
    h.event(egui::Event::PointerButton {
        pos: start,
        button,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.event(egui::Event::PointerMoved(start + delta));
    h.event(egui::Event::PointerButton {
        pos: start + delta,
        button,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
}
#[test]
fn primary_drag_pans_and_secondary_drag_scales_the_source_axes() {
    let mut h = harness(0);
    let frame = h.state().geometry.unwrap().frames[0].unwrap();
    let before = h.state().viewport.track;
    drag(
        &mut h,
        frame.center(),
        egui::vec2(20.0, 30.0),
        egui::PointerButton::Primary,
    );
    let after = h.state().viewport.track;
    assert!((after.x.span() - before.x.span()).abs() < 1e-8);
    assert!(
        (after.x.center()
            - (before.x.center() - 20.0 * before.x.span() / f64::from(frame.width())))
        .abs()
            < 1e-8
    );
    assert!(
        (after.y.center()
            - (before.y.center() + 30.0 * before.y.span() / f64::from(frame.height())))
        .abs()
            < 1e-8
    );
    let mut h = harness(1);
    let frame = h.state().geometry.unwrap().frames[1].unwrap();
    let before = h.state().viewport.clone();
    drag(
        &mut h,
        frame.center(),
        egui::vec2(100.0, 20.0),
        egui::PointerButton::Secondary,
    );
    assert!((h.state().viewport.time.span() / before.time.span() - 0.5).abs() < 1e-8);
    assert_eq!(h.state().viewport.vertical, before.vertical);
    let before = h.state().viewport.clone();
    drag(
        &mut h,
        egui::pos2(frame.left() - 10.0, frame.center().y),
        egui::vec2(20.0, 100.0),
        egui::PointerButton::Secondary,
    );
    assert_eq!(h.state().viewport.time, before.time);
    assert!((h.state().viewport.vertical[1].span() / before.vertical[1].span() - 2.0).abs() < 1e-8);
}

#[test]
fn track_fit_uses_the_settled_frame_and_contains_every_sample() {
    let mut h = harness(0);
    for button in [None, Some("Fit Horizontal"), Some("Fit Vertical")] {
        if let Some(button) = button {
            h.state_mut().viewport.track.x = Range::new(1000.0, 2000.0);
            h.get_by_label(button).click();
            h.run();
        }
        let app = h.state();
        let b = app.viewport.track;
        for sample in &app.controller.samples {
            assert!((b.x.min..=b.x.max).contains(&sample.enu[0]));
            assert!((b.y.min..=b.y.max).contains(&sample.enu[1]));
        }
        let frame = app.geometry.unwrap().frames[0].unwrap();
        assert!(
            (b.x.span() / f64::from(frame.width()) - b.y.span() / f64::from(frame.height())).abs()
                < 1e-9
        );
    }
}

#[test]
#[ignore = "requires MRTKLIB_EGUI_TEST_MRTKLIB_DIR, MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_solution2_overlay_and_difference() {
    let root = PathBuf::from(
        std::env::var_os("MRTKLIB_EGUI_TEST_MRTKLIB_DIR")
            .expect("MRTKLIB_EGUI_TEST_MRTKLIB_DIR is required for the two-file snapshot"),
    );
    let read = |suffix| {
        crate::reader::read(&root.join(format!(
            "tests/data/malib/MALIB_OSS_data_obsnav_240822-1100.{suffix}.pos"
        )))
        .unwrap()
    };
    let mut controller = Controller::fixture(read("pp"));
    controller.dataset2 = Some(read("rt"));
    controller.toggle(1);
    assert!(controller.error.is_none());
    assert!(controller.samples.iter().any(|s| s.source == 0));
    assert!(controller.samples.iter().any(|s| s.source == 1));
    let mut h = harness_with_controller(controller);
    save(&mut h, "snapshot_plot_solution2_overlay");
    h.get_by_label("1-2").click();
    h.run();
    h.get_by_label("Fit Vertical").click();
    h.run();
    assert!(!h.state().controller.samples.is_empty());
    assert!(h.state().controller.samples.iter().all(|s| s.source == 2));
    save(&mut h, "snapshot_plot_solution2_difference");
    select(&mut h, "Gnd Trk", "Position");
    save(&mut h, "snapshot_plot_solution2_difference_position");
    h.get_by_label("1").click();
    h.run();
    h.get_by_label("2").click();
    h.run();
    h.get_by_label("Fit Vertical").click();
    h.run();
    save(&mut h, "snapshot_plot_solution2_overlay_position");
}

fn two_solutions(plot: usize) -> Controller {
    let mut controller = Controller::fixture(crate::reader::synthetic());
    let mut second = crate::reader::synthetic();
    for p in &mut second.points {
        p.position[0] += 50.0;
        p.time += 0.01;
        p.time_ns += 10_000_000;
        p.quality = 5;
    }
    controller.dataset2 = Some(second);
    controller.settings.plot = plot;
    controller.rebuild();
    controller
}

#[test]
fn dataset_buttons_status_and_line_styles_follow_rtkplot() {
    let mut h = harness_with_controller(two_solutions(1));
    assert_eq!(line_style(0), LineStyle::Solid);
    assert_eq!(line_style(1), LineStyle::Dashed { length: 1.0 });
    assert_eq!(line_style(2), LineStyle::Solid);
    h.get_by_label("2").click();
    h.run();
    assert_eq!(h.state().controller.selection.data, [true, true]);
    hover_epoch(&mut h, 0);
    assert!(h.state().epoch_text().starts_with("[1]"));
    assert!(h.state().summary().starts_with("[1]"));
    h.get_by_label("1").click();
    h.run();
    assert_eq!(h.state().controller.selection.data, [false, true]);
    h.get_by_label("Fit Vertical").click();
    h.run();
    hover_epoch(&mut h, 1);
    assert!(h.state().epoch_text().starts_with("[2]"));
    assert!(h.state().summary().starts_with("[2]"));
    h.get_by_label("1-2").click();
    h.run();
    assert_eq!(h.state().controller.selection.data, [false, false]);
    assert!(h.state().controller.selection.difference);
    assert!(h.state().summary().contains("Q5="));
    h.get_by_label("Fit Vertical").click();
    h.run();
    hover_epoch(&mut h, 2);
    assert!(h.state().epoch_text().starts_with("[1-2]"));
    select(&mut h, "Position", "NSat");
    assert!(h.get_by_label("1-2").accesskit_node().is_disabled());
    assert!(h.state().controller.samples.is_empty());
    h.get_by_label("2").click();
    h.run();
    assert!(!h.state().controller.selection.difference);
    assert!(h.state().controller.samples.iter().all(|s| s.source == 1));
    h.get_by_label("2").click();
    h.run();
    assert!(h.state().controller.samples.is_empty());
    assert!(h.state().summary().is_empty());
}

#[test]
fn range_fit_includes_selected_series_or_the_difference() {
    for plot in [0, 1] {
        let mut h = harness_with_controller(two_solutions(plot));
        h.get_by_label("2").click();
        h.run();
        h.get_by_label("Fit Vertical").click();
        h.run();
        let fits = |h: &Harness<'_, PlotApp>| {
            let app = h.state();
            for s in &app.controller.samples {
                if plot == 0 {
                    assert!(
                        (app.viewport.track.x.min..=app.viewport.track.x.max).contains(&s.enu[0])
                    );
                    assert!(
                        (app.viewport.track.y.min..=app.viewport.track.y.max).contains(&s.enu[1])
                    );
                } else {
                    for (i, range) in app.viewport.vertical.iter().enumerate() {
                        assert!((range.min..=range.max).contains(&s.enu[i]));
                    }
                }
            }
        };
        fits(&h);
        h.get_by_label("1-2").click();
        h.run();
        h.get_by_label("Fit Vertical").click();
        h.run();
        fits(&h);
        assert!(!h.state().controller.samples.is_empty());
    }
}

#[test]
fn status_has_one_summary_per_shown_dataset_and_switches_percentages() {
    let mut c = two_solutions(1);
    // A missing epoch makes the two denominators observably different.
    c.dataset.as_mut().unwrap().points.remove(1);
    c.toggle(1);
    let mut h = harness_with_controller(c);
    let summary = h.state().summary();
    assert_eq!(summary.lines().count(), 2);
    assert!(summary.lines().nth(1).unwrap().starts_with("[2]"));
    assert!(!summary.contains("Malformed"));
    assert!(!summary.contains("FIX"));
    h.get_by_label("% Epochs").click();
    h.run();
    assert_ne!(h.state().summary(), summary);
    assert!(h.state().controller.settings.interval_percentages);
    let count_text = |text: &str| {
        text.split("Q1=")
            .nth(1)
            .unwrap()
            .split(' ')
            .next()
            .unwrap()
            .to_string()
    };
    assert_eq!(count_text(&summary), count_text(&h.state().summary()));
    h.get_by_label("1-2").click();
    h.run();
    assert_eq!(h.state().summary().lines().count(), 1);
    assert!(h.state().summary().starts_with("[1-2]"));
}

#[test]
fn cursor_uses_epoch_only_near_a_point_and_reports_the_hovered_dataset() {
    let mut c = two_solutions(1);
    c.toggle(1);
    let mut h = harness_with_controller(c);
    hover_epoch(&mut h, 1);
    assert!(h.state().epoch_text().starts_with("[2]"));
    assert!(h.state().epoch_text().contains("Q=5"));
    let frame = h.state().geometry.unwrap().frames[1].unwrap();
    h.event(egui::Event::PointerMoved(
        frame.left_top() + egui::vec2(70.0, 10.0),
    ));
    h.run();
    assert!(h.state().hovered.is_none());
    let text = h.state().epoch_text();
    assert!(text.contains("GPST  N="), "{text}");
    assert!(!text.contains("Q="));
    assert!(!text.contains('['));
}

#[test]
fn difference_height_cursor_reports_the_plotted_height_difference() {
    let mut c = two_solutions(1);
    c.settings.height = true;
    c.toggle(2);
    let mut h = harness_with_controller(c);
    hover_epoch(&mut h, 2);
    assert!(h.state().epoch_text().contains("dH="));
}

#[test]
fn nsat_panels_follow_the_plot_buttons_and_height_stays_position_only() {
    let mut h = harness(2);
    assert!(h.query_by_label("Plot2").is_some());
    assert!(h.query_by_label("U").is_none() && h.query_by_label("Height").is_none());
    h.get_by_label("Plot2").click();
    h.run();
    let frames = h.state().geometry.unwrap().frames;
    assert!(frames[0].is_some() && frames[1].is_none() && frames[2].is_some());
}

#[test]
fn track_cursor_off_the_points_shows_its_latitude_and_longitude() {
    let mut h = harness(0);
    h.state_mut().hovered = None;
    h.state_mut().cursor = Some((0, [1.0, 2.0]));
    let both = h.state().epoch_text();
    assert!(
        both.contains("°") && both.contains("E=1.0000 N=2.0000"),
        "{both}"
    );
    assert!(!both.contains("H="), "{both}");
    h.state_mut().controller.dataset.as_mut().unwrap().relative = true;
    let relative = h.state().epoch_text();
    assert!(!relative.contains("°") && relative.contains("E=1.0000 N=2.0000"));
}

#[test]
fn absolute_cursor_keeps_llh_and_enu_when_status_text_scrolls() {
    let rendered_widths = |h: &Harness<'_, PlotApp>| {
        let current = h.state().epoch_text();
        h.output()
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == current => {
                    Some((text.galley.size().x, shape.clip_rect.width()))
                }
                _ => None,
            })
            .expect("the complete cursor line must be rendered")
    };
    for kind in [0, 1] {
        for scale in [1.0, 1.6] {
            let mut controller = Controller::fixture(crate::reader::synthetic());
            controller.settings.plot = kind;
            let mut h = scaled_harness(controller, scale, 1.5);
            h.set_size(egui::vec2(2400.0, INITIAL_SIZE[1]));
            h.run();
            hover_epoch(&mut h, 0);
            let full = h.state().epoch_text();
            for field in ["°", "H=", "E=", "N=", "U=", "Q="] {
                assert!(full.contains(field), "{field} missing from {full}");
            }
            let (drawn, available) = rendered_widths(&h);
            assert!(drawn <= available);
            // Derive a narrower viewport from its rendered text, rather than
            // depending on the platform font's width at a hard-coded window size.
            h.set_size(egui::vec2(drawn / 2.0, h.ctx.content_rect().height()));
            h.run();
            h.get_by_label("Fit Horizontal").click();
            h.run();
            hover_epoch(&mut h, 0);
            assert!(h.state().hovered.is_some());
            let narrow = h.state().epoch_text();
            for field in ["°", "H=", "E=", "N=", "U=", "Q="] {
                assert!(narrow.contains(field), "{field} missing from {narrow}");
            }
            let (drawn, available) = rendered_widths(&h);
            assert!(
                drawn > available,
                "the full line must overflow the scrolling column"
            );
            if kind == 0 {
                let point = h.state().geometry.unwrap().frames[0].unwrap().center();
                h.event(egui::Event::PointerMoved(point));
                h.run();
                assert!(h.state().hovered.is_none());
                let text = h.state().epoch_text();
                assert!(
                    text.contains('°') && text.contains("E=") && text.contains("N="),
                    "{text}"
                );
                assert!(!text.contains("H=") && !text.contains("U="));
                let (drawn, available) = rendered_widths(&h);
                assert!(drawn > available);
            }
            assert!(h.query_by_label("LLH").is_none());
            assert!(h.query_by_label("ENU").is_none());
        }
    }
}

#[test]
fn info_indicator_retains_each_dataset_diagnostics_when_window_closes() {
    let mut c = two_solutions(0);
    c.dataset.as_mut().unwrap().malformed = 3;
    c.dataset2
        .as_mut()
        .unwrap()
        .warnings
        .push("Height is geodetic".into());
    c.file_errors[1].push("cannot open solution /missing.pos".into());
    c.error = Some("settings could not be saved".into());
    let mut h = harness_with_controller(c);
    assert_eq!(h.state().info_items().len(), 4);
    h.get_by_label("⚠ 4").click();
    h.run();
    assert!(h.state().info_open);
    assert!(
        h.state()
            .info_items()
            .iter()
            .any(|(error, text)| *error && text.starts_with("[2]"))
    );
    h.state_mut().info_open = false;
    h.run();
    h.get_by_label("1").click();
    h.run();
    assert_eq!(h.state().info_items().len(), 4);
    assert!(!h.state().info_open);
    assert!(h.query_by_label("⚠ 4").is_some());
}

#[test]
fn component_controls_only_show_for_time_plots_and_height_changes_only_third_range() {
    let mut h = harness(0);
    assert!(h.query_by_label("Plot1").is_none());
    select(&mut h, "Gnd Trk", "Position");
    let before = h.state().viewport.clone();
    let button_rect = h.get_by_label("U").rect();
    let toolbar_rect = h.get_by_label("FIX").rect();
    let panel_heights = h
        .state()
        .geometry
        .unwrap()
        .frames
        .map(|frame| frame.unwrap().height());
    h.get_by_label("U").click();
    h.run();
    assert!(h.state().controller.settings.height);
    assert_eq!(h.get_by_label("Height").rect(), button_rect);
    assert_eq!(h.get_by_label("FIX").rect(), toolbar_rect);
    assert_eq!(
        h.state()
            .geometry
            .unwrap()
            .frames
            .map(|frame| frame.unwrap().height()),
        panel_heights
    );
    assert_eq!(h.state().viewport.time, before.time);
    assert_eq!(h.state().viewport.vertical[..2], before.vertical[..2]);
    for s in &h.state().controller.samples {
        assert_eq!(s.vertical, s.height);
    }
    select(&mut h, "Position", "NSat");
    assert!(h.query_by_label("Plot1").is_some());
    assert!(h.query_by_label("Height").is_none());
}

#[test]
fn all_quality_button_restores_each_quality_and_every_control_fits_default_width() {
    let mut h = harness(1);
    let before = h.state().viewport.clone();
    h.get_by_label("All").click();
    h.run();
    assert_eq!(h.state().controller.settings.qualities.0, [false; 8]);
    assert!(h.state().controller.samples.is_empty());
    h.get_by_label("All").click();
    h.run();
    assert_eq!(h.state().controller.settings.qualities.0, [true; 8]);
    assert_eq!(h.state().viewport, before);
    only_ppp(&mut h);
    h.get_by_label("PPP").click();
    h.run();
    assert!(h.state().controller.samples.is_empty());
    h.get_by_label("All").click();
    h.run();
    assert_eq!(h.state().controller.settings.qualities.0, [true; 8]);
    for label in [
        "Plot1",
        "Plot2",
        "Plot3",
        "U",
        "FIX",
        "FLOAT",
        "SBAS",
        "DGPS",
        "SINGLE",
        "PPP",
        "Fit Horizontal",
        "Fit Vertical",
        "Center Origin",
        "5m...",
    ] {
        let node = h.get_by_label(label);
        let rect = node.rect();
        assert!(
            rect.left() >= 0.0 && rect.right() <= INITIAL_SIZE[0],
            "{label} outside default window: {rect:?}"
        );
    }
}

#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_two_dataset_status() {
    let mut c = two_solutions(1);
    c.toggle(1);
    c.settings.last_file = Some(
        "/a/long/directory/for/the/first/solution/complete-first-solution-filename.pos".into(),
    );
    c.settings.last_file2 = Some("/another/long/directory/second-solution-filename.pos".into());
    c.set_override_hz(0, Some("1")).unwrap();
    let mut h = harness_with_controller(c);
    hover_epoch(&mut h, 1);
    save(&mut h, "snapshot_plot_two_dataset_status");
    h.get_by_label("Rate 1: 1 Hz (manual)").click();
    h.run();
    save(&mut h, "snapshot_plot_rate_override");
    h.state_mut().rate_drafts[0] = "2".into();
    h.run();
    h.get_by_label("Apply override").click();
    h.run();
    assert_eq!(h.state().controller.override_hz(0), Some(2.0));
    h.get_by_label("Rate 1: 2 Hz (manual)").click();
    h.run();
    h.get_by_label("Use estimated").click();
    h.run();
    assert_eq!(h.state().controller.override_hz(0), None);
}

#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_info_window() {
    let mut c = two_solutions(0);
    c.dataset.as_mut().unwrap().malformed = 12;
    c.dataset.as_mut().unwrap().duplicates_removed = 2;
    c.dataset
        .as_mut()
        .unwrap()
        .warnings
        .push("Geodetic height: displayed as supplied in the solution file".into());
    c.dataset2
        .as_mut()
        .unwrap()
        .warnings
        .push("UTC converted to GPST using the built-in leap-second table".into());
    c.file_errors[1].push("cannot open solution /example/missing.pos: file does not exist".into());
    let mut h = harness_with_controller(c);
    h.get_by_label("⚠ 5").click();
    h.run();
    save(&mut h, "snapshot_plot_info_window");
}

#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_position_height() {
    let mut h = harness(1);
    h.get_by_label("U").click();
    h.run();
    save(&mut h, "snapshot_plot_position_height");
}

#[test]
fn status_times_match_the_plot_for_each_time_option_and_dataset() {
    for (utc, week_time, first, epoch, second) in [
        (
            false,
            false,
            "2024/08/22 11:00:00.000 GPST",
            "2024/08/22 11:00:05.000 GPST",
            "2024/08/22 11:00:00.010",
        ),
        (
            true,
            false,
            "2024/08/22 10:59:42.000 UTC",
            "2024/08/22 10:59:47.000 UTC",
            "2024/08/22 10:59:42.010",
        ),
        (
            true,
            true,
            "2328/385200.000 GPST",
            "2328/385205.000 GPST",
            "2328/385200.010",
        ),
    ] {
        let mut c = two_solutions(1);
        c.selection.data = [true; 2];
        c.apply_options(Options {
            utc,
            week_time,
            ..Default::default()
        })
        .unwrap();
        let mut h = harness_with_controller(c);
        let (first_time, system) = first.rsplit_once(' ').unwrap();
        let summary = h.state().summary();
        assert!(
            summary.starts_with(&format!("[1] {first_time} - ")),
            "{summary}"
        );
        assert!(summary.lines().all(|line| line.contains(system)));
        assert!(
            summary
                .lines()
                .nth(1)
                .unwrap()
                .starts_with(&format!("[2] {second} - "))
        );
        let plot_time = h.state().controller.samples[0].time;
        assert_eq!(
            format!("{} {system}", time::format(plot_time, week_time, true)),
            first
        );
        hover_epoch(&mut h, 0);
        assert!(
            h.state()
                .epoch_text()
                .starts_with(&format!("[1] {epoch}  "))
        );
        hover_epoch(&mut h, 1);
        assert!(h.state().epoch_text().starts_with(&format!(
            "[2] {} ",
            time::format(plot_time + 5.01, week_time, true)
        )));
        // Plot coordinates already use display time; cursor text must not convert again.
        h.state_mut().hovered = None;
        h.state_mut().cursor = Some((1, [plot_time, 0.125]));
        assert_eq!(h.state().epoch_text(), format!("{first}  N=0.1250 m"));
        h.get_by_label("1-2").click();
        h.run();
        assert!(
            h.state()
                .summary()
                .starts_with(&format!("[1-2] {first_time} - "))
        );
        h.get_by_label("Fit Vertical").click();
        h.run();
        hover_epoch(&mut h, 2);
        assert!(
            h.state()
                .epoch_text()
                .starts_with(&format!("[1-2] {epoch}  "))
        );
    }
}

#[test]
fn hidden_dataset_origin_error_is_reported_without_removing_the_visible_dataset() {
    let mut c = two_solutions(0);
    c.dataset.as_mut().unwrap().relative = true;
    for (i, point) in c.dataset.as_mut().unwrap().points.iter_mut().enumerate() {
        point.position = [i as f64 * 0.02, 1.0, 0.0];
    }
    c.rebuild();
    let mut h = harness_with_controller(c);
    assert_eq!(
        h.state().controller.samples.len(),
        h.state().controller.dataset.as_ref().unwrap().points.len()
    );
    let items = h.state().info_items();
    assert_eq!(items.len(), 1);
    assert!(items[0].0);
    assert!(items[0].1.starts_with("[2]"));
    assert!(items[0].1.contains("absolute Solution-1"));
    h.get_by_label("⚠ 1").click();
    h.run();
    assert!(h.state().info_open);
    h.state_mut().info_open = false;
    // NSat needs no coordinate origin, so the conversion error resolves.
    select(&mut h, "Gnd Trk", "NSat");
    assert!(h.state().info_items().is_empty());
    assert!(h.query_by_label("⚠ 1").is_none());
    assert!(!h.state().controller.samples.is_empty());
}

#[test]
fn absolute_height_statistics_omit_rms_about_zero() {
    assert_eq!(
        component_statistics("1", &[1.0, 3.0], true),
        "[1] AVE=2.0000  STD=1.4142  RMS=2.2361 m"
    );
    assert_eq!(
        component_statistics("1", &[1.0, 3.0], false),
        "[1] AVE=2.0000  STD=1.4142 m"
    );
}

#[test]
fn data2_mark_follows_the_selected_data1_epoch_within_twice_dttol() {
    let mut c = two_solutions(0);
    c.selection.data = [true, true];
    c.rebuild();
    let samples = &c.samples;
    let data1: Vec<_> = samples.iter().filter(|s| s.source == 0).collect();
    for s in [data1[0], data1[data1.len() - 1]] {
        let marks = selected_marks(samples, Some((0, s.index)));
        assert_eq!(marks.len(), 2);
        let companion = &samples[marks[1]];
        assert_eq!(companion.source, 1);
        assert!((companion.time - s.time).abs() < 0.05);
    }
    let first2 = samples.iter().find(|s| s.source == 1).unwrap().index;
    assert_eq!(selected_marks(samples, Some((1, first2))).len(), 1);
    let mut far = two_solutions(0);
    for p in &mut far.dataset2.as_mut().unwrap().points {
        p.time += 0.05;
        p.time_ns += 50_000_000;
    }
    far.selection.data = [true, true];
    far.rebuild();
    let first1 = far.samples.iter().find(|s| s.source == 0).unwrap().index;
    assert_eq!(selected_marks(&far.samples, Some((0, first1))).len(), 1);
}

#[test]
fn off_point_track_cursor_needs_every_shown_dataset_absolute() {
    let mut c = two_solutions(0);
    c.dataset2.as_mut().unwrap().relative = true;
    c.selection.data = [false, true];
    c.rebuild();
    let mut h = harness_with_controller(c);
    h.state_mut().hovered = None;
    h.state_mut().cursor = Some((0, [1.0, 2.0]));
    assert!(!h.state().epoch_text().contains("°"));
    h.state_mut().controller.selection.data = [true, false];
    assert!(h.state().epoch_text().contains("°"));
}

#[test]
fn difference_quality_buttons_follow_the_matched_quality() {
    let mut c = two_solutions(0);
    for p in &mut c.dataset.as_mut().unwrap().points {
        p.quality = 1;
    }
    c.toggle(2);
    let h = harness_with_controller(c);
    assert!(h.state().controller.samples.iter().all(|s| s.quality == 5));
    assert!(h.query_by_label("FIX").is_none());
    assert!(h.query_by_label("SINGLE").is_some());
}

#[test]
fn show_track_controls_marks_scroll_status_and_stops_animation() {
    for kind in 0..3 {
        let mut h = harness(kind);
        assert!(h.state().playback_marks().is_empty());
        assert!(h.state().cursor_time().is_none());
        assert!(h.query_by_label("Time Scroll").is_none());
        let fix = if kind == 0 { "Fix Center" } else { "Fix Horiz" };
        assert!(h.get_by_label(fix).accesskit_node().is_disabled());
        h.get_by_label("Show Track").click();
        h.run();
        assert!(!h.state().playback_marks().is_empty());
        assert!(h.state().cursor_time().is_some());
        assert!(h.query_by_label("Time Scroll").is_some());
        assert!(!h.get_by_label(fix).accesskit_node().is_disabled());
        assert!(h.state().summary().contains("Q="));
        assert!(!h.state().summary().contains("Q1="));
        // The harness advances 250 ms per frame; keep this a start/stop test.
        h.state_mut().controller.settings.options.ref_cycle = 10_000;
        h.get_by_label("Animate").click();
        h.run();
        assert!(h.state().playback.animating);
        h.get_by_label("Show Track").click();
        h.run();
        assert!(!h.state().playback.animating);
        assert!(h.state().playback_marks().is_empty());
        assert!(h.state().cursor_time().is_none());
        assert!(h.query_by_label("Time Scroll").is_none());
        assert!(h.get_by_label(fix).accesskit_node().is_disabled());
    }
}
#[test]
fn scrollbar_pages_and_animation_use_primary_raw_indices_even_when_filtered() {
    let mut c = two_solutions(1);
    c.toggle(0);
    c.toggle(1);
    let mut h = harness_with_controller(c);
    h.get_by_label("Show Track").click();
    h.run();
    h.get_by_label("All").click();
    h.run();
    assert!(h.state().controller.samples.is_empty());
    let scroll = h.get_by_label("Time Scroll").rect();
    h.event(egui::Event::PointerMoved(scroll.center()));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: scroll.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run();
    assert_eq!(h.state().playback.indices, [0, 10]);
    assert_eq!(h.state().selected, Some((1, 10)));
    assert_eq!(h.state().playback_marks()[0].index, 10);
    let now = h.ctx.input(|i| i.time);
    h.state_mut().playback.set_animating(true, now - 0.1);
    h.step();
    assert_eq!(h.state().playback.indices, [0, 20]);
    let last = h.state().playback_count() - 1;
    h.state_mut().playback.indices[1] = last - 1;
    let now = h.ctx.input(|i| i.time);
    h.state_mut().playback.set_animating(true, now - 0.1);
    h.step();
    assert_eq!(h.state().selected, Some((1, last)));
    assert!(!h.state().playback.animating);
}
#[test]
fn fixes_follow_selected_epoch_and_cursor_handle_selects_ceiling_epoch() {
    for kind in 0..3 {
        let mut h = harness(kind);
        h.get_by_label("Show Track").click();
        h.run();
        h.state_mut().playback.indices[0] = 5;
        h.run();
        let s = h.state().current_sample().unwrap();
        if kind == 0 {
            assert!((h.state().viewport.track.x.center() - s.enu[0]).abs() < 1e-8);
            assert!((h.state().viewport.track.y.center() - s.enu[1]).abs() < 1e-8);
        } else {
            if kind == 1 {
                assert!((h.state().viewport.vertical[0].center() - s.enu[0]).abs() < 1e-8);
            }
            h.get_by_label("Fix Horiz").click();
            h.run();
            assert!((h.state().viewport.time.center() - s.time).abs() < 1e-8);
            h.get_by_label("Fix Horiz").click();
            h.run();
            let frame = h.state().geometry.unwrap().frames[0].unwrap();
            let r = h.state().viewport.time;
            let start = egui::pos2(
                frame.left() + ((s.time - r.min) / r.span()) as f32 * frame.width(),
                frame.top(),
            );
            let target = h.state().controller.all_samples[0][8].time - 0.25;
            let end_x = frame.left() + ((target - r.min) / r.span()) as f32 * frame.width();
            drag(
                &mut h,
                start,
                egui::vec2(end_x - start.x, 0.0),
                egui::PointerButton::Primary,
            );
            assert_eq!(h.state().selected, Some((0, 8)));
        }
    }
}
#[test]
fn track_click_selects_primary_first_hit_only_with_show_track() {
    let mut h = harness(0);
    h.get_by_label("Show Track").click();
    h.run();
    h.get_by_label("Fix Center").click();
    h.run();
    let s = &h.state().controller.all_samples[0][10];
    let bounds = h.state().viewport.track;
    let frame = h.state().geometry.unwrap().frames[0].unwrap();
    let pos = egui::pos2(
        frame.left() + ((s.enu[0] - bounds.x.min) / bounds.x.span()) as f32 * frame.width(),
        frame.bottom() - ((s.enu[1] - bounds.y.min) / bounds.y.span()) as f32 * frame.height(),
    );
    h.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run();
    assert_ne!(h.state().selected, Some((0, 0)));
    let selected = h.state().selected;
    h.get_by_label("Show Track").click();
    h.run();
    drag(&mut h, pos, egui::Vec2::ZERO, egui::PointerButton::Primary);
    assert_eq!(h.state().selected, selected);
}
#[test]
fn playback_buttons_fit_default_width_while_all_controls_are_visible() {
    for kind in [0, 1] {
        let mut h = harness(kind);
        h.get_by_label("Show Track").click();
        h.run();
        let labels = if kind == 0 {
            vec!["Map", "Show Grid", "Show Track", "Fix Center", "Animate"]
        } else {
            vec!["Show Track", "Fix Horiz", "Fix Vert", "Animate"]
        };
        for label in
            labels
                .into_iter()
                .chain(["Fit Horizontal", "Fit Vertical", "Center Origin", "5m..."])
        {
            let r = h.get_by_label(label).rect();
            assert!(r.right() <= INITIAL_SIZE[0], "{label}: {r:?}");
        }
    }
}

#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_playback() {
    for (kind, name) in [(0, "track"), (1, "position"), (2, "nsat")] {
        let mut h = harness(kind);
        h.get_by_label("Show Track").click();
        h.run();
        save(&mut h, &format!("snapshot_plot_playback_{name}"));
    }
}

#[test]
fn horizontal_fix_drag_moves_fixed_fraction_and_vertical_fix_blocks_pan() {
    let mut h = harness(1);
    h.get_by_label("Show Track").click();
    h.run();
    h.get_by_label("Fix Horiz").click();
    h.run();
    let before = h.state().viewport.clone();
    let frame = h.state().geometry.unwrap().frames[1].unwrap();
    drag(
        &mut h,
        frame.center(),
        egui::vec2(40.0, 20.0),
        egui::PointerButton::Primary,
    );
    let offset = 80.0 / f64::from(frame.width());
    assert!((h.state().playback.horizontal_offset - offset).abs() < 1e-8);
    assert_eq!(h.state().viewport.vertical, before.vertical);
    let epoch = h.state().current_sample().unwrap();
    assert!(
        (h.state().viewport.time.center() - (epoch.time - offset * before.time.span() / 2.0)).abs()
            < 1e-6
    );
    h.get_by_label("Show Track").click();
    h.run();
    assert!(!h.state().playback.fix_horizontal);
    assert!(!h.state().playback.fix_vertical);
    let before = h.state().viewport.clone();
    let frame = h.state().geometry.unwrap().frames[1].unwrap();
    drag(
        &mut h,
        frame.center(),
        egui::vec2(40.0, 20.0),
        egui::PointerButton::Primary,
    );
    assert_ne!(h.state().viewport.time, before.time);
    assert_ne!(h.state().viewport.vertical[1], before.vertical[1]);
}
#[test]
fn difference_uses_data1_clock_and_reference_marker_visibility() {
    let mut c = two_solutions(0);
    c.toggle(2);
    let mut h = harness_with_controller(c);
    h.get_by_label("Show Track").click();
    h.run();
    h.state_mut().playback.indices[0] = 5;
    h.run();
    assert_eq!(h.state().selected, Some((2, 5)));
    assert_eq!(h.state().playback_marks()[0].source, 2);
    assert!(h.state().summary().starts_with("[1-2] "));
    select(&mut h, "Gnd Trk", "Position");
    assert!(h.state().playback_marks().is_empty());
    assert!(h.state().cursor_time().is_some());
    select(&mut h, "Position", "NSat");
    assert!(h.state().playback_marks().is_empty());
    assert!(h.state().cursor_time().is_none());
}
#[test]
fn scrollbar_thumb_selects_epochs_and_empty_primary_stops_playback() {
    let mut h = harness(1);
    h.get_by_label("Show Track").click();
    h.run();
    let scroll = h.get_by_label("Time Scroll").rect();
    let start = egui::pos2(scroll.left() + 8.5, scroll.center().y);
    drag(
        &mut h,
        start,
        egui::vec2((scroll.width() - 17.0) / 2.0, 0.0),
        egui::PointerButton::Primary,
    );
    let last = h.state().playback_count() - 1;
    assert_eq!(
        h.state().playback.indices[0],
        (last as f32 / 2.0).round() as usize
    );
    h.get_by_label("Animate").click();
    h.run();
    h.state_mut().controller.clear();
    h.run();
    assert!(!h.state().playback.animating);
    assert!(h.state().selected.is_none());
    assert!(h.query_by_label("Time Scroll").is_none());
}

#[test]
fn fit_range_releases_horizontal_fix_but_fit_time_keeps_it() {
    let mut h = harness(1);
    h.get_by_label("Show Track").click();
    h.run();
    h.get_by_label("Fix Horiz").click();
    h.run();
    h.get_by_label("Fit Horizontal").click();
    h.run();
    assert!(h.state().playback.fix_horizontal);
    h.get_by_label("Fit Vertical").click();
    h.run();
    assert!(!h.state().playback.fix_horizontal);
    h.get_by_label("Fix Horiz").click();
    h.run();
    select(&mut h, "Position", "Gnd Trk");
    assert!(!h.state().playback.fix_horizontal);
}

/// Inspect the actual current-epoch rings, excluding scatter points and cursor handles.
fn current_epoch_centers(h: &Harness<'_, PlotApp>, component: usize) -> Vec<egui::Pos2> {
    fn collect(shape: &egui::Shape, frame: egui::Rect, centers: &mut Vec<egui::Pos2>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, frame, centers);
                }
            }
            egui::Shape::Circle(circle)
                if circle.radius == 4.0
                    && circle.stroke.color == Color32::BLACK
                    && frame.contains(circle.center) =>
            {
                centers.push(circle.center)
            }
            _ => {}
        }
    }
    assert_eq!(h.state().controller.settings.options.mark_size, 2);
    let frame = h.state().geometry.unwrap().frames[component].unwrap();
    let mut centers = vec![];
    for shape in &h.output().shapes {
        collect(&shape.shape, frame, &mut centers);
    }
    centers
}

#[test]
fn utc_height_playback_scroll_marks_fixes_and_unfiltered_status_match_the_plot() {
    let mut c = two_solutions(1);
    c.selection.data = [true; 2];
    c.settings.height = true;
    c.settings.options.utc = true;
    c.rebuild();
    let expected_time = c.dataset.as_ref().unwrap().points[10].time - 18.0;
    let mut h = harness_with_controller(c);
    h.state_mut().viewport.vertical[2] = Range::new(-100.0, 100.0);
    h.get_by_label("Show Track").click();
    h.run();
    h.get_by_label("Fix Horiz").click();
    h.run();
    let scroll = h.get_by_label("Time Scroll").rect();
    drag(
        &mut h,
        scroll.center(),
        egui::Vec2::ZERO,
        egui::PointerButton::Primary,
    );
    assert_eq!(h.state().selected, Some((0, 10)));
    assert_eq!(h.state().cursor_time(), Some(expected_time));
    assert_eq!(h.state().viewport.time.center(), expected_time);
    let marks = h.state().playback_marks();
    assert_eq!(marks.len(), 2);
    for mark in &marks {
        let plotted = h
            .state()
            .controller
            .samples
            .iter()
            .find(|s| (s.source, s.index) == (mark.source, mark.index))
            .unwrap();
        assert_eq!(mark.time, plotted.time);
        assert_eq!(mark.component(2), plotted.component(2));
        assert!((mark.height.unwrap() - mark.enu[2]).abs() > 1.0);
    }
    assert_eq!(
        h.state().viewport.vertical[2].center(),
        marks[0].height.unwrap()
    );
    assert_eq!(current_epoch_centers(&h, 2).len(), 2);
    // Hide every plotted epoch: playback and the status fallback still use display values.
    h.get_by_label("All").click();
    h.run();
    assert!(h.state().controller.samples.is_empty());
    assert_eq!(h.state().cursor_time(), Some(expected_time));
    assert!(
        h.state()
            .summary()
            .starts_with("[1] 2024/08/22 10:59:52.000 UTC")
    );
    assert_eq!(current_epoch_centers(&h, 2).len(), 2);
    let frame = h.state().geometry.unwrap().frames[2].unwrap();
    assert!(
        current_epoch_centers(&h, 2)
            .iter()
            .any(|pos| pos.distance(frame.center()) < 1.0)
    );
}

#[test]
fn relative_height_playback_has_no_third_panel_mark_or_vertical_follow() {
    let mut d = crate::reader::synthetic();
    d.relative = true;
    for (i, p) in d.points.iter_mut().enumerate() {
        p.position = [i as f64, i as f64 * 2.0, 100.0 + i as f64];
    }
    let mut c = Controller::fixture(d);
    c.settings.plot = 1;
    c.settings.height = true;
    c.rebuild();
    let mut h = harness_with_controller(c);
    h.state_mut().viewport.vertical[2] = Range::new(1000.0, 1010.0);
    h.get_by_label("Show Track").click();
    h.run();
    assert_eq!(h.state().current_sample().unwrap().component(2), None);
    assert_eq!(h.state().viewport.vertical[2], Range::new(1000.0, 1010.0));
    assert_eq!(current_epoch_centers(&h, 0).len(), 1);
    assert!(current_epoch_centers(&h, 2).is_empty());
}

#[test]
fn fresh_position_allows_vertical_drag_and_keys_with_fix_vert_disabled() {
    let mut h = harness_with_controller({
        let mut c = Controller::fixture(crate::reader::synthetic());
        c.settings.plot = 1;
        c
    });
    assert!(!h.state().playback.show_track);
    assert!(h.state().playback.fix_vertical);
    assert!(h.get_by_label("Fix Vert").accesskit_node().is_disabled());
    for left_axis in [false, true] {
        let frame = h.state().geometry.unwrap().frames[1].unwrap();
        let start = if left_axis {
            egui::pos2(frame.left() - 10.0, frame.center().y)
        } else {
            frame.center()
        };
        let before = h.state().viewport.vertical[1];
        drag(
            &mut h,
            start,
            egui::vec2(0.0, 20.0),
            egui::PointerButton::Primary,
        );
        assert_ne!(h.state().viewport.vertical[1], before);
    }
    let before = h.state().viewport.vertical;
    h.event(egui::Event::Key {
        key: egui::Key::ArrowUp,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    for (after, before) in h.state().viewport.vertical.iter().zip(before) {
        assert_ne!(*after, before);
    }
}

#[test]
fn hidden_or_disabled_fix_toggles_do_not_restrict_navigation() {
    for kind in 0..3 {
        let mut c = Controller::fixture(crate::reader::synthetic());
        c.settings.plot = kind;
        c.settings.options.auto_fit = false;
        let mut h = harness_with_controller(c);
        h.state_mut().playback.fix_center = false;
        h.state_mut().playback.fix_horizontal = true;
        h.state_mut().playback.fix_vertical = true;
        // Position: all controls disabled with Show Track off. Track and NSat:
        // Show Track on, but their incompatible Fix toggles remain hidden.
        h.state_mut().playback.show_track = kind != 1;
        h.run();
        let frame = h.state().geometry.unwrap().frames[0].unwrap();
        let before = h.state().viewport.clone();
        drag(
            &mut h,
            frame.center(),
            egui::vec2(20.0, 20.0),
            egui::PointerButton::Primary,
        );
        if kind == 0 {
            assert_ne!(h.state().viewport.track.x, before.track.x);
            assert_ne!(h.state().viewport.track.y, before.track.y);
        } else {
            assert_ne!(h.state().viewport.vertical[0], before.vertical[0]);
            if kind == 1 {
                assert_ne!(h.state().viewport.time, before.time);
            }
        }
        let frame = h.state().geometry.unwrap().frames[0].unwrap();
        let before = h.state().viewport.clone();
        wheel_at(&mut h, frame.center(), egui::Modifiers::NONE);
        if kind == 0 {
            assert_eq!(h.state().viewport.track.x.center(), before.track.x.center());
            assert_ne!(h.state().viewport.track.y.span(), before.track.y.span());
        } else {
            assert_eq!(
                h.state().viewport.vertical[0].center(),
                before.vertical[0].center()
            );
            assert_ne!(
                h.state().viewport.vertical[0].span(),
                before.vertical[0].span()
            );
        }
    }
}

#[test]
fn data2_mark_follows_track_picking_scrolling_and_animation_like_rtkplot() {
    fn assert_companion(h: &Harness<'_, PlotApp>) {
        let marks = h.state().playback_marks();
        assert_eq!(marks.len(), 2);
        assert_eq!((marks[0].source, marks[1].source), (0, 1));
        assert_eq!(marks[0].index, h.state().playback.indices[0]);
        assert_eq!(marks[1].index, marks[0].index);
        assert!((marks[0].time - marks[1].time).abs() < 0.05);
    }
    let mut c = two_solutions(1);
    c.toggle(1);
    let mut h = harness_with_controller(c);
    h.get_by_label("Show Track").click();
    h.run();
    let scroll = h.get_by_label("Time Scroll").rect();
    drag(
        &mut h,
        scroll.center(),
        egui::Vec2::ZERO,
        egui::PointerButton::Primary,
    );
    assert_eq!(h.state().playback.indices[0], 10);
    assert_companion(&h);
    let now = h.ctx.input(|i| i.time);
    h.state_mut().controller.settings.options.anim_cycle = 3;
    h.state_mut().playback.set_animating(true, now - 0.1);
    h.step();
    assert_eq!(h.state().playback.indices[0], 13);
    assert_companion(&h);
    h.state_mut().playback.set_animating(false, now);
    select(&mut h, "Position", "Gnd Trk");
    h.get_by_label("Fix Center").click();
    h.run();
    h.get_by_label("Fit Horizontal").click();
    h.run();
    let frame = h.state().geometry.unwrap().frames[0].unwrap();
    let bounds = h.state().viewport.track;
    let sample = &h.state().controller.all_samples[0][5];
    let point = egui::pos2(
        frame.left() + ((sample.enu[0] - bounds.x.min) / bounds.x.span()) as f32 * frame.width(),
        frame.bottom() - ((sample.enu[1] - bounds.y.min) / bounds.y.span()) as f32 * frame.height(),
    );
    drag(
        &mut h,
        point,
        egui::Vec2::ZERO,
        egui::PointerButton::Primary,
    );
    assert_ne!(h.state().playback.indices[0], 13);
    assert_companion(&h);
}

#[test]
fn disabled_horizontal_fix_does_not_block_double_click_centering() {
    let mut c = Controller::fixture(crate::reader::synthetic());
    c.settings.plot = 1;
    let mut h = harness_with_controller(c);
    h.state_mut().playback.fix_horizontal = true;
    assert!(!h.state().playback.show_track);
    // Account for the harness's 250 ms frames while injecting the two clicks.
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 10.0);
    let frame = h.state().geometry.unwrap().frames[1].unwrap();
    let point = egui::pos2(frame.left() + frame.width() / 4.0, frame.center().y);
    let before = h.state().viewport.time;
    let target = before.min + before.span() / 4.0;
    for _ in 0..2 {
        drag(
            &mut h,
            point,
            egui::Vec2::ZERO,
            egui::PointerButton::Primary,
        );
    }
    assert!((h.state().viewport.time.center() - target).abs() < 1e-6);
    assert_eq!(h.state().viewport.time.span(), before.span());
}

#[test]
fn data2_matching_uses_gpst_when_utc_display_times_coincide_at_a_leap_second() {
    let mut d = crate::reader::synthetic();
    d.points.truncate(1);
    d.points[0].time = time::calendar("2017/01/01", "00:00:17").unwrap();
    d.points[0].time_ns = d.points[0].time as i128 * 1_000_000_000;
    let mut c = Controller::fixture(d.clone());
    d.points[0].time += 1.0;
    d.points[0].time_ns += 1_000_000_000;
    c.dataset2 = Some(d);
    c.selection.data = [true; 2];
    c.settings.options.utc = true;
    c.rebuild();
    assert_eq!(c.all_samples[0][0].time, c.all_samples[1][0].time);
    let mut h = harness_with_controller(c);
    h.get_by_label("Show Track").click();
    h.run();
    let marks = h.state().playback_marks();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].source, 0);
}

#[test]
fn position_fix_vert_follows_the_displayed_difference() {
    let mut c = two_solutions(1);
    c.toggle(2);
    let mut h = harness_with_controller(c);
    h.get_by_label("Show Track").click();
    h.run();
    h.state_mut().playback.indices[0] = 5;
    h.run();
    let s = h.state().current_sample().unwrap();
    assert_eq!(s.source, 2);
    // The second solution is shifted 50 m in ECEF X, so the difference is far from solution 1.
    let first = h.state().controller.all_samples[0]
        .iter()
        .find(|p| p.index == s.index)
        .unwrap()
        .enu[0];
    assert!((s.enu[0] - first).abs() > 1.0);
    assert!((h.state().viewport.vertical[0].center() - s.enu[0]).abs() < 1e-8);
}

#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_position_show_track() {
    let mut c = two_solutions(1);
    c.selection.data = [true, true];
    c.rebuild();
    let mut h = harness_with_controller(c);
    save(&mut h, "snapshot_plot_position_track_off");
    h.get_by_label("Show Track").click();
    h.run();
    save(&mut h, "snapshot_plot_position_track_on");
}

#[test]
fn show_track_status_has_one_current_line_per_shown_dataset() {
    let mut c = two_solutions(1);
    c.selection.data = [true, true];
    c.rebuild();
    let mut h = harness_with_controller(c);
    let off = h.state().summary();
    assert_eq!(off.lines().count(), 2);
    h.get_by_label("Show Track").click();
    h.run();
    let on = h.state().summary();
    let lines: Vec<_> = on.lines().collect();
    assert_eq!(lines.len(), 2, "{on}");
    assert!(
        lines[0].starts_with("[1] ") && lines[1].starts_with("[2] "),
        "{on}"
    );
    assert!(lines[1].contains("Q=5"), "{on}");
    // Data 2 without an epoch within 0.05 s of the Data 1 time.
    let mut far = two_solutions(1);
    for p in &mut far.dataset2.as_mut().unwrap().points {
        p.time += 0.5;
        p.time_ns += 500_000_000;
    }
    far.selection.data = [true, true];
    far.rebuild();
    let mut h = harness_with_controller(far);
    h.get_by_label("Show Track").click();
    h.run();
    assert!(h.state().summary().ends_with("[2] no epoch within 0.05 s"));
    // Difference: one matched line.
    let mut d = two_solutions(1);
    d.toggle(2);
    let mut h = harness_with_controller(d);
    h.get_by_label("Show Track").click();
    h.run();
    let diff = h.state().summary();
    assert_eq!(diff.lines().count(), 1);
    assert!(diff.starts_with("[1-2] "), "{diff}");
}

#[test]
fn time_cursor_line_drags_from_any_panel_without_a_handle() {
    let mut h = harness(1);
    h.get_by_label("Show Track").click();
    h.run();
    h.state_mut().playback.indices[0] = 5;
    h.run();
    let s = h.state().current_sample().unwrap();
    let frame = h.state().geometry.unwrap().frames[1].unwrap();
    let r = h.state().viewport.time;
    let x = frame.left() + ((s.time - r.min) / r.span()) as f32 * frame.width();
    let target = h.state().controller.all_samples[0][8].time - 0.25;
    let end_x = frame.left() + ((target - r.min) / r.span()) as f32 * frame.width();
    drag(
        &mut h,
        egui::pos2(x, frame.center().y),
        egui::vec2(end_x - x, 0.0),
        egui::PointerButton::Primary,
    );
    assert_eq!(h.state().selected, Some((0, 8)));
}

#[test]
fn map_requires_url_absolute_data_and_valid_origin() {
    let mut h = harness(0);
    h.state_mut().controller.settings.options.tile_preset = crate::map_presets::Preset::Custom;
    h.run();
    assert!(h.get_by_label("Map").accesskit_node().is_disabled());
    assert!(h.state().map_disabled_reason().unwrap().contains("Options"));
    h.state_mut().controller.settings.options.tile_url = "http://localhost/{z}/{x}/{y}".into();
    h.run();
    assert!(!h.get_by_label("Map").accesskit_node().is_disabled());
    h.state_mut().controller.dataset.as_mut().unwrap().relative = true;
    h.run();
    assert!(h.get_by_label("Map").accesskit_node().is_disabled());
    h.state_mut().controller.dataset.as_mut().unwrap().relative = false;
    h.state_mut().controller.selection.difference = true;
    h.run();
    assert!(h.get_by_label("Map").accesskit_node().is_disabled());
    h.state_mut().controller.selection.difference = false;
    h.state_mut().controller.settings.options.origin = 4;
    h.state_mut().controller.dataset.as_mut().unwrap().base = None;
    h.run();
    assert!(h.get_by_label("Map").accesskit_node().is_disabled());
    for kind in [1, 2] {
        let h = harness(kind);
        assert!(h.query_by_label("Map").is_none());
    }
}

#[test]
fn preset_maps_draw_tiles_with_empty_custom_url_against_localhost() {
    use crate::map_presets::Preset;
    use std::sync::atomic::Ordering;
    for preset in [Preset::OpenStreetMap, Preset::GsiPale] {
        let server = crate::map::tests::Server::new();
        let directory = std::env::temp_dir().join(format!(
            "plot-preset-drawing-{}",
            mrtklib_egui_supervisor::generate_token()
        ));
        let mut c = Controller::fixture(crate::reader::synthetic());
        c.settings.options.tile_preset = preset;
        c.settings.options.cache_directory = directory.to_string_lossy().into_owned();
        c.settings.options.map_notice_seen = true;
        c.settings.options.show_map_notice = false;
        assert!(c.settings.options.tile_url.is_empty());
        assert_eq!(c.settings.options.map_url(), preset.url());
        let mut h = harness_with_controller(c);
        // Override only transport; preset selection, URL gate, attribution,
        // cache namespace and the default OSM cache requirement remain real.
        h.state_mut().tiles.test_url = Some(server.url.clone());
        h.get_by_label("Map").click();
        h.run();
        let ctx = h.ctx.clone();
        crate::map::tests::wait(&mut h.state_mut().tiles, &ctx);
        h.run();
        assert!(server.requests.load(Ordering::SeqCst) > 0);
        let zoom = h.state().tiles.drawn_zoom.expect("preset tiles were drawn");
        assert!(
            h.query_by_label(&preset.attribution_rule().at_zoom(zoom))
                .is_some()
        );
        fn has_tile_mesh(shape: &egui::Shape) -> bool {
            match shape {
                egui::Shape::Mesh(mesh) => mesh.texture_id != egui::TextureId::default(),
                egui::Shape::Vec(shapes) => shapes.iter().any(has_tile_mesh),
                _ => false,
            }
        }
        assert!(
            h.output()
                .shapes
                .iter()
                .any(|shape| has_tile_mesh(&shape.shape))
        );
        assert!(h.state().tiles.errors.is_empty());
        h.get_by_label("Map").click();
        h.run();
        crate::map::tests::wait(&mut h.state_mut().tiles, &ctx);
        std::fs::remove_dir_all(directory).unwrap();
    }
}

#[test]
fn map_draws_attribution_only_when_enabled_and_retains_preference() {
    let server = crate::map::tests::Server::new();
    let mut c = Controller::fixture(crate::reader::synthetic());
    c.settings.options.tile_preset = crate::map_presets::Preset::Custom;
    c.settings.options.disk_cache = false;
    c.settings.options.map_notice_seen = true;
    c.settings.options.show_map_notice = false;
    c.settings.options.tile_url = server.url.clone();
    c.settings.options.tile_attribution = "Local test attribution".into();
    let mut h = harness_with_controller(c);
    assert!(h.query_by_label("Local test attribution").is_none());
    h.get_by_label("Map").click();
    h.run();
    assert!(h.state().controller.settings.map);
    assert!(h.query_by_label("Local test attribution").is_some());
    h.state_mut().controller.dataset.as_mut().unwrap().relative = true;
    h.run();
    assert!(h.state().controller.settings.map);
    assert!(h.query_by_label("Local test attribution").is_none());
    h.state_mut().controller.dataset.as_mut().unwrap().relative = false;
    h.run();
    assert!(h.query_by_label("Local test attribution").is_some());
    h.get_by_label("Map").click();
    h.run();
    assert!(h.query_by_label("Local test attribution").is_none());
    // Let the owned requests finish before stopping the local server.
    let ctx = h.ctx.clone();
    crate::map::tests::wait(&mut h.state_mut().tiles, &ctx);
}

#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_map_localhost() {
    let server = crate::map::tests::Server::new();
    let mut c = Controller::fixture(crate::reader::synthetic());
    c.settings.options.tile_preset = crate::map_presets::Preset::Custom;
    c.settings.options.disk_cache = false;
    c.settings.options.map_notice_seen = true;
    c.settings.options.show_map_notice = false;
    c.settings.options.tile_url = server.url.clone();
    c.settings.options.tile_attribution = "Local test attribution".into();
    c.settings.map = true;
    let mut h = harness_with_controller(c);
    let ctx = h.ctx.clone();
    crate::map::tests::wait(&mut h.state_mut().tiles, &ctx);
    h.run();
    save(&mut h, "snapshot_plot_map_localhost");
    crate::map::tests::wait(&mut h.state_mut().tiles, &ctx);
}

fn rendered_text_shapes<'a>(h: &'a Harness<'_, PlotApp>) -> Vec<&'a egui::epaint::TextShape> {
    fn collect<'a>(shape: &'a egui::Shape, texts: &mut Vec<&'a egui::epaint::TextShape>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, texts);
                }
            }
            egui::Shape::Text(text) => texts.push(text),
            _ => {}
        }
    }
    let mut texts = vec![];
    for shape in &h.output().shapes {
        collect(&shape.shape, &mut texts);
    }
    texts
}
fn rendered_text(h: &Harness<'_, PlotApp>) -> Vec<(egui::Pos2, String)> {
    rendered_text_shapes(h)
        .into_iter()
        .map(|t| (t.pos, t.galley.text().to_owned()))
        .collect()
}

#[test]
fn tile_url_is_visible_in_options() {
    let mut h = harness(0);
    h.get_by_label("Options").click();
    h.run();
    h.get_by_label("Options...").click();
    h.run();
    let url = "http://localhost/{z}/{x}/{y}";
    h.state_mut().options.as_mut().unwrap().tile_preset = crate::map_presets::Preset::Custom;
    h.state_mut().options.as_mut().unwrap().tile_url = url.into();
    h.run();
    assert!(rendered_text(&h).iter().any(|(_, text)| text == url));
}

/// The two solid zero grid lines span the frame; trajectory segments do not.
fn full_frame_grid_lines(h: &Harness<'_, PlotApp>, frame: egui::Rect) -> usize {
    fn count(shape: &egui::Shape, frame: egui::Rect) -> usize {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().map(|s| count(s, frame)).sum(),
            egui::Shape::LineSegment {
                points: [a, b],
                stroke,
            } if stroke.color == Color32::from_gray(192)
                && frame.contains(*a)
                && frame.contains(*b)
                && (((a.x - b.x).abs() < 0.01
                    && ((a.y - b.y).abs() - frame.height()).abs() < 0.01)
                    || ((a.y - b.y).abs() < 0.01
                        && ((a.x - b.x).abs() - frame.width()).abs() < 0.01)) =>
            {
                1
            }
            _ => 0,
        }
    }
    h.output()
        .shapes
        .iter()
        .map(|s| count(&s.shape, frame))
        .sum()
}

fn visible_grid_dot_vertices(shapes: &[egui::epaint::ClippedShape], frame: egui::Rect) -> usize {
    fn count(shape: &egui::Shape, frame: egui::Rect) -> usize {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().map(|s| count(s, frame)).sum(),
            egui::Shape::Mesh(mesh)
                if mesh
                    .vertices
                    .iter()
                    .all(|v| v.color == Color32::from_gray(192)) =>
            {
                // Dotted quads can straddle a fractional frame edge; the plot's
                // clip rectangle, rather than each vertex, bounds the rendering.
                mesh.vertices
                    .iter()
                    .filter(|v| frame.contains(v.pos))
                    .count()
            }
            _ => 0,
        }
    }
    shapes
        .iter()
        .filter(|s| s.clip_rect == frame)
        .map(|s| count(&s.shape, frame))
        .sum()
}

#[test]
fn grid_dot_detection_accepts_quads_clipped_at_fractional_frame_edges() {
    let frame = egui::Rect::from_min_max(egui::pos2(10.25, 20.5), egui::pos2(110.75, 120.25));
    let mut dots = egui::epaint::Mesh::default();
    dots.add_colored_rect(
        egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(11.0, 21.0)),
        Color32::from_gray(192),
    );
    assert!(dots.vertices.iter().any(|v| !frame.contains(v.pos)));
    let shapes = [egui::epaint::ClippedShape {
        clip_rect: frame,
        shape: egui::Shape::mesh(dots),
    }];
    assert!(visible_grid_dot_vertices(&shapes, frame) > 0);
    assert_eq!(
        visible_grid_dot_vertices(&shapes, frame.translate(egui::vec2(200.0, 200.0))),
        0
    );
}

#[test]
fn ground_grid_formats_gate_labels_and_drawing_across_resizes() {
    for format in 0..5 {
        let mut h = harness(0);
        h.state_mut().controller.settings.options.show_g_label = format;
        for size in [egui::vec2(1000.0, 760.0), egui::vec2(820.0, 680.0)] {
            h.set_size(size);
            for show in [true, false] {
                h.state_mut().controller.settings.show_grid = show;
                h.run();
                let frame = h.state().geometry.unwrap().frames[0].unwrap();
                let labels: Vec<_> = rendered_text(&h)
                    .into_iter()
                    .filter(|(pos, text)| {
                        pos.y >= frame.top() - 20.0 && text.parse::<f64>().is_ok()
                    })
                    .collect();
                assert_eq!(
                    !labels.is_empty(),
                    show && (format == 2 || format == 4),
                    "format {format}, show {show}"
                );
                // Plot item labels are clipped to the frame, including labels
                // whose anchors lie on its edge. No native outside ticks remain.
                for shape in &h.output().shapes {
                    if let egui::Shape::Text(text) = &shape.shape
                        && text.galley.text().parse::<f64>().is_ok()
                        && text.pos.y >= frame.top() - 20.0
                    {
                        assert_eq!(shape.clip_rect, frame);
                    }
                }
                assert_eq!(
                    visible_grid_dot_vertices(&h.output().shapes, frame) > 0,
                    show && format > 0
                );
                assert_eq!(
                    full_frame_grid_lines(&h, frame),
                    if show && format > 0 { 2 } else { 0 }
                );
            }
        }
    }
}

#[test]
fn ground_grid_options_leave_time_plots_unchanged() {
    let plot_shapes = |h: &Harness<'_, PlotApp>| {
        let frames = h.state().geometry.unwrap().frames;
        h.output()
            .shapes
            .iter()
            .filter(|s| frames.iter().flatten().any(|frame| *frame == s.clip_rect))
            .cloned()
            .collect::<Vec<_>>()
    };
    for kind in [1, 2] {
        let mut h = harness(kind);
        let expected = plot_shapes(&h);
        assert!(!expected.is_empty());
        for format in 0..5 {
            for show in [true, false] {
                h.state_mut().controller.settings.options.show_g_label = format;
                h.state_mut().controller.settings.options.grid_label_size = 30.0;
                h.state_mut().controller.settings.show_grid = show;
                h.run();
                assert!(h.query_by_label("Show Grid").is_none());
                assert_eq!(plot_shapes(&h), expected);
            }
        }
    }
}

fn options_layout(h: &Harness<'_, PlotApp>) -> egui::Vec2 {
    use egui::accesskit::Role;
    use egui_kittest::kittest::By;
    let dialog = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::new("plot options")))
        .unwrap();
    let tolerance = 1.0 / h.ctx.pixels_per_point();
    let area_id = egui::Id::new("plot options").accesskit_id();
    let nodes = h.get(By::new().predicate(|node| node.locate().0 == area_id));
    let body = nodes.get(By::new().role(Role::ScrollView));
    let viewport = body.rect();
    let data = body.accesskit_node();
    let content = egui::Rect::from_min_size(
        viewport.min
            - egui::vec2(
                data.data().scroll_x().unwrap_or(0.0) as f32,
                data.data().scroll_y().unwrap_or(0.0) as f32,
            ),
        viewport.size()
            + egui::vec2(
                data.data().scroll_x_max().unwrap_or(0.0) as f32,
                data.data().scroll_y_max().unwrap_or(0.0) as f32,
            ),
    );
    let label = |text: &str| nodes.get(By::new().role(Role::Label).label(text)).rect();
    let columns = [
        vec!["Time Format", "Lat/Lon Format", "Show Statistics"],
        vec![
            "Grid/Grid Label",
            "Auto Fit",
            "Y-Range (± m)",
            "Coordinate Origin",
        ],
        vec![
            "Plot Style",
            "Mark Size",
            "Grid label size",
            "Statistics size",
            "Animation step",
            "Update cycle (ms)",
        ],
    ];
    let controls: Vec<_> = nodes
        .query_all(By::new().predicate(|n| {
            matches!(
                n.role(),
                Role::Button | Role::ComboBox | Role::SpinButton | Role::CheckBox | Role::TextInput
            )
        }))
        .map(|n| (n.accesskit_node().role(), n.rect()))
        .collect();
    assert_eq!(
        controls.len(),
        if h.state().options.as_ref().unwrap().tile_preset == crate::map_presets::Preset::Custom {
            28
        } else {
            26
        } + usize::from(
            h.state()
                .controller
                .cache_path(h.state().options.as_ref().unwrap())
                .is_ok()
        ),
        "all Options controls must be inside the dialog"
    );
    let mut widgets = controls.clone();
    let mut blocks = Vec::new();
    let mut starts = Vec::new();
    let label_width = label(columns[0][0]).width();
    let mut field_width = None;
    for names in &columns {
        let rects: Vec<_> = names.iter().map(|text| label(text)).collect();
        for rect in &rects {
            assert!(
                (rect.width() - label_width).abs() <= tolerance,
                "label cells must have one measured width across all three columns"
            );
        }
        assert!(
            rects
                .windows(2)
                .all(|r| r[0].bottom() <= r[1].top() + tolerance)
        );
        assert!(
            rects
                .iter()
                .all(|r| (r.left() - rects[0].left()).abs() <= tolerance)
        );
        starts.push(rects[0].left());
        widgets.extend(rects.iter().map(|r| (Role::Label, *r)));
        blocks.push(rects.into_iter().reduce(egui::Rect::union).unwrap());
    }
    assert!(starts.windows(2).all(|x| x[0] < x[1]));
    for (i, names) in columns.iter().enumerate() {
        let first = label(names[0]);
        let last = label(names.last().unwrap());
        let mut fields = Vec::new();
        // During the opening sizing pass labels can retain their text height
        // while fields include padding. Match rows by their vertical extent.
        for (_, rect) in &controls {
            if rect.left() >= starts[i] - tolerance
                && starts
                    .get(i + 1)
                    .is_none_or(|right| rect.left() < *right - tolerance)
                && rect.center().y >= first.top() - tolerance
                && rect.center().y <= last.bottom() + tolerance
            {
                let width = *field_width.get_or_insert(rect.width());
                assert!(
                    (rect.width() - width).abs() <= tolerance,
                    "field cells must have one measured width across all three columns"
                );
                assert!(
                    (rect.left() - first.right() - h.ctx.global_style().spacing.item_spacing.x)
                        .abs()
                        <= tolerance,
                    "fields must align immediately after the uniform label cells"
                );
                fields.push(*rect);
                blocks[i] = blocks[i].union(*rect);
            }
        }
        assert_eq!(
            fields.len(),
            names.len(),
            "column {names:?}, labels {first:?}..{last:?}, controls {controls:?}"
        );
        assert!(
            fields
                .windows(2)
                .all(|pair| (pair[0].left() - pair[1].left()).abs() <= tolerance)
        );
    }
    assert!(
        blocks
            .iter()
            .all(|b| (b.width() - blocks[0].width()).abs() <= tolerance)
    );
    assert!(
        blocks
            .windows(2)
            .all(|b| b[0].right() <= b[1].left() + tolerance)
    );
    let block = blocks.iter().copied().reduce(egui::Rect::union).unwrap();
    let llh = label("Lat/Lon/Hgt");
    assert!((llh.left() - starts[1]).abs() <= tolerance);
    assert!((llh.width() - label_width).abs() <= tolerance);
    assert!(llh.top() >= block.bottom() - tolerance);
    let mut coordinates: Vec<_> = controls
        .iter()
        .filter(|(role, r)| *role == Role::SpinButton && llh.y_range().contains(r.center().y))
        .map(|(_, r)| *r)
        .collect();
    coordinates.sort_by(|a, b| a.left().total_cmp(&b.left()));
    assert_eq!(coordinates.len(), 3);
    assert!(llh.right() <= coordinates[0].left() + tolerance);
    assert!(
        (coordinates[0].left() - llh.right() - h.ctx.global_style().spacing.item_spacing.x).abs()
            <= tolerance
    );
    assert!((coordinates.last().unwrap().right() - blocks[2].right()).abs() <= tolerance);
    let map = label("Map");
    assert!(map.top() >= llh.bottom());
    let fields: Vec<_> = controls
        .iter()
        .filter(|(role, _)| *role == Role::TextInput)
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(
        fields.len(),
        3 + usize::from(
            h.state()
                .controller
                .cache_path(h.state().options.as_ref().unwrap())
                .is_ok()
        )
    );
    for field in &fields[..2] {
        assert!((field.left() - block.left()).abs() <= tolerance);
        assert!((field.right() - block.right()).abs() <= tolerance);
    }
    assert!(label("Tile URL ({z}/{x}/{y})").bottom() <= fields[0].top() + tolerance);
    assert!(fields[0].bottom() <= label("Tile attribution").top() + tolerance);
    assert!(label("Tile attribution").bottom() <= fields[1].top() + tolerance);
    widgets.extend(
        [
            llh,
            map,
            label("Options"),
            label("Tile URL ({z}/{x}/{y})"),
            label("Tile attribution"),
        ]
        .map(|r| (Role::Label, r)),
    );
    for (i, (role, rect)) in widgets.iter().enumerate() {
        assert!(
            dialog.expand(tolerance).contains_rect(*rect)
                || content.expand(tolerance).contains_rect(*rect),
            "{role:?} {rect:?} clipped by {dialog:?}"
        );
        for (other_role, other) in &widgets[i + 1..] {
            let visible = if content.expand(tolerance).contains_rect(*rect) {
                rect.intersect(viewport)
            } else {
                *rect
            };
            let other_visible = if content.expand(tolerance).contains_rect(*other) {
                other.intersect(viewport)
            } else {
                *other
            };
            let overlap = visible.intersect(other_visible);
            assert!(
                overlap.width() <= tolerance || overlap.height() <= tolerance,
                "{role:?} {rect:?} overlaps {other_role:?} {other:?}"
            );
        }
    }
    // Actual rendered text (including disabled LLH values) also stays inside the
    // modal's clip, rather than relying only on accessibility widget rectangles.
    for text in rendered_text_shapes(h) {
        if !text.galley.text().is_empty() && dialog.contains(text.pos) {
            assert!(
                dialog
                    .expand(tolerance)
                    .contains_rect(text.visual_bounding_rect().intersect(viewport)),
                "text {:?} clipped by dialog",
                text.galley.text()
            );
        }
    }
    egui::vec2(label_width, field_width.unwrap())
}

fn options_at_text_scale(scale: f32) -> Harness<'static, PlotApp> {
    let mut h = harness(0);
    h.ctx.all_styles_mut(|style| {
        for font in style.text_styles.values_mut() {
            font.size *= scale;
        }
    });
    h.run();
    h.get_by_label("Options").click();
    h.run();
    h.get_by_label("Options...").click();
    h.run();
    h.state_mut().options.as_mut().unwrap().tile_preset = crate::map_presets::Preset::Custom;
    h.run();
    h
}

#[test]
fn options_columns_follow_reference_order_with_map_below() {
    for scale in [1.0, 1.6] {
        let mut h = options_at_text_scale(scale);
        options_layout(&h);
        select(&mut h, "Grid", "Circles/Label");
        select(&mut h, "Average Pos", "Lat/Lon/Hgt");
        let draft = h.state_mut().options.as_mut().unwrap();
        draft.llh = [35.123456789, 139.123456789, 1234.5678];
        draft.grid_label_size = 18.5;
        draft.statistics_size = 24.0;
        h.run();
        options_layout(&h);
        h.get_by_label("OK").click();
        h.run();
        assert_eq!(h.state().controller.settings.options.show_g_label, 4);
        assert_eq!(h.state().controller.settings.options.grid_label_size, 18.5);
        assert_eq!(h.state().controller.settings.options.statistics_size, 24.0);
    }
}

#[test]
fn options_uniform_cells_fit_in_opening_update() {
    for scale in [1.0, 1.6] {
        let mut h = harness(0);
        h.ctx.all_styles_mut(|style| {
            for font in style.text_styles.values_mut() {
                font.size *= scale;
            }
        });
        // Open directly and inspect the update returned by step; drawing-pass
        // assertions are separate because egui can perform multiple passes.
        let mut draft = h.state().controller.settings.options.clone();
        draft.tile_preset = crate::map_presets::Preset::Custom;
        draft.origin = 5;
        draft.llh = [35.123456789, 139.123456789, 1234.5678];
        h.state_mut().options = Some(draft);
        let frame = h.ctx.cumulative_frame_nr();
        h.step();
        assert_eq!(h.ctx.cumulative_frame_nr(), frame + 1);
        options_layout(&h);
    }
}

#[test]
fn options_uniform_cells_fit_after_text_size_changes() {
    let mut h = options_at_text_scale(1.0);
    let default = options_layout(&h);
    let text_styles = h.ctx.global_style().text_styles.clone();
    for scale in [1.6, 1.0] {
        h.ctx.all_styles_mut(|style| {
            style.text_styles = text_styles.clone();
            for font in style.text_styles.values_mut() {
                font.size *= scale;
            }
        });
        let frame = h.ctx.cumulative_frame_nr();
        h.step();
        assert_eq!(h.ctx.cumulative_frame_nr(), frame + 1);
        let sizes = options_layout(&h);
        if scale > 1.0 {
            assert!(sizes.x > default.x && sizes.y > default.y);
        } else {
            assert!((sizes - default).abs().max_elem() <= 1.0 / h.ctx.pixels_per_point());
        }
    }
}

#[test]
fn options_uniform_cells_fit_after_number_changes() {
    let mut h = options_at_text_scale(1.0);
    let default = options_layout(&h);
    h.state_mut().options.as_mut().unwrap().y_range = 1_234_567_890_123.125;
    h.step();
    let wide = options_layout(&h);
    assert!(wide.y > default.y);
    h.state_mut().options.as_mut().unwrap().y_range = 5.0;
    h.step();
    let restored = options_layout(&h);
    assert!((restored - default).abs().max_elem() <= 1.0 / h.ctx.pixels_per_point());
}

#[test]
fn options_uniform_cells_remeasure_when_text_size_changes() {
    let mut h = options_at_text_scale(1.0);
    let default = options_layout(&h);
    let text_styles = h.ctx.global_style().text_styles.clone();
    h.ctx.all_styles_mut(|style| {
        for font in style.text_styles.values_mut() {
            font.size *= 1.6;
        }
    });
    h.run();
    let large = options_layout(&h);
    assert!(large.x > default.x && large.y > default.y);
    h.ctx.all_styles_mut(|style| {
        style.text_styles = text_styles.clone();
    });
    h.run();
    let restored = options_layout(&h);
    let tolerance = 1.0 / h.ctx.pixels_per_point();
    assert!((restored - default).abs().max_elem() <= tolerance);
}

#[test]
fn grid_and_statistics_use_their_independent_configured_font_sizes() {
    for kind in [0, 1] {
        let mut h = harness(kind);
        assert_eq!(
            h.ctx.style_of(egui::Theme::Light).text_styles[&egui::TextStyle::Small].size,
            Options::default().grid_label_size
        );
        for format in [2, 4] {
            for (grid_size, statistics_size) in [(9.0, 12.0), (18.5, 14.0), (12.0, 24.0)] {
                let options = &mut h.state_mut().controller.settings.options;
                options.statistics = true;
                options.show_g_label = format;
                options.grid_label_size = grid_size;
                options.statistics_size = statistics_size;
                h.run();
                let texts = rendered_text_shapes(&h);
                let overlays: Vec<_> = texts
                    .iter()
                    .filter(|t| t.galley.text().contains("AVE="))
                    .collect();
                assert!(!overlays.is_empty());
                assert!(
                    overlays
                        .iter()
                        .flat_map(|t| &t.galley.job.sections)
                        .all(|s| s.format.font_id == egui::FontId::monospace(statistics_size))
                );
                if kind == 0 {
                    let top = h.state().geometry.unwrap().frames[0].unwrap().top();
                    let labels: Vec<_> = texts
                        .iter()
                        .filter(|t| t.pos.y >= top - 30.0 && t.galley.text().parse::<f64>().is_ok())
                        .collect();
                    assert!(!labels.is_empty());
                    assert!(
                        labels
                            .iter()
                            .flat_map(|t| &t.galley.job.sections)
                            .all(|s| s.format.font_id == egui::FontId::proportional(grid_size))
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_configured_text_sizes() {
    for (format, name) in [(2, "grid"), (4, "circles")] {
        let mut h = harness(0);
        let o = &mut h.state_mut().controller.settings.options;
        o.show_g_label = format;
        o.grid_label_size = 18.0;
        o.statistics = true;
        o.statistics_size = 16.0;
        h.run();
        save(&mut h, &format!("snapshot_plot_text_sizes_{name}"));
    }
}

fn snapshot_grid_format(format: usize, name: &str) {
    let mut h = harness(0);
    h.state_mut().controller.settings.options.show_g_label = format;
    h.run();
    save(&mut h, &format!("snapshot_plot_grid_{name}"));
    h.state_mut().controller.settings.show_grid = false;
    h.run();
    save(&mut h, &format!("snapshot_plot_grid_{name}_hidden"));
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_grid_off() {
    snapshot_grid_format(0, "off");
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_grid_lines() {
    snapshot_grid_format(1, "lines");
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_grid_lines_labels() {
    snapshot_grid_format(2, "lines_labels");
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_grid_circles() {
    snapshot_grid_format(3, "circles");
}
#[test]
#[ignore = "requires MRTKLIB_EGUI_SNAPSHOT_DIR and GPU adapter"]
fn snapshot_grid_circles_labels() {
    snapshot_grid_format(4, "circles_labels");
}

mod layout_contract {
    use super::*;
    include!("../../mrtklib-egui-common/src/layout_test_support.rs");
    #[test]
    fn status_column_reserves_only_its_drawn_controls() {
        for scale in [1.0, 1.6] {
            let mut h = scaled_harness(Controller::fixture(crate::reader::synthetic()), scale, 1.5);
            h.state_mut().errors = (0..10).map(|i| format!("Diagnostic {i}")).collect();
            h.run();
            let percentage = h.get_by_label("% Epochs").rect();
            let info = h
                .get_by_label(&format!("⚠ {}", h.state().info_items().len()))
                .rect();
            let controls = percentage.union(info);
            let summary = h.state().summary();
            let clip = h
                .output()
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if Some(text.galley.text()) == summary.lines().next() =>
                    {
                        Some(shape.clip_rect)
                    }
                    _ => None,
                })
                .unwrap();
            let style = h.ctx.global_style();
            let content_right = h.ctx.content_rect().right()
                - egui::Frame::side_top_panel(&style).total_margin().right;
            let reserved = content_right - clip.right();
            let expected = controls.width() + style.spacing.item_spacing.x;
            assert!(
                (reserved - expected).abs() <= 2.0 / h.ctx.pixels_per_point(),
                "reserved {reserved}, drawn controls and gap {expected}"
            );
            assert_widget_layout(&h, h.ctx.content_rect());
        }
    }

    #[test]
    fn measured_main_minima_keep_every_plot_usable() {
        for (kind, plot_name) in PLOTS.iter().enumerate() {
            let controller = || {
                let mut controller = two_solutions(kind);
                controller.settings.last_file = Some("/observations/solution_one.pos".into());
                controller.settings.last_file2 = Some("/observations/solution_two.pos".into());
                controller
            };
            let mut app = PlotApp::with_controller(controller());
            app.playback.show_track = true;
            assert_minimum_commands(|ui| app.draw(ui));
            for scale in [1.0, 1.6] {
                let mut h = scaled_harness(controller(), scale, 1.5);
                h.state_mut().playback.show_track = true;
                assert_minimum_respected(&mut h);
                let geometry = h.state().geometry.unwrap();
                let line = h.ctx.global_style().text_styles[&egui::TextStyle::Body].size;
                for frame in geometry.frames.into_iter().flatten() {
                    assert!(h.ctx.content_rect().contains_rect(frame));
                    assert!(frame.height() >= line * 3.0, "plot {kind}: {frame:?}");
                }
                let file = h.get_by_label("File").rect();
                let options = h.get_by_label("Options").rect();
                assert!(file.right() <= options.left());
                assert!(options.bottom() <= h.get_by_label("Show Track").rect().top());
                let mut toolbar = vec![
                    h.get(
                        egui_kittest::kittest::By::new()
                            .role(egui::accesskit::Role::ComboBox)
                            .value(plot_name),
                    )
                    .rect(),
                ];
                for label in [
                    "1",
                    "2",
                    "1-2",
                    "Plot1",
                    "Plot2",
                    "Plot3",
                    "U",
                    "All",
                    "FIX",
                    "FLOAT",
                    "SBAS",
                    "DGPS",
                    "SINGLE",
                    "PPP",
                    "Show Grid",
                    "Map",
                    "Show Track",
                    "Fix Center",
                    "Fix Horiz",
                    "Fix Vert",
                    "Animate",
                    "Fit Horizontal",
                    "Fit Vertical",
                    "Center Origin",
                    "5m...",
                ] {
                    if let Some(node) = h.query_by_label(label) {
                        toolbar.push(node.rect());
                    }
                }
                let tolerance = 1.0 / h.ctx.pixels_per_point();
                for pair in toolbar.windows(2) {
                    assert!(
                        pair[0].bottom() <= pair[1].top() + tolerance
                            || (pair[0].right() <= pair[1].left() + tolerance
                                && pair[0].top() < pair[1].bottom()
                                && pair[1].top() < pair[0].bottom()),
                        "toolbar order changed: {pair:?}"
                    );
                }
                let scroll = h.get_by_label("Time Scroll").rect();
                assert!(h.get_by_label("Show Track").rect().bottom() <= scroll.top());
                assert!(scroll.bottom() <= geometry.canvas.top());
                assert!(geometry.canvas.bottom() <= h.get_by_label("% Epochs").rect().top());
            }
        }
    }

    #[test]
    fn options_keep_their_content_geometry_when_capped() {
        for scale in [1.0, 1.6] {
            let mut styled = false;
            let mut app = PlotApp::with_controller(Controller::fixture(crate::reader::synthetic()));
            app.options = Some(Options::default());
            let mut h = Harness::builder()
                .with_pixels_per_point(1.5)
                .with_size(egui::vec2(INITIAL_SIZE[0], INITIAL_SIZE[1]) * (2.0 * scale))
                .build_ui_state(
                    move |ui, app: &mut PlotApp| {
                        if !styled {
                            mrtklib_egui_common::setup(ui.ctx());
                            ui.ctx().all_styles_mut(|style| {
                                for font in style.text_styles.values_mut() {
                                    font.size *= scale;
                                }
                            });
                            styled = true;
                        }
                        app.options_dialog(ui.ctx());
                    },
                    app,
                );
            let full = modal_layout(&h, "plot options");
            assert_modal_contained(&h, &full);
            assert!(full.outer.width() < h.ctx.content_rect().width());
            assert!(full.extent.max_elem() <= 1.0 / h.ctx.pixels_per_point());
            h.set_size(full.outer.size() * 0.75);
            h.run();
            let capped = modal_layout(&h, "plot options");
            assert_modal_contained(&h, &capped);
            assert!(capped.extent.x > 0.0 && capped.extent.y > 0.0);
            assert_no_modal_reflow(&full, &capped, 2.0 / h.ctx.pixels_per_point());
            h.get_by_label("Animation step").scroll_to_me();
            h.run();
            assert!(
                h.ctx
                    .content_rect()
                    .contains_rect(h.get_by_label("Animation step").rect())
            );
        }
    }

    #[test]
    fn information_stays_inside_the_parent_and_does_not_reflow() {
        for scale in [1.0, 1.6] {
            let mut h = scaled_harness(Controller::fixture(crate::reader::synthetic()), scale, 1.5);
            let message = "A retained diagnostic with a path and details. ".repeat(12);
            h.state_mut().errors = (0..30).map(|i| format!("{i}: {message}")).collect();
            h.state_mut().info_open = true;
            h.run();
            let first = h.get_by_label(&format!("0: {message}")).rect();
            let last = h.get_by_label(&format!("29: {message}")).rect();
            let window = h
                .get(
                    egui_kittest::kittest::By::new()
                        .role(egui::accesskit::Role::Window)
                        .label("Plot information"),
                )
                .rect();
            assert!(h.ctx.content_rect().contains_rect(window));
            assert!(
                first.height()
                    < h.ctx.global_style().text_styles[&egui::TextStyle::Body].size * 2.0
            );
            assert!(first.width() > window.width() && last.bottom() > window.bottom());
            h.get_by_label(&format!("29: {message}")).scroll_to_me();
            h.run();
            let last = h.get_by_label(&format!("29: {message}")).rect();
            assert!(last.top() >= window.top() && last.bottom() <= window.bottom());
            assert!(
                (last.size() - first.size()).abs().max_elem()
                    <= h.ctx.global_style().text_styles[&egui::TextStyle::Body].size
            );
        }
    }

    #[test]
    fn options_are_content_sized_centred_and_scroll_when_capped() {
        for scale in [1.0, 1.6] {
            let mut h = scaled_harness(Controller::fixture(crate::reader::synthetic()), scale, 1.5);
            h.state_mut().options = Some(Options::default());
            h.run();
            let area = || {
                h.ctx
                    .memory(|m| m.area_rect(egui::Id::new("plot options")))
                    .unwrap()
            };
            let dialog = area();
            let parent = h.ctx.content_rect();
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
            h.set_size(dialog.size() * 0.75);
            h.run();
            let dialog = h
                .ctx
                .memory(|m| m.area_rect(egui::Id::new("plot options")))
                .unwrap();
            assert!(h.ctx.content_rect().expand(tolerance).contains_rect(dialog));
            assert!(
                (dialog.center() - h.ctx.content_rect().center())
                    .abs()
                    .max_elem()
                    <= tolerance
            );
            for label in ["OK", "Cancel"] {
                assert!(dialog.contains_rect(h.get_by_label(label).rect()));
            }
            h.get_by_label("Animation step").scroll_to_me();
            h.run();
            let field = h.get_by_label("Animation step").rect();
            assert!(
                h.ctx.content_rect().contains_rect(field),
                "scrolling did not reveal {field:?}"
            );
        }
    }

    #[test]
    fn every_icon_glyph_stays_inside_its_button_on_each_drawing_pass() {
        let ctx = egui::Context::default();
        mrtklib_egui_common::setup(&ctx);
        let fonts = ctx.global_style().text_styles.clone();
        for scale in [1.0, 1.6, 2.5] {
            ctx.all_styles_mut(|style| {
                style.text_styles = fonts.clone();
                for font in style.text_styles.values_mut() {
                    font.size *= scale;
                }
            });
            let mut output = ctx.run_ui(Default::default(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    for kind in 0..=8 {
                        for selected in [false, true] {
                            let button = enabled_icon(ui, "glyph", kind, selected, true);
                            for shape in icon_glyphs(button.rect, kind, selected, ui.visuals().text_color()) {
                                assert!(button.rect.contains_rect(shape.visual_bounding_rect()),
                                    "icon {kind}, selected {selected}, scale {scale}: {:?} outside {:?}", shape.visual_bounding_rect(), button.rect);
                            }
                        }
                    }
                });
            });
            output.textures_delta.clear();
        }
    }

    #[test]
    fn all_plot_windows_at_text_and_pixel_scales() {
        for scale in [1.0, 1.6] {
            for pixels in [1.0, 1.5] {
                for plot in 0..3 {
                    for dialog in [0, 1, 2] {
                        let mut controller = Controller::fixture(crate::reader::synthetic());
                        controller.settings.plot = plot;
                        let mut h = raw_harness(controller, scale, pixels);
                        h.state_mut().playback.show_track = true;
                        match dialog {
                            1 => h.state_mut().options = Some(Options::default()),
                            2 => {
                                h.state_mut().info_open = true;
                                h.state_mut()
                                    .errors
                                    .push("Information window layout test".into());
                            }
                            _ => {}
                        }
                        h.step();
                        assert_widget_layout(&h, h.ctx.content_rect());
                        assert_panels(&h);
                        h.run();
                        assert_widget_layout(&h, h.ctx.content_rect());
                        assert_panels(&h);
                    }
                }
            }
        }
    }
    #[test]
    fn map_notes_wrap_at_the_same_control_width_in_both_dialogs() {
        use crate::map_presets::Preset;
        use egui::accesskit::Role;
        for scale in [1.0, 1.6] {
            for preset in Preset::ALL {
                let mut previous_width = None::<f32>;
                for first_use in [false, true] {
                    let mut styled = false;
                    let mut app =
                        PlotApp::with_controller(Controller::fixture(crate::reader::synthetic()));
                    let draft = Options {
                        tile_preset: preset,
                        tile_url: format!(
                            "http://localhost/{{z}}/{{x}}/{{y}}?key={}",
                            "long-value".repeat(50)
                        ),
                        tile_attribution:
                            "Custom attribution with provider terms and credit information. "
                                .repeat(30),
                        cache_directory: std::env::temp_dir()
                            .join("long cache directory ".repeat(60))
                            .to_string_lossy()
                            .into_owned(),
                        ..Default::default()
                    };
                    if first_use {
                        app.map_notice = Some(draft.clone());
                    } else {
                        app.options = Some(draft.clone());
                    }
                    app.map_section.cache_required_note = true;
                    let name = if first_use {
                        "map notice"
                    } else {
                        "plot options"
                    };
                    let mut h = Harness::builder()
                        .with_pixels_per_point(1.5)
                        .with_size(egui::vec2(INITIAL_SIZE[0], INITIAL_SIZE[1]) * (2.0 * scale))
                        .build_ui_state(
                            move |ui, app: &mut PlotApp| {
                                if !styled {
                                    mrtklib_egui_common::setup(ui.ctx());
                                    ui.ctx().all_styles_mut(|style| {
                                        for font in style.text_styles.values_mut() {
                                            font.size *= scale;
                                        }
                                    });
                                    styled = true;
                                }
                                let draft = if first_use {
                                    app.map_notice.as_ref()
                                } else {
                                    app.options.as_ref()
                                }
                                .unwrap();
                                let labels: Vec<_> = SIZES.iter().map(u32::to_string).collect();
                                let choices: Vec<_> = labels.iter().map(String::as_str).collect();
                                let width =
                                    OptionCells::measure(ui, draft, &choices).block_width(ui);
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(egui::Id::new("map control width"), width)
                                });
                                if first_use {
                                    app.map_notice_dialog(ui.ctx());
                                } else {
                                    app.options_dialog(ui.ctx());
                                }
                            },
                            app,
                        );
                    h.run();
                    let tolerance = 2.0 / h.ctx.pixels_per_point();
                    let width: f32 = h
                        .ctx
                        .data(|d| d.get_temp(egui::Id::new("map control width")))
                        .unwrap();
                    let full = modal_layout(&h, name);
                    assert_modal_contained(&h, &full);
                    assert!(full.extent.max_elem() <= tolerance);
                    assert!(
                        (full.viewport.width() - width).abs() <= tolerance,
                        "notes must not enlarge {name}"
                    );
                    if let Some(previous) = previous_width {
                        assert!((width - previous).abs() <= tolerance);
                    }
                    previous_width = Some(width);
                    let fields: Vec<_> = h.query_all(By::new().role(Role::TextInput)).collect();
                    assert_eq!(fields.len(), if preset == Preset::Custom { 4 } else { 2 });
                    let resolved = h.get_by_label("Resolved cache directory").rect();
                    assert!((resolved.width() - width).abs() <= tolerance);
                    assert!(
                        h.get_by_label("Resolved cache directory")
                            .accesskit_node()
                            .data()
                            .is_read_only()
                    );
                    if preset == Preset::Custom {
                        for label in ["Tile URL ({z}/{x}/{y})", "Tile attribution"] {
                            assert!(
                                (h.get_by_label(label).rect().width() - width).abs() <= tolerance
                            );
                        }
                    }
                    let origin = full.viewport.min;
                    let notes: Vec<_> = h
                        .query_all(
                            By::new()
                                .predicate(|node| matches!(node.role(), Role::Label | Role::Link)),
                        )
                        .filter(|node| node.rect().top() >= h.get_by_label("Map").rect().bottom())
                        .map(|node| {
                            (
                                node.accesskit_node().locate().0,
                                node.accesskit_node()
                                    .label()
                                    .or_else(|| {
                                        node.accesskit_node().data().value().map(str::to_owned)
                                    })
                                    .unwrap_or_default(),
                                node.rect().translate(-origin.to_vec2()),
                            )
                        })
                        .collect();
                    for (_, text, rect) in &notes {
                        assert!(
                            rect.left() >= -tolerance && rect.right() <= width + tolerance,
                            "{name} note {text:?} exceeds fields: {rect:?} / {width}"
                        );
                    }
                    let mut wrapped = false;
                    for text in rendered_text_shapes(&h) {
                        if (text.galley.text().starts_with("Zoom ")
                            && text.galley.text().contains(':'))
                            || text.galley.text().starts_with("Attribution: ")
                        {
                            assert!(text.galley.size().x <= width + tolerance);
                            wrapped |= text.galley.rows.len() > 1;
                        }
                        if first_use && text.galley.text() == crate::map_presets::MAP_NOTES {
                            assert!(text.galley.job.wrap.max_width <= width + tolerance);
                        }
                        if text.galley.text() == draft.tile_url
                            || text.galley.text() == draft.tile_attribution
                            || text.galley.text() == draft.cache_directory
                            || text.galley.text().starts_with("Cache: ")
                        {
                            assert_eq!(
                                text.galley.rows.len(),
                                1,
                                "fixed-format fields stay single-line"
                            );
                        }
                    }
                    if matches!(
                        preset,
                        Preset::GsiPale | Preset::GsiStandard | Preset::Custom
                    ) {
                        assert!(wrapped, "long credits and attribution must wrap");
                    }
                    let links: Vec<_> = h
                        .query_all(By::new().role(Role::Link))
                        .map(|node| {
                            (
                                node.accesskit_node().locate().0,
                                node.accesskit_node().label().unwrap(),
                                node.rect().translate(-origin.to_vec2()),
                            )
                        })
                        .collect();
                    if preset != Preset::Custom {
                        assert_eq!(links.len(), 2);
                        assert!(
                            h.get(By::new().role(Role::Link).label("Provider terms"))
                                .rect()
                                .width()
                                <= width
                        );
                    }
                    h.set_size(full.outer.size() * 0.75);
                    h.run();
                    let capped = modal_layout(&h, name);
                    assert_modal_contained(&h, &capped);
                    assert!(capped.extent.x > 0.0 && capped.extent.y > 0.0);
                    assert_no_modal_reflow(&full, &capped, tolerance);
                    let body = h
                        .get(By::new().predicate(|node| {
                            node.locate().0 == egui::Id::new(name).accesskit_id()
                        }))
                        .get(By::new().role(Role::ScrollView));
                    let data = body.accesskit_node();
                    let origin = body.rect().min
                        - egui::vec2(
                            data.data().scroll_x().unwrap_or_default() as f32,
                            data.data().scroll_y().unwrap_or_default() as f32,
                        );
                    for (id, label, rect) in notes.into_iter().chain(links) {
                        let node = h.get(By::new().predicate(|node| node.locate().0 == id));
                        let current = node.rect().translate(-origin.to_vec2());
                        assert!(
                            (current.min - rect.min).abs().max_elem() <= tolerance
                                && (current.size() - rect.size()).abs().max_elem() <= tolerance,
                            "wrapped note reflowed after parent resize: {label}"
                        );
                    }
                    assert!(h.state().tiles.status().is_empty());
                }
            }
        }
    }

    #[test]
    fn first_use_notice_keeps_its_measured_layout_when_capped() {
        for scale in [1.0, 1.6] {
            for preset in crate::map_presets::Preset::ALL {
                let mut styled = false;
                let mut app =
                    PlotApp::with_controller(Controller::fixture(crate::reader::synthetic()));
                app.map_notice = Some(Options {
                    tile_preset: preset,
                    ..Default::default()
                });
                app.map_section.cache_required_note = true;
                app.options_error = Some("Invalid map settings".into());
                let mut h = Harness::builder()
                    .with_pixels_per_point(1.5)
                    .with_size(egui::vec2(INITIAL_SIZE[0], INITIAL_SIZE[1]) * (2.0 * scale))
                    .build_ui_state(
                        move |ui, app: &mut PlotApp| {
                            if !styled {
                                mrtklib_egui_common::setup(ui.ctx());
                                ui.ctx().all_styles_mut(|style| {
                                    for font in style.text_styles.values_mut() {
                                        font.size *= scale;
                                    }
                                });
                                styled = true;
                            }
                            app.map_notice_dialog(ui.ctx());
                        },
                        app,
                    );
                let full = modal_layout(&h, "map notice");
                assert_modal_contained(&h, &full);
                assert!(full.extent.max_elem() <= 1.0 / h.ctx.pixels_per_point());
                let notice = h
                    .get_by_label("Show this notice when turning Map on")
                    .rect();
                assert!(h.get_by_label("Invalid map settings").rect().top() >= notice.bottom());
                h.set_size(full.outer.size() * 0.75);
                h.run();
                let capped = modal_layout(&h, "map notice");
                assert_modal_contained(&h, &capped);
                assert!(capped.extent.x > 0.0 && capped.extent.y > 0.0);
                assert_no_modal_reflow(&full, &capped, 2.0 / h.ctx.pixels_per_point());
                assert!(h.state().tiles.status().is_empty());
            }
        }
    }

    #[test]
    fn windows_remeasure_after_text_changes() {
        for dialog in [false, true] {
            let mut h = harness(1);
            if dialog {
                h.state_mut().options = Some(Options::default());
                h.step();
                h.run();
            }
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
                assert_panels(&h);
                h.run();
                assert_widget_layout(&h, h.ctx.content_rect());
                assert_panels(&h);
            }
        }
    }
    fn assert_panels(h: &Harness<'_, PlotApp>) {
        let panel = |name| {
            egui::containers::panel::PanelState::load(&h.ctx, egui::Id::new(name))
                .unwrap()
                .outer_rect
        };
        let toolbar = panel("plot controls");
        let status = panel("plot status");
        let tolerance = 1.0 / h.ctx.pixels_per_point();
        for label in [
            "File",
            "Options",
            "1",
            "2",
            "1-2",
            "Plot1",
            "Plot2",
            "Plot3",
            "U",
            "Height",
            "All",
            "FIX",
            "FLOAT",
            "SBAS",
            "DGPS",
            "SINGLE",
            "PPP",
            "Show Grid",
            "Map",
            "Show Track",
            "Fix Center",
            "Fix Horiz",
            "Fix Vert",
            "Animate",
            "Fit Horizontal",
            "Fit Vertical",
            "Center Origin",
            "5m...",
        ] {
            if let Some(node) = h.query(By::new().role(egui::accesskit::Role::Button).label(label))
            {
                assert!(
                    toolbar.expand(tolerance).contains_rect(node.rect()),
                    "{label} clipped by toolbar"
                );
            }
        }
        for label in ["% Epochs", "% Interval", "LLH", "ENU", "⚠ 1"] {
            if let Some(node) = h.query(By::new().role(egui::accesskit::Role::Button).label(label))
            {
                assert!(
                    status.expand(tolerance).contains_rect(node.rect()),
                    "{label} clipped by status panel"
                );
            }
        }
        if let Some(node) = h.query_by_label("Time Scroll") {
            assert!(
                panel("time scroll")
                    .expand(tolerance)
                    .contains_rect(node.rect())
            );
        }
    }

    #[test]
    fn changing_toggle_labels_keeps_measured_widths_and_default_toolbar_row() {
        for scale in [1.0, 1.6] {
            let mut controller = Controller::fixture(crate::reader::synthetic());
            controller.settings.plot = 1;
            let mut h = scaled_harness(controller, scale, 1.0);
            let height = h.get_by_label("U").rect();
            let percent = h.get_by_label("% Epochs").rect();
            let geometry = h.state().geometry.unwrap().canvas;
            h.get_by_label("U").click();
            h.step();
            h.step();
            assert_eq!(h.get_by_label("Height").rect().width(), height.width());
            h.run();
            h.get_by_label("% Epochs").click();
            h.step();
            h.step();
            assert_eq!(h.get_by_label("% Interval").rect().width(), percent.width());
            h.run();
            assert_eq!(h.state().geometry.unwrap().canvas, geometry);
            assert_panels(&h);
            if scale == 1.0 {
                let y = h.get_by_label("1").rect().center().y;
                for label in [
                    "Plot1",
                    "Plot2",
                    "Plot3",
                    "Height",
                    "PPP",
                    "Fit Horizontal",
                    "Fit Vertical",
                    "Center Origin",
                    "5m...",
                ] {
                    assert!(
                        (h.get_by_label(label).rect().center().y - y).abs() <= 1.0,
                        "{label} wrapped at default width"
                    );
                }
            }
        }
    }
}

#[test]
fn osm_enables_cache_in_map_draft_without_disabling_ok_and_cancel_reverts() {
    let mut h = options_at_text_scale(1.0);
    let before = h.state().controller.settings.options.clone();
    h.state_mut().options.as_mut().unwrap().disk_cache = false;
    h.run();
    assert!(h.query_by_label("Tile URL ({z}/{x}/{y})").is_some());
    select(&mut h, "Custom", "OpenStreetMap");
    assert!(h.state().options.as_ref().unwrap().disk_cache);
    assert!(h.get_by_label("Disk cache").accesskit_node().is_disabled());
    assert!(!h.get_by_label("OK").accesskit_node().is_disabled());
    assert!(
        h.query_by_label("Disk cache was turned on because OpenStreetMap requires it.")
            .is_some()
    );
    assert!(h.query_by_label("Tile URL ({z}/{x}/{y})").is_none());
    h.get_by_label("Cancel").click();
    h.run();
    assert_eq!(h.state().controller.settings.options, before);
}

#[test]
fn map_first_use_notice_shares_widgets_and_checkbox_and_cancel_keeps_map_off() {
    let server = crate::map::tests::Server::new();
    let mut h = harness(0);
    h.get_by_label("Map").click();
    h.run();
    assert!(h.state().map_notice.is_some());
    assert!(!h.state().controller.settings.map);
    assert_eq!(
        h.state().map_notice.as_ref().unwrap().tile_preset,
        crate::map_presets::Preset::OpenStreetMap
    );
    assert!(h.get_by_label("Disk cache").accesskit_node().is_disabled());
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!h.state().controller.settings.map);
    assert!(!h.state().controller.settings.options.map_notice_seen);
    assert_eq!(server.requests.load(std::sync::atomic::Ordering::SeqCst), 0);
    h.get_by_label("Map").click();
    h.run();
    {
        let draft = h.state_mut().map_notice.as_mut().unwrap();
        draft.tile_preset = crate::map_presets::Preset::Custom;
        draft.tile_url = server.url.clone();
        draft.disk_cache = false;
    }
    h.run();
    assert!(h.query_by_label("Tile URL ({z}/{x}/{y})").is_some());
    h.get_by_label("Show this notice when turning Map on")
        .click();
    h.get_by_label("OK").click();
    h.run();
    assert!(h.state().controller.settings.map);
    assert!(h.state().controller.settings.options.map_notice_seen);
    assert!(!h.state().controller.settings.options.show_map_notice);
    h.get_by_label("Map").click();
    h.run();
    h.get_by_label("Map").click();
    h.run();
    assert!(h.state().map_notice.is_none());
    assert!(h.state().controller.settings.map);
    h.get_by_label("Map").click();
    h.run();
    let draft = h.state().controller.settings.options.clone();
    h.state_mut().options = Some(draft);
    h.run();
    h.get_by_label("Show this notice when turning Map on")
        .click();
    h.get_by_label("OK").click();
    h.run();
    assert!(h.state().controller.settings.options.show_map_notice);
    h.get_by_label("Map").click();
    h.run();
    assert!(h.state().map_notice.is_some());
    let ctx = h.ctx.clone();
    crate::map::tests::wait(&mut h.state_mut().tiles, &ctx);
}
