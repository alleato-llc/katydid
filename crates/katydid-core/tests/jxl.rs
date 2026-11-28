//! JPEG XL. Reading and the container are pure Rust and are tested on every
//! machine, from files made by an encoder that is neither katydid's nor
//! libjxl. Writing goes through libjxl when it is installed; the tests of
//! that say so on stderr and pass without checking anything when it is not.

mod common;

use common::{fast, pixels};
use katydid_core::codec;
use katydid_core::{hide, remove, reveal, Error, Format, HideOptions, Mode, Note};
use katydid_fixtures::jxl;

const PW: &[u8] = b"correct horse";

fn jxl_opts(mode: Mode) -> HideOptions {
    HideOptions {
        format: Format::Jxl,
        mode,
        ..fast()
    }
}

/// Whether libjxl was found, with a note on stderr when it was not, so a
/// run that skipped the encoder says so.
fn can_write() -> bool {
    let missing = Format::Jxl.codec().missing();
    if let Some(why) = &missing {
        eprintln!("skipping the JPEG XL encoder checks: {why}");
    }
    missing.is_none()
}

#[test]
fn a_jpeg_xl_is_recognised_and_decoded_exactly_without_libjxl() {
    let img = pixels(64, 48);
    let file = jxl(&img);
    assert_eq!(Format::sniff(&file), Some(Format::Jxl));
    assert_eq!(codec::describe(&file), "JPEG XL");
    assert_eq!(Format::parse("jxl"), Some(Format::Jxl));
    assert_eq!(Format::from_path("a/photo.JXL".as_ref()), Some(Format::Jxl));
    assert_eq!(codec::decode(&file).unwrap(), img);
    let info = katydid_core::inspect(&file).unwrap();
    assert_eq!(
        (info.width, info.height, info.source_format),
        (64, 48, "JPEG XL")
    );
    // Damaged data never panics. (The decoder renders what it can of a
    // truncated file, as JPEG XL decoders do, so that is not an error.)
    for cut in [file.len() / 2, 8, 3] {
        let _ = codec::decode(&file[..cut]);
    }
    assert!(codec::decode(b"\xff\x0a").is_err());
}

#[test]
fn a_blob_attaches_to_a_bare_codestream_and_to_a_container() {
    let codec = Format::Jxl.codec();
    let img = pixels(48, 40);
    let bare = jxl(&img);
    assert!(
        bare.starts_with(&[0xFF, 0x0A]),
        "the fixture is a bare codestream"
    );
    assert!(codec.attached(&bare).is_empty());
    assert!(codec.detach(&bare, &|_| true).is_none());

    // Attaching wraps it in the container; the picture is the same.
    let with = codec.attach(&bare, b"first").unwrap();
    assert!(with.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n"));
    assert_eq!(Format::sniff(&with), Some(Format::Jxl));
    assert_eq!(codec.attached(&with), [b"first".to_vec()]);
    assert_eq!(
        codec::decode(&with).unwrap(),
        img,
        "an unknown box is skipped by the decoder"
    );

    // Attaching again, now to a container, replaces the blob.
    let again = codec.attach(&with, b"second, longer").unwrap();
    assert_eq!(codec.attached(&again), [b"second, longer".to_vec()]);
    assert_eq!(codec::decode(&again).unwrap(), img);

    // Detaching takes only what was asked for, and leaves a valid file.
    assert!(codec.detach(&again, &|_| false).is_none());
    let without = codec.detach(&again, &|b| b == b"second, longer").unwrap();
    assert!(codec.attached(&without).is_empty());
    assert_eq!(codec::decode(&without).unwrap(), img);
    assert!(without.len() < again.len());

    assert!(codec.attach(b"not a jpeg xl", b"x").is_err());
    // A container with no image in it has nowhere to put a note.
    assert!(codec.attach(b"\0\0\0\x0cJXL \r\n\x87\n", b"x").is_err());
}

#[test]
fn the_container_mode_works_on_an_existing_jpeg_xl_without_libjxl() {
    // No pixel is encoded, so no encoder is needed.
    let img = pixels(96, 64);
    let cover = jxl(&img);
    let hidden = hide(
        &cover,
        &Note::text("beside the image"),
        PW,
        &jxl_opts(Mode::Meta),
    )
    .unwrap();
    assert!(!hidden.report.reencoded);
    assert_eq!(codec::decode(&hidden.bytes).unwrap(), img);
    let found = reveal(&hidden.bytes, PW).unwrap();
    assert_eq!(
        (found.note.as_text(), found.mode),
        (Some("beside the image"), Mode::Meta)
    );

    let removed = remove(&hidden.bytes, PW, 90).unwrap();
    assert_eq!(
        (removed.report.format, &removed.report.removed[..]),
        (Format::Jxl, &[Mode::Meta][..])
    );
    assert_eq!(codec::decode(&removed.bytes).unwrap(), img);
    assert!(matches!(
        reveal(&removed.bytes, PW),
        Err(Error::NothingFound)
    ));
}

#[test]
fn a_jpeg_xl_is_a_cover_for_any_other_format() {
    let cover = jxl(&pixels(160, 120));
    let hidden = hide(&cover, &Note::text("from a jxl cover"), PW, &fast()).unwrap();
    assert_eq!(Format::sniff(&hidden.bytes), Some(Format::WebP));
    assert_eq!(
        reveal(&hidden.bytes, PW).unwrap().note.as_text(),
        Some("from a jxl cover")
    );
}

#[test]
fn what_is_offered_matches_whether_libjxl_was_found() {
    let codec = Format::Jxl.codec();
    let found = codec.missing().is_none();
    assert_eq!(Format::writable().contains(&Format::Jxl), found);
    assert_eq!((codec.has_lossless(), codec.has_lossy()), (found, found));
    // The container mode is offered either way.
    assert!(katydid_core::check_supported(Format::Jxl, Mode::Meta).is_ok());
    for mode in [Mode::Lsb, Mode::Robust] {
        let supported = katydid_core::check_supported(Format::Jxl, mode);
        assert_eq!(supported.is_ok(), found, "{mode:?}");
        if let Err(why) = supported {
            assert!(
                why.contains("libjxl") && why.contains("KATYDID_LIBJXL"),
                "{why}"
            );
            // And hiding says the same, before any work is done.
            match hide(&common::png(64, 64), &Note::text("x"), PW, &jxl_opts(mode)) {
                Err(Error::Unsupported(said)) => assert_eq!(said, why),
                other => panic!("{:?}", other.map(|h| h.report)),
            }
        }
    }
    if !found {
        // A cover that is not already a JPEG XL would have to be encoded.
        let refused = hide(
            &common::png(64, 64),
            &Note::text("x"),
            PW,
            &jxl_opts(Mode::Meta),
        );
        assert!(matches!(refused, Err(Error::Unsupported(why)) if why.contains("libjxl")));
    }
}

#[test]
fn libjxl_writes_exact_lossless_images_with_and_without_transparency() {
    if !can_write() {
        return;
    }
    let codec = Format::Jxl.codec();
    let opaque = pixels(64, 48);
    // Transparency, including fully transparent pixels whose color must
    // survive: the low bits under them carry the note like any others.
    let mut clear = opaque.clone();
    for (i, p) in clear.pixels_mut().enumerate() {
        p[3] = [0, 1, 128, 255][i % 4];
    }
    for img in [opaque, clear] {
        let file = codec.encode_lossless(&img).unwrap();
        assert_eq!(Format::sniff(&file), Some(Format::Jxl));
        assert_eq!(codec::decode(&file).unwrap(), img, "not lossless");
    }
    let lossy = codec.encode_lossy(&pixels(64, 48), 80).unwrap();
    let back = codec::decode(&lossy).unwrap();
    assert_eq!(back.dimensions(), (64, 48));
    assert_ne!(back, pixels(64, 48), "quality 80 should not be exact");
}

#[test]
fn every_mode_round_trips_and_is_removed_in_jpeg_xl() {
    if !can_write() {
        return;
    }
    let cover = common::png(320, 240);
    for mode in Mode::ALL {
        let hidden = hide(&cover, &Note::text("in a jpeg xl"), PW, &jxl_opts(mode))
            .unwrap_or_else(|e| panic!("{mode:?}: {e}"));
        assert_eq!(Format::sniff(&hidden.bytes), Some(Format::Jxl));
        assert_eq!(
            codec::decode(&hidden.bytes).unwrap().dimensions(),
            (320, 240)
        );
        let found = reveal(&hidden.bytes, PW).unwrap();
        assert_eq!(
            (found.note.as_text(), found.mode),
            (Some("in a jpeg xl"), mode)
        );
        assert!(matches!(
            reveal(&hidden.bytes, b"wrong"),
            Err(Error::NothingFound)
        ));

        let removed = remove(&hidden.bytes, PW, 90).unwrap();
        assert_eq!(removed.report.removed, [mode]);
        assert_eq!(Format::sniff(&removed.bytes), Some(Format::Jxl));
        assert!(matches!(
            reveal(&removed.bytes, PW),
            Err(Error::NothingFound)
        ));
    }
}
