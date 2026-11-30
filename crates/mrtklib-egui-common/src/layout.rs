//! Content measurements used before laying out widgets, including the first frame.
use eframe::egui::{self, TextStyle};

pub fn text_width(ui: &egui::Ui, text: &str, style: TextStyle) -> f32 {
    ui.painter()
        .layout_no_wrap(
            text.into(),
            style.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
}

pub fn row_height(ui: &egui::Ui) -> f32 {
    ui.spacing().interact_size.y.max(
        ui.text_style_height(&TextStyle::Button)
            .max(ui.text_style_height(&TextStyle::Body))
            + ui.spacing().button_padding.y * 2.0,
    )
}

pub fn button_size(ui: &egui::Ui, labels: &[&str]) -> egui::Vec2 {
    egui::vec2(
        labels
            .iter()
            .map(|s| text_width(ui, s, TextStyle::Button))
            .fold(0.0, f32::max)
            + ui.spacing().button_padding.x * 2.0,
        row_height(ui),
    )
}

pub fn edit_width(ui: &egui::Ui, texts: &[&str]) -> f32 {
    texts
        .iter()
        .map(|s| text_width(ui, s, TextStyle::Body))
        .fold(ui.spacing().interact_size.x, f32::max)
        + ui.spacing().button_padding.x * 2.0
}

pub fn combo_width(ui: &egui::Ui, choices: &[&str]) -> f32 {
    button_size(ui, choices).x + ui.spacing().icon_width + ui.spacing().icon_spacing
}

pub fn choice_height(ui: &egui::Ui, count: usize) -> f32 {
    count as f32 * (row_height(ui) + ui.spacing().item_spacing.y)
}

pub fn row_width(ui: &egui::Ui, widths: &[f32]) -> f32 {
    widths.iter().sum::<f32>() + ui.spacing().item_spacing.x * widths.len().saturating_sub(1) as f32
}

/// Publish measurements in logical points, and grow a viewport whose new minimum
/// exceeds its current size (also when the font or display scale changes).
pub fn minimum_window_size(ui: &egui::Ui, size: egui::Vec2) {
    let ctx = ui.ctx();
    let pixels = ctx.pixels_per_point();
    let size = (size * pixels).ceil() / pixels;
    let measurement = (size, pixels, ui.style().text_styles.clone());
    let changed = ctx.data_mut(|data| {
        let previous = data.get_temp_mut_or_default::<Option<_>>(egui::Id::new("window minimum"));
        let changed = previous.as_ref() != Some(&measurement);
        *previous = Some(measurement);
        changed
    });
    if !changed {
        return;
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(size));
    let current = ctx.content_rect().size();
    // The backend and egui can round the same extent to neighbouring pixel edges.
    // Do not request a resize for that subpixel difference.
    let tolerance = 1.0 / pixels;
    // Request growth once per new minimum: every command requests a repaint, and a
    // compositor may keep a maximized or tiled window smaller than the minimum.
    if current.x + tolerance < size.x || current.y + tolerance < size.y {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(current.max(size)));
    }
}

/// Available modal content, after its frame and a style-derived gap on every side.
pub fn modal_size(ui: &egui::Ui) -> egui::Vec2 {
    let frame = egui::Frame::popup(ui.style()).total_margin();
    let gap = ui.spacing().item_spacing;
    let parent = ui.ctx().content_rect();
    // Also respect the current area origin while egui re-centres a resized
    // dialog; a growing body must not extend beyond the parent's far edges.
    let remaining = parent.max - ui.min_rect().min - gap - egui::vec2(frame.right, frame.bottom);
    (parent.size() - frame.sum() - gap * 2.0)
        .min(remaining)
        .max(egui::Vec2::ZERO)
}

/// Reserve the heading, footer and their two gaps outside the scrolling body.
fn modal_body_height(ui: &egui::Ui) -> f32 {
    (modal_size(ui).y - ui.min_rect().height() - row_height(ui) - ui.spacing().item_spacing.y * 2.0)
        .max(0.0)
}

/// Scroll the measured, non-reflowing body, retaining the heading and footer.
/// Expose its viewport and scroll extent to accessibility clients as well.
pub fn modal_body<R>(ui: &mut egui::Ui, width: f32, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
    // A vertical scroll bar takes its own width: let the dialog grow by it, up to
    // the parent, instead of narrowing the measured body.
    ui.set_max_width(modal_size(ui).x);
    scroll_area(
        ui,
        egui::ScrollArea::both()
            .id_salt("modal body")
            .min_scrolled_width(0.0)
            .min_scrolled_height(0.0)
            .max_height(modal_body_height(ui)),
        [true, true],
        |ui| {
            ui.set_width(width);
            content(ui)
        },
    )
    .inner
}

/// Expose a scrolling body's viewport and extent to accessibility clients.
pub fn scroll_area<R>(
    ui: &mut egui::Ui,
    scroll: egui::ScrollArea,
    auto_shrink: [bool; 2],
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    let body = scroll
        .auto_shrink(auto_shrink)
        .show(ui, |ui| (ui.unique_id(), content(ui)));
    ui.ctx().accesskit_node_builder(body.inner.0, |node| {
        node.set_role(egui::accesskit::Role::ScrollView);
        // egui's output retains the viewport from before auto_shrink. The actual
        // allocated viewport is limited by the content on each shrinking axis.
        let mut size = body.inner_rect.size();
        for axis in 0..2 {
            if auto_shrink[axis] {
                size[axis] = size[axis].min(body.content_size[axis]);
            }
        }
        let rect = egui::Rect::from_min_size(body.inner_rect.min, size);
        node.set_bounds(egui::accesskit::Rect {
            x0: rect.left().into(),
            y0: rect.top().into(),
            x1: rect.right().into(),
            y1: rect.bottom().into(),
        });
        node.set_scroll_x(body.state.offset.x.into());
        node.set_scroll_y(body.state.offset.y.into());
        node.set_scroll_x_max(f64::from((body.content_size.x - rect.width()).max(0.0)));
        node.set_scroll_y_max(f64::from((body.content_size.y - rect.height()).max(0.0)));
    });
    egui::scroll_area::ScrollAreaOutput {
        inner: body.inner.1,
        id: body.id,
        state: body.state,
        content_size: body.content_size,
        inner_rect: body.inner_rect,
    }
}

/// Use style padding for edits as well as buttons.
pub fn text_edit<'a>(ui: &egui::Ui, text: &'a mut String) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(text).margin(ui.spacing().button_padding)
}

/// A content-sized, centred modal with an inset parent constraint.
pub struct Modal {
    inner: egui::Modal,
    id: egui::Id,
}

impl Modal {
    pub fn show<R>(
        self,
        ctx: &egui::Context,
        content: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::ModalResponse<R> {
        let previous = ctx.memory(|memory| memory.area_rect(self.id));
        let response = self.inner.show(ctx, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            content(ui)
        });
        // Area anchors use the previous size. Keep repainting until a content
        // or font change has also settled the centred position.
        if previous != Some(response.response.rect) {
            ctx.request_repaint();
        }
        response
    }
}

pub fn modal(ctx: &egui::Context, id: egui::Id) -> Modal {
    let parent = ctx
        .content_rect()
        .shrink2(ctx.global_style().spacing.item_spacing);
    Modal {
        inner: egui::Modal::new(id).area(
            egui::Modal::default_area(id)
                .constrain_to(parent)
                .default_size(parent.size()),
        ),
        id,
    }
}
