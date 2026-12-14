//! The display used to choose a region is never an editor document.
use super::*;

pub(super) struct Picker {
    display: u32,
    texture: egui::TextureHandle,
    size: (u32, u32),
    pub(super) selection: Option<Rect>,
    anchor: Option<Point>,
    error: Option<String>,
}

impl Picker {
    pub(super) fn new(ctx: &egui::Context, display: u32, pixels: &image::RgbaImage) -> Self {
        Self {
            display,
            texture: texture(ctx, "region-only", pixels),
            size: pixels.dimensions(),
            selection: None,
            anchor: None,
            error: None,
        }
    }

    fn target(&self) -> capture::CaptureTarget {
        let (width, height) = self.size;
        capture::CaptureTarget {
            display: self.display,
            source_width: width,
            source_height: height,
            region: self.selection.unwrap_or(Rect {
                x: 0,
                y: 0,
                width,
                height,
            }),
        }
    }

    fn paint(&mut self, ui: &mut egui::Ui) {
        let (w, h) = self.size;
        let size = egui::vec2(w as f32, h as f32);
        let available = ui.available_size();
        let scale = (available.x / size.x).min(available.y / size.y);
        let canvas =
            egui::Rect::from_center_size(ui.available_rect_before_wrap().center(), size * scale);
        let response = ui
            .interact(canvas, ui.id().with("region"), Sense::drag())
            .on_hover_cursor(egui::CursorIcon::Crosshair);
        let paint = ui.painter();
        paint.image(
            self.texture.id(),
            canvas,
            egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
            Color32::WHITE,
        );
        if response.drag_started() {
            self.anchor = ui
                .input(|i| i.pointer.press_origin())
                .map(|p| source_point(p, canvas, w, h));
        }
        if let (Some(start), Some(pos)) = (self.anchor, response.interact_pointer_pos()) {
            let end = source_point(pos, canvas, w, h);
            if (start.x - end.x).abs() >= 1. && (start.y - end.y).abs() >= 1. {
                self.selection = Some(pixel_rect(start, end));
            }
        }
        if response.drag_stopped() {
            self.anchor = None;
        }
        if let Some(r) = self.selection {
            let frame = egui::Rect::from_min_size(
                canvas.min + egui::vec2(r.x as f32, r.y as f32) * scale,
                egui::vec2(r.width as f32, r.height as f32) * scale,
            );
            for part in [
                canvas.with_max_y(frame.top()),
                canvas.with_min_y(frame.bottom()),
                egui::Rect::from_min_max(
                    egui::pos2(canvas.left(), frame.top()),
                    frame.left_bottom(),
                ),
                egui::Rect::from_min_max(
                    frame.right_top(),
                    egui::pos2(canvas.right(), frame.bottom()),
                ),
            ] {
                paint.rect_filled(part, 0., Color32::from_black_alpha(132));
            }
            paint.rect_stroke(frame, 0., (2., Color32::WHITE), egui::StrokeKind::Outside);
        }
    }
}
impl Framecraft {
    pub(super) fn dismiss_picker(&mut self) {
        self.picker = None;
        self.source_epoch = self.source_epoch.wrapping_add(1);
        self.page = Page::Session;
    }
    pub(super) fn confirm_picker(&mut self) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        match self.session.set_target(picker.target()) {
            Ok(()) => self.dismiss_picker(),
            Err(error) => picker.error = Some(error),
        }
    }
    pub(super) fn show_picker(&mut self, ctx: &egui::Context) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut confirm = false;
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading(format!("Display {}", picker.display));
                ui.label("Drag around the area to collect.");
                if let Some(rect) = picker.selection {
                    ui.label(format!("{} × {} px", rect.width, rect.height));
                    if ui.button("Reset").clicked() {
                        picker.selection = None;
                    }
                }
                cancel |= ui.button("Cancel").clicked();
                confirm = ui
                    .button(if picker.selection.is_some() {
                        "Use this area"
                    } else {
                        "Use full display"
                    })
                    .clicked();
            });
            if let Some(error) = &picker.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.separator();
            picker.paint(ui);
        });
        if cancel {
            self.dismiss_picker()
        } else if confirm {
            self.confirm_picker()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_does_not_create_a_saveable_document_or_disable_future_capture() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, false);
        for confirm in [true, false] {
            app.picker = Some(Picker::new(&ctx, 1, &image::RgbaImage::new(600, 400)));
            assert!(!app.capture_available());
            if confirm {
                app.confirm_picker()
            } else {
                app.request(&ctx, Pending::CloseScreenshot)
            }
            assert!(app.capture_available() && app.picker.is_none() && app.doc.is_none());
            assert!(!app.can_save_document());
            assert_eq!(app.session.target.unwrap().region.width, 600);
        }
    }
}
