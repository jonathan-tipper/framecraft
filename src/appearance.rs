//! Interface colours only. Document style and annotation pixels are appearance independent.
use eframe::egui::{self, vec2, Color32, FontId, Stroke, TextStyle};

#[derive(Clone, Copy)]
pub struct Palette {
    pub window: Color32,
    pub panel: Color32,
    pub canvas: Color32,
    pub ink: Color32,
    pub secondary: Color32,
    pub action: Color32,
    pub on_action: Color32,
    pub selection: Color32,
    pub line: Color32,
    pub success: Color32,
    pub attention: Color32,
}

fn rgb(value: u32) -> Color32 {
    let [_, r, g, b] = value.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

fn colours(dark: bool) -> Palette {
    let pair = |light, night| rgb(if dark { night } else { light });
    Palette {
        window: pair(0xfcfcfd, 0x24262a),
        panel: pair(0xf5f6f8, 0x202226),
        canvas: pair(0xe6e9ed, 0x15171a),
        ink: pair(0x202631, 0xf3f5f9),
        secondary: pair(0x535e6b, 0xb9c1cf),
        action: pair(0x2455cb, 0xa5c2ff),
        on_action: pair(0xffffff, 0x122342),
        selection: pair(0xe0eaff, 0x273f6c),
        line: pair(0xd7dce3, 0x434952),
        success: pair(0x11644d, 0x74dab0),
        attention: pair(0x9c3d12, 0xffb18d),
    }
}
pub fn palette(ctx: &egui::Context) -> Palette {
    colours(ctx.style().visuals.dark_mode)
}
pub fn install(ctx: &egui::Context) {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let mut style = egui::Style::default();
        let v = &mut style.visuals;
        *v = match theme {
            egui::Theme::Light => egui::Visuals::light(),
            egui::Theme::Dark => egui::Visuals::dark(),
        };
        let p = colours(v.dark_mode);
        v.panel_fill = p.panel;
        v.window_fill = p.window;
        v.window_stroke = Stroke::new(1.0_f32, p.line);
        v.selection.bg_fill = p.selection;
        v.selection.stroke = Stroke::new(1.5_f32, p.action);
        v.hyperlink_color = p.action;
        v.error_fg_color = p.attention;
        v.warn_fg_color = p.attention;
        v.faint_bg_color = p.panel;
        v.extreme_bg_color = p.window;
        v.widgets.noninteractive.fg_stroke.color = p.ink;
        v.widgets.noninteractive.bg_stroke.color = p.line;
        for widget in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            widget.corner_radius = egui::CornerRadius::same(7);
            widget.fg_stroke.color = p.ink;
            widget.weak_bg_fill = p.selection;
            widget.bg_fill = p.selection;
            widget.bg_stroke = Stroke::new(1.0_f32, p.action);
            widget.expansion = 0.;
        }
        v.widgets.inactive.weak_bg_fill = p.window;
        v.widgets.inactive.bg_fill = p.window;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.line);
        style.spacing.item_spacing = vec2(8., 6.);
        style.spacing.button_padding = vec2(10., 6.);
        style.spacing.interact_size.y = 30.;
        style.animation_time = 0.;
        for (role, size) in [
            (TextStyle::Body, 13.),
            (TextStyle::Button, 13.),
            (TextStyle::Small, 12.),
            (TextStyle::Heading, 22.),
        ] {
            style.text_styles.insert(role, FontId::proportional(size));
        }
        ctx.set_style_of(theme, style);
    }
    ctx.set_theme(egui::ThemePreference::System);
}
pub fn primary(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let p = palette(ui.ctx());
    ui.add(
        egui::Button::new(egui::RichText::new(label).strong().color(p.on_action))
            .fill(p.action)
            .min_size(vec2(80., 32.)),
    )
}
