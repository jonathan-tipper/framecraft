use super::*;
impl Framecraft {
    pub(super) fn confirm_close(&mut self, ctx: &egui::Context) {
        egui::Window::new("Save changes before closing?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(480.)
            .show(ctx, |ui| {
                let session = self.origin.session_path().is_some();
                let editable = self.origin.document_path().is_some();
                ui.label(RichText::new(&self.name).strong());
                ui.label(if session {
                    "Save a new PNG in this session. The original stays in its folder."
                } else {
                    "Editable documents keep original pixels beneath crops and redactions."
                });
                if self.error {
                    ui.colored_label(ui.visuals().error_fg_color, &self.status);
                }
                ui.separator();
                ui.add_enabled_ui(self.job.is_none(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Cancel").clicked() {
                            self.pending = None;
                            self.continue_after_save = false;
                        }
                        if ui.button("Discard changes").clicked() {
                            self.continue_after_save = false;
                            if let Some(action) = self.pending.take() {
                                self.execute(ctx, action);
                            }
                            return;
                        }
                        if editable && ui.button("Save Document As…").clicked() {
                            self.continue_after_save = true;
                            self.save_document(ctx, true);
                        }
                        if !editable
                            && !session
                            && ui
                                .add_enabled(self.handoff_ready(), egui::Button::new("Export PNG…"))
                                .clicked()
                        {
                            self.continue_after_save = true;
                            self.export(ctx, false);
                        }
                        let label = if session {
                            "Save Edited Copy"
                        } else if editable {
                            "Save"
                        } else {
                            "Save Document…"
                        };
                        if ui
                            .add_enabled_ui(
                                if session {
                                    self.handoff_ready()
                                } else {
                                    self.can_save_document()
                                },
                                |ui| appearance::primary(ui, label),
                            )
                            .inner
                            .clicked()
                        {
                            self.continue_after_save = true;
                            if session {
                                self.save_edited_copy(ctx);
                            } else {
                                self.save_document(ctx, false);
                            }
                        }
                    });
                });
            });
    }
    fn access_banner(&mut self, ui: &mut egui::Ui) {
        if self.screen_access_open {
            ui.separator();
            ui.heading("Screen Access");
            ui.label(capture::permission_guidance(self.screen_access_status));
            ui.add_enabled_ui(self.capture_available(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Request Access").clicked() {
                        self.screen_access_status = capture::request_permission();
                    }
                    if ui.button("Open System Settings").clicked() {
                        if let Err(error) = capture::open_permission_settings() {
                            self.notify(error, true);
                        }
                    }
                    if ui.button("Check Again").clicked() {
                        self.screen_access_status = capture::permission_status();
                    }
                    if ui.button("Close").clicked() {
                        self.screen_access_open = false;
                    }
                });
            });
            ui.label("After allowing access, quit and reopen Framecraft if macOS requests it. Capture starts only when you explicitly retry.");
            ui.collapsing("Which copy is running?", |ui| {
                        ui.label(concat!("Framecraft ", env!("CARGO_PKG_VERSION")));
                        if let Ok(path) = std::env::current_exe() { ui.label(path.display().to_string()); }
                        ui.label("Use the copy in Applications. A Terminal or IDE launch can have a different permission identity. Updates to an ad-hoc-signed beta may require renewed approval.");
                    });
        }
    }
    fn document_commands(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.origin.document_path().is_some()
            && ui
                .button("Save Document As…")
                .on_hover_text("Keeps original pixels, including areas cropped or redacted.")
                .clicked()
        {
            ui.close_menu();
            self.save_document(ctx, true);
        }
        if ui
            .add_enabled(self.ocr_job.is_none(), egui::Button::new("Copy Text…"))
            .clicked()
        {
            ui.close_menu();
            self.recognise(ctx);
        }
        if ui
            .add_enabled(self.handoff_ready(), egui::Button::new("Drag Image File…"))
            .clicked()
        {
            ui.close_menu();
            let doc = self.doc.clone().unwrap();
            let revision = self.revision;
            self.start_job(ctx, "Preparing image file…", move || {
                prepare_drag(
                    Snapshot::current(&doc)?,
                    Some(revision),
                    "Current edits".into(),
                )
            });
        }
        if let Some(path) = self.origin.session_path().cloned() {
            if ui
                .button("Reveal Saved Image in Finder")
                .on_hover_text("Shows the saved file; unsaved edits are not included.")
                .clicked()
            {
                ui.close_menu();
                self.reveal(ctx, &path);
            }
        }
    }

    fn more(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, editing: bool) {
        ui.menu_button("More", |ui| {
            if editing {
                if ui.button("Open…").clicked() {
                    ui.close_menu();
                    self.open(ctx);
                }
                self.document_commands(ui, ctx);
                ui.separator();
                if ui.button("Sessions").clicked() {
                    ui.close_menu();
                    self.page = Page::Session;
                }
                if ui
                    .add_enabled(
                        self.capture_available(),
                        egui::Button::new("Capture settings…"),
                    )
                    .clicked()
                {
                    ui.close_menu();
                    self.open_setup();
                }
            }
            if ui_icons::button(ui, "Session & app shortcuts…", Icon::Keyboard, false).clicked() {
                ui.close_menu();
                self.open_settings();
            }
            ui.add_enabled_ui(self.capture_available(), |ui| {
                if ui.button("Screen Access…").clicked() {
                    self.screen_access_open = true;
                    self.screen_access_status = capture::permission_status();
                    ui.close_menu();
                }
                if editing {
                    ui.separator();
                    for (label, mode) in [
                        ("Capture Area…", CaptureMode::Area),
                        ("Capture Window…", CaptureMode::Window),
                        ("Capture Screen", CaptureMode::Screen),
                    ] {
                        if ui.button(label).clicked() {
                            ui.close_menu();
                            self.capture(ctx, mode);
                        }
                    }
                }
                if self.last_capture.is_some() {
                    ui.separator();
                    if ui.button("Edit Last Capture…").clicked() {
                        ui.close_menu();
                        self.edit_last_capture(ctx);
                    }
                    if self
                        .last_capture
                        .as_ref()
                        .is_some_and(handoff::LastCapture::failed)
                        && ui.button("Retry Last Output").clicked()
                    {
                        ui.close_menu();
                        self.retry_last_output(ctx);
                    }
                    if ui.button("Clear Last Capture").clicked() {
                        ui.close_menu();
                        self.clear_last_capture();
                    }
                }
            });
        });
    }

    pub(super) fn header(&mut self, ctx: &egui::Context) {
        let p = palette(ctx);
        egui::TopBottomPanel::top("header")
            .frame(
                egui::Frame::new()
                    .fill(p.window)
                    .inner_margin(egui::Margin::symmetric(12, 10)),
            )
            .show(ctx, |ui| {
                ui.add_enabled_ui(self.editor_mutation_allowed(), |ui| {
                    ui.horizontal(|ui| {
                        ui.set_height(34.);
                        if self.page == Page::Editor && self.doc.is_some() {
                            self.editor_bar(ui, ctx);
                        } else {
                            ui.label(RichText::new("Framecraft").strong().size(17.));
                            ui.add_space(14.);
                            ui.selectable_value(
                                &mut self.page,
                                Page::Editor,
                                if self.doc.is_some() {
                                    "Editor"
                                } else {
                                    "Capture"
                                },
                            );
                            ui.selectable_value(&mut self.page, Page::Session, "Sessions");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    self.more(ui, ctx, false);
                                    if icon_enabled(
                                        ui,
                                        self.capture_available(),
                                        "Settings",
                                        Icon::Settings,
                                    )
                                    .clicked()
                                    {
                                        self.open_setup();
                                    }
                                    if ui_icons::button(ui, "Open…", Icon::Folder, false)
                                        .on_hover_text("Open a PNG, JPEG or Framecraft document")
                                        .clicked()
                                    {
                                        self.open(ctx);
                                    }
                                },
                            );
                        }
                    });
                });
                self.access_banner(ui);
                if self.session.active() && self.page == Page::Editor {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Stop the active session before taking another screenshot.");
                        if ui
                            .add_enabled(
                                self.editor_mutation_allowed(),
                                egui::Button::new("Sessions"),
                            )
                            .clicked()
                        {
                            self.page = Page::Session;
                        }
                    });
                }
            });
    }

    fn editor_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = palette(ctx);
        let editing_session = self.origin.session_path().is_some();
        let ready = self.handoff_ready();
        let save = if editing_session {
            "Save Edited Copy"
        } else if self.origin.document_path().is_some() {
            "Save"
        } else {
            "Save Document…"
        };
        let compact = ui.available_width() < 960.;
        ui.spacing_mut().item_spacing.x = if compact { 5. } else { 8. };
        if ui_icons::button(ui, "Close", Icon::Close, false)
            .on_hover_text("Close screenshot")
            .clicked()
        {
            self.request(ctx, Pending::CloseScreenshot);
            return;
        }
        let width = (ui.available_width() - if compact { 610. } else { 665. }).clamp(95., 300.);
        ui.allocate_ui_with_layout(
            egui::vec2(width, 34.),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 1.;
                ui.add(egui::Label::new(RichText::new(&self.name).strong()).truncate())
                    .on_hover_text(&self.name);
                let dirty = self.fresh_capture || self.saved_revision != self.revision;
                let hint = if dirty {
                    "Unsaved edits"
                } else if editing_session {
                    "Session image"
                } else if self.origin.document_path().is_some() {
                    "Editable document"
                } else {
                    "Image"
                };
                ui.label(RichText::new(hint).small().color(if dirty {
                    p.attention
                } else {
                    p.secondary
                }));
            },
        );
        ui.selectable_value(&mut self.preview, false, "Edit");
        ui.selectable_value(&mut self.preview, true, "Preview");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            self.more(ui, ctx, true);
            if ui
                .add_enabled_ui(ready, |ui| ui_icons::primary(ui, "Copy", Icon::Copy, None))
                .inner
                .on_hover_text("Copy the flattened image")
                .clicked()
            {
                self.export(ctx, true);
            }
            if ui
                .add_enabled(ready, egui::Button::new("Export PNG…"))
                .clicked()
            {
                self.export(ctx, false);
            }
            if ui
                .add_enabled_ui(!editing_session || ready, |ui| {
                    ui_icons::button(ui, save, Icon::Save, false)
                })
                .inner
                .on_hover_text(if editing_session {
                    "Create a new PNG in this session"
                } else {
                    "Keeps original pixels beneath crops and redactions"
                })
                .clicked()
            {
                if editing_session {
                    self.save_edited_copy(ctx);
                } else {
                    self.save_document(ctx, false);
                }
            }
            ui.separator();
            if ui.toggle_value(&mut self.inspector, "Inspector").changed()
                && !self.inspector
                && self.property_block_before.is_some()
            {
                let valid = self.parse_block_input().is_some();
                self.finish_block(valid);
            }
        });
    }

    pub(super) fn empty(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = palette(ctx);
        let mode = self.quick_settings.capture_action();
        let (description, detail) = match mode {
            AfterCapture::Edit => (
                "Open the editor",
                "Review the screenshot before copying or saving.",
            ),
            AfterCapture::Save => (
                "Save PNG and open the editor",
                "Keep a PNG before making edits.",
            ),
            AfterCapture::CopyAndReturn => (
                "Copy and return",
                "Paste directly into the app you were using.",
            ),
            AfterCapture::SaveAndReturn => (
                "Save PNG and return",
                "Save a PNG without opening the editor.",
            ),
            AfterCapture::CopyAndSaveEditable => (
                "Copy and save editable document",
                "Editable files retain original pixels beneath crops and redactions.",
            ),
        };
        let top = ((ui.available_height() - 360.) * 0.32).max(8.);
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(top);
            ui.vertical_centered(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(620., 0.),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.label(RichText::new("Take a screenshot").strong().size(24.));
                        ui.add_space(10.);
                        ui.add_enabled_ui(self.capture_available(), |ui| {
                            ui.horizontal(|ui| {
                                let label =
                                    if self.quick_shortcut_state == QuickShortcutState::Active {
                                        format!(
                                            "Capture Area…    {}",
                                            self.quick_settings.shortcut_symbols()
                                        )
                                    } else {
                                        "Capture Area…".into()
                                    };
                                if ui_icons::primary(ui, &label, Icon::Capture, Some(244.))
                                    .on_hover_text(
                                        self.quick_shortcut_state
                                            .description(&self.quick_settings.shortcut_label()),
                                    )
                                    .clicked()
                                {
                                    self.capture(ctx, CaptureMode::Area);
                                }
                                for (label, icon, mode) in [
                                    ("Window…", Icon::Window, CaptureMode::Window),
                                    ("Screen", Icon::Screen, CaptureMode::Screen),
                                ] {
                                    if ui_icons::sized_button(ui, label, icon, false, Some(180.))
                                        .clicked()
                                    {
                                        self.capture(ctx, mode);
                                    }
                                }
                            });
                        });
                        ui.add_space(14.);
                        egui::Frame::new()
                            .fill(p.panel)
                            .corner_radius(12.)
                            .inner_margin(18.)
                            .show(ui, |ui| {
                                ui.set_width(584.);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("After capture").color(p.secondary));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add_enabled(
                                                    self.capture_available(),
                                                    egui::Button::new("Change…"),
                                                )
                                                .clicked()
                                            {
                                                self.open_setup();
                                            }
                                        },
                                    );
                                });
                                ui.label(RichText::new(description).strong().size(16.));
                                ui.label(RichText::new(detail).color(p.secondary));
                                if mode.saves_file() {
                                    ui.separator();
                                    ui.label(self.quick_settings.destination.display().to_string());
                                }
                            });
                        if self.quick_shortcut_state == QuickShortcutState::Unavailable {
                            ui.colored_label(
                                p.attention,
                                "Shortcut unavailable. Choose a different shortcut in Settings.",
                            );
                        }
                        if let Some(last) = self.last_capture.as_ref() {
                            let status = last.status();
                            let failed = last.failed();
                            ui.add_space(8.);
                            ui.add_enabled_ui(self.capture_available(), |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("Last capture");
                                    ui.colored_label(
                                        if failed { p.attention } else { p.success },
                                        status.label(),
                                    );
                                    if ui.button("Edit last capture").clicked() {
                                        self.edit_last_capture(ctx);
                                    }
                                    if failed {
                                        use framecraft::desktop::LastCaptureStatus::*;
                                        let label = match status {
                                            CopyFailed => "Retry copy",
                                            SaveFailed => "Retry save",
                                            SaveUnconfirmed => "Check file",
                                            _ => "Retry output",
                                        };
                                        if ui.button(label).clicked() {
                                            self.retry_last_output(ctx);
                                        }
                                        if matches!(status, SaveFailed | CopyAndSaveFailed)
                                            && ui.button("Choose folder…").clicked()
                                        {
                                            self.open_setup();
                                            if let Some(draft) = &mut self.setup {
                                                draft.show_files();
                                            }
                                        }
                                    }
                                });
                            });
                        }
                        ui.add_space(14.);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("Drop a PNG, JPEG or .framecraft file here, or")
                                    .color(p.secondary),
                            );
                            if ui.link("try a sample image").clicked() {
                                self.load(ctx.clone(), editor::demo_image(), "Sample image".into());
                            }
                        });
                    },
                );
            });
        });
    }
}
