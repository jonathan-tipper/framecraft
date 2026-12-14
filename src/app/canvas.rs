use super::*;
impl Framecraft {
    pub(super) fn canvas(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(if self.doc.is_none() {
                        palette(ctx).window
                    } else {
                        palette(ctx).canvas
                    })
                    .inner_margin(14.0),
            )
            .show(ctx, |ui| {
                if !self.editor_mutation_allowed() {
                    ui.disable();
                }
                if self.doc.is_none() {
                    self.empty(ui, ctx);
                    return;
                }
                let texture = if self.preview {
                    self.preview_texture.as_ref()
                } else {
                    self.flat_texture.as_ref().or_else(|| {
                        self.doc
                            .as_ref()
                            .filter(|d| d.annotations.is_empty())
                            .and(self.source_texture.as_ref())
                    })
                };
                let available = (ui.available_size() - Vec2::new(0.0, 28.0)).max(Vec2::splat(1.));
                let size = texture
                    .map(|texture| texture.size_vec2())
                    .unwrap_or_else(|| {
                        let doc = self.doc.as_ref().unwrap();
                        Vec2::new(doc.source.width() as f32, doc.source.height() as f32)
                    });
                let scale = (available.x / size.x).min(available.y / size.y).max(0.01);
                let displayed = size * scale;
                let (space, _) = ui.allocate_exact_size(available, Sense::hover());
                let rect = egui::Rect::from_center_size(space.center(), displayed);
                let response = ui.interact(rect, ui.id().with("canvas"), Sense::click_and_drag());
                if let Some(texture) = texture {
                    ui.painter().image(
                        texture.id(),
                        rect,
                        egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    ui.painter().rect_filled(rect, 0.0, palette(ctx).panel);
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Updating image preview…",
                        egui::FontId::proportional(16.0),
                        palette(ctx).secondary,
                    );
                }
                if !self.preview {
                    self.paint_selection(ui, rect);
                    let doc = self.doc.as_ref().unwrap();
                    let w = doc.source.width();
                    let h = doc.source.height();
                    let point = |pos: Pos2| source_point(pos, rect, w, h);
                    if response.clicked() {
                        if let Some(pos) = response.interact_pointer_pos() {
                            let p = point(pos);
                            match self.tool {
                                Tool::Select => {
                                    self.selected = editor::hit_test(
                                        &self.doc.as_ref().unwrap().annotations,
                                        p,
                                        6.0 / scale,
                                    );
                                    self.sync_selected();
                                    if self.selected.is_some() {
                                        self.inspector = true;
                                    }
                                    if response.double_clicked() {
                                        self.begin_text_edit();
                                    }
                                }
                                Tool::Text | Tool::Step => self.place_annotation(p),
                                _ => {}
                            }
                        }
                    }
                    if response.drag_started() {
                        self.drag = ctx.input(|i| i.pointer.press_origin()).map(point);
                        self.freehand.clear();
                        if let Some(p) = self.drag {
                            if self.tool == Tool::Select {
                                self.selected = editor::hit_test(
                                    &self.doc.as_ref().unwrap().annotations,
                                    p,
                                    6.0 / scale,
                                );
                                self.sync_selected();
                                self.moving = self
                                    .selected
                                    .and_then(|i| self.doc.as_ref()?.annotations.get(i).cloned());
                                if self.moving.is_some() {
                                    self.begin_move();
                                }
                            } else {
                                self.freehand.push(p);
                            }
                        }
                    }
                    if let (Some(start), Some(pos)) = (self.drag, response.interact_pointer_pos()) {
                        let end = point(pos);
                        if self.tool == Tool::Select {
                            if let (Some(mut mark), Some(index)) =
                                (self.moving.clone(), self.selected)
                            {
                                if editor::translate_annotation(
                                    &mut mark,
                                    Point {
                                        x: end.x - start.x,
                                        y: end.y - start.y,
                                    },
                                    w,
                                    h,
                                )
                                .is_ok()
                                {
                                    self.doc.as_mut().unwrap().annotations[index] = mark;
                                    self.changed();
                                }
                            }
                        } else if self.tool != Tool::Text && self.tool != Tool::Step {
                            if self.tool == Tool::Pen
                                && self.freehand.len() < 10_000
                                && self
                                    .freehand
                                    .last()
                                    .is_none_or(|p| (p.x - end.x).hypot(p.y - end.y) > 1.0)
                            {
                                self.freehand.push(end);
                            }
                            self.paint_draft(ui, rect, start, end);
                            if response.drag_stopped() {
                                if self.tool == Tool::Pen {
                                    self.commit_pen();
                                } else if (start.x - end.x).abs() + (start.y - end.y).abs() > 3.0 {
                                    self.commit(start, end);
                                }
                            }
                        }
                        if response.drag_stopped() {
                            self.drag = None;
                            if self.moving.is_some() {
                                self.finish_move();
                                self.inspector = true;
                            }
                        }
                    }
                    if !ctx.input(|i| i.pointer.any_down()) {
                        self.drag = None;
                        self.freehand.clear();
                    }
                }
                ui.add_space(4.);
                let hint = if self.preview {
                    "Preview · Copy and Export PNG use these flattened pixels."
                } else if self.origin.session_path().is_some() {
                    "Save Edited Copy keeps the original in your session."
                } else {
                    "Editable documents keep the original pixels, even under crops and redactions."
                };
                ui.label(RichText::new(hint).small().color(palette(ctx).secondary));
            });
    }
    pub(super) fn commit(&mut self, from: Point, to: Point) {
        if (self.tool == Tool::Pixelate
            && ((from.x - to.x).abs() < 2.0 || (from.y - to.y).abs() < 2.0))
            || self.tool == Tool::Select
            || (self.tool != Tool::Arrow
                && ((from.x - to.x).abs() < 1.0 || (from.y - to.y).abs() < 1.0))
        {
            return;
        }
        self.checkpoint();
        let doc = self.doc.as_mut().unwrap();
        let colour = self.colour.to_srgba_unmultiplied();
        let rect = pixel_rect(from, to);
        match self.tool {
            Tool::Arrow => doc.annotations.push(Annotation::Arrow {
                from,
                to,
                colour,
                width: self.stroke,
            }),
            Tool::Box => doc.annotations.push(Annotation::Rectangle {
                rect,
                colour,
                width: self.stroke.round() as u32,
            }),
            Tool::Redact => doc.annotations.push(Annotation::Redact { rect }),
            Tool::Crop => doc.crop = Some(rect),
            Tool::Pixelate => doc.annotations.push(Annotation::Pixelate {
                rect,
                block_size: self.pixelate_block,
            }),
            Tool::Highlight => doc.annotations.push(Annotation::Highlight {
                rect,
                colour: [
                    self.highlight_colour[0],
                    self.highlight_colour[1],
                    self.highlight_colour[2],
                    80,
                ],
            }),
            Tool::Select | Tool::Pen | Tool::Text | Tool::Step => {}
        }
        self.changed();
    }
    pub(super) fn commit_pen(&mut self) {
        if self.freehand.is_empty() {
            return;
        }
        self.checkpoint();
        if let Some(d) = self.doc.as_mut() {
            d.annotations.push(Annotation::Freehand {
                points: std::mem::take(&mut self.freehand),
                colour: self.colour.to_srgba_unmultiplied(),
                width: self.stroke,
            });
        }
        self.changed();
    }
    fn paint_selection(&self, ui: &egui::Ui, canvas: egui::Rect) {
        let doc = self.doc.as_ref().unwrap();
        if let Some(a) = self.selected.and_then(|i| doc.annotations.get(i)) {
            if let Some((min, max)) = editor::annotation_bounds(a) {
                ui.painter().rect_stroke(
                    egui::Rect::from_min_max(self.map(canvas, min), self.map(canvas, max)),
                    0.0,
                    Stroke::new(2.0_f32, ACCENT),
                    egui::StrokeKind::Outside,
                );
            }
        }
        for mark in &doc.annotations {
            if matches!(mark, Annotation::Redact { .. }) {
                self.paint_annotation(ui, canvas, mark);
            }
        }
        if let Some(crop) = doc.crop {
            ui.painter().rect_stroke(
                self.map_rect(canvas, crop),
                0.0,
                Stroke::new(2.0_f32, Color32::WHITE),
                egui::StrokeKind::Inside,
            );
        }
    }
    fn map(&self, canvas: egui::Rect, p: Point) -> Pos2 {
        let d = self.doc.as_ref().unwrap();
        Pos2::new(
            canvas.left() + p.x / d.source.width() as f32 * canvas.width(),
            canvas.top() + p.y / d.source.height() as f32 * canvas.height(),
        )
    }
    fn map_rect(&self, canvas: egui::Rect, r: Rect) -> egui::Rect {
        egui::Rect::from_min_max(
            self.map(
                canvas,
                Point {
                    x: r.x as f32,
                    y: r.y as f32,
                },
            ),
            self.map(
                canvas,
                Point {
                    x: (r.x + r.width) as f32,
                    y: (r.y + r.height) as f32,
                },
            ),
        )
    }
    fn paint_annotation(&self, ui: &egui::Ui, canvas: egui::Rect, a: &Annotation) {
        let p = ui.painter_at(canvas);
        let scale = canvas.width() / self.doc.as_ref().unwrap().source.width() as f32;
        match a {
            Annotation::Text { .. } | Annotation::Step { .. } | Annotation::Pixelate { .. } => {} // Composited by the shared raster renderer.
            Annotation::Highlight { rect, colour } => {
                p.rect_filled(
                    self.map_rect(canvas, *rect),
                    0.0,
                    Color32::from_rgba_unmultiplied(colour[0], colour[1], colour[2], colour[3]),
                );
            }
            Annotation::Freehand {
                points,
                colour,
                width,
            } => {
                let stroke = Stroke::new(
                    (*width * scale).max(1.0),
                    Color32::from_rgba_unmultiplied(colour[0], colour[1], colour[2], colour[3]),
                );
                if points.len() == 1 {
                    p.circle_filled(
                        self.map(canvas, points[0]),
                        stroke.width / 2.0,
                        stroke.color,
                    );
                } else {
                    p.add(egui::Shape::line(
                        points.iter().map(|pt| self.map(canvas, *pt)).collect(),
                        stroke,
                    ));
                }
            }
            Annotation::Arrow {
                from,
                to,
                colour,
                width,
            } => {
                let from = self.map(canvas, *from);
                let to = self.map(canvas, *to);
                p.arrow(
                    from,
                    to - from,
                    Stroke::new(
                        (width * scale).max(1.0),
                        Color32::from_rgba_unmultiplied(colour[0], colour[1], colour[2], colour[3]),
                    ),
                );
            }
            Annotation::Rectangle {
                rect,
                colour,
                width,
            } => {
                p.rect_stroke(
                    self.map_rect(canvas, *rect),
                    0.0,
                    Stroke::new(
                        (*width as f32 * scale).max(1.0),
                        Color32::from_rgba_unmultiplied(colour[0], colour[1], colour[2], colour[3]),
                    ),
                    egui::StrokeKind::Inside,
                );
            }
            Annotation::Redact { rect } => {
                p.rect_filled(
                    self.map_rect(canvas, *rect),
                    0.0,
                    Color32::from_rgb(20, 24, 30),
                );
            }
        }
    }
    fn paint_draft(&self, ui: &egui::Ui, canvas: egui::Rect, from: Point, to: Point) {
        let annotation = match self.tool {
            Tool::Pen => Annotation::Freehand {
                points: self.freehand.clone(),
                colour: self.colour.to_srgba_unmultiplied(),
                width: self.stroke,
            },
            Tool::Highlight => {
                let c = self.highlight_colour;
                Annotation::Highlight {
                    rect: pixel_rect(from, to),
                    colour: [c[0], c[1], c[2], 80],
                }
            }
            Tool::Arrow => Annotation::Arrow {
                from,
                to,
                colour: self.colour.to_srgba_unmultiplied(),
                width: self.stroke,
            },
            Tool::Redact => Annotation::Redact {
                rect: pixel_rect(from, to),
            },
            _ => Annotation::Rectangle {
                rect: pixel_rect(from, to),
                colour: self.colour.to_srgba_unmultiplied(),
                width: self.stroke as u32,
            },
        };
        self.paint_annotation(ui, canvas, &annotation);
        // Even a live annotation preview cannot reveal an existing redaction.
        for a in &self.doc.as_ref().unwrap().annotations {
            if matches!(a, Annotation::Redact { .. }) {
                self.paint_annotation(ui, canvas, a);
            }
        }
    }
}

impl Framecraft {}
