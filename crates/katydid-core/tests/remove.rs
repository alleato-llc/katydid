//! Removing a note: afterwards nothing can be found, the image is still a
//! valid image of the same format, and only what had to change did.

mod common;

use common::{fast, noise, pixels, png};
use katydid_core::codec;
use katydid_core::{hide, remove, reveal, Cipher, Error, Format, HideOptions, Mode, Note};

const PW: &[u8] = b"correct horse";

fn stego(format: Format, mode: Mode) -> Vec<u8> {
    let opts = HideOptions {
        format,
        mode,
        ..fast()
    };
    hide(&png(320, 240), &Note::text("a note to remove"), PW, &opts)
        .unwrap()
        .bytes
}

const MATRIX: [(Format, Mode); 11] = [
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

#[test]
fn a_removed_note_cannot_be_found_in_any_format_or_mode() {
    for (format, mode) in MATRIX {
        let before = stego(format, mode);
        assert!(reveal(&before, PW).is_ok());

        let removed =
            remove(&before, PW, 90).unwrap_or_else(|e| panic!("{format:?} {mode:?}: {e}"));
        assert_eq!(removed.report.removed, [mode], "{format:?}");
        assert_eq!(removed.report.format, format);
        assert_eq!((removed.report.width, removed.report.height), (320, 240));
        // Still an image of the same format and size, and it holds nothing.
        assert_eq!(Format::sniff(&removed.bytes), Some(format), "{mode:?}");
        assert_eq!(
            codec::decode(&removed.bytes).unwrap().dimensions(),
            (320, 240)
        );
        assert!(
            matches!(reveal(&removed.bytes, PW), Err(Error::NothingFound)),
            "{format:?} {mode:?}"
        );
        // Removing again finds nothing to remove.
        assert!(
            matches!(remove(&removed.bytes, PW, 90), Err(Error::NothingFound)),
            "{format:?} {mode:?}"
        );
    }
}

#[test]
fn only_what_carried_the_note_changes() {
    // meta: the pixels are exactly as they were, and the file shrinks back.
    for format in Format::writable() {
        let before = stego(format, Mode::Meta);
        let after = remove(&before, PW, 90).unwrap();
        assert_eq!(
            codec::decode(&after.bytes).unwrap(),
            codec::decode(&before).unwrap(),
            "{format:?}"
        );
        assert!(after.bytes.len() < before.len());
        assert_eq!(after.report.quality, None, "no re-encode");
    }

    // lsb: no sample moves by more than the one bit that carried the note,
    // only a small part of the image moves at all, and alpha never does.
    let before = stego(Format::WebP, Mode::Lsb);
    let after = remove(&before, PW, 90).unwrap();
    assert_eq!(
        after.report.quality, None,
        "written losslessly, not re-compressed"
    );
    let (a, b) = (
        codec::decode(&before).unwrap(),
        codec::decode(&after.bytes).unwrap(),
    );
    let mut changed = 0;
    for (p, q) in a.pixels().zip(b.pixels()) {
        assert_eq!(p[3], q[3]);
        for c in 0..3 {
            let d = p[c].abs_diff(q[c]);
            assert!(d <= 1);
            changed += usize::from(d);
        }
    }
    // The frame is about 90 bytes: 720 slots, about half of which flip.
    assert!((200..600).contains(&changed), "{changed} samples changed");

    // robust: a second lossy generation, reported as such.
    let after = remove(&stego(Format::Avif, Mode::Robust), PW, 80).unwrap();
    assert_eq!(after.report.quality, Some(80));
}

#[test]
fn the_wrong_password_removes_nothing() {
    for (format, mode) in MATRIX {
        let before = stego(format, mode);
        assert!(
            matches!(remove(&before, b"wrong", 90), Err(Error::NothingFound)),
            "{format:?} {mode:?}"
        );
        assert!(matches!(remove(&before, b"", 90), Err(Error::NothingFound)));
    }
    // A clean image, bytes that are not an image, and a bad quality.
    let clean = Format::WebP
        .codec()
        .encode_lossless(&pixels(64, 64))
        .unwrap();
    assert!(matches!(remove(&clean, PW, 90), Err(Error::NothingFound)));
    assert!(matches!(
        remove(b"not an image", PW, 90),
        Err(Error::Image(_))
    ));
    assert!(matches!(
        remove(&stego(Format::WebP, Mode::Lsb), PW, 0),
        Err(Error::InvalidOption(_))
    ));
    assert!(matches!(
        remove(&stego(Format::WebP, Mode::Lsb), PW, 101),
        Err(Error::InvalidOption(_))
    ));
}

#[test]
fn an_unencrypted_note_is_removed_with_no_password() {
    let opts = HideOptions {
        cipher: Cipher::None,
        ..fast()
    };
    let before = hide(&png(160, 120), &Note::text("open"), b"", &opts)
        .unwrap()
        .bytes;
    let after = remove(&before, b"", 90).unwrap();
    assert!(matches!(
        reveal(&after.bytes, b""),
        Err(Error::NothingFound)
    ));
}

#[test]
fn someone_elses_note_in_the_same_image_is_left_alone() {
    // Two people, two passwords, one image: a note in the pixels and a note
    // in the container. Removing one must not disturb the other.
    for format in Format::writable() {
        let pixel_mode = if format.codec().has_lossless() {
            Mode::Lsb
        } else {
            Mode::Robust
        };
        let first = hide(
            &png(320, 240),
            &Note::text("alice"),
            b"alice-pw",
            &HideOptions {
                format,
                mode: pixel_mode,
                ..fast()
            },
        )
        .unwrap()
        .bytes;
        let both = hide(
            &first,
            &Note::text("bob"),
            b"bob-pw",
            &HideOptions {
                format,
                mode: Mode::Meta,
                ..fast()
            },
        )
        .unwrap()
        .bytes;
        assert_eq!(
            reveal(&both, b"alice-pw").unwrap().note.as_text(),
            Some("alice")
        );
        assert_eq!(
            reveal(&both, b"bob-pw").unwrap().note.as_text(),
            Some("bob")
        );

        let without_bob = remove(&both, b"bob-pw", 90).unwrap();
        assert_eq!(without_bob.report.removed, [Mode::Meta]);
        assert!(reveal(&without_bob.bytes, b"bob-pw").is_err(), "{format:?}");
        assert_eq!(
            reveal(&without_bob.bytes, b"alice-pw")
                .unwrap()
                .note
                .as_text(),
            Some("alice"),
            "{format:?}"
        );
    }
}

#[test]
fn every_note_under_the_password_is_removed_in_one_go() {
    // The same password used twice on one image, in the pixels and then in
    // the container: reveal shows the container one first, with the other
    // still underneath. Remove must leave neither.
    let lsb = hide(&png(320, 240), &Note::text("underneath"), PW, &fast())
        .unwrap()
        .bytes;
    let both = hide(
        &lsb,
        &Note::text("on top"),
        PW,
        &HideOptions {
            mode: Mode::Meta,
            ..fast()
        },
    )
    .unwrap()
    .bytes;
    assert_eq!(reveal(&both, PW).unwrap().note.as_text(), Some("on top"));

    let after = remove(&both, PW, 90).unwrap();
    assert_eq!(after.report.removed, [Mode::Meta, Mode::Lsb]);
    assert!(matches!(reveal(&after.bytes, PW), Err(Error::NothingFound)));
}

#[test]
fn a_large_note_and_two_bit_embedding_are_removed_too() {
    let opts = HideOptions {
        lsb_bits: 2,
        cipher: Cipher::None,
        ..fast()
    };
    let before = hide(
        &png(160, 120),
        &Note::file("blob.bin", noise(9000)),
        b"",
        &opts,
    )
    .unwrap()
    .bytes;
    assert_eq!(reveal(&before, b"").unwrap().detail, Some(2));
    let after = remove(&before, b"", 90).unwrap();
    assert!(matches!(
        reveal(&after.bytes, b""),
        Err(Error::NothingFound)
    ));
    // Two bits can move a sample by up to three.
    let (a, b) = (
        codec::decode(&before).unwrap(),
        codec::decode(&after.bytes).unwrap(),
    );
    assert!(a.iter().zip(b.iter()).all(|(x, y)| x.abs_diff(*y) <= 3));
}

#[test]
fn a_note_that_outlived_conversion_to_png_is_removed_there() {
    // LSB bits survive in any lossless container, so a stego WebP converted
    // to PNG by another tool still reveals, and can be cleaned as a PNG.
    let webp = stego(Format::WebP, Mode::Lsb);
    let as_png = common::encode(&codec::decode(&webp).unwrap(), image::ImageFormat::Png);
    assert!(reveal(&as_png, PW).is_ok());
    let after = remove(&as_png, PW, 90).unwrap();
    assert_eq!(
        (after.report.format, &after.report.removed[..]),
        (Format::Png, &[Mode::Lsb][..])
    );
    assert!(matches!(reveal(&after.bytes, PW), Err(Error::NothingFound)));

    // The same for a robust note: PNG has no lossy encoder, so the scrambled
    // image is written exactly and no quality is reported.
    let lossy = stego(Format::Jpeg, Mode::Robust);
    let as_png = common::encode(&codec::decode(&lossy).unwrap(), image::ImageFormat::Png);
    assert_eq!(reveal(&as_png, PW).unwrap().mode, Mode::Robust);
    let after = remove(&as_png, PW, 90).unwrap();
    assert_eq!(
        (after.report.format, after.report.quality),
        (Format::Png, None)
    );
    assert_eq!(after.report.removed, [Mode::Robust]);
    assert!(matches!(reveal(&after.bytes, PW), Err(Error::NothingFound)));
}

#[test]
fn detaching_keeps_a_strangers_blob_and_the_image_data() {
    // Straight at the codecs: a blob that is not ours stays, byte for byte.
    let img = pixels(48, 40);
    for format in Format::writable() {
        let codec = format.codec();
        let base = if codec.has_lossy() {
            codec.encode_lossy(&img, 80).unwrap()
        } else {
            codec.encode_lossless(&img).unwrap()
        };
        let with_theirs = codec.attach(&base, b"theirs").unwrap();
        let with_both = if format == Format::Avif {
            codec.attach(&with_theirs, b"ours!!").unwrap()
        } else {
            // The others replace the note on attach, so there is one at most.
            with_theirs.clone()
        };
        assert!(
            codec.detach(&with_both, &|_| false).is_none(),
            "nothing matched: nothing to do"
        );
        assert!(codec.detach(b"not this format", &|_| true).is_none());

        let target: &[u8] = if format == Format::Avif {
            b"ours!!"
        } else {
            b"theirs"
        };
        let after = codec.detach(&with_both, &|blob| blob == target).unwrap();
        assert_eq!(
            codec::decode(&after).unwrap(),
            codec::decode(&base).unwrap(),
            "{format:?}"
        );
        let left = codec.attached(&after);
        if format == Format::Avif {
            assert_eq!(left, [b"theirs".to_vec()], "the other blob is untouched");
        } else {
            assert!(left.is_empty());
        }
    }
}
