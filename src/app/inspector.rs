use super::*;

/// Keep selected stroke values separate from the next drawing tool.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct LineDraft {
    colour: [u8; 4],
    weight: f32,
    label: &'static str,
}
impl LineDraft {
    pub(super) fn read(mark: &Annotation) -> Option<Self> {
        let (colour, weight, label) = match mark {
            Annotation::Arrow { colour, width, .. } => (*colour, *width, "Selected arrow"),
            Annotation::Rectangle { colour, width, .. } => {
                (*colour, *width as f32, "Selected rectangle")
            }
            Annotation::Freehand { colour, width, .. } => (*colour, *width, "Selected drawing"),
            _ => return None,
        };
        Some(Self {
            colour,
            weight,
            label,
        })
    }
}
impl Framecraft {
    fn apply_line(&mut self, draft: LineDraft) {
        let Some(index) = self.selected else { return };
        let Some(mark) = self.doc.as_ref().and_then(|d| d.annotations.get(index)) else {
            return;
        };
        let Some(original) = LineDraft::read(mark) else {
            return;
        };
        if draft == original || draft.label != original.label {
            return;
        }
        self.checkpoint();
        match &mut self.doc.as_mut().unwrap().annotations[index] {
            Annotation::Arrow { colour, width, .. }
            | Annotation::Freehand { colour, width, .. } => {
                *colour = draft.colour;
                *width = draft.weight;
            }
            Annotation::Rectangle { colour, width, .. } => {
                *colour = draft.colour;
                *width = draft.weight.round() as u32;
            }
            _ => unreachable!(),
        }
        self.sync_selected();
        self.changed();
    }

    pub(super) fn toolrail(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("tools")
            .exact_width(132.)
            .resizable(false)
            .frame(egui::Frame::new().fill(palette(ctx).panel).inner_margin(8.))
            .show(ctx, |ui| {
                ui.add_enabled_ui(self.editor_mutation_allowed(), |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        section(ui, "Tools");
                        for (tool, label, icon) in [
                            (Tool::Select, "Select", Icon::Select),
                            (Tool::Highlight, "Highlight", Icon::Highlight),
                            (Tool::Pixelate, "Pixelate", Icon::Pixelate),
                            (Tool::Redact, "Redact", Icon::Redact),
                            (Tool::Arrow, "Arrow", Icon::Arrow),
                            (Tool::Box, "Rectangle", Icon::Rectangle),
                            (Tool::Pen, "Draw", Icon::Pen),
                            (Tool::Text, "Text", Icon::Text),
                            (Tool::Step, "Step", Icon::Step),
                            (Tool::Crop, "Crop", Icon::Crop),
                        ] {
                            if matches!(tool,Tool::Arrow|Tool::Highlight|Tool::Crop){ ui.separator(); }
                            if ui_icons::full_width(ui, label, icon, self.tool == tool).clicked() {
                                self.cancel_tool();
                                self.selected = None;
                                self.tool = tool;
                                self.inspector = tool != Tool::Select;
                                self.preview = false;
                                self.notify(
                                    match tool {
                                        Tool::Select => "Select a mark to adjust it.".into(),
                                        Tool::Text => "Click the image where the text should go, then type your label.".into(),
                                        Tool::Step => "Click the image to place a numbered step.".into(),
                                        _ => format!(
                                            "{label}: drag to draw. Escape cancels a held gesture."
                                        ),
                                    },
                                    false,
                                );
                            }
                        }
                        ui.separator();
                        ui.add_enabled_ui(!self.history.undo.is_empty(), |ui| {
                            if ui_icons::full_width(ui, "Undo", Icon::Undo, false).clicked() {
                                self.undo(false);
                            }
                        });
                        ui.add_enabled_ui(!self.history.redo.is_empty(), |ui| {
                            if ui_icons::full_width(ui, "Redo", Icon::Redo, false).clicked() {
                                self.undo(true);
                            }
                        });
                    });
                });
            });
    }
    pub(super) fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("properties")
            .exact_width(216.)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(palette(ctx).panel)
                    .inner_margin(12.),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().slider_width = 75.;
                ui.style_mut()
                    .text_styles
                    .insert(egui::TextStyle::Heading, egui::FontId::proportional(15.));
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                if !self.editor_mutation_allowed() {
                    ui.disable();
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.property_controls(ui);
                    self.annotation_controls(ui);
                    if self.tool != Tool::Select {
                        ui.separator();
                        if ui_icons::button(ui, "Cancel tool", Icon::Cancel, false).clicked() {
                            self.cancel_tool();
                        }
                        ui.label(
                            RichText::new(
                                "Escape cancels a held drag. Undo reverses a completed mark.",
                            )
                            .small()
                            .color(palette(ui.ctx()).secondary),
                        );
                    }
                    ui.add_space(16.0);
                    let mut changed = false;
                    let mut before = None;
                    egui::CollapsingHeader::new("Background & framing").show(ui, |ui| {
                        if self.style_before.is_none() {
                            before = self.doc.as_ref().map(Edits::read);
                        }
                        if let Some(doc) = self.doc.as_mut() {
                            ui.horizontal_wrapped(|ui| {
                                for theme in
                                    [Theme::Midnight, Theme::Lagoon, Theme::Paper, Theme::Sunset]
                                {
                                    if ui
                                        .selectable_label(doc.style.theme == theme, theme.label())
                                        .clicked()
                                    {
                                        changed |= doc.style.theme != theme;
                                        doc.style.theme = theme;
                                    }
                                }
                            });
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut doc.style.padding, 0..=180)
                                        .text("Padding"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut doc.style.radius, 0..=64)
                                        .text("Corners"),
                                )
                                .changed();
                            changed |= ui.checkbox(&mut doc.style.shadow, "Soft shadow").changed();
                            if ui
                                .button("Bare pixels")
                                .on_hover_text("No background, corners or shadow.")
                                .clicked()
                            {
                                changed |= doc.style.padding != 0
                                    || doc.style.radius != 0
                                    || doc.style.shadow;
                                doc.style.padding = 0;
                                doc.style.radius = 0;
                                doc.style.shadow = false;
                            }
                            if doc.crop.is_some() && ui.button("Reset crop").clicked() {
                                doc.crop = None;
                                changed = true;
                            }
                        } else {
                            ui.label(
                                RichText::new("Capture or open an image to set its style.")
                                    .color(palette(ui.ctx()).secondary),
                            );
                        }
                    });
                    if changed {
                        if self.style_before.is_none() {
                            self.style_before = before;
                        }
                        self.changed();
                    }
                    if !ctx.input(|i| i.pointer.any_down()) {
                        if let Some(before) = self.style_before.take() {
                            if self
                                .doc
                                .as_ref()
                                .is_some_and(|doc| Edits::read(doc) != before)
                            {
                                self.push_edit(before);
                            }
                        }
                    }
                    ui.add_space(24.0);
                    ui.separator();
                    ui.label(
                        RichText::new("Preview shows the final framing.")
                            .small()
                            .color(palette(ui.ctx()).secondary),
                    );
                });
            });
    }
    pub(super) fn property_controls(&mut self, ui: &mut egui::Ui) {
        let selected = self
            .selected
            .and_then(|i| self.doc.as_ref()?.annotations.get(i));
        if self.tool == Tool::Text || matches!(selected, Some(Annotation::Text { .. })) {
            return; // Text has its own labelled editor rather than unrelated mark controls.
        }
        let highlight = matches!(selected, Some(Annotation::Highlight { .. }))
            || (selected.is_none() && self.tool == Tool::Highlight);
        let pixelate = matches!(selected, Some(Annotation::Pixelate { .. }))
            || (selected.is_none() && self.tool == Tool::Pixelate);
        if let Some(original) = selected.and_then(LineDraft::read) {
            let mut draft = self.line_draft.unwrap_or(original);
            ui.heading(draft.label);
            ui.horizontal(|ui| {
                ui.label("Colour");
                ui.color_edit_button_srgba_unmultiplied(&mut draft.colour);
            });
            ui.add(
                egui::Slider::new(&mut draft.weight, 2.0..=16.0)
                    .clamping(egui::SliderClamping::Edits)
                    .text("Weight"),
            );
            if matches!(selected, Some(Annotation::Rectangle { .. })) {
                draft.weight = draft.weight.round();
            }
            self.line_draft = Some(draft);
            ui.add_enabled_ui(original != draft, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Apply").clicked() {
                        self.apply_line(draft);
                    }
                    if ui.button("Cancel").clicked() {
                        self.line_draft = Some(original);
                    }
                });
            });
            return;
        }
        if highlight {
            ui.heading(if self.selected.is_some() {
                "Selected highlight"
            } else {
                "Next highlight"
            });
            ui.label("Highlight colour");
            ui.horizontal_wrapped(|ui| {
                for (name, rgb) in [
                    ("Yellow", [255, 212, 71]),
                    ("Green", [135, 217, 137]),
                    ("Cyan", [112, 213, 228]),
                    ("Blue", [131, 169, 250]),
                    ("Pink", [239, 152, 190]),
                    ("Orange", [244, 174, 107]),
                ] {
                    let button =
                        egui::Button::new(RichText::new(name).color(Color32::from_rgb(26, 31, 40)))
                            .fill(Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
                            .selected(self.highlight_value() == rgb);
                    let response = ui.add(button);
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::Button,
                            ui.is_enabled(),
                            self.highlight_value() == rgb,
                            name,
                        )
                    });
                    if response.clicked() {
                        self.set_highlight_colour(rgb);
                    }
                }
            });
            let custom = ui.button("Custom colour…");
            if custom.clicked() {
                self.colour_return = Some(custom.id);
                self.begin_colour();
            }
            ui.label(
                RichText::new("Highlights stay translucent.")
                    .small()
                    .color(palette(ui.ctx()).secondary),
            );
        } else if pixelate {
            ui.heading(if self.selected.is_some() {
                "Selected pixelation"
            } else {
                "Next pixelation"
            });
            let mut value = self.block_value();
            let slider = ui.add(
                egui::Slider::new(&mut value, 2..=128)
                    .text("Block size")
                    .show_value(false),
            );
            if slider.changed() {
                self.preview_block(value);
            }
            if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                self.finish_block(true);
            }
            let id = ui.make_persistent_id("pixelation-number");
            if !ui.memory(|m| m.has_focus(id)) && self.property_block_before.is_none() {
                self.block_input = self.block_value().to_string();
            }
            let block_label = ui.label("Block size in original-image pixels");
            let input = ui
                .add(
                    egui::TextEdit::singleline(&mut self.block_input)
                        .id(id)
                        .desired_width(90.)
                        .char_limit(4),
                )
                .labelled_by(block_label.id);
            if input.gained_focus() {
                self.begin_block();
            }
            if input.changed() {
                if let Some(value) = self.parse_block_input() {
                    self.preview_block(value);
                }
            }
            let escape = (input.has_focus() || input.lost_focus())
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            let enter = (input.has_focus() || input.lost_focus())
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            if escape {
                self.finish_block(false);
                self.block_error = None;
                ui.memory_mut(|m| m.surrender_focus(id));
            } else if enter {
                if self.parse_block_input().is_some() {
                    self.finish_block(true);
                    ui.memory_mut(|m| m.surrender_focus(id));
                } else {
                    input.request_focus();
                }
            } else if input.lost_focus() {
                let valid = self.parse_block_input().is_some();
                self.finish_block(valid);
            }
            if let Some(error) = &self.block_error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.label("Original-image pixels. Larger blocks hide more detail.");
            ui.label(
                RichText::new("Use Redact for a solid cover. The original is retained.")
                    .small()
                    .color(palette(ui.ctx()).secondary),
            );
        } else if matches!(self.tool, Tool::Arrow | Tool::Box | Tool::Pen) {
            ui.heading(match self.tool {
                Tool::Arrow => "Next arrow",
                Tool::Box => "Next rectangle",
                _ => "Next drawing",
            });
            ui.horizontal(|ui| {
                ui.label("Colour");
                ui.color_edit_button_srgba(&mut self.colour);
            });
            ui.add(egui::Slider::new(&mut self.stroke, 2.0..=16.0).text("Weight"));
        } else if self.tool == Tool::Redact || matches!(selected, Some(Annotation::Redact { .. })) {
            ui.heading(if selected.is_some() {
                "Selected redaction"
            } else {
                "Next redaction"
            });
            ui.label(
                "Copy or export a PNG to share a solid cover. Editable files keep the original.",
            );
        } else if self.tool == Tool::Crop {
            ui.heading("Crop");
            ui.label("Drag to choose the area to keep. Check the result in Preview.");
        } else if self.tool == Tool::Select && selected.is_none() {
            ui.heading("Screenshot");
            ui.label("Select a mark to change its properties.");
        }
        if matches!(self.tool, Tool::Highlight | Tool::Pixelate | Tool::Redact)
            && ui
                .button("Add centred region")
                .on_hover_text(
                    "Keyboard alternative to drawing; use Select and arrow keys to move it.",
                )
                .clicked()
        {
            if let Some(d) = &self.doc {
                let w = d.source.width() as f32;
                let h = d.source.height() as f32;
                let count = self.doc.as_ref().unwrap().annotations.len();
                self.commit(
                    Point {
                        x: w * 0.3,
                        y: h * 0.4,
                    },
                    Point {
                        x: w * 0.7,
                        y: h * 0.6,
                    },
                );
                if self.doc.as_ref().unwrap().annotations.len() > count {
                    self.selected = Some(count);
                    self.tool = Tool::Select;
                } else {
                    self.notify("Choose a region at least 2 by 2 pixels.", false);
                }
            }
        }
    }
    pub(super) fn annotation_controls(&mut self, ui: &mut egui::Ui) {
        let selected_text = self.selected.is_some_and(|i| {
            matches!(
                self.doc.as_ref().and_then(|d| d.annotations.get(i)),
                Some(Annotation::Text { .. })
            )
        });
        let selected_step = self.selected.is_some_and(|i| {
            matches!(
                self.doc.as_ref().and_then(|d| d.annotations.get(i)),
                Some(Annotation::Step { .. })
            )
        });
        if selected_text {
            ui.heading("Text label");
            ui.label("Edit the wording, size and colour together.");
            if ui.button("Edit text…").clicked() {
                self.begin_text_edit();
            }
            ui.label("You can also double-click a label on the image.");
        } else if self.tool == Tool::Text {
            ui.heading("Add text");
            ui.label("Click where the label should go, then type your text.");
            if ui.button("Add text at centre…").clicked() {
                if let Some(doc) = &self.doc {
                    self.place_annotation(Point {
                        x: doc.source.width() as f32 * 0.5,
                        y: doc.source.height() as f32 * 0.5,
                    });
                }
            }
        }
        if self.tool == Tool::Step || selected_step {
            ui.heading(if selected_step {
                "Selected step"
            } else {
                "Next step"
            });
            ui.add(egui::Slider::new(&mut self.text_size, editor::TEXT_SIZE_RANGE).text("Size"));
            ui.add(
                egui::DragValue::new(&mut self.step_number)
                    .range(1..=9999)
                    .prefix("Step "),
            );
            ui.horizontal(|ui| {
                ui.label("Step colour");
                ui.color_edit_button_srgba(&mut self.colour);
            });
            if selected_step && ui.button("Apply step changes").clicked() {
                self.checkpoint();
                if let Some(Annotation::Step {
                    number,
                    radius,
                    colour,
                    ..
                }) = self
                    .selected
                    .and_then(|i| self.doc.as_mut()?.annotations.get_mut(i))
                {
                    *number = self.step_number;
                    *radius = self.text_size.max(8.0);
                    *colour = self.colour.to_srgba_unmultiplied();
                }
                self.changed();
            }
        }
        let names = self
            .doc
            .as_ref()
            .map(|d| {
                d.annotations
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        format!(
                            "{}: {}",
                            i + 1,
                            match a {
                                Annotation::Text { .. } => "Text",
                                Annotation::Step { .. } => "Step",
                                Annotation::Arrow { .. } => "Arrow",
                                Annotation::Rectangle { .. } => "Rectangle",
                                Annotation::Highlight { .. } => "Highlight",
                                Annotation::Freehand { .. } => "Drawing",
                                Annotation::Redact { .. } => "Redaction",
                                Annotation::Pixelate { .. } => "Pixelation",
                            }
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !names.is_empty() {
            let mark_label = ui.label("Select mark");
            let mark_combo = egui::ComboBox::from_id_salt("selected-annotation")
                .width(ui.available_width() - 8.0)
                .selected_text(
                    self.selected
                        .and_then(|i| names.get(i))
                        .map_or("None", String::as_str),
                )
                .show_ui(ui, |ui| {
                    for (i, name) in names.iter().enumerate() {
                        if ui
                            .selectable_value(&mut self.selected, Some(i), name)
                            .changed()
                        {
                            self.tool = Tool::Select;
                            self.sync_selected();
                        }
                    }
                })
                .response
                .labelled_by(mark_label.id);
            mark_combo.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::ComboBox,
                    ui.is_enabled(),
                    "Select mark",
                )
            });
            if self.selected.is_none() {
                return;
            }
            if ui.button("Delete selected mark").clicked() {
                self.delete_selected();
            }
            egui::Grid::new("nudge-mark").num_columns(2).show(ui, |ui| {
                for (index, (name, delta)) in [
                    ("Left", Point { x: -1.0, y: 0.0 }),
                    ("Right", Point { x: 1.0, y: 0.0 }),
                    ("Up", Point { x: 0.0, y: -1.0 }),
                    ("Down", Point { x: 0.0, y: 1.0 }),
                ]
                .into_iter()
                .enumerate()
                {
                    if ui
                        .add_sized([86.0, 30.0], egui::Button::new(name))
                        .clicked()
                    {
                        self.move_selected(delta);
                    }
                    if index % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        }
    }
}

#[test]
fn changing_a_selected_line_is_one_edit_and_keeps_tool_defaults() {
    let ctx = egui::Context::default();
    let mut app = Framecraft::with_context(&ctx, true);
    app.tool = Tool::Arrow;
    app.commit(Point { x: 6., y: 9. }, Point { x: 124., y: 80. });
    app.selected = Some(0);
    app.sync_selected();
    let original = app.line_draft.unwrap();
    let draft = LineDraft {
        weight: 11.,
        colour: [42, 60, 100, 255],
        ..original
    };
    app.apply_line(draft);
    app.apply_line(draft);
    assert_eq!(app.history.undo.len(), 2);
    assert_eq!(app.stroke, original.weight);
    assert_eq!(app.colour.to_srgba_unmultiplied(), original.colour);
    app.undo(false);
    assert!(LineDraft::read(&app.doc.as_ref().unwrap().annotations[0]) == Some(original));
}
