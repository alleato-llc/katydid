//! Hide then reveal, across every format, mode and cipher.

mod common;

use common::{fast, png};
use katydid_core::{hide, reveal, Cipher, Error, Format, HideOptions, Mode, Note};

const PW: &[u8] = b"correct horse";

fn supported() -> Vec<(Format, Mode)> {
    let mut out = Vec::new();
    for format in Format::writable() {
        for mode in Mode::ALL {
            if katydid_core::check_supported(format, mode).is_ok() {
                out.push((format, mode));
            }
        }
    }
    out
}

#[test]
fn the_supported_matrix_is_what_the_docs_say() {
    // JPEG XL is offered only where libjxl was found when this runs.
    let mut expected = vec![
        (Format::WebP, Mode::Lsb),
        (Format::WebP, Mode::Robust),
        (Format::WebP, Mode::Meta),
        (Format::Avif, Mode::Robust),
        (Format::Avif, Mode::Meta),
        (Format::Png, Mode::Lsb),
        (Format::Png, Mode::Meta),
        (Format::Jpeg, Mode::Robust),
        (Format::Jpeg, Mode::Meta),
        (Format::Tiff, Mode::Lsb),
        (Format::Tiff, Mode::Meta),
    ];
    if Format::Jxl.codec().missing().is_none() {
        expected.extend(Mode::ALL.map(|mode| (Format::Jxl, mode)));
    }
    assert_eq!(supported(), expected);
}

#[test]
fn text_round_trips_in_every_format_and_mode() {
    let cover = png(320, 240);
    let note = Note::text("meet at the old oak, noon. Bring the ledger. ünïcödé ✓");
    for (format, mode) in supported() {
        let opts = HideOptions {
            format,
            mode,
            ..fast()
        };
        let hidden =
            hide(&cover, &note, PW, &opts).unwrap_or_else(|e| panic!("{format:?} {mode:?}: {e}"));
        assert_eq!(
            Format::sniff(&hidden.bytes),
            Some(format),
            "{format:?} {mode:?}"
        );
        assert_eq!((hidden.report.width, hidden.report.height), (320, 240));
        let found =
            reveal(&hidden.bytes, PW).unwrap_or_else(|e| panic!("{format:?} {mode:?}: {e}"));
        assert_eq!(found.note, note, "{format:?} {mode:?}");
        assert_eq!(found.mode, mode);
        assert_eq!(found.cipher, Cipher::Aes256Gcm);
    }
}

#[test]
fn every_cipher_round_trips() {
    let cover = png(160, 120);
    let note = Note::text("one note, seven locks");
    for cipher in Cipher::ALL {
        let password: &[u8] = if cipher.needs_password() { PW } else { b"" };
        let hidden = hide(&cover, &note, password, &HideOptions { cipher, ..fast() })
            .unwrap_or_else(|e| panic!("{cipher:?}: {e}"));
        let found = reveal(&hidden.bytes, password).unwrap_or_else(|e| panic!("{cipher:?}: {e}"));
        assert_eq!(found.note, note, "{cipher:?}");
        assert_eq!(found.cipher, cipher);
    }
}

#[test]
fn overhead_matches_what_each_cipher_actually_adds() {
    let cover = png(160, 120);
    for cipher in Cipher::ALL {
        let password: &[u8] = if cipher.needs_password() { PW } else { b"" };
        let hidden = hide(
            &cover,
            &Note::text(""),
            password,
            &HideOptions { cipher, ..fast() },
        )
        .unwrap();
        assert_eq!(
            hidden.report.embedded_bytes,
            katydid_core::overhead(cipher),
            "{cipher:?}"
        );
    }
}

#[test]
fn a_file_note_keeps_its_name_and_bytes() {
    let data: Vec<u8> = (0..4000u32).map(|i| (i * 7 % 251) as u8).collect();
    let note = Note::file("ledger.bin", data.clone());
    let hidden = hide(&png(160, 120), &note, PW, &fast()).unwrap();
    let found = reveal(&hidden.bytes, PW).unwrap();
    assert_eq!(found.note.file_name(), Some("ledger.bin"));
    assert_eq!(found.note.data, data);
}

#[test]
fn a_file_name_cannot_carry_a_path() {
    for hostile in [
        "../../etc/passwd",
        "/etc/passwd",
        "..\\..\\boot.ini",
        "a/b/../passwd",
    ] {
        let hidden = hide(
            &png(64, 64),
            &Note::file(hostile, vec![1, 2, 3]),
            PW,
            &fast(),
        )
        .unwrap();
        let name = reveal(&hidden.bytes, PW)
            .unwrap()
            .note
            .file_name()
            .unwrap()
            .to_string();
        assert!(
            !name.contains('/') && !name.contains('\\') && name != "..",
            "{hostile} -> {name}"
        );
    }
    let hidden = hide(&png(64, 64), &Note::file("..", vec![1]), PW, &fast()).unwrap();
    assert_eq!(
        reveal(&hidden.bytes, PW).unwrap().note.file_name(),
        Some("note.bin")
    );
}

#[test]
fn the_wrong_password_finds_nothing() {
    let cover = png(320, 240);
    for (format, mode) in supported() {
        let hidden = hide(
            &cover,
            &Note::text("secret"),
            PW,
            &HideOptions {
                format,
                mode,
                ..fast()
            },
        )
        .unwrap();
        assert!(
            matches!(reveal(&hidden.bytes, b"wrong"), Err(Error::NothingFound)),
            "{format:?} {mode:?}"
        );
        assert!(matches!(
            reveal(&hidden.bytes, b""),
            Err(Error::NothingFound)
        ));
    }
}

#[test]
fn a_clean_image_holds_nothing() {
    assert!(matches!(
        reveal(&png(160, 120), PW),
        Err(Error::NothingFound)
    ));
    assert!(matches!(
        reveal(&png(160, 120), b""),
        Err(Error::NothingFound)
    ));
}

#[test]
fn bytes_that_are_not_an_image_are_an_image_error() {
    assert!(matches!(
        reveal(b"definitely not an image", PW),
        Err(Error::Image(_))
    ));
    assert!(matches!(
        hide(b"nope", &Note::text("x"), PW, &fast()),
        Err(Error::Image(_))
    ));
}

#[test]
fn an_unencrypted_note_needs_no_password() {
    let opts = HideOptions {
        cipher: Cipher::None,
        ..fast()
    };
    let hidden = hide(&png(160, 120), &Note::text("in the clear"), b"", &opts).unwrap();
    assert_eq!(
        reveal(&hidden.bytes, b"").unwrap().note.as_text(),
        Some("in the clear")
    );
}

#[test]
fn an_unencrypted_note_can_still_be_keyed_by_a_password() {
    // Cipher::None with a password: not encrypted, but placed where only the
    // password finds it.
    let opts = HideOptions {
        cipher: Cipher::None,
        ..fast()
    };
    let hidden = hide(&png(160, 120), &Note::text("scattered"), PW, &opts).unwrap();
    assert!(matches!(
        reveal(&hidden.bytes, b""),
        Err(Error::NothingFound)
    ));
    assert_eq!(
        reveal(&hidden.bytes, PW).unwrap().note.as_text(),
        Some("scattered")
    );
}

#[test]
fn a_cipher_without_a_password_is_refused() {
    for cipher in Cipher::ALL.into_iter().filter(|c| c.needs_password()) {
        let err = hide(
            &png(64, 64),
            &Note::text("x"),
            b"",
            &HideOptions { cipher, ..fast() },
        )
        .unwrap_err();
        assert!(matches!(err, Error::InvalidOption(_)), "{cipher:?}: {err}");
    }
}

#[test]
fn an_empty_note_round_trips() {
    let hidden = hide(&png(64, 64), &Note::text(""), PW, &fast()).unwrap();
    assert_eq!(reveal(&hidden.bytes, PW).unwrap().note.as_text(), Some(""));
}

#[test]
fn out_of_range_options_are_refused() {
    let cover = png(64, 64);
    let note = Note::text("x");
    for opts in [
        HideOptions {
            lsb_bits: 0,
            ..fast()
        },
        HideOptions {
            lsb_bits: 3,
            ..fast()
        },
        HideOptions {
            quality: 0,
            ..fast()
        },
        HideOptions {
            quality: 101,
            ..fast()
        },
        HideOptions {
            strength: 0,
            ..fast()
        },
        HideOptions {
            strength: 4,
            ..fast()
        },
    ] {
        assert!(
            matches!(hide(&cover, &note, PW, &opts), Err(Error::InvalidOption(_))),
            "{opts:?}"
        );
    }
}

#[test]
fn jpeg_and_existing_webp_and_avif_work_as_covers() {
    let img = common::pixels(160, 120);
    let jpeg = common::encode(&img, image::ImageFormat::Jpeg);
    let webp = Format::WebP.codec().encode_lossless(&img).unwrap();
    let avif = Format::Avif.codec().encode_lossy(&img, 80).unwrap();
    for cover in [jpeg, webp, avif] {
        let hidden = hide(&cover, &Note::text("from another format"), PW, &fast()).unwrap();
        assert_eq!(
            reveal(&hidden.bytes, PW).unwrap().note.as_text(),
            Some("from another format")
        );
    }
}

// --- what shows without a password --------------------------------------------

#[test]
fn a_probe_sees_open_notes_and_container_notes_and_nothing_else() {
    use katydid_core::{probe, report, Probe};
    let cover = png(320, 240);
    assert_eq!(probe(&cover).unwrap(), Probe::NoSign, "a clean image");

    for (format, mode) in supported() {
        let opts = |cipher| HideOptions {
            format,
            mode,
            cipher,
            ..fast()
        };
        // No password at all: found, in the mode it was hidden in.
        let open = hide(&cover, &Note::text("open"), b"", &opts(Cipher::None))
            .unwrap()
            .bytes;
        assert_eq!(
            probe(&open).unwrap(),
            Probe::OpenNote(mode),
            "{format:?} {mode:?}"
        );

        // Under a password, encrypted or not: the container mode shows that
        // something is there, and the pixel modes show nothing at all.
        let expected = if mode == Mode::Meta {
            Probe::Attached
        } else {
            Probe::NoSign
        };
        for cipher in [Cipher::Aes256Gcm, Cipher::None] {
            let locked = hide(&cover, &Note::text("locked"), PW, &opts(cipher))
                .unwrap()
                .bytes;
            assert_eq!(
                probe(&locked).unwrap(),
                expected,
                "{format:?} {mode:?} {cipher:?}"
            );
        }
    }
    // Bytes that are not an image are an error, as for reveal.
    assert!(matches!(probe(b"junk"), Err(Error::Image(_))));

    // The wording never claims more than was seen.
    let (verdict, sentence) = report::probe_lines(Probe::NoSign);
    assert_eq!(verdict, "Nothing shows");
    assert!(sentence.contains("without a password") && sentence.contains("right password"));
    assert_eq!(report::probe_lines(Probe::Attached).0, "Something is here");
    assert!(report::probe_lines(Probe::Attached)
        .1
        .contains("If it is a note"));
    assert_eq!(
        report::probe_lines(Probe::OpenNote(Mode::Lsb)).0,
        "A note is here"
    );
}
