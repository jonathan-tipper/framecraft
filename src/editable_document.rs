//! Standalone editable screenshots. The v1 record stores the original RGBA
//! pixels and committed edits, independently of the application's view state.

use crate::editor::{self, Annotation, Document, Point, Rect, Style, Theme};
use image::{
    codecs::png::{PngDecoder, PngEncoder},
    ColorType, DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, Limits, RgbaImage,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub use crate::file_revision::FileRevision;

pub const EXTENSION: &str = "framecraft";
const MAGIC: &[u8; 8] = b"FRAMEDOC";
const VERSION: u32 = 1;
const HEADER_SIZE: u64 = 16;
const MAX_JSON_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const PNG_END: &[u8; 12] = b"\x00\x00\x00\x00IEND\xae\x42\x60\x82";

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "Annotation",
    tag = "kind",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum AnnotationV1 {
    Arrow {
        from: Point,
        to: Point,
        colour: [u8; 4],
        width: f32,
    },
    Rectangle {
        rect: Rect,
        colour: [u8; 4],
        width: u32,
    },
    Highlight {
        rect: Rect,
        colour: [u8; 4],
    },
    Pixelate {
        rect: Rect,
        block_size: u32,
    },
    Freehand {
        points: Vec<Point>,
        colour: [u8; 4],
        width: f32,
    },
    Redact {
        rect: Rect,
    },
    Text {
        position: Point,
        text: String,
        font_size: f32,
        colour: [u8; 4],
        background: Option<[u8; 4]>,
    },
    Step {
        center: Point,
        number: u32,
        radius: f32,
        colour: [u8; 4],
        text_colour: [u8; 4],
    },
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Theme", rename_all = "snake_case")]
enum ThemeV1 {
    Midnight,
    Lagoon,
    Paper,
    Sunset,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Style", deny_unknown_fields)]
struct StyleV1 {
    padding: u32,
    radius: u32,
    shadow: bool,
    #[serde(with = "ThemeV1")]
    theme: Theme,
}

#[derive(Serialize)]
#[serde(transparent)]
struct MarkRef<'a>(#[serde(with = "AnnotationV1")] &'a Annotation);

#[derive(Deserialize)]
#[serde(transparent)]
struct MarkV1(#[serde(with = "AnnotationV1")] Annotation);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordV1<Mark> {
    #[serde(deserialize_with = "Deserialize::deserialize")]
    crop: Option<Rect>,
    annotations: Vec<Mark>,
    #[serde(with = "StyleV1")]
    style: Style,
}

pub fn open(path: &Path) -> Result<Document, String> {
    open_versioned(path).map(|(doc, _)| doc)
}

pub fn open_versioned(path: &Path) -> Result<(Document, FileRevision), String> {
    let metadata = fs::metadata(path).map_err(|err| format!("Could not open document: {err}"))?;
    if !metadata.is_file() {
        return Err("Choose a Framecraft document file.".into());
    }
    let file = File::open(path).map_err(|err| format!("Could not open document: {err}"))?;
    let size = file.metadata().map_err(|err| err.to_string())?.len();
    if size > MAX_FILE_BYTES {
        return Err("This document exceeds the 512 MiB file limit.".into());
    }

    let disk = FileRevision::read(&file).map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(file);
    let mut header = [0_u8; HEADER_SIZE as usize];
    reader
        .read_exact(&mut header)
        .map_err(|err| format!("Could not read the document header: {err}"))?;
    if &header[..8] != MAGIC {
        return Err("Choose a Framecraft document with a valid header.".into());
    }
    let version = u32::from_le_bytes(header[8..12].try_into().unwrap());
    if version != VERSION {
        return Err(format!("This app cannot open document version {version}. Try an updated version of Framecraft."));
    }
    let length = u64::from(u32::from_le_bytes(header[12..16].try_into().unwrap()));
    let png_start = HEADER_SIZE + length;
    if length == 0 || length > MAX_JSON_BYTES || png_start + PNG_END.len() as u64 >= size {
        return Err("The document edit record has an invalid length.".into());
    }

    // The image decoder may finish as soon as it has the pixels. Check the
    // terminal chunk separately so a truncated document cannot appear valid.
    let mut end = [0_u8; PNG_END.len()];
    reader
        .seek(SeekFrom::End(-(PNG_END.len() as i64)))
        .and_then(|_| reader.read_exact(&mut end))
        .map_err(|err| format!("Could not read the end of the source PNG: {err}"))?;
    if &end != PNG_END {
        return Err("The source PNG is incomplete or damaged.".into());
    }

    reader
        .seek(SeekFrom::Start(HEADER_SIZE))
        .map_err(|err| format!("Could not locate the document edits: {err}"))?;
    let record: RecordV1<MarkV1> = serde_json::from_reader((&mut reader).take(length))
        .map_err(|err| format!("Could not read the document edits: {err}"))?;

    let mut limits = Limits::default();
    limits.max_image_width = Some(editor::MAX_DIMENSION);
    limits.max_image_height = Some(editor::MAX_DIMENSION);
    limits.max_alloc = Some(editor::MAX_PIXELS * 8);
    let decoder = PngDecoder::with_limits(reader, limits)
        .map_err(|err| format!("Could not read the source PNG: {err}"))?;
    let (width, height) = decoder.dimensions();
    editor::check_dimensions(width, height)?;
    if decoder.color_type() != ColorType::Rgba8
        || decoder.is_apng().map_err(|err| err.to_string())?
    {
        return Err("The document needs a single RGBA8 source PNG.".into());
    }
    let source = DynamicImage::from_decoder(decoder)
        .map_err(|err| format!("Could not decode the source PNG: {err}"))?
        .into_rgba8();
    let doc = Document {
        source,
        crop: record.crop,
        annotations: record.annotations.into_iter().map(|mark| mark.0).collect(),
        style: record.style,
    };
    editor::validate_document(&doc).map_err(|err| format!("Invalid document edits: {err}"))?;
    if !disk.matches_path(path) {
        return Err("The document changed while opening. Open it again.".into());
    }
    Ok((doc, disk))
}

#[derive(Clone, Copy)]
pub enum SaveMode {
    New,
    Replace(FileRevision),
}

#[derive(Clone, Debug)]
pub struct PublishedDocument {
    pub version: FileRevision,
    pub path: PathBuf,
    pub directory_sync_error: Option<String>,
}
impl PublishedDocument {
    pub(crate) fn confirm(path: PathBuf, version: FileRevision) -> Self {
        let directory_sync_error = sync_parent(&path).err().map(|err| err.to_string());
        Self {
            path,
            version,
            directory_sync_error,
        }
    }

    pub fn retry_directory_sync(&mut self) {
        self.directory_sync_error = self
            .version
            .guard(&self.path)
            .and_then(|_guard| sync_parent(&self.path).map_err(|e| e.to_string()))
            .err();
    }
}

pub(crate) fn sync_parent(path: &Path) -> std::io::Result<()> {
    File::open(directory(path))?.sync_all()
}

pub(crate) fn write_capture(file: &mut File, source: &RgbaImage) -> Result<(), String> {
    write_v1(file, source, None, &[], &Style::unframed())
}

pub fn save(doc: &Document, path: &Path, mode: SaveMode) -> Result<PublishedDocument, String> {
    editor::validate_document(doc)?;
    let mut stage = tempfile::NamedTempFile::new_in(directory(path))
        .map_err(|err| format!("Could not prepare a document save: {err}"))?;
    write_v1(
        stage.as_file_mut(),
        &doc.source,
        doc.crop,
        &doc.annotations,
        &doc.style,
    )?;
    stage
        .as_file()
        .sync_all()
        .map_err(|err| format!("Could not sync the document: {err}"))?;
    let version = FileRevision::read(stage.as_file()).map_err(|err| err.to_string())?;
    let _guard = match mode {
        SaveMode::New => None,
        SaveMode::Replace(expected) => Some(expected.guard(path)?),
    };
    let published = match mode {
        SaveMode::New => stage.persist_noclobber(path),
        SaveMode::Replace(_) => stage.persist(path),
    };
    published.map_err(|err| {
        format!(
            "Could not save the document: {}. Choose Save Document As… to use another path.",
            err.error
        )
    })?;
    Ok(PublishedDocument::confirm(path.to_path_buf(), version))
}

fn directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn write_v1(
    file: &mut File,
    source: &RgbaImage,
    crop: Option<Rect>,
    annotations: &[Annotation],
    style: &Style,
) -> Result<(), String> {
    let mut writer = BufWriter::new(file);
    let record = RecordV1 {
        crop,
        annotations: annotations.iter().map(MarkRef).collect(),
        style: style.clone(),
    };
    writer
        .write_all(MAGIC)
        .and_then(|_| writer.write_all(&VERSION.to_le_bytes()))
        .and_then(|_| writer.write_all(&[0; 4]))
        .map_err(|err| format!("Could not write the document header: {err}"))?;
    serde_json::to_writer(&mut writer, &record)
        .map_err(|err| format!("Could not write the document edits: {err}"))?;
    let length = writer.stream_position().map_err(|err| err.to_string())? - HEADER_SIZE;
    if length > MAX_JSON_BYTES {
        return Err(
            "The document edit record exceeds 64 MiB. Reduce the number of marks or save a PNG."
                .into(),
        );
    }
    PngEncoder::new(&mut writer)
        .write_image(
            source.as_raw(),
            source.width(),
            source.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(|err| format!("Could not write the source PNG: {err}"))?;
    if writer.stream_position().map_err(|err| err.to_string())? > MAX_FILE_BYTES {
        return Err("The document exceeds the 512 MiB file limit.".into());
    }
    writer
        .seek(SeekFrom::Start(12))
        .and_then(|_| writer.write_all(&(length as u32).to_le_bytes()))
        .and_then(|_| writer.flush())
        .map_err(|err| format!("Could not finish writing the document: {err}"))
}
