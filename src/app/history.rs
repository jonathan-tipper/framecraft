//! History owns editable values only. Render generations never travel backwards.
use super::*;

pub(super) enum Origin {
    Standalone,
    Editable {
        path: PathBuf,
        version: framecraft::editable_document::FileRevision,
    },
    Session {
        path: PathBuf,
        handle: CaptureHandle,
    },
}
impl Origin {
    pub(super) fn document_path(&self) -> Option<&PathBuf> {
        match self {
            Self::Editable { path, .. } => Some(path),
            _ => None,
        }
    }
    pub(super) fn session_path(&self) -> Option<&PathBuf> {
        match self {
            Self::Session { path, .. } => Some(path),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Edits {
    pub(super) crop: Option<Rect>,
    pub(super) annotations: Vec<Annotation>,
    pub(super) style: Style,
}
impl Edits {
    pub(super) fn read(d: &Document) -> Self {
        Self {
            crop: d.crop,
            annotations: d.annotations.clone(),
            style: d.style.clone(),
        }
    }
    fn apply(self, d: &mut Document) {
        d.crop = self.crop;
        d.annotations = self.annotations;
        d.style = self.style;
    }
}

#[derive(Default)]
pub(super) struct History {
    pub(super) undo: Vec<Edits>,
    pub(super) redo: Vec<Edits>,
    saved: Option<Edits>,
}
impl Framecraft {
    pub(super) fn has_unsaved_changes(&self) -> bool {
        self.doc.is_some()
            && (self.fresh_capture
                || self.history.saved.is_none()
                || self.saved_revision != self.revision)
    }
    pub(super) fn invalidate_saved_state(&mut self) {
        // Publication replaced the previous version. Until sync succeeds,
        // no history entry represents a confirmed save at this path.
        self.history.saved = None;
    }
    pub(super) fn mark_saved(&mut self) {
        self.saved_revision = self.revision;
        self.history.saved = self.doc.as_ref().map(Edits::read);
    }
    pub(super) fn checkpoint(&mut self) {
        if let Some(d) = &self.doc {
            self.push_edit(Edits::read(d));
        }
    }
    pub(super) fn push_edit(&mut self, before: Edits) {
        let h = &mut self.history;
        h.undo.push(before);
        if h.undo.len() > 40 {
            h.undo.remove(0);
        }
        h.redo.clear();
    }
    pub(super) fn undo(&mut self, redo: bool) {
        let Some(d) = self.doc.as_mut() else { return };
        let h = &mut self.history;
        let (from, to) = if redo {
            (&mut h.redo, &mut h.undo)
        } else {
            (&mut h.undo, &mut h.redo)
        };
        let Some(state) = from.pop() else { return };
        let clean = h.saved.as_ref() == Some(&state);
        to.push(Edits::read(d));
        state.apply(d);
        self.selected = None;
        self.moving = None;
        self.changed();
        if clean {
            self.saved_revision = self.revision;
        }
    }
    pub(super) fn begin_move(&mut self) {
        self.gesture_before = self.doc.as_ref().map(Edits::read);
        self.gesture_was_saved = self.saved_revision == self.revision;
    }
    pub(super) fn finish_move(&mut self) {
        let changed = self
            .moving
            .as_ref()
            .zip(
                self.selected
                    .and_then(|i| self.doc.as_ref()?.annotations.get(i)),
            )
            .is_some_and(|(a, b)| a != b);
        if changed {
            if let Some(before) = self.gesture_before.take() {
                self.push_edit(before);
            }
        } else {
            self.gesture_before = None;
            if self.gesture_was_saved {
                self.saved_revision = self.revision;
            }
        }
        self.moving = None;
    }
    pub(super) fn cancel_tool(&mut self) {
        if self.text_draft.is_some() {
            self.cancel_text_draft();
            return;
        }
        if let Some(before) = self.property_block_before.take() {
            if let Some(edits) = self.property_before.take() {
                if let Some(doc) = &mut self.doc {
                    edits.apply(doc);
                }
                self.changed();
                if self.property_was_saved {
                    self.saved_revision = self.revision;
                }
            } else {
                self.pixelate_block = before;
            }
            return;
        }
        if let (Some(mark), Some(index)) = (self.moving.take(), self.selected) {
            if let Some(doc) = &mut self.doc {
                doc.annotations[index] = mark;
            }
            self.gesture_before = None;
            self.changed();
            if self.gesture_was_saved {
                self.saved_revision = self.revision;
            }
        }
        self.drag = None;
        self.freehand.clear();
        self.tool = Tool::Select;
        self.notify("Tool cancelled. Completed marks are retained.", false);
    }
    pub(super) fn begin_colour(&mut self) {
        let rgb = self.highlight_value();
        self.colour_before = self.doc.as_ref().map(Edits::read);
        self.colour_was_saved = self.saved_revision == self.revision;
        self.colour_dialog = Some((rgb, rgb));
    }
    pub(super) fn update_colour(
        &mut self,
        original: [u8; 3],
        draft: [u8; 3],
        finish: bool,
        commit: bool,
    ) {
        if finish {
            self.colour_dialog = None;
        }
        let value = if finish && !commit { original } else { draft };
        if self.highlight_value() != value {
            if let Some(Annotation::Highlight { colour, .. }) = self
                .selected
                .and_then(|i| self.doc.as_mut()?.annotations.get_mut(i))
            {
                *colour = [value[0], value[1], value[2], 80];
                self.changed();
            } else {
                self.highlight_colour = value;
            }
        }
        if finish {
            if commit && draft != original && self.selected.is_some() {
                if let Some(before) = self.colour_before.take() {
                    self.push_edit(before);
                }
            } else {
                self.colour_before = None;
                if self.colour_was_saved {
                    self.saved_revision = self.revision;
                }
            }
        } else {
            self.colour_dialog = Some((original, draft));
        }
    }
    pub(super) fn block_value(&self) -> u32 {
        match self
            .selected
            .and_then(|i| self.doc.as_ref()?.annotations.get(i))
        {
            Some(Annotation::Pixelate { block_size, .. }) => *block_size,
            _ => self.pixelate_block,
        }
    }
    pub(super) fn begin_block(&mut self) {
        if self.property_block_before.is_none() {
            self.property_block_before = Some(self.block_value());
            self.property_was_saved = self.saved_revision == self.revision;
            self.property_before = self
                .selected
                .and_then(|_| self.doc.as_ref().map(Edits::read));
        }
    }
    pub(super) fn preview_block(&mut self, value: u32) {
        self.begin_block();
        if self.block_value() == value {
            return;
        }
        if let Some(Annotation::Pixelate { block_size, .. }) = self
            .selected
            .and_then(|i| self.doc.as_mut()?.annotations.get_mut(i))
        {
            *block_size = value;
            self.changed();
        } else {
            self.pixelate_block = value;
        }
    }
    pub(super) fn finish_block(&mut self, commit: bool) {
        if !commit {
            self.cancel_tool();
        } else {
            let changed = self
                .property_block_before
                .take()
                .is_some_and(|v| v != self.block_value());
            if let Some(before) = self.property_before.take() {
                if changed {
                    self.push_edit(before);
                } else if self.property_was_saved {
                    self.saved_revision = self.revision;
                }
            }
        }
        self.block_input = self.block_value().to_string();
    }
    pub(super) fn parse_block_input(&mut self) -> Option<u32> {
        match self.block_input.parse::<u32>() {
            Ok(v) if (2..=128).contains(&v) => {
                self.block_error = None;
                Some(v)
            }
            _ => {
                self.block_error = Some("Enter a whole number from 2 to 128.".into());
                None
            }
        }
    }
    pub(super) fn highlight_value(&self) -> [u8; 3] {
        if let Some(Annotation::Highlight { colour, .. }) = self
            .selected
            .and_then(|i| self.doc.as_ref()?.annotations.get(i))
        {
            return [colour[0], colour[1], colour[2]];
        }
        self.highlight_colour
    }
    pub(super) fn set_highlight_colour(&mut self, rgb: [u8; 3]) {
        if self.selected.is_some_and(|i| {
            matches!(
                self.doc.as_ref().and_then(|d| d.annotations.get(i)),
                Some(Annotation::Highlight { .. })
            )
        }) {
            if self.highlight_value() == rgb {
                return;
            }
            self.checkpoint();
            if let Some(Annotation::Highlight { colour, .. }) = self
                .selected
                .and_then(|i| self.doc.as_mut()?.annotations.get_mut(i))
            {
                *colour = [rgb[0], rgb[1], rgb[2], 80];
            }
            self.changed();
        } else {
            self.highlight_colour = rgb;
        }
    }
}
