use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

pub(super) const BG: Color32 = Color32::from_rgb(23, 24, 29);
pub(super) const PAPER: Color32 = Color32::from_rgb(235, 237, 244);
pub(super) const MUTED: Color32 = Color32::from_rgb(159, 163, 177);
pub(super) const ACCENT: Color32 = Color32::from_rgb(255, 151, 95);
pub(super) const TINT: Color32 = Color32::from_rgba_premultiplied(31, 34, 42, 178);
pub(super) const RIM: Color32 = white(38);

// egui 0.31 composites the UI in gamma space.
pub(super) const fn white(alpha: u8) -> Color32 {
    Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha)
}
pub(super) const RADIUS: u8 = 5;
const SHADOW: egui::epaint::Shadow = egui::epaint::Shadow {
    offset: [0, 5],
    blur: 18,
    spread: 0,
    color: Color32::from_black_alpha(46),
};

pub(super) fn background(ctx: &egui::Context) {
    let rect = ctx.screen_rect();
    let mut mesh = egui::Mesh::default();
    for (point, color) in [
        (rect.left_top(), Color32::from_rgb(54, 49, 61)),
        (rect.right_top(), Color32::from_rgb(29, 43, 58)),
        (rect.left_bottom(), Color32::from_rgb(24, 34, 45)),
        (rect.right_bottom(), Color32::from_rgb(30, 27, 36)),
        (rect.center(), BG),
    ] {
        mesh.colored_vertex(point, color);
    }
    mesh.indices.extend([0, 1, 4, 1, 3, 4, 3, 2, 4, 2, 0, 4]);
    ctx.layer_painter(egui::LayerId::background()).add(mesh);
}

pub(super) fn glass() -> egui::Frame {
    egui::Frame::new()
        .fill(TINT)
        .stroke(Stroke::new(1.0_f32, RIM))
        .shadow(SHADOW)
        .corner_radius(RADIUS)
        .inner_margin(5)
}

pub(super) fn primary(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(BG).strong())
        .fill(ACCENT)
        .corner_radius(RADIUS)
        .stroke(Stroke::NONE)
}

pub(super) fn install(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut(|style| {
        style.spacing.button_padding = Vec2::new(7.0, 4.0);
        style.spacing.item_spacing = Vec2::new(5.0, 4.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.slider_rail_height = 3.0;
        style.spacing.window_margin = 7.into();
        style.spacing.menu_margin = 5.into();
        style.spacing.icon_width = 17.0;
        style.spacing.scroll = egui::style::ScrollStyle {
            bar_width: 6.0,
            floating_width: 4.0,
            handle_min_length: 24.0,
            bar_inner_margin: 2.0,
            dormant_background_opacity: 0.0,
            active_background_opacity: 0.0,
            interact_background_opacity: 0.0,
            dormant_handle_opacity: 0.34,
            active_handle_opacity: 0.48,
            interact_handle_opacity: 0.76,
            ..egui::style::ScrollStyle::floating()
        };
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(16.0));
        let visuals = &mut style.visuals;
        visuals.panel_fill = Color32::TRANSPARENT;
        visuals.window_fill = TINT;
        visuals.window_stroke = Stroke::new(1.0_f32, RIM);
        visuals.window_corner_radius = RADIUS.into();
        visuals.menu_corner_radius = RADIUS.into();
        visuals.window_shadow = SHADOW;
        visuals.popup_shadow = SHADOW;
        visuals.window_highlight_topmost = false;
        visuals.extreme_bg_color = Color32::from_black_alpha(74);
        visuals.faint_bg_color = Color32::from_black_alpha(38);
        visuals.hyperlink_color = ACCENT;
        visuals.selection.bg_fill = ACCENT.gamma_multiply(0.28);
        visuals.selection.stroke = Stroke::new(1.5_f32, ACCENT);
        visuals.slider_trailing_fill = true;
        let widgets = &mut visuals.widgets;
        for (w, fill, text) in [
            (
                &mut widgets.noninteractive,
                Color32::from_rgb(44, 48, 60),
                PAPER,
            ),
            (&mut widgets.inactive, white(15), PAPER),
            (&mut widgets.hovered, white(32), Color32::WHITE),
            (&mut widgets.active, ACCENT.gamma_multiply(0.22), PAPER),
            (&mut widgets.open, ACCENT.gamma_multiply(0.16), ACCENT),
        ] {
            w.corner_radius = RADIUS.into();
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0_f32, RIM);
            w.fg_stroke = Stroke::new(1.5_f32, text);
            w.expansion = 0.0;
        }
        widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT.gamma_multiply(0.65));
        widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    });
}

pub(super) fn slider(ui: &mut egui::Ui, slider: egui::Slider<'_>) -> egui::Response {
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        visuals.handle_shape = egui::style::HandleShape::Circle;
        visuals.selection.bg_fill = ACCENT;
        visuals.widgets.inactive.bg_fill = white(65);
        // egui shares the handle fill with the rail. Restyle just this widget's
        // circle, retaining its exact center, hit area, keyboard and value field.
        let layer = ui.layer_id();
        let first = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx());
        let response = ui.add(slider);
        let fill = if !ui.is_enabled() {
            ui.visuals().gray_out(ACCENT)
        } else if response.hovered() || response.has_focus() {
            Color32::from_rgb(255, 179, 135)
        } else {
            ACCENT
        };
        ui.ctx().graphics_mut(|g| {
            let list = g.entry(layer);
            for i in first.0..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(i), |shape| {
                    if let egui::Shape::Circle(handle) = &mut shape.shape {
                        handle.fill = fill;
                        handle.radius = 5.5;
                        handle.stroke = Stroke::NONE;
                    }
                });
            }
        });
        response
    })
    .inner
}

pub(super) fn dock(ui: &mut egui::Ui) -> egui_dock::Style {
    let mut dock = egui_dock::Style::from_egui(ui.style());
    // egui_dock draws its own tab overflow thumb, outside ScrollArea.
    let visuals = ui.visuals_mut();
    visuals.extreme_bg_color = Color32::TRANSPARENT;
    visuals.widgets.inactive.bg_fill = PAPER.gamma_multiply(0.34);
    visuals.widgets.hovered.bg_fill = PAPER.gamma_multiply(0.76);
    visuals.widgets.active.bg_fill = PAPER.gamma_multiply(0.84);
    dock.main_surface_border_stroke = Stroke::NONE;
    dock.tab_bar.height = 28.0;
    dock.tab_bar.corner_radius = RADIUS.into();
    dock.tab_bar.bg_fill = TINT;
    dock.tab_bar.hline_color = RIM;
    dock.tab.tab_body.bg_fill = Color32::TRANSPARENT;
    dock.tab.tab_body.stroke = Stroke::NONE;
    dock.tab.tab_body.inner_margin = egui::Margin::ZERO;
    dock.tab.hline_below_active_tab_name = true;
    dock.tab.inactive.bg_fill = Color32::TRANSPARENT;
    dock.tab.inactive.outline_color = Color32::TRANSPARENT;
    dock.tab.inactive.text_color = MUTED;
    dock.tab.hovered.bg_fill = white(22);
    dock.tab.active.bg_fill = white(16);
    dock.tab.focused.bg_fill = ACCENT.gamma_multiply(0.19);
    dock.tab.focused.text_color = ACCENT;
    dock.tab.focused.outline_color = ACCENT.gamma_multiply(0.38);
    dock.separator.width = 4.0;
    dock.separator.color_hovered = ACCENT.gamma_multiply(0.6);
    dock.separator.color_dragged = ACCENT;
    dock.overlay.selection_color = ACCENT.gamma_multiply(0.35);
    dock.overlay.button_color = Color32::from_rgb(44, 48, 60);
    dock.overlay.button_border_stroke = Stroke::new(1.0_f32, ACCENT);
    dock
}
