// Included by each application's UI tests so the geometry contract stays identical.
use egui_kittest::kittest::{By, NodeT, Queryable};

// build_ui_state adds an eight-point outer frame around its callback. The native
// eframe App::ui receives the whole viewport, so main-window tests use that rect.
pub(super) fn native_ui(ui: &mut egui::Ui) -> egui::Ui {
    let rect = ui.ctx().content_rect();
    let mut native = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    native.set_clip_rect(rect);
    native
}

fn assert_widget_layout<State>(h: &egui_kittest::Harness<'_, State>, bounds: egui::Rect) {
    assert_widget_layout_with_clip(h, bounds, |rect, _| rect);
}

fn assert_widget_layout_with_clip<State>(h: &egui_kittest::Harness<'_, State>, bounds: egui::Rect,
    visible_rect: impl Fn(egui::Rect, egui::accesskit::NodeId) -> egui::Rect) {
    use egui::accesskit::Role;
    let tolerance = 1.0 / h.ctx.pixels_per_point();
    let widgets: Vec<_> = h
        .query_all(By::new().predicate(|node| {
            matches!(
                node.role(),
                Role::Button
                    | Role::ComboBox
                    | Role::SpinButton
                    | Role::CheckBox
                    | Role::TextInput
                    | Role::Slider
            )
        }))
        .map(|node| {
            // Floating areas are separate windows; their intentional overlap with
            // the main form is not an overlap between sibling controls.
            let mut area = node;
            let mut visible = node.rect();
            while let Some(parent) = area.parent() {
                if parent.accesskit_node().role() == Role::ScrollView {
                    visible = visible.intersect(parent.rect());
                }
                if parent.parent().is_none() {
                    break;
                }
                area = parent;
            }
            (
                format!("{node:?}"),
<<<<<<< HEAD
                visible_rect(node.rect(), area.accesskit_node().locate().0),
=======
                visible,
>>>>>>> unit/g9-layout-rule
                area.accesskit_node().locate().0,
            )
        })
        .filter(|(_, rect, _)| rect.is_positive())
        .collect();
    assert!(!widgets.is_empty(), "no interactive widgets were inspected");
    let areas = h.ctx.memory(|memory| {
        memory
            .areas()
            .visible_layer_ids()
            .into_iter()
            .filter_map(|layer| {
                memory
                    .area_rect(layer.id)
                    .map(|rect| (layer.id.accesskit_id(), rect))
            })
            .collect::<Vec<_>>()
    });
    for (name, rect, area) in &widgets {
        if let Some((_, area_rect)) = areas.iter().find(|(id, _)| *id == *area) {
            assert!(
                area_rect.expand(tolerance).contains_rect(*rect),
                "widget {name} at {rect:?} clipped by its floating window {area_rect:?}"
            );
        }
        assert!(
            bounds.expand(tolerance).contains_rect(*rect),
            "widget {name} at {rect:?} clipped by {bounds:?}"
        );
    }
    for (index, (name, rect, area)) in widgets.iter().enumerate() {
        for (other_name, other, other_area) in &widgets[index + 1..] {
            if area != other_area {
                continue;
            }
            let overlap = rect.intersect(*other);
            assert!(
                overlap.width() <= tolerance || overlap.height() <= tolerance,
                "widgets overlap: {name} {rect:?} and {other_name} {other:?}"
            );
        }
    }
}

// Inspect commands from the real first drawing callback, before Harness settles.
fn assert_minimum_commands(mut draw: impl FnMut(&mut egui::Ui)) {
    let ctx = egui::Context::default();
    mrtklib_egui_common::setup(&ctx);
    let fonts = ctx.global_style().text_styles.clone();
    let mut previous: Option<(f32, egui::Vec2)> = None;
    for (scale, pixels) in [(1.0, 1.0), (1.6, 1.0), (1.6, 1.5), (1.0, 1.5)] {
        ctx.all_styles_mut(|style| {
            style.text_styles = fonts.clone();
            for font in style.text_styles.values_mut() {
                font.size *= scale;
            }
        });
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(2400.0, 1800.0),
            )),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(pixels);
        let mut output = ctx.run_ui(input.clone(), &mut draw);
        let minimum = output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .find_map(|command| {
                if let egui::ViewportCommand::MinInnerSize(size) = command {
                    Some(*size)
                } else {
                    None
                }
            })
            .expect("the initial pass and each font/scale change must publish a minimum");
        assert!(minimum.is_finite() && minimum.min_elem() > 0.0);
        if let Some((old_scale, old_minimum)) = previous
            && scale > old_scale
        {
            assert!(minimum.x > old_minimum.x && minimum.y > old_minimum.y);
        }
        output.textures_delta.clear();
        previous = Some((scale, minimum));
        // Stand in for the native backend applying the requested constraint.
        input.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, minimum));
        let mut settled = ctx.run_ui(input, &mut draw);
        settled.textures_delta.clear();
    }
}

fn assert_minimum_respected<State>(h: &mut egui_kittest::Harness<'_, State>) {
    // kittest handles InnerSize but not MinInnerSize. The app also explicitly grows
    // an undersized viewport, which exercises the same lower bound headlessly.
    h.set_size(egui::Vec2::splat(1.0));
    h.run();
    assert_widget_layout(h, h.ctx.content_rect());
    assert!(h.ctx.content_rect().size().min_elem() > 1.0);
    assert!(
        !h.output().viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::InnerSize(_)))
    );
}

#[allow(dead_code)] // Post has no dialogs; the other applications share these checks.
struct ModalLayout {
    outer: egui::Rect,
    viewport: egui::Rect,
    extent: egui::Vec2,
    widgets: Vec<egui::Rect>,
}

#[allow(dead_code)]
fn modal_layout<State>(h: &egui_kittest::Harness<'_, State>, name: &str) -> ModalLayout {
    use egui::accesskit::Role;
    let id = egui::Id::new(name);
    let outer = h.ctx.memory(|memory| memory.area_rect(id)).unwrap();
    let area = h.get(By::new().predicate(|node| node.locate().0 == id.accesskit_id()));
    let body = area.get(By::new().role(Role::ScrollView));
    let data = body.accesskit_node();
    let offset = egui::vec2(
        data.data().scroll_x().unwrap_or(0.0) as f32,
        data.data().scroll_y().unwrap_or(0.0) as f32,
    );
    let viewport = body.rect();
    let extent = egui::vec2(
        data.data().scroll_x_max().unwrap_or(0.0) as f32,
        data.data().scroll_y_max().unwrap_or(0.0) as f32,
    );
    let origin = viewport.min - offset;
    let widgets = body
        .query_all(By::new().predicate(|node| {
            matches!(
                node.role(),
                Role::Label
                    | Role::Button
                    | Role::CheckBox
                    | Role::ComboBox
                    | Role::SpinButton
                    | Role::TextInput
            )
        }))
        .map(|node| node.rect().translate(-origin.to_vec2()))
        .collect();
    ModalLayout {
        outer,
        viewport,
        extent,
        widgets,
    }
}

#[allow(dead_code)]
fn assert_modal_contained<State>(h: &egui_kittest::Harness<'_, State>, layout: &ModalLayout) {
    let parent = h.ctx.content_rect();
    let tolerance = 2.0 / h.ctx.pixels_per_point();
    assert!(
        parent.expand(tolerance).contains_rect(layout.outer),
        "{:?} outside {parent:?}",
        layout.outer
    );
    assert!(
        (layout.outer.center() - parent.center()).abs().max_elem() <= tolerance,
        "{:?} not centred in {parent:?}",
        layout.outer
    );
    assert!(
        layout
            .outer
            .expand(tolerance)
            .contains_rect(layout.viewport),
        "viewport {:?} outside {:?}",
        layout.viewport,
        layout.outer
    );
    assert_widget_layout(h, parent);
}

#[allow(dead_code)]
fn assert_no_modal_reflow(before: &ModalLayout, after: &ModalLayout, tolerance: f32) {
    assert_eq!(before.widgets.len(), after.widgets.len());
    for (before, after) in before.widgets.iter().zip(&after.widgets) {
        assert!(
            (before.min - after.min).abs().max_elem() <= tolerance
                && (before.size() - after.size()).abs().max_elem() <= tolerance,
            "dialog content reflowed: {before:?} -> {after:?}"
        );
    }
}
