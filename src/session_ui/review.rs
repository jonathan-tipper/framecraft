//! Selection in the list changes focus only. Sharing requires an explicit version choice.
use super::*;
#[derive(Default)]
pub(super) struct Commands {
    pub(super) output: Option<Action>,
    pub(super) rename: Option<(usize, String)>,
    pub(super) variant: Option<(usize, CaptureVariant, bool)>,
    pub(super) reorder: Option<(usize, usize)>,
    pub(super) relink: Option<usize>,
}

impl SessionView {
    pub(super) fn review(&mut self, ui: &mut egui::Ui, busy: bool, changes: &mut Commands) {
        let ctx = ui.ctx().clone();
        let selected = self
            .captures
            .iter()
            .filter(|row| row.selected && row.shareable())
            .count();
        if self.captures.is_empty() {
            ui.label("Your saved screenshots will appear here. You can also open a previous session above.");
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{selected} in pack"));
                if ui
                    .add_enabled_ui(selected > 0 && !busy, |ui| {
                        crate::appearance::primary(ui, "Review share pack…")
                    })
                    .inner
                    .clicked()
                {
                    changes.output = Some(Action::ExportPack(
                        self.captures
                            .iter()
                            .filter_map(CaptureRow::pack_frame)
                            .collect(),
                    ));
                }
                if ui
                    .add_enabled(selected > 0, egui::Button::new("Clear selection"))
                    .clicked()
                {
                    for row in &mut self.captures {
                        row.selected = false;
                    }
                }
                if ui.button("Refresh saved edits").clicked() {
                    self.refresh_variants();
                }
            });
        }
        if !self.captures.is_empty() {
            let row_count = self.captures.len();
            let p = crate::appearance::palette(&ctx);
            let height = (ui.clip_rect().bottom() - ui.cursor().top() - 164.).clamp(172., 540.);
            let mut index = self
                .captures
                .iter()
                .position(|r| Some(r.capture.sequence) == self.focused)
                .unwrap_or(0);
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(226., height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("frame-list")
                                .max_height(height + 115.)
                                .show(ui, |ui| {
                                    ui.set_width(208.);
                                    let mut position = 0;
                                    for (i, row) in self.captures.iter().enumerate() {
                                        let included = row.selected && row.shareable();
                                        if included {
                                            position += 1;
                                        }
                                        let label = format!(
                                            "{:03}   {}",
                                            row.capture.sequence, row.capture.title
                                        );
                                        ui.push_id(row.capture.sequence, |ui| {
                                            if ui
                                                .add_sized(
                                                    [206., 32.],
                                                    egui::Button::new(&label)
                                                        .truncate()
                                                        .selected(i == index),
                                                )
                                                .on_hover_text(&label)
                                                .clicked()
                                            {
                                                index = i;
                                            }
                                            let version = match row.variant {
                                                CaptureVariant::Original => "Original".to_string(),
                                                CaptureVariant::Edited(n) => {
                                                    format!("Edit {}", n + 1)
                                                }
                                            };
                                            let caption = if row.error.is_some() {
                                                format!("{version} unavailable")
                                            } else if included {
                                                format!("{version}   ·   Pack {position}")
                                            } else if row.shareable() {
                                                version
                                            } else {
                                                format!("{version}   ·   Preview only")
                                            };
                                            ui.label(RichText::new(caption).small().color(
                                                if included { p.action } else { p.secondary },
                                            ));
                                        });
                                    }
                                });
                        },
                    );
                    let row = &mut self.captures[index];
                    self.focused = Some(row.capture.sequence);
                    ui.push_id(("frame-detail", row.capture.sequence), |ui| {
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                let include = ui.add_enabled(
                                    row.can_toggle_pack(selected),
                                    egui::Checkbox::new(&mut row.selected, "Include in pack"),
                                );
                                if !row.shareable() {
                                    include.on_disabled_hover_text("Choose a saved version first.");
                                } else if !include.enabled() {
                                    include.on_disabled_hover_text(format!(
                                        "A pack holds up to {} frames. Remove a frame to add another.",
                                        framecraft::output::MAX_PACK_FRAMES
                                    ));
                                }
                                ui.label(RichText::new(&row.capture.title).strong());
                            });
                            let (area, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), height),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(area, 8., p.canvas);
                            if let Some(texture) = &row.texture {
                                let display = self
                                    .detail
                                    .as_ref()
                                    .filter(|(seq, v, _)| {
                                        *seq == row.capture.sequence && v == &row.variant
                                    })
                                    .map_or(texture, |(_, _, texture)| texture);
                                let size = display.size_vec2();
                                let available = area.shrink(10.).size();
                                let fit = size * (available.x / size.x).min(available.y / size.y);
                                ui.painter().image(
                                    display.id(),
                                    egui::Rect::from_center_size(area.center(), fit),
                                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                                    egui::Color32::WHITE,
                                );
                            } else {
                                ui.painter().text(
                                    area.center(),
                                    egui::Align2::CENTER_CENTER,
                                    if busy {
                                        "Loading preview…"
                                    } else {
                                        "Preview unavailable"
                                    },
                                    egui::FontId::proportional(15.),
                                    p.secondary,
                                );
                                if ui.button("Load preview").clicked() {
                                    changes.variant = Some((index, row.variant.clone(), false));
                                }
                            }
                            row.controls(ui, index, row_count, changes);
                        });
                    });
                });
            });
        }
    }
}

impl CaptureRow {
    fn can_toggle_pack(&self, selected: usize) -> bool {
        self.shareable() && (self.selected || selected < framecraft::output::MAX_PACK_FRAMES)
    }

    fn controls(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        row_count: usize,
        changes: &mut Commands,
    ) {
        ui.horizontal_wrapped(|ui| {
            let current = if self.shareable() {
                match self.variant {
                    CaptureVariant::Original => "Original screenshot".into(),
                    CaptureVariant::Edited(i) => format!("Edited copy {}", i + 1),
                }
            } else {
                "Choose image to share".to_string()
            };
            egui::ComboBox::from_id_salt("variant")
                .width(166.)
                .selected_text(current)
                .show_ui(ui, |ui| {
                    let mut choose = |choice: CaptureVariant, label: String| {
                        if ui
                            .selectable_label(self.shareable() && self.variant == choice, label)
                            .clicked()
                        {
                            changes.variant = Some((index, choice, true));
                        }
                    };
                    choose(CaptureVariant::Original, "Original screenshot".into());
                    for info in &self.variants {
                        if let CaptureVariant::Edited(i) = info.variant {
                            choose(CaptureVariant::Edited(i), format!("Edited copy {}", i + 1));
                        }
                    }
                });
            if ui
                .add_enabled(self.shareable(), egui::Button::new("Edit image"))
                .clicked()
            {
                changes.output = Some(if self.variant == CaptureVariant::Original {
                    Action::Edit(self.handle.clone())
                } else {
                    Action::EditVariant(self.handle.clone(), self.variant.clone())
                });
            }
            if ui
                .add_enabled(self.shareable(), egui::Button::new("Copy image"))
                .clicked()
            {
                changes.output = Some(Action::Copy(self.handle.clone(), self.variant.clone()));
            }
            ui.menu_button("More", |ui| {
                if ui
                    .add_enabled(self.shareable(), egui::Button::new("Show in Finder"))
                    .clicked()
                {
                    changes.output =
                        Some(Action::Reveal(self.handle.clone(), self.variant.clone()));
                    ui.close_menu();
                }
                if ui
                    .add_enabled(self.shareable(), egui::Button::new("Drag a copy…"))
                    .clicked()
                {
                    changes.output = Some(Action::Drag(self.handle.clone(), self.variant.clone()));
                    ui.close_menu();
                }
            });
        });
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if self.can_relink() && ui.button("Import replacement original…").clicked() {
            changes.relink = Some(index);
        }
        if !self.shareable() {
            ui.label(
                RichText::new("Choose the original or an edited copy before sharing.").small(),
            );
        }
        egui::CollapsingHeader::new("Rename image").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.draft).desired_width(260.0));
                if ui.button("Save name").clicked() {
                    changes.rename = Some((index, self.draft.clone()));
                }
            });
        });
        if self.selected && self.shareable() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Pack caption");
                ui.add(egui::TextEdit::singleline(&mut self.caption).desired_width(185.));
                if ui
                    .add_enabled(index > 0, egui::Button::new("Move up"))
                    .clicked()
                {
                    changes.reorder = Some((index, index.saturating_sub(1)));
                }
                if ui
                    .add_enabled(index + 1 < row_count, egui::Button::new("Move down"))
                    .clicked()
                {
                    changes.reorder = Some((index, index + 1));
                }
            });
        }
    }
}

#[test]
fn review_focus_survives_reordering_and_actions_fit_at_minimum_size() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = SessionStore::create(dir.path(), "Review").unwrap();
    let pixels = image::RgbaImage::new(12, 8);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut view = SessionView::new();
    for index in 0..2 {
        let capture = store
            .save(&pixels, None, framecraft::session::Trigger::Manual)
            .unwrap();
        view.captures.push(CaptureRow {
            handle: store.handle(capture.clone()),
            capture,
            texture: Some(thumbnail(&ctx, &pixels, "sample")),
            draft: String::new(),
            selected: index == 0,
            variant: CaptureVariant::Original,
            approved: (index == 0).then_some(CaptureVariant::Original),
            variants: vec![],
            caption: String::new(),
            error: None,
        });
    }
    let first = view.captures[0].capture.sequence;
    // At capacity, already selected rows must still be removable.
    let limit = framecraft::output::MAX_PACK_FRAMES;
    assert!(view.captures[0].can_toggle_pack(limit));
    let other = &mut view.captures[1];
    other.approved = Some(CaptureVariant::Original);
    assert!(other.can_toggle_pack(limit - 1));
    assert!(!other.can_toggle_pack(limit));
    for _ in 0..2 {
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900., 620.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::TopBottomPanel::top("header")
                    .exact_height(54.)
                    .show(ctx, |_| {});
                assert!(view.show(ctx, true).is_none());
            },
        );
        assert_eq!(view.focused, Some(first));
        let tree = out.platform_output.accesskit_update.unwrap();
        for name in [
            "Include in pack",
            "Review share pack…",
            "Edit image",
            "Copy image",
            "Move down",
        ] {
            let bounds = tree
                .nodes
                .iter()
                .find(|(_, n)| n.label() == Some(name))
                .unwrap_or_else(|| panic!("Missing {name}"))
                .1
                .bounds()
                .unwrap();
            assert!(bounds.x1 <= 900. && bounds.y1 <= 620., "{name} {bounds:?}");
        }
        view.captures.swap(0, 1);
    }
}
