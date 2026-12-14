use super::*;
use framecraft::editable_document::{self, PublishedDocument, SaveMode};

impl Framecraft {
    pub(super) fn open_document_now(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.session.pause();
        self.start_job(ctx, "Opening editable document…", move || {
            editable_document::open_versioned(&path)
                .map(|(doc, v)| Outcome::DocumentOpened(doc, path, v))
        });
    }

    pub(super) fn receive_document(
        &mut self,
        ctx: &egui::Context,
        doc: Document,
        path: PathBuf,
        version: editable_document::FileRevision,
    ) {
        self.install_document(ctx.clone(), doc, filename(&path));
        self.origin = Origin::Editable { path, version };
        self.notify("Editable document opened.", false);
    }

    pub(super) fn can_save_document(&self) -> bool {
        self.doc.is_some()
            && self.job.is_none()
            && self.origin.session_path().is_none()
            && self.picker.is_none()
    }

    pub(super) fn save_document(&mut self, ctx: &egui::Context, save_as: bool) {
        if !self.can_save_document() {
            return;
        }
        if !save_as {
            if let Origin::Editable { path, version } = &self.origin {
                self.save_document_to(ctx, path.clone(), SaveMode::Replace(*version));
                return;
            }
        }

        let name = self
            .origin
            .document_path()
            .map(PathBuf::as_path)
            .map_or_else(
                || {
                    format!(
                        "{}.{}",
                        self.quick_settings.filename_prefix,
                        editable_document::EXTENSION
                    )
                },
                filename,
            );
        let path = rfd::FileDialog::new()
            .set_title("Save Document · keeps pixels beneath crops and redactions")
            .set_directory(&self.quick_settings.destination)
            .set_file_name(&name)
            .add_filter("Framecraft documents", &[editable_document::EXTENSION])
            .save_file();
        let Some(path) = path else {
            self.continue_after_save = false;
            return;
        };
        let path = if is_document_path(&path) {
            path
        } else {
            let mut name = path.into_os_string();
            name.push(".framecraft");
            PathBuf::from(name)
        };
        self.save_document_to(ctx, path, SaveMode::New);
    }

    fn save_document_to(&mut self, ctx: &egui::Context, path: PathBuf, mode: SaveMode) {
        let Some(doc) = self.doc.clone() else { return };
        let revision = self.revision;
        self.start_job(ctx, "Saving editable document…", move || {
            editable_document::save(&doc, &path, mode)
                .map(|saved| Outcome::DocumentSaved(saved, revision))
        });
    }

    pub(super) fn receive_document_save(
        &mut self,
        ctx: &egui::Context,
        saved: PublishedDocument,
        revision: u64,
    ) {
        if revision != self.revision {
            self.continue_after_save = false;
            return;
        }
        let PublishedDocument {
            path,
            version,
            directory_sync_error,
        } = saved;
        self.name = filename(&path);
        let display = path.display().to_string();
        self.origin = Origin::Editable { path, version };
        if let Some(err) = directory_sync_error {
            self.invalidate_saved_state();
            self.continue_after_save = false;
            self.notify(
                format!("Document written to {display}, but folder sync failed: {err}. Check the file and save again."),
                true,
            );
            return;
        }
        self.notify(format!("Editable document saved to {display}."), false);
        self.finish_editor_save(ctx, revision);
    }
}

pub(super) fn is_document_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(editable_document::EXTENSION))
}

fn filename(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, thread};

    fn finish_job(app: &mut Framecraft, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.job.is_some() {
            app.poll(ctx);
            assert!(Instant::now() < deadline, "{}", app.status);
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn save_relaunch_and_edit_routes_restore_the_document_and_keep_png_export_separate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("first.framecraft");
        let ctx = egui::Context::default();
        let mut first = Framecraft::with_context(&ctx, true);
        first
            .doc
            .as_mut()
            .unwrap()
            .annotations
            .push(Annotation::Text {
                position: Point { x: 35.25, y: 45.0 },
                text: "Original label".into(),
                font_size: 17.0,
                colour: [255; 4],
                background: None,
            });
        first.doc.as_mut().unwrap().crop = Some(Rect {
            x: 10,
            y: 10,
            width: 100,
            height: 90,
        });
        first.changed();
        first.save_document_to(&ctx, path.clone(), SaveMode::New);
        finish_job(&mut first, &ctx);
        assert_eq!(first.origin.document_path(), Some(&path));
        assert_eq!(first.saved_revision, first.revision);
        let rendered = editor::render(first.doc.as_ref().unwrap()).unwrap();
        first.request(&ctx, Pending::Quit);
        assert!(first.closing);
        drop(first);

        let ctx = egui::Context::default();
        let mut second = Framecraft::with_context(&ctx, false);
        second.open_path(&ctx, path.clone());
        finish_job(&mut second, &ctx);
        assert_eq!(second.saved_revision, second.revision);
        assert!(second.history.undo.is_empty());
        let doc = second.doc.as_ref().unwrap();
        assert_eq!(editor::render(doc).unwrap(), rendered);
        let Annotation::Text { text, .. } = &mut second.doc.as_mut().unwrap().annotations[0] else {
            panic!("Editable text was not restored");
        };
        *text = "Revised label".into();
        second.changed();
        let export = dir.path().join("output.png");
        let revision = second.revision;
        let expected = editor::render(second.doc.as_ref().unwrap()).unwrap();
        second.start_job(&ctx, "Export fixture", move || {
            Snapshot::pixels(expected)?.save(&export)?;
            Ok(Outcome::Exported(export, revision))
        });
        finish_job(&mut second, &ctx);
        assert_ne!(second.saved_revision, second.revision);
        second.request(&ctx, Pending::CloseScreenshot);
        assert!(matches!(second.pending, Some(Pending::CloseScreenshot)));
        second.continue_after_save = true;
        second.save_document(&ctx, false);
        finish_job(&mut second, &ctx);
        assert!(second.doc.is_none());
        assert!(second.origin.document_path().is_none());
        assert!(matches!(
            &editable_document::open(&path).unwrap().annotations[0],
            Annotation::Text { text, .. } if text == "Revised label"
        ));
    }

    #[test]
    fn unconfirmed_replacement_cannot_reuse_the_previous_saved_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("first.framecraft");
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, false);
        app.load(ctx.clone(), image::RgbaImage::new(80, 60), "First".into());
        let saved =
            editable_document::save(app.doc.as_ref().unwrap(), &path, SaveMode::New).unwrap();
        let version = saved.version;
        app.receive_document_save(&ctx, saved, app.revision);
        app.tool = Tool::Arrow;
        app.commit(Point { x: 1., y: 2. }, Point { x: 12., y: 16. });
        let mut next =
            editable_document::save(app.doc.as_ref().unwrap(), &path, SaveMode::Replace(version))
                .unwrap();
        next.directory_sync_error = Some("injected".into());
        app.receive_document_save(&ctx, next, app.revision);
        assert!(app.error);
        app.undo(false);
        app.request(&ctx, Pending::CloseScreenshot);
        assert!(matches!(app.pending, Some(Pending::CloseScreenshot)));
        assert_eq!(editable_document::open(&path).unwrap().annotations.len(), 1);
    }

    #[test]
    fn invalid_open_preserves_current_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.framecraft");
        fs::write(&path, b"truncated").unwrap();
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        let revision = app.revision;
        app.open_path(&ctx, path.clone());
        finish_job(&mut app, &ctx);
        assert!(app.error);
        assert!(app.doc.is_some());
        assert_eq!(app.name, "Sample canvas");
        assert_eq!(app.revision, revision);
        assert_eq!(fs::read(&path).unwrap(), b"truncated");
    }
}
