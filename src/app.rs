mod canvas;
mod commands;
mod document_io;
mod inspector;
use crate::appearance::{self, palette};
mod handoff;
mod history;
use history::{Edits, History, Origin};
mod region_picker;

use crate::session_ui::{Action as SessionAction, ReviewFrame, SessionView};
use crate::setup_ui::{SetupAction, SetupDraft};
use crate::ui_icons::{self, Icon};
use eframe::egui::{self, Color32, Pos2, RichText, Sense, Stroke, Vec2};
use framecraft::desktop::{DesktopAction, DesktopControls, QuickShortcutState};
use framecraft::native_handoff::{
    CaptureThumbnail, CaptureWindowGuard, EditorWindow, ThumbnailAction, ThumbnailPlacement,
};
use framecraft::quick_capture::{self, AfterCapture, QuickCaptureSettings};
use framecraft::{
    capture::{self, CaptureMode},
    editor::{self, Annotation, Document, Point, Rect, Style, Theme},
};
use framecraft::{
    library::CaptureVariant,
    output::{self, PackFrame, Snapshot},
    session::CaptureHandle,
    settings::ShortcutSettings,
};
use std::{
    borrow::Cow,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

const ACCENT: Color32 = Color32::from_rgb(39, 90, 223);
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Select,
    Arrow,
    Box,
    Redact,
    Crop,
    Highlight,
    Pixelate,
    Pen,
    Text,
    Step,
}
#[derive(Clone, Copy, PartialEq)]
enum Page {
    Session,
    Editor,
}
enum Outcome {
    Loaded(image::RgbaImage, String),
    DocumentOpened(
        Document,
        PathBuf,
        framecraft::editable_document::FileRevision,
    ),
    DocumentSaved(framecraft::editable_document::PublishedDocument, u64),
    Captured(Option<image::RgbaImage>),
    AutoSaved(image::RgbaImage, Result<PathBuf, String>),
    Direct(handoff::LastCapture),
    RecoveredLastCapture(Arc<image::RgbaImage>, String),
    Exported(PathBuf, u64),
    DragReady(output::DragFile, Option<u64>, image::RgbaImage, String),
    Revealed,
    PackPrepared(Arc<Vec<PackFrame>>, Vec<PathBuf>),
    PackExported(PathBuf),
    Copied(arboard::Clipboard),
    RegionSource(image::RgbaImage, u32, u64),
    SessionLoaded(image::RgbaImage, PathBuf, CaptureHandle),
}
type RenderResult = Result<(image::RgbaImage, image::RgbaImage), String>;
type RenderJob = (u64, mpsc::Receiver<RenderResult>);

struct Job {
    rx: mpsc::Receiver<Result<Outcome, String>>,
}

enum Pending {
    Open(PathBuf),
    OpenDocument(PathBuf),
    Capture(CaptureMode),

    Session(CaptureHandle, CaptureVariant),
    Quit,
    CloseScreenshot,
    EditLastCapture,
}
struct OcrJob {
    revision: u64,
    cancelled: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<String, String>>,
}
struct PackDraft {
    frames: Arc<Vec<PackFrame>>,
    roots: Vec<PathBuf>,
    title: String,
    name: String,
    previews: Vec<egui::TextureHandle>,
}

struct TextDraft {
    index: Option<usize>,
    position: Point,
    text: String,
    size: f32,
    colour: Color32,
    background: Option<[u8; 4]>,
    focus: bool,
}
impl TextDraft {
    fn validation_error(&self) -> Option<&'static str> {
        if self.text.trim().is_empty() {
            Some("Type some text before adding the label.")
        } else if self.text.chars().count() > editor::MAX_TEXT_CHARS {
            Some("Keep the label to 2,048 characters or fewer.")
        } else if self.text.split('\n').count() > editor::MAX_TEXT_LINES {
            Some("Keep the label to 32 lines or fewer.")
        } else if self.text.chars().any(|c| c.is_control() && c != '\n') {
            Some("Remove tabs and other control characters. Line breaks are supported.")
        } else if !self.size.is_finite() || !editor::TEXT_SIZE_RANGE.contains(&self.size) {
            Some("Choose a text size from 8 to 256 pixels.")
        } else {
            None
        }
    }
}

pub struct Framecraft {
    page: Page,
    session: SessionView,
    picker: Option<region_picker::Picker>,
    source_epoch: u64,
    origin: Origin,
    selected: Option<usize>,
    moving: Option<Annotation>,
    text_draft: Option<TextDraft>,
    text_size: f32,
    step_number: u32,
    flat_texture: Option<egui::TextureHandle>,
    fresh_capture: bool,
    highlight_colour: [u8; 3],
    pixelate_block: u32,
    block_input: String,
    block_error: Option<String>,
    colour_dialog: Option<([u8; 3], [u8; 3])>,
    colour_before: Option<Edits>,
    colour_was_saved: bool,
    colour_return: Option<egui::Id>,
    property_before: Option<Edits>,
    property_block_before: Option<u32>,
    property_was_saved: bool,
    gesture_before: Option<Edits>,
    gesture_was_saved: bool,
    capture_cancel: Option<Arc<AtomicBool>>,
    editor_window: Option<EditorWindow>,
    capture_window_guard: Option<CaptureWindowGuard>,
    last_capture: Option<handoff::LastCapture>,
    thumbnail: CaptureThumbnail,
    screen_access_open: bool,
    screen_access_status: capture::PermissionStatus,
    saved_revision: u64,
    rendered_revision: Option<u64>,
    pending: Option<Pending>,
    continue_after_save: bool,
    allow_close: bool,
    closing: bool,
    shortcuts_registered: bool,
    ocr_job: Option<OcrJob>,
    ocr_text: Option<(u64, String)>,
    pack: Option<PackDraft>,
    pack_cancel: Option<Arc<AtomicBool>>,
    pack_progress: Option<mpsc::Receiver<usize>>,
    drag_files: Vec<output::DragFile>,
    drag_ready: Option<usize>,
    drag_preview: Option<egui::TextureHandle>,
    drag_label: String,
    desktop: Option<DesktopControls>,
    desktop_attempted: bool,
    shortcuts_settings: ShortcutSettings,
    quick_settings: QuickCaptureSettings,
    quick_shortcut_state: QuickShortcutState,
    offer_shortcut_try: bool,
    setup: Option<SetupDraft>,
    settings_open: bool,
    settings_error: Option<String>,
    shortcut_draft: Option<ShortcutSettings>,
    freehand: Vec<Point>,
    doc: Option<Document>,
    name: String,
    source_texture: Option<egui::TextureHandle>,
    preview_texture: Option<egui::TextureHandle>,
    tool: Tool,
    inspector: bool,
    preview: bool,
    drag: Option<Point>,
    colour: Color32,
    stroke: f32,
    line_draft: Option<inspector::LineDraft>,
    history: History,
    style_before: Option<Edits>,
    status_page: Page,
    status: String,
    error: bool,
    job: Option<Job>,
    revision: u64,
    dirty: Option<Instant>,
    render_job: Option<RenderJob>,
    clipboard: Option<arboard::Clipboard>,
}

impl Framecraft {
    pub fn new(cc: &eframe::CreationContext<'_>, demo: bool) -> Self {
        let mut app = Self::with_context(&cc.egui_ctx, demo);
        if cfg!(target_os = "macos") {
            match EditorWindow::from_handle(cc) {
                Ok(window) => app.editor_window = Some(window),
                Err(error) => app.notify(error, true),
            }
        }
        match QuickCaptureSettings::path()
            .and_then(|path| QuickCaptureSettings::load_with_review(&path, &app.shortcuts_settings))
        {
            Ok((settings, warning)) => {
                if let Some(warning) = warning {
                    app.setup = Some(SetupDraft::review_shortcut(settings.clone(), warning));
                }
                app.quick_settings = settings;
            }
            Err(error) => {
                app.notify(&error, true);
                app.setup = Some(SetupDraft::new(app.quick_settings.clone()));
                app.setup.as_mut().unwrap().error = Some(error);
            }
        }
        if !demo && !app.quick_settings.setup_complete && app.setup.is_none() {
            app.setup = Some(SetupDraft::new(app.quick_settings.clone()));
        }
        app
    }

    fn with_context(ctx: &egui::Context, demo: bool) -> Self {
        install_mac_font(ctx);
        appearance::install(ctx);
        let mut app = Self {
            page: Page::Editor,
            session: SessionView::new(),
            picker: None,
            source_epoch: 0,
            origin: Origin::Standalone,
            selected: None,
            moving: None,
            text_draft: None,
            text_size: 28.0,
            step_number: 1,
            flat_texture: None,
            fresh_capture: false,
            highlight_colour: [255, 212, 71],
            pixelate_block: 12,
            block_input: "12".into(),
            block_error: None,
            colour_dialog: None,
            colour_before: None,
            colour_was_saved: false,
            colour_return: None,
            property_before: None,
            property_block_before: None,
            property_was_saved: false,
            gesture_before: None,
            gesture_was_saved: false,
            capture_cancel: None,
            editor_window: None,
            capture_window_guard: None,
            last_capture: None,
            thumbnail: CaptureThumbnail::default(),
            screen_access_open: false,
            screen_access_status: capture::PermissionStatus::Unknown,
            saved_revision: 0,
            rendered_revision: None,
            pending: None,
            continue_after_save: false,
            allow_close: false,
            closing: false,
            shortcuts_registered: false,
            ocr_job: None,
            ocr_text: None,
            pack: None,
            pack_cancel: None,
            pack_progress: None,
            drag_files: vec![],
            drag_ready: None,
            drag_preview: None,
            drag_label: String::new(),
            desktop: None,
            desktop_attempted: false,
            shortcuts_settings: ShortcutSettings::load().unwrap_or_default(),
            quick_settings: QuickCaptureSettings::default(),
            quick_shortcut_state: QuickShortcutState::Off,
            offer_shortcut_try: false,
            setup: None,
            settings_open: false,
            settings_error: None,
            shortcut_draft: None,
            freehand: vec![],
            doc: None,
            name: String::new(),
            source_texture: None,
            preview_texture: None,
            tool: Tool::Select,
            inspector: false,
            preview: false,
            drag: None,
            colour: ACCENT,
            stroke: 5.0,
            line_draft: None,
            history: History::default(),
            style_before: None,
            status_page: Page::Editor,
            status: "Ready to capture. Your images stay on this Mac.".into(),
            error: false,
            job: None,
            revision: 0,
            dirty: None,
            render_job: None,
            clipboard: None,
        };
        if demo {
            app.load(ctx.clone(), editor::demo_image(), "Sample canvas".into());
        }
        app
    }
    fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.status_page = self.page;
        self.status = text.into();
        self.error = error;
    }
    fn changed(&mut self) {
        self.revision += 1;
        self.preview_texture = None;
        self.flat_texture = None;
        self.rendered_revision = None;
        self.ocr_text = None;
        self.drag_ready = None;
        if let Some(job) = &self.ocr_job {
            job.cancelled.store(true, Ordering::Release);
        }
        self.dirty = self.doc.as_ref().map(|_| Instant::now());
    }
    fn load(&mut self, ctx: egui::Context, pixels: image::RgbaImage, name: String) {
        self.install_document(ctx, Document::from_source(pixels), name);
        self.notify(
            "Screenshot ready. Copy it, save it, or add an annotation.",
            false,
        );
    }
    fn install_document(&mut self, ctx: egui::Context, doc: Document, name: String) {
        self.page = Page::Editor;
        self.fresh_capture = false;
        self.colour_dialog = None;
        self.text_draft = None;
        self.property_before = None;
        self.property_block_before = None;
        self.block_error = None;
        self.gesture_before = None;
        self.colour_before = None;
        self.origin = Origin::Standalone;
        self.selected = None;
        self.moving = None;
        self.picker = None;
        self.freehand.clear();
        self.flat_texture = None;
        self.source_texture = Some(texture(&ctx, "source", &doc.source));
        self.doc = Some(doc);
        self.name = name;
        self.tool = Tool::Select;
        self.inspector = false;
        self.line_draft = None;
        self.history = History::default();
        self.style_before = None;
        self.preview_texture = None;
        self.preview = false;
        self.drag = None;
        self.changed();
        self.mark_saved();
    }
    fn start_job<F>(&mut self, ctx: &egui::Context, label: &str, f: F)
    where
        F: FnOnce() -> Result<Outcome, String> + Send + 'static,
    {
        if self.job.is_some() || self.closing {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let result = f();
            let _ = tx.send(result);
            repaint.request_repaint();
        });
        self.job = Some(Job { rx });
        self.notify(label, false);
    }
    fn open_setup(&mut self) {
        if self.editor_mutation_allowed() && !self.session.active() {
            self.setup = Some(SetupDraft::new(self.quick_settings.clone()));
        }
    }
    fn finish_setup(&mut self, mut candidate: QuickCaptureSettings) -> Result<(), String> {
        candidate.setup_complete = true;
        candidate.validate(&self.shortcuts_settings)?;
        if candidate.after_capture.saves_file() {
            std::fs::create_dir_all(&candidate.destination)
                .map_err(|e| format!("Could not create save folder: {e}"))?;
            capture::probe_destination(&candidate.destination).map_err(|e| e.to_string())?;
        }
        let controls = self
            .desktop
            .as_mut()
            .ok_or("Menu controls are unavailable. Reopen Framecraft and retry setup.")?;
        let shortcut = candidate
            .shortcut_enabled
            .then_some(candidate.shortcut.as_str());
        let warning =
            controls.commit_quick_capture(shortcut, || candidate.save(&self.shortcuts_settings))?;
        self.quick_shortcut_state = if candidate.shortcut_enabled {
            QuickShortcutState::Active
        } else {
            QuickShortcutState::Off
        };
        controls.set_quick_shortcut_status(self.quick_shortcut_state, &candidate.shortcut_label());
        self.offer_shortcut_try = candidate.shortcut_enabled;
        if !candidate.show_thumbnail || !candidate.after_capture.stays_in_source() {
            self.thumbnail.hide();
        }
        self.quick_settings = candidate;
        if let Some(warning) = warning {
            self.notify(warning, true);
        } else {
            self.notify("Capture setup saved.", false);
        }
        Ok(())
    }
    fn rehearse_shortcut(&mut self) {
        self.offer_shortcut_try = false;
        let output = match self.quick_settings.after_capture {
            AfterCapture::Edit => "The selection opens in the editor.".into(),
            AfterCapture::Save | AfterCapture::SaveAndReturn => format!(
                "Your PNG goes into {}.",
                self.quick_settings.destination.display()
            ),
            AfterCapture::CopyAndReturn => {
                "Press Command + V in that app to paste the selection.".into()
            }
            AfterCapture::CopyAndSaveEditable => format!(
                "Press Command + V to paste while the editable document saves to {}.",
                self.quick_settings.destination.display()
            ),
        };
        self.notify(format!("Switch to another app and press {}. Drag to capture or press Escape to cancel. {output} Reopen Capture setup from the menu bar to make changes.", self.quick_settings.shortcut_label()), false);
    }
    fn open_settings(&mut self) {
        if self.setup.is_some() || self.text_draft.is_some() {
            return;
        }
        if !self.settings_open && self.text_draft.is_none() {
            self.shortcut_draft = Some(self.shortcuts_settings.clone());
            self.settings_error = None;
            self.settings_open = true;
        }
    }
    fn capture_available(&self) -> bool {
        self.editor_mutation_allowed() && !self.session.active() && self.picker.is_none()
    }
    fn capture(&mut self, ctx: &egui::Context, mode: CaptureMode) {
        self.capture_with_permission(ctx, mode, capture::permission_status);
    }
    fn capture_with_permission(
        &mut self,
        ctx: &egui::Context,
        mode: CaptureMode,
        status: impl FnOnce() -> capture::PermissionStatus,
    ) {
        if !self.capture_available() {
            self.notify(
                if self.session.active() {
                    "Stop the capture session before taking a new screenshot."
                } else {
                    "Finish the current operation or close the dialog before capturing."
                },
                true,
            );
            return;
        }
        if cfg!(target_os = "macos") && !self.check_screen_access(status()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            return;
        }
        self.request(ctx, Pending::Capture(mode));
    }
    fn check_screen_access(&mut self, status: capture::PermissionStatus) -> bool {
        self.screen_access_status = status;
        if let Err(message) = capture::require_permission(status) {
            self.screen_access_open = true;
            self.notify(message, true);
            return false;
        }
        true
    }
    fn capture_now(&mut self, ctx: &egui::Context, mode: CaptureMode) {
        // Recheck after an unsaved-edit prompt: a session may have started meanwhile.
        if self.session.active() {
            self.notify(
                "Stop the capture session before taking a new screenshot.",
                true,
            );
            return;
        }
        if self.job.is_some() {
            return;
        }
        if !cfg!(target_os = "macos") {
            self.notify(
                "Screen capture requires macOS. Import an image to use the editor here.",
                true,
            );
            return;
        }
        if self.editor_window.is_none() {
            self.notify("Framecraft could not prepare its window for capture. Reopen the app and try again.", true);
            return;
        }
        if !self.check_screen_access(capture::permission_status()) {
            handoff::show_editor(ctx);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.capture_cancel = Some(cancel.clone());
        self.thumbnail.hide();
        self.capture_window_guard = self.editor_window.as_ref().map(EditorWindow::begin_capture);
        let preferences = self.quick_settings.clone();
        self.start_job(
            ctx,
            "Select an area or window. Escape cancels.",
            move || {
                // Give the compositor a moment to remove our editor from the desktop.
                std::thread::sleep(Duration::from_millis(350));
                let cancelled = || cancel.load(Ordering::Acquire);
                let placement = ThumbnailPlacement::before_selection(mode);
                let pixels = capture::capture_cancellable(mode, &cancelled)?;
                let placement = if pixels.is_some() {
                    placement.confirm_after_selection(mode)
                } else {
                    ThumbnailPlacement::Unavailable
                };
                Ok(handoff::finish_capture(
                    placement,
                    pixels,
                    &preferences,
                    &cancelled,
                    framecraft::native_handoff::copy_image_local,
                ))
            },
        );
    }
    fn open(&mut self, ctx: &egui::Context) {
        if self.job.is_some() {
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Images and Framecraft documents",
                &["png", "jpg", "jpeg", "framecraft"],
            )
            .pick_file()
        {
            self.open_path(ctx, path);
        }
    }
    fn open_path(&mut self, ctx: &egui::Context, path: PathBuf) {
        let action = if document_io::is_document_path(&path) {
            Pending::OpenDocument(path)
        } else {
            Pending::Open(path)
        };
        self.request(ctx, action);
    }
    fn open_path_now(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.session.pause();
        self.start_job(ctx, "Opening image...", move || {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            editor::load_image(&path).map(|image| Outcome::Loaded(image, name))
        });
    }
    fn select_session_source(&mut self, ctx: &egui::Context, display: u32) {
        if self.editor_mutation_allowed() {
            self.select_session_source_now(ctx, display);
        }
    }
    fn select_session_source_now(&mut self, ctx: &egui::Context, display: u32) {
        if self.session.active() {
            self.notify("Stop the session before changing its source.", true);
            return;
        }
        if self.job.is_some() {
            return;
        }
        self.session.pause();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        let restore = ctx.clone();
        self.source_epoch = self.source_epoch.wrapping_add(1);
        let epoch = self.source_epoch;
        self.start_job(
            ctx,
            "Preparing the display. Drag around the shared content.",
            move || {
                std::thread::sleep(Duration::from_millis(350));
                let result = capture::capture_display(display)
                    .map(|im| Outcome::RegionSource(im, display, epoch));
                restore.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                restore.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                restore.send_viewport_cmd(egui::ViewportCommand::Focus);
                restore.request_repaint();
                result
            },
        );
    }
    fn save_edited_copy(&mut self, ctx: &egui::Context) {
        if !self.handoff_ready() {
            self.notify("Wait for the current image preview before saving.", false);
            return;
        }
        if self.job.is_some() {
            return;
        }
        if let (Origin::Session { handle, .. }, Some(doc)) = (&self.origin, &self.doc) {
            let doc = doc.clone();
            let revision = self.revision;
            let handle = handle.clone();
            self.start_job(
                ctx,
                "Saving edited copy in the session folder...",
                move || {
                    let output = Snapshot::current(&doc)?;
                    let original = handle.snapshot()?.path;
                    let saved = save_edit(&original, &output.pixels)?;
                    handle.register_edit(&saved).map_err(|e| {
                        format!(
                            "PNG saved at {} but review metadata could not be updated: {e}",
                            saved.display()
                        )
                    })?;
                    Ok(Outcome::Exported(saved, revision))
                },
            );
        }
    }
    fn handoff_ready(&self) -> bool {
        self.picker.is_none()
            && self.doc.is_some()
            && self.job.is_none()
            && self.rendered_revision == Some(self.revision)
    }
    fn export(&mut self, ctx: &egui::Context, copy: bool) {
        if !self.handoff_ready() {
            self.notify(
                "Wait for the current image preview before copying or saving.",
                false,
            );
            return;
        }
        if self.job.is_some() || self.doc.is_none() {
            return;
        }
        let path = if copy {
            None
        } else {
            match rfd::FileDialog::new()
                .set_directory(&self.quick_settings.destination)
                .set_file_name(format!(
                    "{}-edited.png",
                    self.quick_settings.filename_prefix
                ))
                .add_filter("PNG", &["png"])
                .save_file()
            {
                // Preserve the exact path approved by the save dialog.
                // The file is encoded as PNG regardless of its chosen suffix.
                Some(path) => Some(path),
                None => {
                    self.continue_after_save = false;
                    return;
                }
            }
        };
        let doc = self.doc.as_ref().unwrap().clone();
        let revision = self.revision;
        self.start_job(
            ctx,
            if copy {
                "Rendering to clipboard..."
            } else {
                "Rendering PNG..."
            },
            move || {
                let snapshot = Snapshot::current(&doc)?;
                if let Some(path) = path {
                    snapshot.save(&path)?;
                    Ok(Outcome::Exported(path, revision))
                } else {
                    copy_snapshot(snapshot).map(Outcome::Copied)
                }
            },
        );
    }
    fn finish_editor_save(&mut self, ctx: &egui::Context, revision: u64) {
        if revision != self.revision {
            return;
        }
        self.mark_saved();
        self.fresh_capture = false;
        if std::mem::take(&mut self.continue_after_save) {
            if let Some(action) = self.pending.take() {
                self.execute(ctx, action);
            }
        }
    }
    fn poll(&mut self, ctx: &egui::Context) {
        let completed = self.job.as_ref().and_then(|j| match j.rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("The operation stopped unexpectedly. Try again.".into()))
            }
            _ => None,
        });
        if let Some(result) = completed {
            self.job = None;
            let was_one_off = self.capture_cancel.take().is_some();
            // Restore only the pre-capture presentation. Foregrounding the
            // editor is a separate decision, made below for edit routes.
            self.capture_window_guard.take();
            match result {
                Ok(Outcome::RegionSource(pixels, display, epoch)) => {
                    if epoch != self.source_epoch || self.session.active() {
                        self.notify(
                            "The session started. Pending source selection was discarded.",
                            true,
                        );
                        return;
                    }
                    self.picker = Some(region_picker::Picker::new(ctx, display, &pixels));
                }
                Ok(Outcome::SessionLoaded(pixels, path, handle)) => {
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    self.load(ctx.clone(), pixels, name);
                    self.origin = Origin::Session { path, handle };
                    if let Some(d) = self.doc.as_mut() {
                        d.style.padding = 0;
                        d.style.radius = 0;
                        d.style.shadow = false;
                    }
                    self.changed();
                    self.mark_saved();
                }
                Ok(Outcome::Loaded(pixels, name)) => self.load(ctx.clone(), pixels, name),
                Ok(Outcome::DocumentOpened(doc, path, version)) => {
                    self.receive_document(ctx, doc, path, version)
                }
                Ok(Outcome::DocumentSaved(saved, revision)) => {
                    self.receive_document_save(ctx, saved, revision);
                }
                Ok(Outcome::Captured(Some(pixels))) => {
                    self.last_capture = None;
                    self.load(ctx.clone(), pixels, "New capture".into());
                    self.fresh_capture = true;
                    handoff::show_editor(ctx);
                }
                Ok(Outcome::AutoSaved(pixels, saved)) => {
                    self.last_capture = None;
                    self.load(ctx.clone(), pixels, "New capture".into());
                    handoff::show_editor(ctx);
                    match saved {
                        Ok(path) => {
                            self.name = path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            self.notify(
                                format!(
                                    "Saved {}. Edits can be saved as a separate copy.",
                                    path.display()
                                ),
                                false,
                            );
                        }
                        Err(error) => {
                            self.fresh_capture = true;
                            self.notify(format!("Automatic save failed: {error} Your screenshot is open. Choose Export PNG to keep it."), true);
                        }
                    }
                }
                Ok(Outcome::Captured(None)) => self.notify("Capture cancelled.", false),
                Ok(Outcome::Direct(capture)) => self.receive_direct_capture(ctx, capture),
                Ok(Outcome::RecoveredLastCapture(pixels, error)) => {
                    self.load(ctx.clone(), pixels.as_ref().clone(), "Last capture".into());
                    self.fresh_capture = true;
                    self.notify(
                        format!("Could not reopen the saved document: {error}. The retained original is open. Choose Save Document to keep it."),
                        true,
                    );
                }
                Ok(Outcome::Exported(path, revision)) => {
                    self.session.refresh_variants();
                    self.notify(format!("Saved {}", path.display()), false);
                    if self.origin.document_path().is_none() {
                        self.finish_editor_save(ctx, revision);
                    }
                }
                Ok(Outcome::DragReady(file, revision, preview, label)) => {
                    if revision.is_some_and(|revision| revision != self.revision) {
                        self.notify("The image changed. Prepare the drag PNG again.", true);
                        return;
                    }
                    if self.drag_files.len() >= 32 {
                        self.notify("32 drag files are retained for delayed drops. Quit and reopen Framecraft before preparing more.",true);
                        return;
                    }
                    self.drag_preview = Some(texture(ctx, "drag-preview", &preview));
                    self.drag_label = label;
                    self.drag_files.push(file);
                    self.drag_ready = Some(self.drag_files.len() - 1);
                    self.notify(
                        "PNG prepared. Drag the file button into another app.",
                        false,
                    );
                }
                Ok(Outcome::Revealed) => self.notify("Revealed in Finder.", false),
                Ok(Outcome::PackPrepared(frames, roots)) => {
                    let previews = frames
                        .iter()
                        .enumerate()
                        .map(|(i, f)| {
                            texture(
                                ctx,
                                &format!("pack-{i}"),
                                &editor::fit_preview(&f.snapshot.pixels, 320, 180),
                            )
                        })
                        .collect();
                    self.notify(
                        "Review the selected variants, captions and order before export.",
                        false,
                    );
                    self.pack = Some(PackDraft {
                        frames,
                        roots,
                        title: "Evidence pack".into(),
                        name: "Framecraft-pack".into(),
                        previews,
                    });
                }
                Ok(Outcome::PackExported(path)) => {
                    self.pack = None;
                    self.pack_cancel = None;
                    self.pack_progress = None;
                    self.notify(format!("Pack saved to {}", path.display()), false);
                }
                Ok(Outcome::Copied(clipboard)) => {
                    self.clipboard = Some(clipboard);
                    self.notify("Copied. Redactions are baked into the pixels.", false);
                }
                Err(error) => {
                    self.continue_after_save = false;
                    self.pack_cancel = None;
                    self.pack_progress = None;
                    if was_one_off {
                        handoff::show_editor(ctx);
                        self.notify(format!("Capture failed before output: {error}"), true);
                    } else {
                        self.notify(error, true);
                    }
                }
            }
            if was_one_off {
                // A background result may be the final repaint. Publish the
                // receipt now so a failure is visible without opening a menu.
                self.sync_last_capture_controls();
            }
        }
        let rendered = self
            .render_job
            .as_ref()
            .and_then(|(rev, rx)| match rx.try_recv() {
                Ok(r) => Some((*rev, r)),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some((*rev, Err("Preview worker stopped.".into())))
                }
                _ => None,
            });
        if let Some((rev, result)) = rendered {
            self.render_job = None;
            if rev == self.revision {
                match result {
                    Ok((pixels, flat)) => {
                        self.rendered_revision = Some(rev);
                        self.preview_texture = Some(texture(ctx, "preview", &pixels));
                        self.flat_texture = Some(texture(ctx, "flat-source", &flat));
                    }
                    Err(e) => self.notify(e, true),
                }
            }
        }
        if self.render_job.is_none()
            && self
                .dirty
                .is_some_and(|t| t.elapsed() > Duration::from_millis(140))
        {
            if let Some(doc) = self.doc.clone() {
                let (tx, rx) = mpsc::channel();
                let repaint = ctx.clone();
                let rev = self.revision;
                self.render_job = Some((rev, rx));
                self.dirty = None;
                std::thread::spawn(move || {
                    let result = editor::render(&doc).and_then(|output| {
                        editor::render_edit_source(&doc).map(|flat| (output, flat))
                    });
                    let _ = tx.send(result);
                    repaint.request_repaint();
                });
            }
        }
        if self.dirty.is_some() || self.job.is_some() || self.render_job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
    fn editor_mutation_allowed(&self) -> bool {
        self.picker.is_none()
            && self.job.is_none()
            && self.pending.is_none()
            && self.pack.is_none()
            && !self.closing
            && !self.settings_open
            && self.setup.is_none()
            && self.colour_dialog.is_none()
            && self.text_draft.is_none()
            && self.ocr_job.is_none()
            && self.ocr_text.is_none()
            && self.drag_ready.is_none()
    }
    fn shortcuts(&mut self, ctx: &egui::Context) {
        if !self.editor_mutation_allowed() || ctx.wants_keyboard_input() {
            return;
        }
        // A held gesture owns the current edit until release or cancellation.
        if self.drag.is_some() || self.moving.is_some() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                self.cancel_tool();
            }
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.open_setup();
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O)) {
            self.open(ctx);
            return;
        }
        if self.page != Page::Editor {
            return;
        }
        let cmd = egui::Modifiers::COMMAND;
        let shift = cmd | egui::Modifiers::SHIFT;
        let capture_keys = cmd | egui::Modifiers::ALT;
        let take = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        if !cfg!(target_os = "macos") && take(capture_keys, egui::Key::Num4) {
            self.capture(ctx, CaptureMode::Area);
        } else if !cfg!(target_os = "macos") && take(capture_keys, egui::Key::Num5) {
            self.capture(ctx, CaptureMode::Window);
        } else if !cfg!(target_os = "macos") && take(capture_keys, egui::Key::Num3) {
            self.capture(ctx, CaptureMode::Screen);
        } else if take(cmd, egui::Key::S) {
            if self.origin.document_path().is_some() {
                self.save_document(ctx, false);
            } else if self.origin.session_path().is_some() {
                self.save_edited_copy(ctx);
            } else {
                self.export(ctx, false);
            }
        } else if take(shift, egui::Key::C) {
            self.export(ctx, true);
        } else if take(shift, egui::Key::Z) {
            self.undo(true);
        } else if take(cmd, egui::Key::Z) {
            self.undo(false);
        }
        if take(egui::Modifiers::NONE, egui::Key::Delete)
            || take(egui::Modifiers::NONE, egui::Key::Backspace)
        {
            self.delete_selected();
        }
        for (key, delta) in [
            (egui::Key::ArrowLeft, Point { x: -1.0, y: 0.0 }),
            (egui::Key::ArrowRight, Point { x: 1.0, y: 0.0 }),
            (egui::Key::ArrowUp, Point { x: 0.0, y: -1.0 }),
            (egui::Key::ArrowDown, Point { x: 0.0, y: 1.0 }),
        ] {
            if take(egui::Modifiers::NONE, key) {
                self.move_selected(delta);
            }
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.cancel_tool();
        }
    }
    fn close_screenshot(&mut self) {
        self.page = if self.origin.session_path().is_some() {
            Page::Session
        } else {
            Page::Editor
        };
        self.doc = None;
        self.line_draft = None;
        self.inspector = false;
        self.source_texture = None;
        self.flat_texture = None;
        self.preview_texture = None;
        self.origin = Origin::Standalone;
        self.selected = None;
        self.moving = None;
        self.drag = None;
        self.freehand.clear();
        self.history = History::default();
        self.tool = Tool::Select;
        self.fresh_capture = false;
        self.colour_dialog = None;
        self.text_draft = None;
        self.property_before = None;
        self.property_block_before = None;
        self.block_error = None;
        self.gesture_before = None;
        self.colour_before = None;
        self.style_before = None;
        self.changed();
        self.notify(
            "Screenshot closed. Framecraft is ready for another capture.",
            false,
        );
    }
    fn request(&mut self, ctx: &egui::Context, action: Pending) {
        if self.picker.is_some() {
            match action {
                Pending::Quit => self.dismiss_picker(),
                Pending::CloseScreenshot => return self.dismiss_picker(),
                _ => return,
            }
        }
        if self.setup.is_some() {
            self.notify("Finish or cancel Capture setup first.", false);
            return;
        }
        if self.closing || self.colour_dialog.is_some() || self.text_draft.is_some() {
            return;
        }
        if self.job.is_some() {
            self.notify("Wait for the current operation to finish.", true);
            return;
        }
        let replaces_document = !matches!(action, Pending::Capture(_))
            || !self.quick_settings.capture_action().stays_in_source();
        if replaces_document
            && self.doc.is_some()
            && (self.fresh_capture || self.revision != self.saved_revision)
            && self.picker.is_none()
        {
            self.pending = Some(action);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        } else {
            self.execute(ctx, action);
        }
    }
    fn execute(&mut self, ctx: &egui::Context, action: Pending) {
        match action {
            Pending::Open(path) => self.open_path_now(ctx, path),
            Pending::OpenDocument(path) => self.open_document_now(ctx, path),
            Pending::Capture(mode) => self.capture_now(ctx, mode),

            Pending::Session(handle, variant) => {
                self.session.pause();
                self.start_job(ctx, "Opening selected image variant…", move || {
                    let (image, path) = handle.load_variant(&variant)?;
                    Ok(Outcome::SessionLoaded(image, path, handle))
                });
            }
            Pending::CloseScreenshot => self.close_screenshot(),
            Pending::EditLastCapture => self.open_last_capture(ctx),
            Pending::Quit => {
                self.session.desktop_action(DesktopAction::Stop, ctx);
                self.closing = true;
            }
        }
    }
    fn sync_selected(&mut self) {
        self.line_draft = None;
        if let Some(mark) = self
            .selected
            .and_then(|i| self.doc.as_ref()?.annotations.get(i))
        {
            self.line_draft = inspector::LineDraft::read(mark);
            match mark {
                Annotation::Text {
                    font_size, colour, ..
                } => {
                    self.text_size = *font_size;
                    self.colour =
                        Color32::from_rgba_unmultiplied(colour[0], colour[1], colour[2], colour[3]);
                }
                Annotation::Step {
                    number,
                    colour,
                    radius,
                    ..
                } => {
                    self.step_number = *number;
                    self.text_size = *radius;
                    self.colour =
                        Color32::from_rgba_unmultiplied(colour[0], colour[1], colour[2], colour[3]);
                }
                _ => {}
            }
        }
    }
    fn begin_text_edit(&mut self) {
        if !self.editor_mutation_allowed() {
            return;
        }
        if let Some((
            index,
            Annotation::Text {
                position,
                text,
                font_size,
                colour,
                background,
            },
        )) = self
            .selected
            .and_then(|i| Some((i, self.doc.as_ref()?.annotations.get(i)?)))
        {
            self.text_draft = Some(TextDraft {
                index: Some(index),
                position: *position,
                text: text.clone(),
                size: *font_size,
                colour: Color32::from_rgba_unmultiplied(colour[0], colour[1], colour[2], colour[3]),
                background: *background,
                focus: true,
            });
        }
    }
    fn cancel_text_draft(&mut self) {
        self.text_draft = None;
        self.notify(
            "Text changes cancelled. Your screenshot is unchanged.",
            false,
        );
    }
    fn commit_text_draft(&mut self) -> bool {
        let Some(draft) = &self.text_draft else {
            return false;
        };
        if let Some(error) = draft.validation_error() {
            self.notify(error, true);
            return false;
        }
        let mark = Annotation::Text {
            position: draft.position,
            text: draft.text.clone(),
            font_size: draft.size,
            colour: draft.colour.to_srgba_unmultiplied(),
            background: draft.background,
        };
        let index = draft.index;
        let Some(doc) = &self.doc else {
            return false;
        };
        if let Some(index) = index {
            if !matches!(doc.annotations.get(index), Some(Annotation::Text { .. })) {
                return false;
            }
            if doc.annotations.get(index) == Some(&mark) {
                self.text_draft = None;
                self.notify("Text is unchanged.", false);
                return true;
            }
        }
        self.checkpoint();
        let doc = self.doc.as_mut().unwrap();
        let selected = match index {
            Some(index) => {
                doc.annotations[index] = mark;
                index
            }
            None => {
                doc.annotations.push(mark);
                doc.annotations.len() - 1
            }
        };
        self.selected = Some(selected);
        self.text_draft = None;
        self.tool = Tool::Select;
        self.changed();
        self.sync_selected();
        self.notify(
            "Text applied. Double-click the label to edit it again; save the screenshot when ready.",
            false,
        );
        true
    }
    fn place_annotation(&mut self, at: Point) {
        if self.doc.is_none() || !self.editor_mutation_allowed() {
            return;
        }
        if self.tool == Tool::Text {
            self.selected = None;
            self.text_draft = Some(TextDraft {
                index: None,
                position: at,
                text: String::new(),
                size: self.text_size,
                colour: Color32::WHITE,
                background: Some([17, 22, 29, 235]),
                focus: true,
            });
            return;
        }
        if self.tool != Tool::Step {
            return;
        }
        let mark = Annotation::Step {
            center: at,
            number: self.step_number,
            radius: self.text_size.max(12.0),
            colour: self.colour.to_srgba_unmultiplied(),
            text_colour: [17, 22, 29, 255],
        };
        self.checkpoint();
        let doc = self.doc.as_mut().unwrap();
        doc.annotations.push(mark);
        self.selected = Some(doc.annotations.len() - 1);
        self.step_number = (self.step_number + 1).min(9999);
        self.changed();
    }
    fn delete_selected(&mut self) {
        if let Some(index) = self.selected {
            if self
                .doc
                .as_ref()
                .is_some_and(|d| index < d.annotations.len())
            {
                self.checkpoint();
                self.doc.as_mut().unwrap().annotations.remove(index);
                self.selected = None;
                self.changed();
            }
        }
    }
    fn move_selected(&mut self, delta: Point) {
        if let Some(index) = self.selected {
            let Some(doc) = self.doc.as_ref() else { return };
            let Some(mut mark) = doc.annotations.get(index).cloned() else {
                self.selected = None;
                return;
            };
            match editor::translate_annotation(
                &mut mark,
                delta,
                doc.source.width(),
                doc.source.height(),
            ) {
                Ok(true) => {
                    self.checkpoint();
                    self.doc.as_mut().unwrap().annotations[index] = mark;
                    self.changed();
                }
                Ok(false) => {}
                Err(error) => self.notify(error, true),
            }
        }
    }
    fn recognise(&mut self, ctx: &egui::Context) {
        if self.ocr_job.is_some() {
            return;
        }
        let Some(doc) = self.doc.clone() else { return };
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancelled.clone();
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        self.ocr_job = Some(OcrJob {
            revision: self.revision,
            cancelled,
            rx,
        });
        self.ocr_text = None;
        std::thread::spawn(move || {
            let result = Snapshot::current(&doc).and_then(|snapshot| {
                if worker_cancel.load(Ordering::Acquire) {
                    return Err("Text extraction cancelled.".into());
                }
                framecraft::naming::recognise_text(&snapshot.pixels)
            });
            if !worker_cancel.load(Ordering::Acquire) {
                let _ = tx.send(result);
            }
            wake.request_repaint();
        });
    }
    fn poll_ocr(&mut self, ctx: &egui::Context) {
        let result = self
            .ocr_job
            .as_ref()
            .and_then(|job| match job.rx.try_recv() {
                Ok(result) => Some((job.revision, job.cancelled.load(Ordering::Acquire), result)),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some((job.revision, true, Err("Text extraction stopped.".into())))
                }
                _ => None,
            });
        if let Some((revision, cancelled, result)) = result {
            self.ocr_job = None;
            if !cancelled && revision == self.revision {
                match result {
                    Ok(text) => self.ocr_text = Some((revision, text)),
                    Err(error) => self.notify(error, true),
                }
            }
        }
        if self.ocr_job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
    fn prepare_pack(&mut self, ctx: &egui::Context, frames: Vec<ReviewFrame>) {
        self.start_job(
            ctx,
            "Loading the exact selected variants for review…",
            move || {
                if frames.is_empty() || frames.len() > output::MAX_PACK_FRAMES {
                    return Err("Select 1 to 100 frames.".into());
                }
                let mut roots = vec![];
                let mut result = vec![];
                let mut pixels = 0u64;
                for (i, frame) in frames.into_iter().enumerate() {
                    let (image, path) = frame
                        .handle
                        .load_variant(&frame.variant)
                        .map_err(|e| format!("Frame {}: {e}", i + 1))?;
                    pixels += u64::from(image.width()) * u64::from(image.height());
                    if pixels > output::MAX_PACK_PIXELS {
                        return Err(
                            "The selection exceeds 64 million pixels. Select fewer frames.".into(),
                        );
                    }
                    if let Some(root) = path.parent() {
                        let root = root.to_path_buf();
                        if !roots.contains(&root) {
                            roots.push(root);
                        }
                    }
                    result.push(PackFrame {
                        snapshot: Snapshot::pixels(image)?,
                        caption: frame.caption,
                        variant_label: variant_label(&frame.variant),
                    });
                }
                output::validate_pack(&result)?;
                Ok(Outcome::PackPrepared(Arc::new(result), roots))
            },
        );
    }
    fn session_action(&mut self, ctx: &egui::Context, action: SessionAction) {
        match action {
            SessionAction::SelectDisplay(display) => self.select_session_source(ctx, display),
            SessionAction::Edit(handle) => {
                self.request(ctx, Pending::Session(handle, CaptureVariant::Original))
            }
            SessionAction::EditVariant(handle, variant) => {
                self.request(ctx, Pending::Session(handle, variant))
            }
            SessionAction::Copy(handle, variant) => {
                self.start_job(ctx, "Copying selected variant…", move || {
                    let (image, _) = handle.load_variant(&variant)?;
                    copy_snapshot(Snapshot::pixels(image)?).map(Outcome::Copied)
                })
            }
            SessionAction::Drag(handle, variant) => {
                self.start_job(ctx, "Preparing selected variant…", move || {
                    let (image, _) = handle.load_variant(&variant)?;
                    prepare_drag(
                        Snapshot::pixels(image)?,
                        None,
                        format!(
                            "Frame {} / {}",
                            handle.snapshot()?.sequence,
                            variant_label(&variant)
                        ),
                    )
                })
            }
            SessionAction::Reveal(handle, variant) => {
                self.start_job(ctx, "Finding selected variant…", move || {
                    let (_, path) = handle.load_variant(&variant)?;
                    reveal_file(&path)?;
                    Ok(Outcome::Revealed)
                })
            }
            SessionAction::ExportPack(frames) => self.prepare_pack(ctx, frames),
        }
    }
    fn reveal(&mut self, ctx: &egui::Context, path: &std::path::Path) {
        let path = path.to_path_buf();
        self.start_job(ctx, "Revealing selected image…", move || {
            reveal_file(&path)?;
            Ok(Outcome::Revealed)
        });
    }
    fn native_controls(&mut self, ctx: &egui::Context) {
        if !self.desktop_attempted {
            self.desktop_attempted = true;
            let wake = ctx.clone();
            match DesktopControls::new(move || wake.request_repaint()) {
                Ok(mut controls) => {
                    if self.quick_settings.setup_complete && self.quick_settings.shortcut_enabled {
                        match controls.configure_quick_capture(Some(&self.quick_settings.shortcut))
                        {
                            Ok(()) => self.quick_shortcut_state = QuickShortcutState::Active,
                            Err(error) => {
                                self.quick_shortcut_state = QuickShortcutState::Unavailable;
                                self.notify(format!("Everyday shortcut unavailable: {error} Open Capture setup to choose another."), true);
                            }
                        }
                    }
                    controls.set_quick_shortcut_status(
                        self.quick_shortcut_state,
                        &self.quick_settings.shortcut_label(),
                    );
                    self.desktop = Some(controls);
                }
                Err(error) => {
                    if self.quick_settings.setup_complete && self.quick_settings.shortcut_enabled {
                        self.quick_shortcut_state = QuickShortcutState::Unavailable;
                    }
                    self.notify(error, true);
                }
            }
        }
        let capture_available = self.capture_available();
        if !capture_available {
            self.thumbnail.hide();
        }
        let close_available =
            self.picker.is_some() || (self.doc.is_some() && self.editor_mutation_allowed());
        let mut actions = if let Some(controls) = &mut self.desktop {
            let actions = controls.poll_with_capture_hide(|| self.thumbnail.hide());
            // Carbon owns the active binding, so recording the same chord
            // cannot rely on a second key-down arriving in the egui window.
            if controls.suppressed_quick_press() && ctx.input(|i| i.focused) {
                if let Some(draft) = &mut self.setup {
                    draft.offer_registered_stroke(&self.quick_settings);
                }
            }
            let (state, count, source) = self.session.desktop_status();
            controls.update(state, count, &source);
            controls.set_capture_available(capture_available);
            controls.set_close_available(close_available);
            controls.set_last_capture(
                self.last_capture.as_ref().map(handoff::LastCapture::status),
                capture_available,
            );
            controls.set_capture_cancellable(self.capture_cancel.is_some());
            actions
        } else {
            vec![]
        };
        if let Some(action) = self.thumbnail.take_action() {
            actions.push(match action {
                ThumbnailAction::Edit => DesktopAction::EditLastCapture,
                ThumbnailAction::Clear => DesktopAction::ClearLastCapture,
            });
        }
        for action in actions {
            if self.closing {
                continue;
            }
            if action == DesktopAction::Quit {
                self.request(ctx, Pending::Quit);
                continue;
            }
            match action {
                DesktopAction::EditLastCapture => {
                    self.edit_last_capture(ctx);
                    continue;
                }
                DesktopAction::ClearLastCapture => {
                    self.clear_last_capture();
                    continue;
                }
                DesktopAction::RetryLastOutput => {
                    self.retry_last_output(ctx);
                    continue;
                }
                DesktopAction::CloseScreenshot => {
                    if self.picker.is_some()
                        || (self.doc.is_some() && self.editor_mutation_allowed())
                    {
                        self.request(ctx, Pending::CloseScreenshot);
                    }
                    continue;
                }
                DesktopAction::CancelCapture => {
                    if let Some(flag) = &self.capture_cancel {
                        flag.store(true, Ordering::Release);
                        self.notify("Cancelling capture…", false);
                    }
                    continue;
                }
                DesktopAction::CaptureArea => {
                    self.capture(ctx, CaptureMode::Area);
                    continue;
                }
                DesktopAction::CaptureWindow => {
                    self.capture(ctx, CaptureMode::Window);
                    continue;
                }
                DesktopAction::CaptureScreen => {
                    self.capture(ctx, CaptureMode::Screen);
                    continue;
                }
                DesktopAction::Settings => {
                    if self.pending.is_none() && !self.closing {
                        self.open_setup();
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    continue;
                }
                DesktopAction::Review => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                _ => {}
            }
            self.session.desktop_action(action, ctx);
        }
        if self.session.take_started() {
            self.source_epoch = self.source_epoch.wrapping_add(1);
            self.picker = None;
            let result = self
                .desktop
                .as_mut()
                .ok_or("Menu controls are unavailable.".to_string())
                .and_then(|controls| controls.configure_shortcuts(&self.shortcuts_settings, true));
            match result {
                Ok(()) => {
                    self.shortcuts_registered = true;
                    self.session.set_controls_ready(true);
                }
                Err(error) => {
                    self.shortcuts_registered = false;
                    self.session.set_controls_ready(false);
                    self.notify(error, true);
                }
            }
        }
        if !self.session.active() && self.shortcuts_registered {
            if let Some(controls) = &mut self.desktop {
                controls.clear_shortcuts();
            }
            self.shortcuts_registered = false;
        }
    }
    fn text_dialog(&mut self, ctx: &egui::Context) {
        let Some(draft) = &mut self.text_draft else {
            return;
        };
        let editing = draft.index.is_some();
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        egui::Window::new(if editing { "Edit text" } else { "Add text" })
            .id(egui::Id::new("text-label-dialog"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(360.0)
            .show(ctx, |ui| {
                let label = ui.label("Text label");
                let response = ui
                    .add(
                        egui::TextEdit::multiline(&mut draft.text)
                            .id(egui::Id::new("text-label-input"))
                            .desired_rows(4)
                            .desired_width(f32::INFINITY)
                            .char_limit(editor::MAX_TEXT_CHARS)
                            .hint_text("Type your label here…"),
                    )
                    .labelled_by(label.id);
                if draft.focus {
                    response.request_focus();
                    draft.focus = false;
                }
                ui.add(
                    egui::Slider::new(&mut draft.size, editor::TEXT_SIZE_RANGE).text("Text size"),
                );
                ui.horizontal(|ui| {
                    ui.label("Text colour");
                    ui.color_edit_button_srgba(&mut draft.colour);
                });
                if let Some(error) = draft.validation_error() {
                    ui.label(error);
                }
                ui.label("Return adds a new line. Escape cancels your changes.");
                ui.horizontal(|ui| {
                    apply = ui
                        .add_enabled(
                            draft.validation_error().is_none(),
                            egui::Button::new(if editing { "Apply changes" } else { "Add text" }),
                        )
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            cancel = true;
        }
        if !open || cancel {
            self.cancel_text_draft();
        } else if apply {
            self.commit_text_draft();
        }
    }
    fn dialogs(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        self.text_dialog(ctx);
        if let Some((original, mut draft)) = self.colour_dialog.take() {
            let mut finish = false;
            let mut commit = false;
            egui::Window::new("Highlight colour")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Preview the colour, then apply or cancel.");
                    ui.color_edit_button_srgb(&mut draft);
                    ui.horizontal(|ui| {
                        if ui.button("Apply colour").clicked() {
                            finish = true;
                            commit = true;
                        }
                        if ui.button("Cancel").clicked() {
                            finish = true;
                        }
                    });
                });
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                finish = true;
            }
            self.update_colour(original, draft, finish, commit);
            if finish {
                if let Some(id) = self.colour_return.take() {
                    ctx.memory_mut(|m| m.request_focus(id));
                }
            }
        }
        if self.pending.is_some() && !self.closing {
            self.confirm_close(ctx);
        }
        if let Some(job) = &self.ocr_job {
            let cancelled = job.cancelled.clone();
            egui::Window::new("Reading current image")
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.spinner();
                    ui.label("Only the rendered crop and visible pixels are read locally.");
                    if ui.button("Cancel extraction").clicked() {
                        cancelled.store(true, Ordering::Release);
                        self.ocr_text = None;
                    }
                });
        }
        if let Some((revision, mut text)) = self.ocr_text.take() {
            let mut keep = true;
            egui::Window::new("Review text before copying").default_width(540.0).show(ctx,|ui| {
                ui.label("Reading order and recognition can be wrong. Edit the result before copying.");
                if text.is_empty() {ui.label("No text was recognised. The clipboard has not changed.");}
                egui::ScrollArea::vertical().max_height(320.0).show(ui,|ui| {ui.add(egui::TextEdit::multiline(&mut text).desired_width(f32::INFINITY).desired_rows(10).char_limit(32768));});
                ui.horizontal(|ui| {
                    if ui.add_enabled(!text.is_empty() && revision==self.revision,egui::Button::new("Copy reviewed text")).clicked() {
                        match arboard::Clipboard::new().and_then(|mut clipboard|{clipboard.set_text(text.clone())?;Ok(clipboard)}) {Ok(clipboard)=>{self.clipboard=Some(clipboard);self.notify("Reviewed text copied.",false);keep=false;},Err(error)=>self.notify(error.to_string(),true)}
                    }
                    if ui.button("Close and forget").clicked(){keep=false;}
                });
            });
            if keep && revision == self.revision {
                self.ocr_text = Some((revision, text));
            }
        }
        if let Some(index) = self.drag_ready {
            let path = self.drag_files[index].path.clone();
            egui::Window::new("Drag reviewed PNG").collapsible(false).show(ctx,|ui| {
            ui.label(&self.drag_label);
            if let Some(preview)=&self.drag_preview {ui.image(preview);}
            ui.label("Only the prepared image is included. The temporary file lasts until Framecraft quits.");
            let response=ui.add(egui::Button::new("Drag frame-0001.png into another app").sense(Sense::drag()));
            if response.drag_started() {if let Err(error)=framecraft::desktop::start_file_drag(frame,&path){self.notify(error,true);}}
            if ui.button("Reveal prepared PNG").clicked(){self.reveal(ctx,&path);}
            if ui.button("Done").clicked(){self.drag_ready=None;}
        });
        }
        if let Some(mut draft) = self.pack.take() {
            let mut keep = true;
            let mut export_to = None;
            egui::Window::new("Review evidence pack").default_width(660.0).default_height(530.0).show(ctx,|ui| {
                ui.label(format!("{} selected PNGs + index.html. Images below are frozen snapshots of the exact output.",draft.frames.len()));
                ui.add_enabled_ui(self.job.is_none(),|ui| {
                    ui.horizontal(|ui| {ui.label("Title");ui.add(egui::TextEdit::singleline(&mut draft.title).char_limit(200));});
                    ui.horizontal(|ui| {ui.label("New folder");ui.text_edit_singleline(&mut draft.name);});
                });
                egui::ScrollArea::vertical().max_height(340.0).show(ui,|ui| {
                    for (i,image) in draft.frames.iter().enumerate() {ui.separator();ui.label(format!("{}. {}",i+1,image.variant_label));ui.image(&draft.previews[i]);ui.label(&image.caption);}
                });
                if self.job.is_some() {ui.spinner();if let Some(cancel)=&self.pack_cancel{if ui.button("Cancel export").clicked(){cancel.store(true,Ordering::Release);}}}
                else {ui.horizontal(|ui| {
                    if ui.button("Choose parent folder and export…").clicked(){export_to=rfd::FileDialog::new().pick_folder();}
                    if ui.button("Back to selection").clicked(){keep=false;}
                });}
            });
            if let Some(parent) = export_to {
                let frames = draft.frames.clone();
                let roots = draft.roots.clone();
                let title = draft.title.clone();
                let name = draft.name.clone();
                let cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = cancel.clone();
                let (tx, rx) = mpsc::channel();
                self.pack_cancel = Some(cancel);
                self.pack_progress = Some(rx);
                self.start_job(ctx, "Exporting reviewed evidence pack…", move || {
                    output::export_pack(
                        &parent,
                        &name,
                        &title,
                        &frames,
                        &roots,
                        &worker_cancel,
                        |n| {
                            let _ = tx.send(n);
                        },
                    )
                    .map(Outcome::PackExported)
                });
            }
            if keep {
                self.pack = Some(draft);
            }
        }
        if let Some(progress) = &self.pack_progress {
            if let Some(count) = progress.try_iter().last() {
                self.status = format!(
                    "Staged {count} PNGs. The pack is published only after all files succeed."
                );
            }
        }
        if self.settings_open {
            egui::Window::new("Session & app shortcuts")
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .collapsible(false).resizable(false).default_width(540.0)
                .vscroll(true).max_height((ctx.screen_rect().height() - 90.0).max(240.0))
                .show(ctx, |ui| {
                    ui.label("Command (⌘) and Option (⌥) are the keys beside the space bar.");
                    ui.label(RichText::new("You can always use the Capture Area button or menu bar icon.").color(palette(ui.ctx()).secondary));
                    ui.label(self.quick_shortcut_state.description(&self.quick_settings.shortcut_label()));
                    ui.add_space(12.0);
                    ui.strong("Screenshot commands");
                    ui.label(RichText::new("While Framecraft is the active application").small().color(palette(ui.ctx()).secondary));
                    egui::Grid::new("capture-shortcut-reference").num_columns(2).spacing([32.0, 6.0]).show(ui, |ui| {
                        for (action, key) in [("Capture Area", "Command + Option + 4"), ("Capture Window", "Command + Option + 5"), ("Capture Screen", "Command + Option + 3"), ("Open image or document", "Command + O"), ("Save document or PNG", "Command + S"), ("Copy Image", "Command + Shift + C")] {
                            ui.label(action); ui.label(key); ui.end_row();
                        }
                    });
                    ui.add_space(14.0); ui.separator(); ui.add_space(6.0);
                    ui.strong("During a capture session");
                    ui.label(RichText::new("These work from other apps after you start a collection in Sessions.").small().color(palette(ui.ctx()).secondary));
                    if self.session.active() { ui.label("Stop the session before changing these shortcuts."); }
                    let draft = self.shortcut_draft.get_or_insert_with(|| self.shortcuts_settings.clone());
                    ui.add_enabled_ui(!self.session.active(), |ui| {
                        shortcut_editor(ui, "Capture next frame", &mut draft.capture, 24);
                        shortcut_editor(ui, "Pause or resume", &mut draft.pause_resume, 24);
                        shortcut_editor(ui, "Stop collection", &mut draft.stop, 24);
                    });
                    if let Some(error) = &self.settings_error { ui.colored_label(ui.visuals().error_fg_color, error); }
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!self.session.active(), egui::Button::new("Save Shortcuts")).clicked() {
                            let candidate = self.shortcut_draft.as_ref().unwrap().clone();
                            let result = candidate.validate()
                                .and_then(|_| if self.quick_settings.setup_complete && self.quick_settings.shortcut_enabled { self.quick_settings.validate(&candidate) } else { Ok(()) })
                                .and_then(|_| self.desktop.as_mut().ok_or("Menu controls are unavailable. Close and reopen Framecraft.")?.configure_shortcuts(&candidate, true))
                                .and_then(|_| candidate.save());
                            if let Some(controls) = &mut self.desktop { controls.clear_shortcuts(); }
                            match result {
                                Ok(()) => { self.shortcuts_settings = candidate; self.shortcut_draft = None; self.settings_open = false; self.settings_error = None; self.notify("Session shortcuts saved. They become active when a collection starts.", false); }
                                Err(error) => self.settings_error = Some(error),
                            }
                        }
                        if ui.add_enabled(!self.session.active(), egui::Button::new("Restore Defaults")).clicked() { self.shortcut_draft = Some(ShortcutSettings::default()); self.settings_error = None; }
                        if ui.button("Close").clicked() { self.shortcut_draft = None; self.settings_error = None; self.settings_open = false; }
                    });
                });
        }
    }
}
fn install_mac_font(_ctx: &egui::Context) {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        // Use the user's installed system font; never package Apple's font files.
        let path = std::path::Path::new("/System/Library/Fonts/SFNS.ttf");
        if std::fs::metadata(path).is_ok_and(|m| m.len() <= 16 * 1024 * 1024) {
            if let Ok(bytes) = std::fs::read(path) {
                if ab_glyph::FontArc::try_from_vec(bytes.clone()).is_ok() {
                    let mut fonts = egui::FontDefinitions::default();
                    fonts.font_data.insert(
                        "mac-system".into(),
                        egui::FontData::from_owned(bytes).into(),
                    );
                    fonts
                        .families
                        .entry(egui::FontFamily::Proportional)
                        .or_default()
                        .insert(0, "mac-system".into());
                    _ctx.set_fonts(fonts);
                }
            }
        }
    }
}

pub(super) fn shortcut_editor(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    last_function_key: u8,
) {
    ui.push_id(label, |ui| {
        let Ok(mut parts) = framecraft::settings::ShortcutParts::parse(value) else {
            ui.label(format!(
                "{label}: choose Restore Defaults to repair this shortcut."
            ));
            return;
        };
        ui.add_space(8.0);
        ui.label(RichText::new(label).strong());
        let before = parts.display();
        ui.horizontal(|ui| {
            ui.checkbox(&mut parts.command, "Command");
            ui.checkbox(&mut parts.option, "Option");
            ui.checkbox(&mut parts.control, "Control");
            ui.checkbox(&mut parts.shift, "Shift");
            egui::ComboBox::from_label("Key")
                .selected_text(&parts.key)
                .width(56.0)
                .show_ui(ui, |ui| {
                    for key in ('A'..='Z')
                        .map(|c| c.to_string())
                        .chain((0..=9).map(|n| n.to_string()))
                        .chain((1..=last_function_key).map(|n| format!("F{n}")))
                    {
                        ui.selectable_value(&mut parts.key, key.clone(), key);
                    }
                });
        });
        // A shortcut always needs a modifier. Keep the last one selected rather
        // than creating a string the controls cannot parse on their next frame.
        if !(parts.command || parts.option || parts.control || parts.shift) {
            parts = framecraft::settings::ShortcutParts::parse(&before).unwrap();
        }
        let display = parts.display();
        if display != before {
            *value = display.clone();
        }
        ui.label(
            RichText::new(display)
                .small()
                .color(palette(ui.ctx()).secondary),
        );
    });
}

fn reveal_file(path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("/usr/bin/open")
            .arg("-R")
            .arg(path)
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err("Finder could not reveal the selected file. Check that it still exists.".into())
        }
    }
    #[cfg(not(target_os = "macos"))]
    Err(format!(
        "Reveal in Finder requires macOS. File: {}",
        path.display()
    ))
}
fn prepare_drag(
    snapshot: Snapshot,
    revision: Option<u64>,
    label: String,
) -> Result<Outcome, String> {
    let preview = editor::fit_preview(&snapshot.pixels, 480, 320);
    snapshot
        .drag_file()
        .map(|file| Outcome::DragReady(file, revision, preview, label))
}
fn copy_snapshot(snapshot: Snapshot) -> Result<arboard::Clipboard, String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    clipboard
        .set_image(arboard::ImageData {
            width: snapshot.pixels.width() as usize,
            height: snapshot.pixels.height() as usize,
            bytes: Cow::Owned(snapshot.pixels.into_raw()),
        })
        .map_err(|e| e.to_string())?;
    Ok(clipboard)
}
fn variant_label(variant: &CaptureVariant) -> String {
    match variant {
        CaptureVariant::Original => "Original".into(),
        CaptureVariant::Edited(index) => format!("Saved edited copy {}", index + 1),
    }
}

impl eframe::App for Framecraft {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.session.poll(ctx);
        self.native_controls(ctx);
        self.poll(ctx);
        self.poll_ocr(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.request(ctx, Pending::Quit);
        }
        if self.closing {
            if self.session.is_drained() && self.job.is_none() {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.spinner();
                ui.label("Finishing saved images and metadata before quitting…");
            });
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        if self.pending.is_some()
            && self.job.is_none()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.pending = None;
            self.continue_after_save = false;
        }
        if self.picker.is_some() {
            self.show_picker(ctx);
            return;
        }
        self.shortcuts(ctx);
        if self.editor_mutation_allowed() {
            let path = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()));
            if let Some(path) = path {
                self.open_path(ctx, path);
            }
        }
        self.workspace(ctx);
        self.dialogs(ctx, frame);
        self.setup_window(ctx);
    }
}

impl Framecraft {
    fn workspace(&mut self, ctx: &egui::Context) {
        self.header(ctx);
        if self.page == self.status_page || self.job.is_some() || self.error {
            egui::TopBottomPanel::bottom("status")
                .frame(
                    egui::Frame::new()
                        .fill(palette(ctx).window)
                        .inner_margin(egui::Margin::symmetric(14, 8)),
                )
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if self.job.is_some() {
                            ui.spinner();
                        }
                        if self.offer_shortcut_try
                            && self.editor_mutation_allowed()
                            && ui.button("Try your shortcut").clicked()
                        {
                            self.rehearse_shortcut();
                        }
                        ui.label(RichText::new(&self.status).small().color(if self.error {
                            ui.visuals().error_fg_color
                        } else {
                            palette(ctx).secondary
                        }));
                        if let Some(doc) = self.doc.as_ref().filter(|_| self.page == Page::Editor) {
                            if let Ok((w, h)) = editor::dimensions(doc) {
                                ui.label(
                                    RichText::new(format!("  /  {w} x {h} px"))
                                        .small()
                                        .color(palette(ctx).action),
                                );
                            }
                        }
                    });
                });
        }
        if self.page == Page::Session {
            let interactions = self.editor_mutation_allowed();
            if let Some(action) = self.session.show(ctx, interactions) {
                self.session_action(ctx, action);
            }
        } else {
            if self.doc.is_some() {
                self.toolrail(ctx);
                if self.inspector {
                    self.sidebar(ctx);
                }
            }
            self.canvas(ctx);
        }
    }
    fn setup_window(&mut self, ctx: &egui::Context) {
        if let Some(mut draft) = self.setup.take() {
            match draft.show(ctx, &self.shortcuts_settings) {
                SetupAction::Cancel => {}
                SetupAction::Finish => {
                    if let Err(error) = self.finish_setup(draft.settings.clone()) {
                        draft.error = Some(error);
                        self.setup = Some(draft);
                    }
                }
                SetupAction::None => self.setup = Some(draft),
            }
        }
    }
}

fn icon_enabled(ui: &mut egui::Ui, enabled: bool, label: &str, icon: Icon) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| ui_icons::button(ui, label, icon, false))
        .inner
}

fn texture(ctx: &egui::Context, name: &str, pixels: &image::RgbaImage) -> egui::TextureHandle {
    let resized;
    let pixels = if pixels.width() > 4096 || pixels.height() > 4096 {
        resized = editor::fit_preview(pixels, 4096, 4096);
        &resized
    } else {
        pixels
    };
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [pixels.width() as usize, pixels.height() as usize],
        pixels.as_raw(),
    );
    ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
}
fn section(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(13.0)
            .strong()
            .color(palette(ui.ctx()).secondary),
    );
    ui.add_space(6.0);
}
fn pixel_rect(a: Point, b: Point) -> Rect {
    let x = a.x.min(b.x).floor() as u32;
    let y = a.y.min(b.y).floor() as u32;
    Rect {
        x,
        y,
        width: (a.x.max(b.x).ceil() as u32).saturating_sub(x).max(1),
        height: (a.y.max(b.y).ceil() as u32).saturating_sub(y).max(1),
    }
}

fn source_point(pos: Pos2, rect: egui::Rect, width: u32, height: u32) -> Point {
    // Rectangles use exclusive right/bottom edges, so allow width and height.
    Point {
        x: ((pos.x - rect.left()) / rect.width() * width as f32).clamp(0.0, width as f32),
        y: ((pos.y - rect.top()) / rect.height() * height as f32).clamp(0.0, height as f32),
    }
}

fn save_edit(original: &std::path::Path, image: &image::RgbaImage) -> Result<PathBuf, String> {
    let parent = original.parent().ok_or("Capture has no parent folder.")?;
    let stem = original.file_stem().unwrap_or_default().to_string_lossy();
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    image
        .write_to(temporary.as_file_mut(), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    for n in 1..=10_000 {
        let path = parent.join(format!("{stem}-edited-{n:02}.png"));
        match temporary.persist_noclobber(&path) {
            Ok(_) => {
                std::fs::File::open(parent)
                    .and_then(|f| f.sync_all())
                    .map_err(|e| {
                        format!(
                            "PNG saved at {} but directory durability is uncertain: {e}",
                            path.display()
                        )
                    })?;
                return Ok(path);
            }
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => temporary = e.file,
            Err(e) => return Err(e.error.to_string()),
        }
    }
    Err("Too many edited copies with the same name.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_tracks_saved_content_across_undo_redo_and_branching() {
        let (ctx, mut app) = edited_fixture(Tool::Box);
        app.finish_editor_save(&ctx, app.revision);
        let at_save = app.revision;
        app.undo(false);
        assert_ne!(app.saved_revision, app.revision);
        app.undo(true);
        assert!(app.revision > at_save);
        assert_eq!(app.saved_revision, app.revision);
        app.undo(false);
        app.commit(Point { x: 3., y: 3. }, Point { x: 44., y: 45. });
        assert!(app.history.redo.is_empty());
        assert_ne!(app.saved_revision, app.revision);
        app.request(&ctx, Pending::CloseScreenshot);
        assert!(app.pending.is_some());
    }

    fn edited_fixture(tool: Tool) -> (egui::Context, Framecraft) {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = tool;
        app.commit(Point { x: 10., y: 10. }, Point { x: 100., y: 80. });
        app.selected = Some(0);
        (ctx, app)
    }
    #[test]
    fn editor_layout_preserves_canvas_and_commands_across_appearances() {
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut app = Framecraft::with_context(&ctx, true);
            ctx.set_theme(theme);
            app.name = "Long name that would otherwise displace actions ".repeat(8);
            let source = app.source_texture.as_ref().unwrap().id();
            for size in [
                Vec2::new(900., 620.),
                Vec2::new(1080., 760.),
                Vec2::new(1440., 900.),
            ] {
                for inspector in [false, true] {
                    app.inspector = inspector;
                    let output = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
                            ..Default::default()
                        },
                        |ctx| app.workspace(ctx),
                    );
                    let tree = output.platform_output.accesskit_update.unwrap();
                    let mut end = 0.;
                    for name in [
                        "Close",
                        "Edit",
                        "Preview",
                        "Inspector",
                        "Save Document…",
                        "Export PNG…",
                        "Copy",
                        "More",
                    ] {
                        let rect = tree
                            .nodes
                            .iter()
                            .find(|(_, n)| n.label() == Some(name))
                            .unwrap_or_else(|| panic!("missing {name}"))
                            .1
                            .bounds()
                            .unwrap();
                        assert!(
                            rect.x0 >= end && rect.x1 <= size.x as f64 && rect.y1 <= 58.,
                            "{name} {rect:?} after {end} at {size:?}"
                        );
                        end = rect.x1;
                    }
                    let rect = output
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Mesh(m) if m.texture_id == source => {
                                Some(m.calc_bounds().intersect(s.clip_rect))
                            }
                            _ => None,
                        })
                        .expect("visible sample");
                    let share = rect.area() / (size.x * size.y);
                    if size.x == 1080. {
                        assert!(
                            share >= if inspector { 0.35 } else { 0.55 },
                            "{share} {rect:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn replacement_resets_tools_and_close_does_not_queue_empty_renders() {
        let (ctx, mut app) = edited_fixture(Tool::Arrow);
        app.inspector = true;
        app.load(ctx.clone(), image::RgbaImage::new(16, 16), "New".into());
        assert!(app.tool == Tool::Select && !app.inspector);
        assert!(app.history.undo.is_empty());
        app.close_screenshot();
        assert!(app.doc.is_none() && app.dirty.is_none());
    }
    #[test]
    fn dirty_session_header_actions_fit_minimum_window() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = Framecraft::with_context(&ctx, true);
        let root = tempfile::tempdir().unwrap();
        let mut store = framecraft::session::SessionStore::create(root.path(), "Review").unwrap();
        let capture = store
            .save(
                &image::RgbaImage::new(12, 8),
                None,
                framecraft::session::Trigger::Manual,
            )
            .unwrap();
        app.origin = Origin::Session {
            path: capture.path.clone(),
            handle: store.handle(capture),
        };
        app.changed();
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(900.0, 620.0),
                )),
                ..Default::default()
            },
            |ctx| app.header(ctx),
        );
        let update = output.platform_output.accesskit_update.unwrap();
        for name in [
            "Close",
            "Copy",
            "Export PNG…",
            "Save Edited Copy",
            "More",
            "Inspector",
            "Preview",
        ] {
            let node = update
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(name))
                .unwrap_or_else(|| panic!("Missing action: {name}"));
            let bounds = node.1.bounds().unwrap();
            assert!(
                bounds.x0 >= 0.0 && bounds.x1 <= 900.0 && bounds.y0 >= 0.0 && bounds.y1 <= 620.0,
                "{name} outside minimum window: {bounds:?}"
            );
        }
    }

    #[test]
    fn setup_blocks_capture_import_and_document_replacement() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        let revision = app.revision;
        app.open_setup();
        assert!(app.setup.is_some());
        assert!(!app.capture_available());
        assert!(!app.editor_mutation_allowed());
        app.request(&ctx, Pending::CloseScreenshot);
        assert!(app.doc.is_some());
        assert!(app.pending.is_none());
        app.open_settings();
        assert!(!app.settings_open);
        app.setup = None;
        assert_eq!(app.revision, revision);
        assert!(app.editor_mutation_allowed());
    }

    #[test]
    fn auto_save_failure_retains_pixels_as_unsaved_for_manual_recovery() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, false);
        let pixels = image::RgbaImage::from_pixel(8, 8, image::Rgba([1, 2, 3, 255]));
        let (tx, rx) = mpsc::channel();
        app.job = Some(Job { rx });
        tx.send(Ok(Outcome::AutoSaved(
            pixels.clone(),
            Err("Disk full".into()),
        )))
        .unwrap();
        app.poll(&ctx);
        assert_eq!(app.doc.as_ref().unwrap().source, pixels);
        assert!(app.fresh_capture);
        assert!(app.error);
        assert!(app.status.contains("Export PNG"));
        app.request(&ctx, Pending::CloseScreenshot);
        assert!(app.pending.is_some());
        assert!(app.doc.is_some());
    }

    #[test]
    fn auto_saved_capture_is_clean_but_subsequent_edits_are_unsaved() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, false);
        let (tx, rx) = mpsc::channel();
        app.job = Some(Job { rx });
        tx.send(Ok(Outcome::AutoSaved(
            image::RgbaImage::new(8, 8),
            Ok(PathBuf::from("/tmp/Screenshot-20261108-142233.png")),
        )))
        .unwrap();
        app.poll(&ctx);
        assert!(!app.fresh_capture);
        assert_eq!(app.saved_revision, app.revision);
        assert!(app.status.starts_with("Saved /tmp/"));
        app.changed();
        app.request(&ctx, Pending::CloseScreenshot);
        assert!(app.pending.is_some());
    }

    #[test]
    fn text_click_starts_a_draft_without_creating_an_invisible_mark() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Text;
        let revision = app.revision;
        app.place_annotation(Point { x: 50.0, y: 50.0 });
        assert!(app.text_draft.is_some());
        assert!(app.doc.as_ref().unwrap().annotations.is_empty());
        assert_eq!(app.revision, revision);
        assert!(!app.editor_mutation_allowed());
        assert!(!app.commit_text_draft());
        app.text_draft.as_mut().unwrap().text = "Review this\nNext step".into();
        assert!(app.commit_text_draft());
        assert_eq!(app.history.undo.len(), 1);
        assert_eq!(app.doc.as_ref().unwrap().annotations.len(), 1);
        assert!(app.text_draft.is_none());
        app.undo(false);
        assert!(app.doc.as_ref().unwrap().annotations.is_empty());
        app.undo(true);
        assert!(
            matches!(&app.doc.as_ref().unwrap().annotations[0], Annotation::Text { text, position, .. } if text == "Review this\nNext step" && position.x == 50.0)
        );
    }

    #[test]
    fn text_edit_commits_atomically_and_cancel_preserves_pixels() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Text;
        app.place_annotation(Point { x: 50.0, y: 50.0 });
        app.text_draft.as_mut().unwrap().text = "Original".into();
        assert!(app.commit_text_draft());
        let original = app.doc.as_ref().unwrap().annotations.clone();
        let revision = app.revision;
        app.begin_text_edit();
        let draft = app.text_draft.as_mut().unwrap();
        draft.text = "Discard this".into();
        draft.size = 40.0;
        draft.colour = Color32::RED;
        app.cancel_text_draft();
        assert_eq!(app.doc.as_ref().unwrap().annotations, original);
        assert_eq!(app.revision, revision);
        assert_eq!(app.history.undo.len(), 1);
        app.begin_text_edit();
        let draft = app.text_draft.as_mut().unwrap();
        draft.text = "Changed".into();
        draft.size = 40.0;
        draft.colour = Color32::RED;
        assert!(app.commit_text_draft());
        assert_eq!(app.history.undo.len(), 2);
        assert!(
            matches!(&app.doc.as_ref().unwrap().annotations[0], Annotation::Text { text, font_size, colour, .. } if text == "Changed" && *font_size == 40.0 && *colour == [255, 0, 0, 255])
        );
        app.undo(false);
        assert_eq!(app.doc.as_ref().unwrap().annotations, original);
        app.undo(true);
        assert!(
            matches!(&app.doc.as_ref().unwrap().annotations[0], Annotation::Text { text, .. } if text == "Changed")
        );
    }

    #[test]
    fn text_draft_rejects_invalid_content_and_protects_against_other_commands() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Text;
        app.place_annotation(Point { x: 50.0, y: 50.0 });
        for value in [
            " ".to_owned(),
            "a\n".repeat(editor::MAX_TEXT_LINES),
            "bad\tcontrol".into(),
            "a".repeat(editor::MAX_TEXT_CHARS + 1),
        ] {
            app.text_draft.as_mut().unwrap().text = value;
            assert!(!app.commit_text_draft());
            assert!(app.doc.as_ref().unwrap().annotations.is_empty());
            assert!(app.history.undo.is_empty());
        }
        app.request(&ctx, Pending::Quit);
        app.open_settings();
        assert!(!app.closing);
        assert!(app.pending.is_none());
        assert!(!app.settings_open);
        assert!(!app.capture_available());
        app.load(ctx, image::RgbaImage::new(20, 20), "next".into());
        assert!(app.text_draft.is_none());
    }

    #[test]
    fn text_dialog_focus_accepts_typing_and_escape_discards_only_draft() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Text;
        app.place_annotation(Point { x: 50.0, y: 50.0 });
        let revision = app.revision;
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.text_dialog(ctx));
        assert!(ctx.memory(|m| m.has_focus(egui::Id::new("text-label-input"))));
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Text("A typed label".into())],
                ..Default::default()
            },
            |ctx| {
                app.shortcuts(ctx);
                app.text_dialog(ctx);
            },
        );
        assert_eq!(app.text_draft.as_ref().unwrap().text, "A typed label");
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                app.shortcuts(ctx);
                app.text_dialog(ctx);
            },
        );
        assert!(app.text_draft.is_none());
        assert!(app.doc.as_ref().unwrap().annotations.is_empty());
        assert!(app.history.undo.is_empty());
        assert_eq!(app.revision, revision);
    }

    #[test]
    fn unchanged_text_apply_does_not_dirty_a_saved_document() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Text;
        app.place_annotation(Point { x: 50.0, y: 50.0 });
        app.text_draft.as_mut().unwrap().text = "Original".into();
        app.commit_text_draft();
        app.saved_revision = app.revision;
        let revision = app.revision;
        app.begin_text_edit();
        assert!(app.commit_text_draft());
        assert_eq!(app.revision, revision);
        assert_eq!(app.saved_revision, revision);
        assert_eq!(app.history.undo.len(), 1);
    }

    #[test]
    fn missing_permission_preserves_edits_and_opens_recovery_without_a_capture_job() {
        let (_, mut app) = edited_fixture(Tool::Highlight);
        let revision = app.revision;
        let pixels = editor::render(app.doc.as_ref().unwrap()).unwrap();
        for status in [
            capture::PermissionStatus::NotGranted,
            capture::PermissionStatus::Unknown,
        ] {
            assert!(!app.check_screen_access(status));
            assert!(app.screen_access_open);
            assert!(app.job.is_none());
            assert!(app.capture_cancel.is_none());
            assert!(app.pending.is_none());
            assert_eq!(app.revision, revision);
            assert_eq!(editor::render(app.doc.as_ref().unwrap()).unwrap(), pixels);
        }
        assert!(app.check_screen_access(capture::PermissionStatus::Granted));
        assert!(
            app.job.is_none(),
            "permission checks never auto-start capture"
        );
    }
    fn complete(app: &mut Framecraft, ctx: &egui::Context, result: Result<Outcome, String>) {
        let (tx, rx) = mpsc::channel();
        app.job = Some(Job { rx });
        tx.send(result).unwrap();
        app.poll(ctx);
    }
    #[test]
    fn replacement_clears_abandoned_transaction_state() {
        let (ctx, mut app) = edited_fixture(Tool::Pixelate);
        app.begin_block();
        app.block_error = Some("invalid".into());
        app.load(ctx, image::RgbaImage::new(20, 20), "next".into());
        assert!(app.property_block_before.is_none());
        assert!(app.property_before.is_none());
        assert!(app.block_error.is_none());
        assert!(app.gesture_before.is_none());
    }

    #[test]
    fn failed_and_stale_save_cannot_close_or_acknowledge_newer_work() {
        let (ctx, mut app) = edited_fixture(Tool::Highlight);
        app.pending = Some(Pending::CloseScreenshot);
        app.continue_after_save = true;
        complete(&mut app, &ctx, Err("disk full".into()));
        assert!(app.doc.is_some());
        assert!(app.pending.is_some());
        assert!(!app.continue_after_save);
        assert!(app.error);
        let stale = app.revision;
        app.changed();
        app.continue_after_save = true;
        complete(
            &mut app,
            &ctx,
            Ok(Outcome::Exported(PathBuf::from("saved.png"), stale)),
        );
        assert!(app.doc.is_some());
        assert_ne!(app.saved_revision, app.revision);
        let current = app.revision;
        complete(
            &mut app,
            &ctx,
            Ok(Outcome::Exported(PathBuf::from("saved.png"), current)),
        );
        assert!(app.doc.is_none());
        assert!(!app.closing);
    }
    #[test]
    fn colour_preview_cancel_restores_clean_state_and_commit_is_one_undo() {
        let (_, mut app) = edited_fixture(Tool::Highlight);
        app.saved_revision = app.revision;
        let original = app.highlight_value();
        let count = app.history.undo.len();
        app.begin_colour();
        app.update_colour(original, [0, 120, 240], false, false);
        assert_eq!(app.highlight_value(), [0, 120, 240]);
        assert_eq!(app.history.undo.len(), count);
        app.update_colour(original, [0, 120, 240], true, false);
        assert_eq!(app.highlight_value(), original);
        assert_eq!(app.saved_revision, app.revision);
        assert_eq!(app.history.undo.len(), count);
        app.begin_colour();
        app.update_colour(original, [240, 20, 30], false, false);
        app.update_colour(original, [240, 20, 30], true, true);
        assert_eq!(app.history.undo.len(), count + 1);
        app.undo(false);
        assert_eq!(app.highlight_value(), original);
    }
    #[test]
    fn next_colour_cancel_does_not_dirty_document() {
        let (_, mut app) = edited_fixture(Tool::Highlight);
        app.selected = None;
        let rev = app.revision;
        let original = app.highlight_colour;
        app.begin_colour();
        app.update_colour(original, [1, 2, 3], false, false);
        app.update_colour(original, [1, 2, 3], true, false);
        assert_eq!(app.highlight_colour, original);
        assert_eq!(app.revision, rev);
    }
    #[test]
    fn block_transaction_validates_rolls_back_and_commits_once() {
        let (_, mut app) = edited_fixture(Tool::Pixelate);
        app.saved_revision = app.revision;
        let count = app.history.undo.len();
        app.begin_block();
        app.preview_block(48);
        app.block_input = "999".into();
        assert!(app.parse_block_input().is_none());
        assert_eq!(app.block_value(), 48);
        app.finish_block(false);
        assert_eq!(app.block_value(), 12);
        assert_eq!(app.saved_revision, app.revision);
        assert_eq!(app.history.undo.len(), count);
        app.begin_block();
        app.preview_block(32);
        app.preview_block(64);
        app.finish_block(true);
        assert_eq!(app.history.undo.len(), count + 1);
        app.undo(false);
        app.selected = Some(0);
        assert_eq!(app.block_value(), 12);
        assert_eq!(app.pixelate_block, 12);
    }
    #[test]
    fn next_block_cancel_preserves_document_and_defaults() {
        let (_, mut app) = edited_fixture(Tool::Pixelate);
        app.selected = None;
        let rev = app.revision;
        app.preview_block(64);
        app.finish_block(false);
        assert_eq!(app.pixelate_block, 12);
        assert_eq!(app.revision, rev);
    }
    #[test]
    fn cancelled_move_preserves_redo_and_clean_state() {
        let (_, mut app) = edited_fixture(Tool::Redact);
        app.saved_revision = app.revision;
        app.history
            .redo
            .push(Edits::read(app.doc.as_ref().unwrap()));
        app.moving = Some(app.doc.as_ref().unwrap().annotations[0].clone());
        app.begin_move();
        editor::translate_annotation(
            &mut app.doc.as_mut().unwrap().annotations[0],
            Point { x: 4., y: 5. },
            1200,
            750,
        )
        .unwrap();
        app.changed();
        app.cancel_tool();
        assert_eq!(app.history.redo.len(), 1);
        assert_eq!(app.saved_revision, app.revision);
    }
    #[test]
    fn colour_modal_guards_replacement_and_capture() {
        let (ctx, mut app) = edited_fixture(Tool::Highlight);
        app.begin_colour();
        assert!(!app.capture_available());
        app.request(&ctx, Pending::CloseScreenshot);
        assert!(app.pending.is_none());
        assert!(app.doc.is_some());
    }
    #[test]
    fn tiny_pixelation_does_not_enter_history() {
        let (_, mut app) = edited_fixture(Tool::Pixelate);
        let count = app.history.undo.len();
        app.commit(Point { x: 1., y: 1. }, Point { x: 2., y: 2. });
        assert_eq!(app.history.undo.len(), count);
        assert_eq!(app.doc.as_ref().unwrap().annotations.len(), 1);
    }

    #[test]
    fn fresh_capture_close_is_guarded_but_saved_image_can_close() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, false);
        app.load(ctx.clone(), image::RgbaImage::new(80, 60), "capture".into());
        app.fresh_capture = true;
        app.request(&ctx, Pending::CloseScreenshot);
        assert!(matches!(app.pending, Some(Pending::CloseScreenshot)));
        assert!(app.doc.is_some());
        app.pending = None;
        app.fresh_capture = false;
        app.request(&ctx, Pending::CloseScreenshot);
        assert!(app.doc.is_none());
        assert!(!app.closing);
    }
    #[test]
    fn cancel_move_restores_original_without_creating_redo_edit() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Redact;
        app.commit(Point { x: 10., y: 10. }, Point { x: 40., y: 40. });
        let original = app.doc.as_ref().unwrap().annotations[0].clone();
        app.selected = Some(0);
        app.moving = Some(original.clone());
        app.begin_move();
        editor::translate_annotation(
            &mut app.doc.as_mut().unwrap().annotations[0],
            Point { x: 20., y: 20. },
            1200,
            750,
        )
        .unwrap();
        app.cancel_tool();
        assert_eq!(app.doc.as_ref().unwrap().annotations[0], original);
        assert!(app.history.redo.is_empty());
        assert_eq!(app.history.undo.len(), 1);
    }
    #[test]
    fn selected_highlight_changes_neither_next_default_nor_other_marks() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Highlight;
        app.commit(Point { x: 10., y: 10. }, Point { x: 40., y: 40. });
        app.selected = Some(0);
        let next = app.highlight_colour;
        app.set_highlight_colour([255, 0, 20]);
        assert_eq!(app.highlight_colour, next);
        assert!(matches!(
            app.doc.as_ref().unwrap().annotations[0],
            Annotation::Highlight {
                colour: [255, 0, 20, 80],
                ..
            }
        ));
        app.undo(false);
        assert!(
            matches!(app.doc.as_ref().unwrap().annotations[0],Annotation::Highlight{colour,..} if colour[..3]==next)
        );
    }

    #[test]
    fn first_launch_starts_with_single_capture_and_dialogs_gate_it() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, false);
        assert!(app.page == Page::Editor);
        assert!(app.doc.is_none());
        assert!(app.capture_available());
        app.settings_open = true;
        assert!(!app.capture_available());
        app.settings_open = false;
        app.pending = Some(Pending::Quit);
        assert!(!app.capture_available());
    }

    #[test]
    fn menu_capture_prompts_before_replacing_edits_and_repeated_capture_keeps_prompt() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.changed();
        app.page = Page::Session;
        app.capture_with_permission(&ctx, CaptureMode::Area, || {
            capture::PermissionStatus::Granted
        });
        assert!(matches!(
            app.pending,
            Some(Pending::Capture(CaptureMode::Area))
        ));
        assert!(app.job.is_none());
        app.capture_with_permission(&ctx, CaptureMode::Screen, || {
            capture::PermissionStatus::Granted
        });
        assert!(matches!(
            app.pending,
            Some(Pending::Capture(CaptureMode::Area))
        ));
        assert!(app.doc.is_some());
    }

    #[test]
    fn shortcut_draft_does_not_change_the_bindings_used_by_a_session() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, false);
        let committed = app.shortcuts_settings.clone();
        app.open_settings();
        app.shortcut_draft.as_mut().unwrap().capture = "Control + Shift + F9".into();
        assert_eq!(app.shortcuts_settings, committed);
        assert!(!app.editor_mutation_allowed());
        app.open_settings();
        assert_eq!(
            app.shortcut_draft.as_ref().unwrap().capture,
            "Control + Shift + F9"
        );
    }

    #[test]
    fn newly_loaded_image_keeps_original_dimensions_until_styling_is_chosen() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, false);
        app.load(ctx, image::RgbaImage::new(80, 60), "fixture".into());
        assert_eq!(
            editor::dimensions(app.doc.as_ref().unwrap()).unwrap(),
            (80, 60)
        );
    }

    #[test]
    fn started_then_stopped_session_still_rejects_old_source_selection() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, false);
        app.source_epoch = 2;
        let (tx, rx) = mpsc::channel();
        app.job = Some(Job { rx });
        tx.send(Ok(Outcome::RegionSource(
            image::RgbaImage::new(10, 10),
            1,
            1,
        )))
        .unwrap();
        app.poll(&ctx);
        assert!(app.picker.is_none());
        assert!(app.doc.is_none());
        assert!(app.session.target.is_none());
    }
    #[test]
    fn stale_drag_completion_cannot_resurface_a_previous_revision() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        let revision = app.revision;
        let file = Snapshot::pixels(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([255, 0, 0, 255]),
        ))
        .unwrap()
        .drag_file()
        .unwrap();
        let path = file.path.clone();
        let (tx, rx) = mpsc::channel();
        app.job = Some(Job { rx });
        app.changed();
        tx.send(Ok(Outcome::DragReady(
            file,
            Some(revision),
            image::RgbaImage::new(2, 2),
            "Current edits".into(),
        )))
        .unwrap();
        app.poll(&ctx);
        assert!(app.drag_ready.is_none());
        assert!(app.drag_files.is_empty());
        assert!(!path.exists());
    }
    #[test]
    fn pending_operations_disable_document_mutation() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        let (_tx, rx) = mpsc::channel();
        app.job = Some(Job { rx });
        assert!(!app.editor_mutation_allowed());
        app.job = None;
        assert!(app.editor_mutation_allowed());
        app.pending = Some(Pending::Quit);
        assert!(!app.editor_mutation_allowed());
    }
    #[test]
    fn changing_a_redaction_invalidates_all_reviewed_pixels_and_handoff() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Redact;
        app.commit(Point { x: 4.0, y: 4.0 }, Point { x: 20.0, y: 20.0 });
        app.flat_texture = app.source_texture.clone();
        app.rendered_revision = Some(app.revision);
        assert!(app.handoff_ready());
        app.selected = Some(0);
        app.move_selected(Point { x: 40.0, y: 0.0 });
        assert!(app.flat_texture.is_none());
        assert!(app.preview_texture.is_none());
        assert!(!app.handoff_ready());
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.canvas(ctx));
    }
    #[test]
    fn selecting_a_step_preserves_its_radius_in_properties() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Step;
        app.text_size = 44.0;
        app.place_annotation(Point { x: 100.0, y: 100.0 });
        app.text_size = 12.0;
        app.sync_selected();
        assert_eq!(app.text_size, 44.0);
    }
    #[test]
    fn session_page_does_not_consume_editor_undo_delete_or_escape() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Redact;
        app.commit(Point { x: 4.0, y: 4.0 }, Point { x: 20.0, y: 20.0 });
        app.selected = Some(0);
        app.page = Page::Session;
        let revision = app.revision;
        for (key, modifiers) in [
            (egui::Key::Z, egui::Modifiers::COMMAND),
            (egui::Key::Delete, egui::Modifiers::NONE),
            (egui::Key::Escape, egui::Modifiers::NONE),
        ] {
            let _ = ctx.run(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    modifiers,
                    ..Default::default()
                },
                |ctx| app.shortcuts(ctx),
            );
        }
        assert_eq!(app.revision, revision);
        assert_eq!(app.doc.as_ref().unwrap().annotations.len(), 1);
        assert_eq!(app.selected, Some(0));
    }
    #[test]
    fn text_step_move_delete_undo_retains_composited_redaction() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Text;
        app.place_annotation(Point { x: 50.0, y: 50.0 });
        app.text_draft.as_mut().unwrap().text = "Review this".into();
        assert!(app.commit_text_draft());
        app.move_selected(Point { x: 10.0, y: 5.0 });
        assert!(
            matches!(&app.doc.as_ref().unwrap().annotations[0],Annotation::Text{position,..} if position.x==60.0)
        );
        app.delete_selected();
        assert!(app.doc.as_ref().unwrap().annotations.is_empty());
        app.undo(false);
        assert_eq!(app.doc.as_ref().unwrap().annotations.len(), 1);
        app.tool = Tool::Step;
        app.place_annotation(Point { x: 100.0, y: 100.0 });
        assert_eq!(app.step_number, 2);
        app.undo(false);
        assert_eq!(app.doc.as_ref().unwrap().annotations.len(), 1);
        app.undo(true);
        assert_eq!(app.doc.as_ref().unwrap().annotations.len(), 2);
        app.tool = Tool::Redact;
        app.commit(Point { x: 0.0, y: 0.0 }, Point { x: 200.0, y: 200.0 });
        let output = Snapshot::current(app.doc.as_ref().unwrap()).unwrap();
        assert!(output.pixels.width() > 0);
    }
    #[test]
    fn replacing_dirty_document_requires_a_decision() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Redact;
        app.commit(Point { x: 4.0, y: 4.0 }, Point { x: 20.0, y: 20.0 });
        app.open_path(&ctx, PathBuf::from("not-opened.png"));
        assert!(matches!(app.pending, Some(Pending::Open(_))));
        assert!(app.job.is_none());
        assert_eq!(app.doc.as_ref().unwrap().annotations.len(), 1);
    }
    #[test]
    fn stale_and_cancelled_ocr_never_create_copyable_text() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        for (revision, cancelled) in [
            (app.revision.saturating_sub(1), false),
            (app.revision, true),
        ] {
            let (tx, rx) = mpsc::channel();
            tx.send(Ok("SECRET stale text".into())).unwrap();
            app.ocr_job = Some(OcrJob {
                revision,
                cancelled: Arc::new(AtomicBool::new(cancelled)),
                rx,
            });
            app.poll_ocr(&ctx);
            assert!(app.ocr_text.is_none());
            assert!(app.clipboard.is_none());
        }
    }
    #[test]
    fn changed_document_forgets_recognised_text_and_drag_selection() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.ocr_text = Some((app.revision, "private".into()));
        app.drag_ready = Some(0);
        app.changed();
        assert!(app.ocr_text.is_none());
        assert!(app.drag_ready.is_none());
    }
    #[test]
    fn use_selected_area_retains_display_and_pixel_bounds() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        let rect = Rect {
            x: 40,
            y: 30,
            width: 300,
            height: 150,
        };
        let pixels = image::RgbaImage::new(800, 400);
        complete(&mut app, &ctx, Ok(Outcome::RegionSource(pixels, 2, 0)));
        assert!(!app.can_save_document() && !app.handoff_ready());
        app.picker.as_mut().unwrap().selection = Some(rect);
        app.confirm_picker();
        assert_eq!(app.doc.as_ref().unwrap().source.dimensions(), (1120, 700));
        let target = app.session.target.unwrap();
        assert_eq!(target.display, 2);
        assert_eq!(target.region, rect);
        assert!(app.page == Page::Session);
        assert!(app.picker.is_none());
    }

    #[test]
    fn quick_edit_save_preserves_original_and_never_clobbers_prior_edits() {
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("original.png");
        let pixels = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]));
        pixels.save(&original).unwrap();
        let bytes = std::fs::read(&original).unwrap();
        let edited = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 255]));
        let a = save_edit(&original, &edited).unwrap();
        let b = save_edit(&original, &edited).unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&original).unwrap(), bytes);
        assert_eq!(editor::load_image(&a).unwrap(), edited);
    }

    #[test]
    fn session_layout_runs_at_minimum_size() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, false);
        for _ in 0..2 {
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(900.0, 620.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    app.header(ctx);
                    app.session.show(ctx, true);
                },
            );
            assert!(!output.shapes.is_empty());
        }
    }

    #[test]
    fn drag_to_canvas_edge_redacts_last_source_pixel() {
        let canvas = egui::Rect::from_min_size(Pos2::new(40.0, 20.0), Vec2::new(200.0, 100.0));
        let end = source_point(canvas.right_bottom(), canvas, 800, 400);
        let rect = pixel_rect(Point { x: 790.0, y: 390.0 }, end);
        assert_eq!(
            rect,
            Rect {
                x: 790,
                y: 390,
                width: 10,
                height: 10
            }
        );
        let doc = Document {
            source: image::RgbaImage::from_pixel(800, 400, image::Rgba([255, 0, 0, 255])),
            crop: None,
            annotations: vec![Annotation::Redact { rect }],
            style: Style {
                padding: 0,
                radius: 0,
                shadow: false,
                theme: Theme::Paper,
            },
        };
        let output = editor::render(&doc).unwrap();
        assert_ne!(output.get_pixel(799, 399).0, [255, 0, 0, 255]);
        assert_eq!(output.get_pixel(799, 399).0[3], 255);
    }

    #[test]
    fn zero_area_boundary_gesture_does_not_add_invalid_crop() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.tool = Tool::Crop;
        let w = app.doc.as_ref().unwrap().source.width() as f32;
        app.commit(Point { x: w, y: 0.0 }, Point { x: w, y: 50.0 });
        assert!(app.doc.as_ref().unwrap().crop.is_none());
        assert!(app.history.undo.is_empty());
    }

    #[test]
    fn redaction_invalidates_preview_and_survives_undo_redo() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        app.preview_texture = app.source_texture.clone();
        app.tool = Tool::Redact;
        app.commit(Point { x: 10.0, y: 10.0 }, Point { x: 50.0, y: 50.0 });
        assert!(app.preview_texture.is_none());
        assert_eq!(app.doc.as_ref().unwrap().annotations.len(), 1);
        app.undo(false);
        assert!(app.doc.as_ref().unwrap().annotations.is_empty());
        app.undo(true);
        assert!(matches!(
            app.doc.as_ref().unwrap().annotations[0],
            Annotation::Redact { .. }
        ));
    }

    #[test]
    fn ui_layout_runs_at_minimum_window_size() {
        let ctx = egui::Context::default();
        let mut app = Framecraft::with_context(&ctx, true);
        for _ in 0..2 {
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(900.0, 620.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    app.header(ctx);
                    app.sidebar(ctx);
                    app.canvas(ctx);
                },
            );
            assert!(!output.shapes.is_empty());
        }
    }
}
