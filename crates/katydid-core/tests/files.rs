//! The file-level layer every frontend shares.

mod common;

use std::path::Path;

use katydid_core::files::{self, HideRequest, NoteSource};
use katydid_core::{Cipher, Compression, Error, Format, MediaType, Mode, Note, Revealed};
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
    let saved = files::save_note(&found, None, &out_dir, false).unwrap();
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

    let note = Revealed {
        note: Note::text("t"),
        cipher: Cipher::None,
        compression: Compression::None,
        media_type: MediaType::TEXT,
        mode: Mode::Lsb,
        detail: None,
    };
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
    assert!(matches!(files::hide_file(&req), Err(Error::Incomplete(_))));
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
        p("a/photo-copy.webp")
    );
    // The name is plain on purpose: it must not say what made the file.
    for format in Format::ALL {
        let ext = format.codec().extensions()[0];
        let out = files::default_output(&p(&format!("x.{ext}")), format);
        assert_eq!(out, p(&format!("x-copy.{ext}")));
        assert!(!out.to_string_lossy().contains("katydid"));
    }
    // Either spelling of one format counts as the cover's own, and is kept.
    assert_eq!(
        files::default_output(&p("a/photo.jpeg"), Format::Jpeg),
        p("a/photo-copy.jpeg")
    );
    assert_eq!(
        files::default_output(&p("scan.TIF"), Format::Tiff),
        p("scan-copy.TIF")
    );
    assert_eq!(
        files::default_output(&p("photo"), Format::Avif),
        p("photo.avif")
    );
}

// --- the storage boundary, the form, and the report --------------------------

use katydid_core::files::HideForm;
use katydid_core::report;
use katydid_core::storage::{Disk, Memory, Sink, Source};

fn form(cover: &str, output: &str) -> HideForm {
    HideForm {
        cover: cover.into(),
        output: output.into(),
        note: NoteSource::Text("x".into()),
        password: Zeroizing::new(b"pw".to_vec()),
        options: common::fast(),
        overwrite: false,
    }
}

#[test]
fn the_services_run_entirely_in_memory() {
    // No filesystem at all: the same code path the frontends use, against a
    // store that lives in the test.
    let store = Memory::new();
    store.insert("in/cover.png", common::png(96, 64));
    let request = form("in/cover.png", "").plan().unwrap();
    assert_eq!(
        request.output,
        Path::new("in/cover.webp"),
        "the default output sits beside the cover"
    );

    let report = files::hide_with(&store, &store, &request).unwrap();
    assert_eq!((report.width, report.height), (96, 64));
    assert_eq!(
        store.paths(),
        [Path::new("in/cover.png"), Path::new("in/cover.webp")]
    );

    let found = files::reveal_with(&store, Path::new("in/cover.webp"), b"pw").unwrap();
    assert_eq!(found.note.as_text(), Some("x"));
    let saved = files::save_note_with(&store, &found, None, Path::new("out"), false).unwrap();
    assert_eq!(saved, Path::new("out/note.txt"));
    assert_eq!(store.get("out/note.txt").unwrap(), b"x");

    // The same rules as on disk: no silent overwrite, and never the cover.
    assert!(matches!(
        files::hide_with(&store, &store, &request),
        Err(Error::Exists(_))
    ));
    let onto_cover = HideForm {
        overwrite: true,
        ..form("in/cover.webp", "in/cover.webp")
    }
    .plan()
    .unwrap();
    assert!(matches!(
        files::hide_with(&store, &store, &onto_cover),
        Err(Error::Incomplete(_))
    ));
}

#[test]
fn a_failed_write_leaves_nothing_behind_and_reports_the_path() {
    let store = Memory::new();
    store.insert("cover.png", common::png(96, 64));
    store.fail_writes_to("cover.webp");
    let request = form("cover.png", "").plan().unwrap();
    let error = files::hide_with(&store, &store, &request).unwrap_err();
    assert!(matches!(error, Error::Io(_)), "{error}");
    assert!(error.to_string().contains("cover.webp"), "{error}");
    assert_eq!(store.paths(), [Path::new("cover.png")], "no partial output");
}

#[test]
fn the_form_is_checked_once_with_one_wording() {
    let message = |form: HideForm| form.plan().unwrap_err().to_string();
    assert_eq!(message(form("", "")), "Choose a cover image.");
    assert_eq!(message(form("  ", "")), "Choose a cover image.");
    assert_eq!(
        message(HideForm {
            password: Zeroizing::new(Vec::new()),
            ..form("c.png", "")
        }),
        "AES-256-GCM (standard) needs a password (or set the cipher to None)."
    );
    assert_eq!(
        message(form("c.png", "out.png")),
        "The output must end in .webp to match the format."
    );
    assert_eq!(
        message(HideForm {
            note: NoteSource::File("".into()),
            ..form("c.png", "")
        }),
        "Choose a file to hide."
    );
    let avif_lsb = HideForm {
        options: katydid_core::HideOptions {
            format: Format::Avif,
            ..common::fast()
        },
        ..form("c.png", "")
    };
    assert!(matches!(avif_lsb.plan(), Err(Error::Unsupported(_))));

    // What passes: defaults filled in, paths tidied.
    let plan = form(" pics/c.png ", "").plan().unwrap();
    assert_eq!(
        (plan.cover.as_path(), plan.output.as_path()),
        (Path::new("pics/c.png"), Path::new("pics/c.webp"))
    );
    let plan = form("c.webp", "").plan().unwrap();
    assert_eq!(
        plan.output,
        Path::new("c-copy.webp"),
        "never the cover itself"
    );
    let plan = form("c.png", "elsewhere/o.webp").plan().unwrap();
    assert_eq!(plan.output, Path::new("elsewhere/o.webp"));
    // No password is fine when nothing is encrypted.
    let open = HideForm {
        password: Zeroizing::new(Vec::new()),
        options: katydid_core::HideOptions {
            cipher: Cipher::None,
            ..common::fast()
        },
        ..form("c.png", "")
    };
    assert!(open.plan().is_ok());
    // But no cipher with a password: it would protect nothing.
    let pretend = HideForm {
        options: katydid_core::HideOptions {
            cipher: Cipher::None,
            ..common::fast()
        },
        ..form("c.png", "")
    };
    assert_eq!(
        message(pretend),
        "With the cipher set to None the note is not encrypted, so it takes no password: clear the password, or choose a cipher."
    );
}

#[test]
fn a_typed_path_has_its_home_expanded() {
    assert_eq!(
        files::expand("  plain/path.png "),
        Path::new("plain/path.png")
    );
    if let Some(home) = std::env::var_os("HOME") {
        assert_eq!(
            files::expand("~/Pictures/a.png"),
            Path::new(&home).join("Pictures/a.png")
        );
    }
    // Only a leading ~/ means home.
    assert_eq!(files::expand("a/~/b"), Path::new("a/~/b"));
    assert_eq!(files::expand("~user/x"), Path::new("~user/x"));
    assert!(
        matches!(files::required("", "Missing."), Err(Error::Incomplete(m)) if m == "Missing.")
    );
}

#[test]
fn disk_writes_are_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("out.webp");
    let listing = || {
        let mut names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };

    // A write lands whole, replaces what was there, and leaves no temporary.
    Disk.write(&target, b"first").unwrap();
    Disk.write(&target, b"second, and longer").unwrap();
    assert_eq!(Disk.read(&target).unwrap(), b"second, and longer");
    assert_eq!(listing(), ["out.webp"]);

    // A write that cannot complete (the destination is a directory, so the
    // final rename fails) leaves the destination as it was and cleans up.
    let blocked = dir.path().join("blocked");
    std::fs::create_dir(&blocked).unwrap();
    std::fs::write(blocked.join("keep"), b"precious").unwrap();
    assert!(Disk.write(&blocked, b"would clobber").is_err());
    assert_eq!(std::fs::read(blocked.join("keep")).unwrap(), b"precious");
    assert_eq!(
        listing(),
        ["blocked", "out.webp"],
        "the temporary file was removed"
    );

    // A destination whose directory does not exist fails cleanly too.
    assert!(Disk
        .write(&dir.path().join("missing/dir/x.webp"), b"x")
        .is_err());
    assert_eq!(listing(), ["blocked", "out.webp"]);

    // Same-file detection sees through different spellings of one path.
    assert!(Disk.same(&target, &dir.path().join("./out.webp")));
    assert!(!Disk.same(&target, &dir.path().join("other.webp")));
    assert!(Disk.exists(&target) && !Disk.exists(&dir.path().join("other.webp")));
}

#[test]
fn a_file_planted_where_the_temporary_goes_never_receives_the_bytes() {
    // The temporary once had a predictable name, so someone who could write
    // to the directory could plant a link there in advance and have the
    // image or note written through it. Plant links at every name the old
    // scheme would have used for this process: none of them is followed,
    // and the write still lands.
    let dir = tempfile::tempdir().unwrap();
    let victim = dir.path().join("victim");
    std::fs::write(&victim, b"untouched").unwrap();
    let pid = std::process::id();
    #[cfg(unix)]
    for name in [
        format!(".out.webp.katydid-{pid}.tmp"),
        format!(".note.txt.katydid-{pid}.tmp"),
    ] {
        std::os::unix::fs::symlink(&victim, dir.path().join(name)).unwrap();
    }
    Disk.write(&dir.path().join("out.webp"), b"image").unwrap();
    Disk.write_private(&dir.path().join("note.txt"), b"secret")
        .unwrap();
    assert_eq!(std::fs::read(&victim).unwrap(), b"untouched");
    assert_eq!(
        std::fs::read(dir.path().join("note.txt")).unwrap(),
        b"secret"
    );
    // And the temporary's name never says what made it.
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            !name.contains("katydid") || name.contains(&pid.to_string()),
            "{name}"
        );
    }
}

#[test]
fn a_revealed_note_is_saved_for_its_owner_alone() {
    // In memory: the service asks for a private write.
    let store = Memory::new();
    let found = Revealed {
        note: Note::text("the secret"),
        cipher: Cipher::Aes256Gcm,
        compression: Compression::None,
        media_type: MediaType::detect(b"the secret", None),
        mode: Mode::Lsb,
        detail: None,
    };
    let path = files::save_note_with(&store, &found, None, Path::new("out"), false).unwrap();
    assert!(store.is_private(&path));

    // On disk: readable and writable by the owner, by no one else.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = files::save_note(&found, None, dir.path(), false).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{mode:o}");
    }
}

#[test]
fn the_reports_say_the_same_thing_for_every_frontend() {
    let store = Memory::new();
    store.insert("cover.png", common::png(320, 240));
    let robust = HideForm {
        options: katydid_core::HideOptions {
            mode: Mode::Robust,
            quality: 50,
            cipher: Cipher::None,
            ..common::fast()
        },
        password: Zeroizing::new(Vec::new()),
        ..form("cover.png", "")
    }
    .plan()
    .unwrap();
    let hidden = files::hide_with(&store, &store, &robust).unwrap();
    let lines = report::hide_lines(&hidden, &robust.output, &robust.options);
    assert_eq!(lines[0], "Hidden in cover.webp");
    assert!(
        lines[1].starts_with("Used ")
            && lines[1].ends_with("bytes (Lossy (robust), None (unencrypted))"),
        "{lines:?}"
    );
    assert_eq!(
        lines[2],
        "Note: plain text (text/plain), 1 bytes, stored uncompressed"
    );
    assert_eq!(lines[3], "Written at quality 50, strength 2");
    assert_eq!(
        lines[4],
        "Quality or strength was raised so the note survives encoding."
    );
    assert!(report::was_escalated(&hidden, &robust.options));

    let found = files::reveal_with(&store, &robust.output, b"").unwrap();
    assert_eq!(
        report::reveal_lines(&found),
        [
            "Found a note: Lossy (robust), strength 2, None (unencrypted)",
            "plain text (text/plain), stored uncompressed"
        ]
    );
    assert_eq!(
        report::saved_line(&found, Path::new("note.txt")),
        "Saved 1 bytes to note.txt"
    );

    let info = katydid_core::inspect(&store.get("cover.png").unwrap()).unwrap();
    let lines = report::inspect_lines(&info);
    assert_eq!(lines[0], "PNG  320 x 240");
    assert!(lines
        .iter()
        .any(|l| l.contains("Lossless, 1 bit(s) per sample") && l.contains("28800")));
    assert_eq!(
        lines.last().unwrap().trim(),
        "Container                        unlimited"
    );
}

// --- removing a note, at file level -------------------------------------------

use katydid_core::files::{RemoveForm, RemoveTarget};

fn remove_form(image: &str, target: RemoveTarget) -> RemoveForm {
    RemoveForm {
        image: image.into(),
        target,
        password: Zeroizing::new(b"pw".to_vec()),
        quality: 90,
        overwrite: false,
    }
}

/// A store holding `photo.webp` with a note in it.
fn store_with_note() -> Memory {
    let store = Memory::new();
    store.insert("cover.png", common::png(96, 64));
    let request = form("cover.png", "photo.webp").plan().unwrap();
    files::hide_with(&store, &store, &request).unwrap();
    store
}

#[test]
fn a_note_is_removed_to_a_copy_or_in_place_as_the_user_chooses() {
    // A copy: the original keeps its note, the copy has none.
    let store = store_with_note();
    let original = store.get("photo.webp").unwrap();
    let request = remove_form("photo.webp", RemoveTarget::SaveAs(String::new()))
        .plan()
        .unwrap();
    assert_eq!(
        request.output,
        Path::new("photo-clean.webp"),
        "the default name for a copy"
    );
    let report = files::remove_with(&store, &store, &request).unwrap();
    assert_eq!(report.removed, [Mode::Lsb]);
    assert_eq!(
        store.get("photo.webp").unwrap(),
        original,
        "the original is untouched"
    );
    assert!(files::reveal_with(&store, Path::new("photo.webp"), b"pw").is_ok());
    assert!(matches!(
        files::reveal_with(&store, Path::new("photo-clean.webp"), b"pw"),
        Err(Error::NothingFound)
    ));
    assert_eq!(
        report::remove_lines(&report, &request.output, false),
        [
            "Removed the note; saved a clean copy to photo-clean.webp",
            "It was hidden in: Lossless (pixel LSB)",
            "Only the bits that carried the note were changed.",
        ]
    );

    // In place: the original is replaced.
    let store = store_with_note();
    let request = remove_form("photo.webp", RemoveTarget::InPlace)
        .plan()
        .unwrap();
    assert!(request.in_place);
    let report = files::remove_with(&store, &store, &request).unwrap();
    assert!(matches!(
        files::reveal_with(&store, Path::new("photo.webp"), b"pw"),
        Err(Error::NothingFound)
    ));
    assert_eq!(
        store.paths(),
        [Path::new("cover.png"), Path::new("photo.webp")],
        "no second file"
    );
    assert_eq!(
        report::remove_lines(&report, &request.output, true)[0],
        "Removed the note from photo.webp"
    );
}

#[test]
fn removal_writes_nothing_unless_a_note_was_removed() {
    let store = store_with_note();
    let original = store.get("photo.webp").unwrap();
    let wrong = RemoveForm {
        password: Zeroizing::new(b"wrong".to_vec()),
        ..remove_form("photo.webp", RemoveTarget::InPlace)
    };
    assert!(matches!(
        files::remove_with(&store, &store, &wrong.plan().unwrap()),
        Err(Error::NothingFound)
    ));
    assert_eq!(
        store.get("photo.webp").unwrap(),
        original,
        "a wrong password must not touch the file"
    );

    // A copy is not written either, on any failure.
    for form in [
        RemoveForm {
            password: Zeroizing::new(b"wrong".to_vec()),
            ..remove_form("photo.webp", RemoveTarget::SaveAs("out.webp".into()))
        },
        remove_form("missing.webp", RemoveTarget::SaveAs("out.webp".into())),
        remove_form("cover.png", RemoveTarget::SaveAs("out.webp".into())),
        // The image is a WebP, so the copy cannot be called .avif.
        remove_form("photo.webp", RemoveTarget::SaveAs("out.avif".into())),
    ] {
        assert!(files::remove_with(&store, &store, &form.plan().unwrap()).is_err());
    }
    assert_eq!(
        store.paths(),
        [Path::new("cover.png"), Path::new("photo.webp")]
    );

    // A failed write of an in-place removal leaves the original whole.
    store.fail_writes_to("photo.webp");
    let request = remove_form("photo.webp", RemoveTarget::InPlace)
        .plan()
        .unwrap();
    assert!(matches!(
        files::remove_with(&store, &store, &request),
        Err(Error::Io(_))
    ));
    assert_eq!(store.get("photo.webp").unwrap(), original);
}

#[test]
fn a_copy_never_lands_on_the_original_or_on_another_file_unasked() {
    let store = store_with_note();
    let message = |form: RemoveForm| {
        files::remove_with(&store, &store, &form.plan().unwrap())
            .unwrap_err()
            .to_string()
    };
    // Naming the original as the "copy" is not the same as choosing to overwrite it.
    assert!(message(remove_form(
        "photo.webp",
        RemoveTarget::SaveAs("photo.webp".into())
    ))
    .contains("overwrite the original"));
    store.insert("taken.webp", b"precious".to_vec());
    assert!(message(remove_form(
        "photo.webp",
        RemoveTarget::SaveAs("taken.webp".into())
    ))
    .contains("already exists"));
    assert_eq!(store.get("taken.webp").unwrap(), b"precious");
    let allowed = RemoveForm {
        overwrite: true,
        ..remove_form("photo.webp", RemoveTarget::SaveAs("taken.webp".into()))
    };
    files::remove_with(&store, &store, &allowed.plan().unwrap()).unwrap();
    assert_ne!(store.get("taken.webp").unwrap(), b"precious");

    assert_eq!(
        remove_form("", RemoveTarget::InPlace)
            .plan()
            .unwrap_err()
            .to_string(),
        "Choose an image to remove the note from."
    );
    assert_eq!(
        message(remove_form(
            "photo.webp",
            RemoveTarget::SaveAs("out.avif".into())
        )),
        "The output must end in .webp, like the image."
    );
}

#[test]
fn the_removal_report_describes_what_each_mode_cost() {
    let report = |removed: Vec<Mode>, quality| katydid_core::RemoveReport {
        format: Format::WebP,
        removed,
        width: 1,
        height: 1,
        quality,
    };
    let lines = report::remove_lines(&report(vec![Mode::Meta], None), Path::new("a.webp"), true);
    assert_eq!(lines[2], "The picture itself was not touched.");
    let lines = report::remove_lines(
        &report(vec![Mode::Robust], Some(85)),
        Path::new("a.webp"),
        true,
    );
    assert_eq!(
        lines[2],
        "The image was encoded again at quality 85, which costs a little detail."
    );
    let lines = report::remove_lines(
        &report(vec![Mode::Meta, Mode::Lsb], None),
        Path::new("a.webp"),
        false,
    );
    assert_eq!(
        lines[1],
        "It was hidden in: Container (metadata), then Lossless (pixel LSB)"
    );
}

#[test]
fn the_output_format_follows_the_covers_name() {
    let of = |name: &str| files::format_for_cover(Path::new(name));
    assert_eq!(of("a/photo.png"), Format::Png);
    assert_eq!(of("photo.JPG"), Format::Jpeg);
    assert_eq!(of("photo.jpeg"), Format::Jpeg);
    assert_eq!(of("photo.avif"), Format::Avif);
    assert_eq!(of("scan.tif"), Format::Tiff);
    assert_eq!(of("photo.webp"), Format::WebP);
    // Nothing katydid writes: the default.
    for name in ["photo", "photo.gif", "photo.bmp", ""] {
        assert_eq!(of(name), Format::default(), "{name:?}");
    }
    // JPEG XL only where its encoder was found.
    let jxl = Format::Jxl.codec().missing().is_none();
    assert_eq!(
        of("photo.jxl"),
        if jxl { Format::Jxl } else { Format::default() }
    );
}
