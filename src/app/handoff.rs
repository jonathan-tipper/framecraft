use super::*;
use framecraft::{
    desktop::LastCaptureStatus,
    editable_document::{self, PublishedDocument},
};
use image::RgbaImage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Destination {
    Clipboard,
    File,
}

#[derive(Clone)]
enum Receipt {
    Copied,
    Saved(PathBuf),
    Failed(Destination, String),
    Combined(CombinedReceipt),
}

#[derive(Clone)]
struct CombinedReceipt {
    clipboard: Result<(), String>,
    document: Result<PublishedDocument, String>,
}

impl CombinedReceipt {
    fn status(&self) -> LastCaptureStatus {
        use LastCaptureStatus::*;
        match (&self.clipboard, &self.document) {
            (Ok(()), Ok(saved)) if saved.directory_sync_error.is_none() => CopiedAndSaved,
            (Ok(()), Ok(_)) => SaveUnconfirmed,
            (Ok(()), Err(_)) => SaveFailed,
            (Err(_), Ok(saved)) if saved.directory_sync_error.is_none() => CopyFailed,
            (Err(_), _) => CopyAndSaveFailed,
        }
    }

    fn message(&self) -> String {
        let clipboard = match &self.clipboard {
            Ok(()) => "Copied on this Mac.".into(),
            Err(error) => format!("Copy failed: {error}."),
        };
        let document = match &self.document {
            Ok(saved) => match &saved.directory_sync_error {
                None => format!("Editable document saved to {}.", saved.path.display()),
                Some(error) => format!(
                    "Editable document written to {}, but folder sync failed: {error}.",
                    saved.path.display()
                ),
            },
            Err(error) => format!("Save failed: {error}"),
        };
        format!("{clipboard} {document}")
    }
}

pub(super) struct LastCapture {
    pixels: Arc<RgbaImage>,
    placement: ThumbnailPlacement,
    receipt: Receipt,
}

impl LastCapture {
    pub(super) fn status(&self) -> LastCaptureStatus {
        match &self.receipt {
            Receipt::Copied => LastCaptureStatus::Copied,
            Receipt::Saved(_) => LastCaptureStatus::Saved,
            Receipt::Failed(Destination::Clipboard, _) => LastCaptureStatus::CopyFailed,
            Receipt::Failed(Destination::File, _) => LastCaptureStatus::SaveFailed,
            Receipt::Combined(receipt) => receipt.status(),
        }
    }
    pub(super) fn failed(&self) -> bool {
        self.status().status_item_title().is_some()
    }
}

/// Publish the selected outputs, or return a cancellation before publication
/// without disturbing the previous capture.
pub(super) fn finish_capture(
    placement: ThumbnailPlacement,
    pixels: Option<RgbaImage>,
    settings: &QuickCaptureSettings,
    cancelled: &dyn Fn() -> bool,
    copy: impl FnOnce(&RgbaImage, &dyn Fn() -> bool) -> Result<bool, String>,
) -> Outcome {
    let Some(pixels) = pixels.filter(|_| !cancelled()) else {
        return Outcome::Captured(None);
    };
    let destination = match settings.capture_action() {
        AfterCapture::Edit => return Outcome::Captured(Some(pixels)),
        AfterCapture::Save => {
            return match quick_capture::save_capture_cancellable(&pixels, settings, cancelled) {
                Ok(Some(path)) => Outcome::AutoSaved(pixels, Ok(path)),
                Ok(None) => Outcome::Captured(None),
                Err(error) => Outcome::AutoSaved(pixels, Err(error)),
            };
        }
        AfterCapture::CopyAndReturn => Destination::Clipboard,
        AfterCapture::SaveAndReturn => Destination::File,
        AfterCapture::CopyAndSaveEditable => {
            return publish_combined(Arc::new(pixels), placement, None, settings, cancelled, copy);
        }
    };
    publish(
        Arc::new(pixels),
        placement,
        destination,
        settings,
        cancelled,
        copy,
    )
}

fn publish(
    pixels: Arc<RgbaImage>,
    placement: ThumbnailPlacement,
    destination: Destination,
    settings: &QuickCaptureSettings,
    cancelled: &dyn Fn() -> bool,
    copy: impl FnOnce(&RgbaImage, &dyn Fn() -> bool) -> Result<bool, String>,
) -> Outcome {
    let receipt = match destination {
        Destination::Clipboard => match copy(&pixels, cancelled) {
            Ok(true) => Receipt::Copied,
            Ok(false) => return Outcome::Captured(None),
            Err(error) => Receipt::Failed(destination, error),
        },
        Destination::File => {
            match quick_capture::save_capture_cancellable(&pixels, settings, cancelled) {
                Ok(Some(path)) => Receipt::Saved(path),
                Ok(None) => return Outcome::Captured(None),
                Err(error) => Receipt::Failed(destination, error),
            }
        }
    };
    Outcome::Direct(LastCapture {
        pixels,
        placement,
        receipt,
    })
}

fn publish_combined(
    pixels: Arc<RgbaImage>,
    placement: ThumbnailPlacement,
    previous: Option<CombinedReceipt>,
    settings: &QuickCaptureSettings,
    cancelled: &dyn Fn() -> bool,
    copy: impl FnOnce(&RgbaImage, &dyn Fn() -> bool) -> Result<bool, String>,
) -> Outcome {
    if cancelled() {
        return Outcome::Captured(None);
    }
    let clipboard = if previous
        .as_ref()
        .is_some_and(|receipt| receipt.clipboard.is_ok())
    {
        Ok(())
    } else {
        match copy(&pixels, cancelled) {
            Ok(true) => Ok(()),
            Ok(false) => return Outcome::Captured(None),
            Err(error) => Err(error),
        }
    };

    // Publish the pasteboard item before starting file I/O. Once the output
    // phase begins, finish the independent document write and report each result.
    let document = match previous.map(|receipt| receipt.document) {
        Some(Ok(mut published)) => {
            if published.directory_sync_error.is_some() {
                published.retry_directory_sync();
            }
            Ok(published)
        }
        _ => quick_capture::save_editable_capture(&pixels, settings),
    };
    Outcome::Direct(LastCapture {
        pixels,
        placement,
        receipt: Receipt::Combined(CombinedReceipt {
            clipboard,
            document,
        }),
    })
}

pub(super) fn show_editor(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

impl Framecraft {
    pub(super) fn receive_direct_capture(&mut self, ctx: &egui::Context, capture: LastCapture) {
        let label = capture.status().label();
        let mut message = match &capture.receipt {
            Receipt::Copied => "Copied on this Mac. Paste into your app.".into(),
            Receipt::Saved(path) => format!("Saved {}", path.display()),
            Receipt::Failed(_, error) => format!("{label}: {error}. Choose Retry Last Output, or Edit Last Capture to save the image manually."),
            Receipt::Combined(receipt) => {
                let mut message = receipt.message();
                if capture.failed() {
                    message.push_str(" Choose Retry Last Output or Edit Last Capture.");
                }
                message
            }
        };
        if self.quick_settings.show_thumbnail {
            if let Err(error) = self
                .thumbnail
                .show(&capture.pixels, capture.placement, label, ctx)
            {
                message.push_str(&format!(
                    " Thumbnail unavailable: {error}. Edit Last Capture is in the menu bar."
                ));
            }
        }
        self.notify(message, capture.failed());
        self.last_capture = Some(capture);
    }

    pub(super) fn sync_last_capture_controls(&mut self) {
        let available = self.capture_available();
        if let Some(controls) = &mut self.desktop {
            controls.set_last_capture(
                self.last_capture.as_ref().map(LastCapture::status),
                available,
            );
        }
    }

    pub(super) fn edit_last_capture(&mut self, ctx: &egui::Context) {
        if self.capture_available() && self.last_capture.is_some() {
            self.thumbnail.hide();
            self.request(ctx, Pending::EditLastCapture);
        }
    }

    pub(super) fn open_last_capture(&mut self, ctx: &egui::Context) {
        let Some(last) = &self.last_capture else {
            return;
        };
        if let Receipt::Combined(CombinedReceipt {
            document: Ok(saved),
            ..
        }) = &last.receipt
        {
            let path = saved.path.clone();
            let pixels = last.pixels.clone();
            self.start_job(ctx, "Opening last editable capture…", move || {
                Ok(match editable_document::open_versioned(&path) {
                    Ok((doc, v)) => Outcome::DocumentOpened(doc, path, v),
                    Err(error) => Outcome::RecoveredLastCapture(pixels, error),
                })
            });
            show_editor(ctx);
            return;
        }
        let path = match &last.receipt {
            Receipt::Saved(path) => Some(path.as_path()),
            _ => None,
        };
        let name = path
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "New capture".into());
        let fresh = path.is_none();
        self.load(ctx.clone(), last.pixels.as_ref().clone(), name);
        self.fresh_capture = fresh;
        show_editor(ctx);
    }

    pub(super) fn clear_last_capture(&mut self) {
        if self.capture_available() && self.last_capture.take().is_some() {
            self.thumbnail.hide();
            self.sync_last_capture_controls();
            self.notify("Cleared the last capture from Framecraft memory.", false);
        }
    }

    pub(super) fn retry_last_output(&mut self, ctx: &egui::Context) {
        if !self.capture_available() {
            return;
        }
        let Some(last) = &self.last_capture else {
            return;
        };
        if !last.failed() {
            return;
        }
        let receipt = last.receipt.clone();
        let pixels = last.pixels.clone();
        let placement = last.placement;
        let settings = self.quick_settings.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.capture_cancel = Some(cancel.clone());
        self.thumbnail.hide();
        self.start_job(ctx, "Retrying the last output…", move || {
            let cancelled = || cancel.load(Ordering::Acquire);
            let copy = framecraft::native_handoff::copy_image_local;
            Ok(match receipt {
                Receipt::Failed(destination, _) => {
                    publish(pixels, placement, destination, &settings, &cancelled, copy)
                }
                Receipt::Combined(receipt) => publish_combined(
                    pixels,
                    placement,
                    Some(receipt),
                    &settings,
                    &cancelled,
                    copy,
                ),
                Receipt::Copied | Receipt::Saved(_) => unreachable!("retry requires a failure"),
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture_pixels(value: u8) -> RgbaImage {
        RgbaImage::from_fn(64, 32, |x, y| image::Rgba([x as u8, y as u8, value, 255]))
    }

    fn fixture(
        ctx: &egui::Context,
        destination: &std::path::Path,
        action: AfterCapture,
    ) -> Framecraft {
        let mut app = Framecraft::with_context(ctx, true);
        app.fresh_capture = true;
        app.quick_settings = QuickCaptureSettings {
            destination: destination.into(),
            setup_complete: true,
            after_capture: action,
            show_thumbnail: false,
            ..Default::default()
        };
        app
    }

    // Drive the normal worker result boundary in an egui frame, including the
    // native presentation commands an unsolicited editor activation would send.
    fn complete(ctx: &egui::Context, app: &mut Framecraft, outcome: Outcome) {
        let (tx, rx) = mpsc::channel();
        app.job = Some(Job { rx });
        tx.send(Ok(outcome)).unwrap();
        let output = ctx.run(Default::default(), |ctx| app.poll(ctx));
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(!commands.iter().any(|c| matches!(
            c,
            egui::ViewportCommand::Focus
                | egui::ViewportCommand::Minimized(false)
                | egui::ViewportCommand::Visible(true)
        )));
    }

    #[test]
    fn a_dirty_document_is_guarded_only_for_capture_modes_that_will_replace_it() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        for mode in [
            AfterCapture::Edit,
            AfterCapture::Save,
            AfterCapture::CopyAndReturn,
            AfterCapture::SaveAndReturn,
            AfterCapture::CopyAndSaveEditable,
        ] {
            let mut app = fixture(&ctx, root.path(), mode);
            // An injected permission result and no native window keep this
            // entry-point test independent of system permissions or live pixels.
            app.capture_with_permission(&ctx, CaptureMode::Area, || {
                capture::PermissionStatus::Granted
            });
            assert_eq!(
                matches!(app.pending, Some(Pending::Capture(CaptureMode::Area))),
                !mode.stays_in_source(),
                "{mode:?}"
            );
            assert!(app.fresh_capture);
            assert!(app.job.is_none());
        }
    }

    #[test]
    fn direct_copy_preserves_the_editor_and_only_the_latest_raw_selection_is_retained() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx, root.path(), AfterCapture::CopyAndReturn);
        let revision = app.revision;
        let name = app.name.clone();
        for i in [1, 2] {
            let pixels = capture_pixels(i);
            let out = finish_capture(
                ThumbnailPlacement::Unavailable,
                Some(pixels.clone()),
                &app.quick_settings,
                &|| false,
                |copied, _| {
                    assert_eq!(copied, &pixels);
                    Ok(true)
                },
            );
            complete(&ctx, &mut app, out);
            assert_eq!(*app.last_capture.as_ref().unwrap().pixels, pixels);
            assert!(app.status.contains("Copied"));
        }
        let fail_copy = |_: &RgbaImage, _: &dyn Fn() -> bool| -> Result<bool, String> {
            panic!("cancelled output published")
        };
        let cancelled = finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(capture_pixels(3)),
            &app.quick_settings,
            &|| true,
            fail_copy,
        );
        complete(&ctx, &mut app, cancelled);
        let escape = finish_capture(
            ThumbnailPlacement::Unavailable,
            None,
            &app.quick_settings,
            &|| false,
            fail_copy,
        );
        complete(&ctx, &mut app, escape);
        assert_eq!(
            *app.last_capture.as_ref().unwrap().pixels,
            capture_pixels(2)
        );
        assert!(app.fresh_capture);
        assert_eq!(app.revision, revision);
        assert_eq!(app.name, name);
        assert!(app.pending.is_none());
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
        app.edit_last_capture(&ctx);
        assert!(matches!(app.pending, Some(Pending::EditLastCapture)));
        assert_eq!(app.name, name);
        // Cancel the unsaved-document decision, then clear the RAM copy.
        app.pending = None;
        app.clear_last_capture();
        assert!(app.last_capture.is_none());
        assert_eq!(app.name, name);
        assert_eq!(app.revision, revision);
    }

    #[test]
    fn direct_save_is_exact_and_recovers_a_failed_publication_without_recapture() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = fixture(
            &ctx,
            &root.path().join("missing"),
            AfterCapture::SaveAndReturn,
        );
        let revision = app.revision;
        let pixels = capture_pixels(17);
        let done = finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(pixels.clone()),
            &app.quick_settings,
            &|| false,
            |_, _| panic!("save wrote the clipboard"),
        );
        complete(&ctx, &mut app, done);
        assert_eq!(
            app.last_capture
                .as_ref()
                .unwrap()
                .status()
                .status_item_title(),
            Some("Save failed")
        );
        assert!(app.error && app.status.contains("Save failed"));
        app.quick_settings.destination = root.path().into();
        app.retry_last_output(&ctx);
        assert!(app.job.is_some());
        app.capture_with_permission(&ctx, CaptureMode::Window, || {
            panic!("a second capture entered an in-flight retry")
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.job.is_some() {
            assert!(Instant::now() < deadline, "publishing fixture timed out");
            app.poll(&ctx);
            std::thread::sleep(Duration::from_millis(1));
        }
        let Receipt::Saved(path) = &app.last_capture.as_ref().unwrap().receipt else {
            panic!("expected saved file")
        };
        let path = path.clone();
        assert_eq!(
            app.last_capture
                .as_ref()
                .unwrap()
                .status()
                .status_item_title(),
            None
        );
        assert_eq!(image::open(&path).unwrap().to_rgba8(), pixels);
        assert_eq!(root.path().read_dir().unwrap().count(), 1);
        assert_eq!(app.revision, revision);
        assert!(app.fresh_capture);
        app.edit_last_capture(&ctx);
        let pending = app.pending.take().unwrap();
        app.execute(&ctx, pending);
        assert_eq!(app.doc.as_ref().unwrap().source, pixels);
        assert!(!app.fresh_capture);
        assert_eq!(app.name, path.file_name().unwrap().to_string_lossy());
        app.clear_last_capture();
        assert!(path.is_file());
    }

    #[test]
    fn direct_clipboard_failure_retains_recoverable_pixels_and_cancellation_keeps_the_previous_receipt(
    ) {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx, root.path(), AfterCapture::CopyAndReturn);
        let pixels = capture_pixels(22);
        let failed = finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(pixels.clone()),
            &app.quick_settings,
            &|| false,
            |_, _| Err("pasteboard busy".into()),
        );
        complete(&ctx, &mut app, failed);
        assert!(app.error && app.status.contains("pasteboard busy"));
        assert_eq!(
            app.last_capture
                .as_ref()
                .unwrap()
                .status()
                .status_item_title(),
            Some("Copy failed")
        );
        let cancelled_during_encoding = finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(capture_pixels(23)),
            &app.quick_settings,
            &|| false,
            |_, _| Ok(false),
        );
        complete(&ctx, &mut app, cancelled_during_encoding);
        assert!(app.last_capture.as_ref().unwrap().failed());
        app.edit_last_capture(&ctx);
        let pending = app.pending.take().unwrap();
        app.execute(&ctx, pending);
        assert_eq!(app.doc.as_ref().unwrap().source, pixels);
        assert!(app.fresh_capture);
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn a_new_capture_opened_in_the_editor_retires_obsolete_raw_output() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx, root.path(), AfterCapture::CopyAndReturn);
        let first = finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(capture_pixels(1)),
            &app.quick_settings,
            &|| false,
            |_, _| Ok(true),
        );
        complete(&ctx, &mut app, first);
        let (tx, rx) = mpsc::channel();
        app.job = Some(Job { rx });
        tx.send(Ok(Outcome::Captured(Some(capture_pixels(2)))))
            .unwrap();
        app.poll(&ctx);
        assert!(
            app.last_capture.is_none(),
            "Edit Last Capture must not point at an older raw image"
        );
        assert_eq!(app.doc.as_ref().unwrap().source, capture_pixels(2));
    }

    #[test]
    fn combined_mode_copies_before_writing_and_reopens_the_same_editable_file() {
        use framecraft::editable_document;

        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx, root.path(), AfterCapture::CopyAndSaveEditable);
        let revision = app.revision;
        let pixels = capture_pixels(41);
        let result = finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(pixels.clone()),
            &app.quick_settings,
            &|| false,
            |selected, _| {
                assert_eq!(selected, &pixels);
                assert_eq!(root.path().read_dir().unwrap().count(), 0);
                Ok(true)
            },
        );
        complete(&ctx, &mut app, result);
        assert_eq!(app.revision, revision);
        assert!(app.fresh_capture);
        assert_eq!(
            app.last_capture.as_ref().unwrap().status(),
            LastCaptureStatus::CopiedAndSaved
        );
        let path = root
            .path()
            .read_dir()
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(document_io::is_document_path(&path));
        assert_eq!(editable_document::open(&path).unwrap().source, pixels);

        app.edit_last_capture(&ctx);
        let pending = app.pending.take().unwrap();
        app.execute(&ctx, pending);
        let wait_until_opened = |app: &mut Framecraft| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.job.is_some() {
                app.poll(&ctx);
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        wait_until_opened(&mut app);
        assert_eq!(app.origin.document_path(), Some(&path));
        assert_eq!(app.doc.as_ref().unwrap().source, pixels);
        assert!(!app.fresh_capture);

        std::fs::remove_file(&path).unwrap();
        app.edit_last_capture(&ctx);
        wait_until_opened(&mut app);
        assert!(app.error && app.status.contains("retained original"));
        assert_eq!(app.doc.as_ref().unwrap().source, pixels);
        assert!(app.fresh_capture && app.origin.document_path().is_none());
    }

    #[test]
    fn combined_cancellation_preserves_the_previous_output() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx, root.path(), AfterCapture::CopyAndSaveEditable);
        let first = finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(capture_pixels(1)),
            &app.quick_settings,
            &|| false,
            |_, _| Ok(true),
        );
        complete(&ctx, &mut app, first);
        let cancelled = finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(capture_pixels(2)),
            &app.quick_settings,
            &|| false,
            |_, _| Ok(false),
        );
        complete(&ctx, &mut app, cancelled);
        assert_eq!(root.path().read_dir().unwrap().count(), 1);
        assert_eq!(
            app.last_capture.as_ref().unwrap().pixels.as_ref(),
            &capture_pixels(1)
        );

        let next = finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(capture_pixels(3)),
            &app.quick_settings,
            &|| false,
            |pixels, _| {
                assert_eq!(pixels, &capture_pixels(3));
                Ok(true)
            },
        );
        complete(&ctx, &mut app, next);
        assert_eq!(root.path().read_dir().unwrap().count(), 2);
        assert_eq!(
            app.last_capture.as_ref().unwrap().pixels.as_ref(),
            &capture_pixels(3)
        );
    }

    fn record(result: Outcome) -> LastCapture {
        let Outcome::Direct(capture) = result else {
            panic!("Expected a direct capture")
        };
        capture
    }

    fn retry_combined(
        capture: LastCapture,
        settings: &QuickCaptureSettings,
        copy: impl FnOnce(&RgbaImage, &dyn Fn() -> bool) -> Result<bool, String>,
    ) -> LastCapture {
        let Receipt::Combined(receipt) = capture.receipt else {
            panic!("Expected separate copy and save results");
        };
        record(publish_combined(
            capture.pixels,
            capture.placement,
            Some(receipt),
            settings,
            &|| false,
            copy,
        ))
    }

    #[test]
    fn combined_save_failure_retries_only_the_file() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let folder = root.path().join("missing");
        let app = fixture(&ctx, &folder, AfterCapture::CopyAndSaveEditable);
        let first = record(finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(capture_pixels(12)),
            &app.quick_settings,
            &|| false,
            |_, _| Ok(true),
        ));
        assert_eq!(first.status(), LastCaptureStatus::SaveFailed);
        std::fs::create_dir(&folder).unwrap();
        let saved = retry_combined(first, &app.quick_settings, |_, _| {
            panic!("An independent save retry would overwrite a newer clipboard item")
        });
        assert_eq!(saved.status(), LastCaptureStatus::CopiedAndSaved);
        assert_eq!(folder.read_dir().unwrap().count(), 1);
    }

    #[test]
    fn combined_copy_failure_retries_only_the_clipboard() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let app = fixture(&ctx, root.path(), AfterCapture::CopyAndSaveEditable);
        let first = record(finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(capture_pixels(55)),
            &app.quick_settings,
            &|| false,
            |_, _| Err("Pasteboard unavailable".into()),
        ));
        assert_eq!(first.status(), LastCaptureStatus::CopyFailed);
        let path = root
            .path()
            .read_dir()
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let bytes = std::fs::read(&path).unwrap();
        let saved = retry_combined(first, &app.quick_settings, |pixels, _| {
            assert_eq!(pixels, &capture_pixels(55));
            Ok(true)
        });
        assert_eq!(saved.status(), LastCaptureStatus::CopiedAndSaved);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(root.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn published_document_with_sync_warning_retries_the_same_path() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let app = fixture(&ctx, root.path(), AfterCapture::CopyAndSaveEditable);
        let mut first = record(finish_capture(
            ThumbnailPlacement::Unavailable,
            Some(capture_pixels(9)),
            &app.quick_settings,
            &|| false,
            |_, _| Ok(true),
        ));
        let Receipt::Combined(CombinedReceipt {
            document: Ok(saved),
            ..
        }) = &mut first.receipt
        else {
            panic!("The document should already be published")
        };
        let path = saved.path.clone();
        saved.directory_sync_error = Some("Injected directory sync failure".into());
        assert_eq!(first.status(), LastCaptureStatus::SaveUnconfirmed);
        let checked = retry_combined(first, &app.quick_settings, |_, _| {
            panic!("Sync retry touched the clipboard")
        });
        let Receipt::Combined(CombinedReceipt {
            document: Ok(saved),
            ..
        }) = &checked.receipt
        else {
            panic!("The published document should remain available")
        };
        assert_eq!(saved.path, path);
        assert_eq!(checked.status(), LastCaptureStatus::CopiedAndSaved);
        assert_eq!(root.path().read_dir().unwrap().count(), 1);
    }
}
