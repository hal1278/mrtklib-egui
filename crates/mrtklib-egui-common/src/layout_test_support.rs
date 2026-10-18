// Included by each application's UI tests so the geometry contract stays identical.
use egui_kittest::kittest::{By, NodeT, Queryable};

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
            while let Some(parent) = area.parent() {
                if parent.parent().is_none() {
                    break;
                }
                area = parent;
            }
            (
                format!("{node:?}"),
                visible_rect(node.rect(), area.accesskit_node().locate().0),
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
