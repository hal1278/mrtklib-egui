//! Parts shared by the mrtklib-egui applications: window setup, fonts and the classic style.

pub mod file_dialog;
mod font;
pub mod layout;
pub mod logging;
pub mod paths;

use eframe::egui::{self, Color32, FontId, TextStyle};

/// Open the main window of an application with the shared fonts and style.
pub fn run<A: eframe::App + 'static>(
    title: &str,
    inner_size: [f32; 2],
    make_app: impl FnOnce() -> A + 'static,
) -> eframe::Result {
    run_with_context(title, inner_size, move |_| make_app())
}

/// Open a window whose constructor needs a context for worker repaint callbacks.
pub fn run_with_context<A: eframe::App + 'static>(
    title: &str,
    inner_size: [f32; 2],
    make_app: impl FnOnce(&egui::Context) -> A + 'static,
) -> eframe::Result {
    #[cfg_attr(not(windows), expect(unused_mut))]
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(inner_size),
        ..Default::default()
    };
    // wgpu enumerates every enabled backend at startup, and an Intel Vulkan driver crashed
    // the process there; DX12 is part of every supported Windows (see docs/design.md).
    // `WGPU_BACKEND` still overrides it.
    #[cfg(windows)]
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends =
            eframe::wgpu::Backends::from_env().unwrap_or(eframe::wgpu::Backends::DX12);
    }
    eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            setup(&cc.egui_ctx);
            Ok(Box::new(make_app(&cc.egui_ctx)))
        }),
    )
}

/// Install the platform's fonts (see `font`) and the dense, classic look shared by all
/// applications.
pub fn setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    font::add_fonts(&mut fonts);
    ctx.set_fonts(fonts);

    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = Color32::from_gray(240);
    visuals.window_fill = Color32::from_gray(240);
    for w in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
    ] {
        w.corner_radius = egui::CornerRadius::ZERO;
    }
    // The same light look in both themes: RTKLIB has no dark mode.
    ctx.set_visuals_of(egui::Theme::Light, visuals.clone());
    ctx.set_visuals_of(egui::Theme::Dark, visuals);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(4.0, 3.0);
        s.spacing.button_padding = egui::vec2(8.0, 2.0);
        // Solid scroll bars, as in RTKLIB: always visible when content overflows, and
        // in their own space, never over text (egui's floating bars hide until hovered).
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(12.5));
        s.text_styles
            .insert(TextStyle::Button, FontId::proportional(12.5));
        s.text_styles
            .insert(TextStyle::Monospace, FontId::monospace(12.0));
    });
}
