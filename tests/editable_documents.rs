use framecraft::{
    editable_document::{self, SaveMode},
    editor::{self, Annotation, Document, Point, Rect, Style, Theme},
};
use image::{Rgba, RgbaImage};
use std::fs;

const V1: &[u8] = include_bytes!("fixtures/editable-v1.framecraft");

#[test]
fn fresh_v1_fixture_preserves_the_exact_pixels() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("fixture.framecraft");
    fs::write(&path, V1).unwrap();
    let document = editable_document::open(&path).unwrap();
    assert_eq!(document.source.dimensions(), (2, 2));
    assert_eq!(
        document.source.as_raw(),
        &[0, 10, 20, 255, 30, 40, 50, 128, 60, 70, 80, 0, 90, 100, 110, 255]
    );
    assert!(document.crop.is_none() && document.annotations.is_empty());
    assert_eq!(editor::render(&document).unwrap(), document.source);
}

fn edited_document() -> Document {
    let rect = Rect {
        x: 13,
        y: 11,
        width: 23,
        height: 15,
    };
    let from = Point {
        x: 5.123_456,
        y: 18.5,
    };
    let to = Point { x: 71.75, y: 62.0 };
    let colour = [0, 40, 248, 193];
    Document {
        source: RgbaImage::from_fn(96, 80, |x, y| Rgba([x as u8, y as u8, 128, 255])),
        crop: Some(Rect {
            x: 2,
            y: 3,
            width: 90,
            height: 72,
        }),
        annotations: vec![
            Annotation::Arrow {
                from,
                to,
                colour,
                width: 2.375,
            },
            Annotation::Rectangle {
                rect,
                colour,
                width: 2,
            },
            Annotation::Highlight { rect, colour },
            Annotation::Pixelate {
                rect,
                block_size: 7,
            },
            Annotation::Freehand {
                points: vec![from, to],
                colour,
                width: 1.125,
            },
            Annotation::Redact { rect },
            Annotation::Text {
                position: to,
                text: "Editable β\nlabel".into(),
                font_size: 13.25,
                colour,
                background: Some([224, 231, 240, 245]),
            },
            Annotation::Step {
                center: from,
                number: 27,
                radius: 10.5,
                colour,
                text_colour: [5, 5, 5, 255],
            },
        ],
        style: Style {
            padding: 8,
            radius: 4,
            shadow: true,
            theme: Theme::Paper,
        },
    }
}

#[test]
fn moved_document_reopens_with_identical_marks_and_output_and_can_be_edited() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("original.framecraft");
    let moved = root.path().join("moved.framecraft");
    let mut expected = edited_document();
    let rendered = editor::render(&expected).unwrap();
    let receipt = editable_document::save(&expected, &path, SaveMode::New).unwrap();
    assert_eq!(receipt.path, path);
    assert!(receipt.directory_sync_error.is_none());
    fs::rename(path, &moved).unwrap();
    let (mut reopened, version) = editable_document::open_versioned(&moved).unwrap();
    assert_eq!(reopened.source, expected.source);
    assert_eq!(reopened.crop, expected.crop);
    assert_eq!(reopened.annotations, expected.annotations);
    assert_eq!(editor::render(&reopened).unwrap(), rendered);
    let Annotation::Text { text, .. } = &mut reopened.annotations[6] else {
        panic!("Editable text was not restored");
    };
    *text = "Revised label".into();
    reopened.crop.take();
    expected.annotations.clone_from(&reopened.annotations);
    expected.crop = None;
    editable_document::save(&reopened, &moved, SaveMode::Replace(version)).unwrap();
    let reopened = editable_document::open(&moved).unwrap();
    assert_eq!(reopened.annotations, expected.annotations);
    assert_eq!(
        editor::render(&reopened).unwrap(),
        editor::render(&expected).unwrap()
    );
}

#[test]
fn rejects_corrupt_versions_lengths_and_png_tail() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("fixture.framecraft");
    for (bytes, message) in [
        (&b"NOTADOC"[..], ""),
        (&V1[..V1.len() - 4], "PNG"),
        (&V1[..24], "length"),
    ] {
        fs::write(&path, bytes).unwrap();
        assert!(editable_document::open(&path)
            .unwrap_err()
            .contains(message));
    }
    let mut invalid = V1.to_vec();
    invalid[8] = 2;
    fs::write(&path, invalid).unwrap();
    assert!(editable_document::open(&path)
        .unwrap_err()
        .contains("version 2"));
    let mut invalid = V1.to_vec();
    invalid[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    fs::write(&path, invalid).unwrap();
    assert!(editable_document::open(&path)
        .unwrap_err()
        .contains("length"));
}

#[test]
fn failed_save_and_name_collision_leave_the_prior_document_intact() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("capture.framecraft");
    fs::write(&path, V1).unwrap();
    let mut expected = edited_document();
    assert!(editable_document::save(&expected, &path, SaveMode::New).is_err());
    expected.crop.as_mut().unwrap().width = u32::MAX;
    assert!(editable_document::save(
        &expected,
        &path,
        SaveMode::Replace(editable_document::open_versioned(&path).unwrap().1)
    )
    .is_err());
    assert_eq!(fs::read(&path).unwrap(), V1);
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    let missing = root.path().join("missing").join("capture.framecraft");
    assert!(editable_document::save(&edited_document(), &missing, SaveMode::New).is_err());
}

#[test]
fn rejects_invalid_edit_records_without_touching_the_file() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("fixture.framecraft");
    let length = u32::from_le_bytes(V1[12..16].try_into().unwrap()) as usize;
    let png = &V1[16 + length..];
    for edits in [
        br#"{"annotations":[],"style":{"padding":0,"radius":0,"shadow":false,"theme":"lagoon"}}"#.as_slice(),
        br#"{"crop":{"x":1,"y":0,"width":2,"height":2},"annotations":[],"style":{"padding":0,"radius":0,"shadow":false,"theme":"lagoon"}}"#.as_slice(),
        br#"{"crop":null,"annotations":[{"kind":"layer"}],"style":{"padding":0,"radius":0,"shadow":false,"theme":"lagoon"}}"#.as_slice(),
    ] {
        let mut invalid = V1[..12].to_vec();
        invalid.extend_from_slice(&(edits.len() as u32).to_le_bytes());
        invalid.extend_from_slice(edits);
        invalid.extend_from_slice(png);
        fs::write(&path, &invalid).unwrap();
        assert!(editable_document::open(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), invalid);
    }
}

#[test]
fn failed_publication_cleans_up_the_stage() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("occupied.framecraft");
    fs::create_dir(&path).unwrap();
    let marker = path.join("untouched");
    fs::write(&marker, b"existing").unwrap();
    assert!(editable_document::save(&edited_document(), &path, SaveMode::New).is_err());
    assert_eq!(fs::read(&marker).unwrap(), b"existing");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn changed_or_missing_document_is_not_replaced_or_confirmed() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("v.framecraft");
    let mut saved = editable_document::save(&edited_document(), &path, SaveMode::New).unwrap();
    let (doc, v) = editable_document::open_versioned(&path).unwrap();
    let new = editable_document::save(&doc, &path, SaveMode::Replace(v)).unwrap();
    assert!(editable_document::save(&doc, &path, SaveMode::Replace(v)).is_err());
    saved.directory_sync_error = Some("injected".into());
    saved.retry_directory_sync();
    assert!(saved.directory_sync_error.is_some());
    let mut changed = fs::read(&path).unwrap();
    changed[20] ^= 1;
    fs::write(&path, &changed).unwrap();
    assert!(editable_document::save(&doc, &path, SaveMode::Replace(new.version)).is_err());
    assert_eq!(fs::read(&path).unwrap(), changed);
    fs::remove_file(&path).unwrap();
    assert!(editable_document::save(&doc, &path, SaveMode::Replace(new.version)).is_err());
    assert!(!path.exists());
}
