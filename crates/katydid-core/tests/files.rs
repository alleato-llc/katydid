//! The file-level layer every frontend shares.

mod common;

use std::path::Path;

use katydid_core::files::{self, HideRequest, NoteSource};
use katydid_core::{Error, Format, Note};
use zeroize::Zeroizing;

fn request(dir: &Path, note: NoteSource) -> HideRequest {
    let cover = dir.join("cover.png");
    std::fs::write(&cover, common::png(96, 64)).unwrap();
    HideRequest {
        cover,
        output: dir.join("out.webp"),
        note,
        password: Zeroizing::new(b"pw".to_vec()),
        options: common::fast(),
        overwrite: false,
    }
}

#[test]
fn hide_and_reveal_through_files() {
    let dir = tempfile::tempdir().unwrap();
    let req = request(dir.path(), NoteSource::Text("on disk".into()));
    let report = files::hide_file(&req).unwrap();
    assert_eq!((report.width, report.height), (96, 64));
    let found = files::reveal_file(&req.output, b"pw").unwrap();
    assert_eq!(found.note.as_text(), Some("on disk"));
}

#[test]
fn a_file_note_is_restored_under_its_own_name() {
    let dir = tempfile::tempdir().unwrap();
    let secret = dir.path().join("plans.txt");
    std::fs::write(&secret, b"the plans").unwrap();
    let req = request(dir.path(), NoteSource::File(secret));
    files::hide_file(&req).unwrap();

    let found = files::reveal_file(&req.output, b"pw").unwrap();
    let out_dir = dir.path().join("restored");
    std::fs::create_dir(&out_dir).unwrap();
    let saved = files::save_note(&found.note, None, &out_dir, false).unwrap();
    assert_eq!(saved, out_dir.join("plans.txt"));
    assert_eq!(std::fs::read(&saved).unwrap(), b"the plans");
}

#[test]
fn nothing_is_overwritten_unless_asked() {
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(dir.path(), NoteSource::Text("x".into()));
    std::fs::write(&req.output, b"precious").unwrap();
    assert!(matches!(files::hide_file(&req), Err(Error::Exists(_))));
    assert_eq!(std::fs::read(&req.output).unwrap(), b"precious");
    req.overwrite = true;
    files::hide_file(&req).unwrap();
    assert_ne!(std::fs::read(&req.output).unwrap(), b"precious");

    let note = Note::text("t");
    let saved = files::save_note(&note, None, dir.path(), false).unwrap();
    assert_eq!(saved, dir.path().join("note.txt"));
    assert!(files::save_note(&note, None, dir.path(), false).is_err());
    files::save_note(&note, None, dir.path(), true).unwrap();
    let exact = dir.path().join("chosen.dat");
    assert_eq!(
        files::save_note(&note, Some(&exact), dir.path(), false).unwrap(),
        exact
    );
}

#[test]
fn the_cover_is_never_overwritten_even_when_overwriting_is_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(dir.path(), NoteSource::Text("x".into()));
    let original = std::fs::read(&req.cover).unwrap();
    req.output = req.cover.clone();
    req.overwrite = true;
    assert!(matches!(
        files::hide_file(&req),
        Err(Error::InvalidOption(_))
    ));
    assert_eq!(std::fs::read(&req.cover).unwrap(), original);
}

#[test]
fn missing_files_name_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(dir.path(), NoteSource::File(dir.path().join("absent.txt")));
    let err = files::hide_file(&req).unwrap_err().to_string();
    assert!(err.contains("absent.txt"), "{err}");
    req.note = NoteSource::Text("x".into());
    req.cover = dir.path().join("no-cover.png");
    assert!(files::hide_file(&req)
        .unwrap_err()
        .to_string()
        .contains("no-cover.png"));
    assert!(files::reveal_file(&dir.path().join("gone.webp"), b"")
        .unwrap_err()
        .to_string()
        .contains("gone.webp"));
    assert!(
        !req.output.exists(),
        "a failed hide must not leave an output behind"
    );
}

#[test]
fn default_output_follows_the_format_and_never_names_the_cover() {
    let p = |s: &str| Path::new(s).to_path_buf();
    assert_eq!(
        files::default_output(&p("a/photo.png"), Format::WebP),
        p("a/photo.webp")
    );
    assert_eq!(
        files::default_output(&p("a/photo.png"), Format::Avif),
        p("a/photo.avif")
    );
    assert_eq!(
        files::default_output(&p("a/photo.webp"), Format::WebP),
        p("a/photo-katydid.webp")
    );
    assert_eq!(
        files::default_output(&p("photo"), Format::Avif),
        p("photo.avif")
    );
}
