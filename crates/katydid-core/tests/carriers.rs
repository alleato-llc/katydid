//! Carrier-specific behaviour: capacity, exactness, robustness, tampering.

mod common;

use common::{fast, pixels, png};
use image::{ImageFormat, Rgba};
use katydid_core::codec;
use katydid_core::{hide, inspect, reveal, Cipher, Error, Format, HideOptions, Mode, Note};

const PW: &[u8] = b"correct horse";

/// Bytes that do not compress, so capacity tests measure what they claim to.
fn noise(n: usize) -> Vec<u8> {
    let mut s = 0x9E3779B9u32;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s >> 24) as u8
        })
        .collect()
}

// --- lsb -------------------------------------------------------------------

#[test]
fn lsb_changes_each_sample_by_at_most_one_and_never_alpha() {
    let cover = pixels(160, 120);
    let opts = fast();
    let hidden = hide(
        &common::encode(&cover, ImageFormat::Png),
        &Note::file("n", noise(2000)),
        PW,
        &opts,
    )
    .unwrap();
    let out = codec::decode(&hidden.bytes).unwrap();
    let mut changed = 0;
    for (a, b) in cover.pixels().zip(out.pixels()) {
        assert_eq!(a[3], b[3]);
        for c in 0..3 {
            let d = (i32::from(a[c]) - i32::from(b[c])).abs();
            assert!(d <= 1);
            changed += d;
        }
    }
    assert!(changed > 0);
}

#[test]
fn lsb_two_bits_doubles_capacity_and_is_found_without_being_told() {
    let cover = png(64, 64);
    let info = inspect(&cover).unwrap();
    assert_eq!(info.lsb_bytes, vec![64 * 64 * 3 / 8, 64 * 64 * 3 * 2 / 8]);

    // Too big for one bit per sample, fits in two.
    let note = Note::file("n", noise(2000));
    let one = hide(&cover, &note, PW, &fast());
    assert!(
        matches!(one, Err(Error::TooLarge { capacity: 1536, .. })),
        "{one:?}"
    );
    let two = hide(
        &cover,
        &note,
        PW,
        &HideOptions {
            lsb_bits: 2,
            ..fast()
        },
    )
    .unwrap();
    assert_eq!(two.report.lsb_bits, Some(2));
    let found = reveal(&two.bytes, PW).unwrap();
    assert_eq!(found.note, note);
    assert_eq!(found.detail, Some(2));
}

#[test]
fn lsb_fills_a_cover_to_exactly_its_capacity() {
    let cover = png(64, 64);
    let opts = HideOptions {
        cipher: Cipher::None,
        ..fast()
    };
    let capacity = inspect(&cover).unwrap().capacity(&opts).unwrap();
    // A file note named "n": the overhead figure plus one byte of name.
    let room = capacity - katydid_core::overhead(Cipher::None) - 1;
    let exact = Note::file("n", noise(room));
    let hidden = hide(&cover, &exact, b"", &opts).unwrap();
    assert_eq!(hidden.report.embedded_bytes, capacity);
    assert_eq!(reveal(&hidden.bytes, b"").unwrap().note, exact);

    let over = Note::file("n", noise(room + 1));
    assert!(matches!(
        hide(&cover, &over, b"", &opts),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn lsb_skips_fully_transparent_pixels() {
    let mut img = pixels(64, 64);
    for (x, _, p) in img.enumerate_pixels_mut() {
        if x < 32 {
            *p = Rgba([10, 20, 30, 0]);
        } else if x < 40 {
            p[3] = 128;
        }
    }
    let cover = common::encode(&img, ImageFormat::Png);
    let info = inspect(&cover).unwrap();
    assert!(info.has_alpha);
    assert_eq!(info.lsb_bytes[0], 32 * 64 * 3 / 8);

    let note = Note::file("n", noise(600));
    let hidden = hide(&cover, &note, PW, &fast()).unwrap();
    let out = codec::decode(&hidden.bytes).unwrap();
    for (a, b) in img.pixels().zip(out.pixels()) {
        assert_eq!(a[3], b[3], "alpha must be untouched");
        if a[3] == 0 {
            assert_eq!(a, b, "transparent pixels must be untouched");
        }
    }
    assert_eq!(reveal(&hidden.bytes, PW).unwrap().note, note);
}

#[test]
fn compression_lets_a_repetitive_note_exceed_raw_capacity() {
    let cover = png(64, 64);
    let text = "all work and no play makes jack a dull boy. ".repeat(200);
    assert!(text.len() > inspect(&cover).unwrap().lsb_bytes[0]);
    let hidden = hide(&cover, &Note::text(text.clone()), PW, &fast()).unwrap();
    assert_eq!(
        reveal(&hidden.bytes, PW).unwrap().note.as_text(),
        Some(text.as_str())
    );
}

#[test]
fn lsb_does_not_survive_lossy_re_encoding() {
    // The honest limit of the mode: documented, so pinned.
    let hidden = hide(&png(160, 120), &Note::text("fragile"), PW, &fast()).unwrap();
    let img = codec::decode(&hidden.bytes).unwrap();
    let lossy = Format::WebP.codec().encode_lossy(&img, 90).unwrap();
    assert!(reveal(&lossy, PW).is_err());
}

#[test]
fn a_damaged_unencrypted_lsb_note_is_reported_not_returned() {
    let opts = HideOptions {
        cipher: Cipher::None,
        ..fast()
    };
    let note = Note::file("n", noise(1400));
    let hidden = hide(&png(64, 64), &note, b"", &opts).unwrap();
    let mut img = codec::decode(&hidden.bytes).unwrap();
    // Flip the low bit of every sample in a band: this hits body bits for
    // certain (the note fills most of the cover).
    for y in 20..40 {
        for x in 0..64 {
            let p = img.get_pixel_mut(x, y);
            p[0] ^= 1;
        }
    }
    let damaged = Format::WebP.codec().encode_lossless(&img).unwrap();
    match reveal(&damaged, b"") {
        Err(Error::Malformed(_)) | Err(Error::NothingFound) => {}
        other => panic!("damage went unnoticed: {other:?}"),
    }
}

#[test]
fn a_tampered_encrypted_note_fails_closed() {
    let note = Note::file("n", noise(1300));
    for cipher in [
        Cipher::Aes256Gcm,
        Cipher::XChaCha20Poly1305,
        Cipher::Threefish256,
    ] {
        let hidden = hide(&png(64, 64), &note, PW, &HideOptions { cipher, ..fast() }).unwrap();
        let mut img = codec::decode(&hidden.bytes).unwrap();
        for y in 20..40 {
            for x in 0..64 {
                img.get_pixel_mut(x, y)[1] ^= 1;
            }
        }
        let damaged = Format::WebP.codec().encode_lossless(&img).unwrap();
        assert!(reveal(&damaged, PW).is_err(), "{cipher:?}");
    }
}

// --- robust ----------------------------------------------------------------

#[test]
fn robust_output_is_really_lossy_and_much_smaller_than_lossless() {
    let cover = png(640, 480);
    let lossless = hide(&cover, &Note::text("x"), PW, &fast()).unwrap();
    for format in Format::ALL {
        let opts = HideOptions {
            format,
            mode: Mode::Robust,
            quality: 80,
            strength: 2,
            ..fast()
        };
        let hidden = hide(&cover, &Note::text("survives the squeeze"), PW, &opts).unwrap();
        assert!(hidden.bytes.len() * 3 < lossless.bytes.len(), "{format:?}");
        assert_eq!(hidden.report.quality, Some(80));
        assert_eq!(hidden.report.strength, Some(2));
        let out = codec::decode(&hidden.bytes).unwrap();
        assert_ne!(out, codec::decode(&cover).unwrap());
        let found = reveal(&hidden.bytes, PW).unwrap();
        assert_eq!(found.note.as_text(), Some("survives the squeeze"));
        assert_eq!((found.mode, found.detail), (Mode::Robust, Some(2)));
    }
}

#[test]
fn robust_escalates_when_the_requested_setting_destroys_the_note() {
    // Strength 1 (4 px blocks) cannot survive quality 50. The writer must
    // notice rather than hand back an unreadable image, and should keep the
    // requested quality (a small file) by reaching for strength first.
    let opts = HideOptions {
        mode: Mode::Robust,
        quality: 50,
        strength: 1,
        ..fast()
    };
    let hidden = hide(&png(640, 480), &Note::text("still here"), PW, &opts).unwrap();
    assert_eq!(hidden.report.quality, Some(50));
    assert!(hidden.report.strength.unwrap() > 1);
    assert_eq!(
        reveal(&hidden.bytes, PW).unwrap().note.as_text(),
        Some("still here")
    );

    // With no stronger level that fits, quality is what gives.
    let big = Note::file("n", noise(600));
    let hidden = hide(&png(640, 480), &big, PW, &opts).unwrap();
    assert_eq!(hidden.report.strength, Some(1));
    assert!(hidden.report.quality.unwrap() > 50);
    assert_eq!(reveal(&hidden.bytes, PW).unwrap().note, big);
}

#[test]
fn robust_capacity_is_reported_and_enforced() {
    let cover = png(320, 240);
    let info = inspect(&cover).unwrap();
    assert_eq!(
        info.robust_bytes.len(),
        usize::from(katydid_core::STRENGTHS)
    );
    assert!(
        info.robust_bytes[0] > info.robust_bytes[1] && info.robust_bytes[1] > info.robust_bytes[2]
    );

    let opts = HideOptions {
        mode: Mode::Robust,
        strength: 2,
        ..fast()
    };
    let capacity = info.capacity(&opts).unwrap();
    let too_big = Note::file("n", noise(capacity));
    match hide(&cover, &too_big, PW, &opts) {
        Err(Error::TooLarge { capacity: c, .. }) => assert_eq!(c, capacity),
        other => panic!("{other:?}"),
    }
}

#[test]
fn robust_fills_most_of_its_capacity() {
    let cover = png(320, 240);
    let opts = HideOptions {
        mode: Mode::Robust,
        strength: 2,
        cipher: Cipher::None,
        ..fast()
    };
    let capacity = inspect(&cover).unwrap().capacity(&opts).unwrap();
    let note = Note::file(
        "n",
        noise(capacity - katydid_core::overhead(Cipher::None) - 1),
    );
    let hidden = hide(&cover, &note, b"", &opts).unwrap();
    assert_eq!(hidden.report.embedded_bytes, capacity);
    assert_eq!(reveal(&hidden.bytes, b"").unwrap().note, note);
}

#[test]
fn robust_survives_saturated_and_flat_covers() {
    // Pure white, pure black and flat grey: nowhere to hide and, at the
    // extremes, no room to move the mean in one direction.
    for value in [0u8, 128, 255] {
        let img = image::RgbaImage::from_pixel(512, 512, Rgba([value, value, value, 255]));
        let cover = common::encode(&img, ImageFormat::Png);
        for format in Format::ALL {
            let opts = HideOptions {
                format,
                mode: Mode::Robust,
                strength: 2,
                ..fast()
            };
            let hidden = hide(&cover, &Note::text("flat"), PW, &opts)
                .unwrap_or_else(|e| panic!("{format:?} value {value}: {e}"));
            assert_eq!(
                reveal(&hidden.bytes, PW).unwrap().note.as_text(),
                Some("flat")
            );
        }
    }
}

#[test]
fn a_cover_too_small_for_robust_says_so() {
    let opts = HideOptions {
        mode: Mode::Robust,
        ..fast()
    };
    assert!(matches!(
        hide(&png(24, 24), &Note::text("x"), PW, &opts),
        Err(Error::TooLarge { capacity: 0, .. })
    ));
}

// --- meta ------------------------------------------------------------------

#[test]
fn meta_leaves_an_existing_file_bit_for_bit_intact() {
    let img = pixels(160, 120);
    for (format, cover) in [
        (
            Format::WebP,
            Format::WebP.codec().encode_lossy(&img, 75).unwrap(),
        ),
        (
            Format::WebP,
            Format::WebP.codec().encode_lossless(&img).unwrap(),
        ),
        (
            Format::Avif,
            Format::Avif.codec().encode_lossy(&img, 75).unwrap(),
        ),
    ] {
        let opts = HideOptions {
            format,
            mode: Mode::Meta,
            ..fast()
        };
        let hidden = hide(&cover, &Note::text("riding along"), PW, &opts).unwrap();
        assert!(!hidden.report.reencoded);
        assert_eq!(hidden.report.capacity_bytes, None);
        // Same pixels out as the untouched cover gives.
        assert_eq!(
            codec::decode(&hidden.bytes).unwrap(),
            codec::decode(&cover).unwrap(),
            "{format:?}"
        );
        assert_eq!(
            reveal(&hidden.bytes, PW).unwrap().note.as_text(),
            Some("riding along")
        );
    }
}

#[test]
fn meta_converts_a_cover_in_another_format() {
    let cover = png(160, 120);
    let webp = hide(
        &cover,
        &Note::text("a"),
        PW,
        &HideOptions {
            mode: Mode::Meta,
            ..fast()
        },
    )
    .unwrap();
    assert!(webp.report.reencoded);
    // WebP converts losslessly: identical pixels.
    assert_eq!(
        codec::decode(&webp.bytes).unwrap(),
        codec::decode(&cover).unwrap()
    );

    let opts = HideOptions {
        format: Format::Avif,
        mode: Mode::Meta,
        quality: 70,
        ..fast()
    };
    let avif = hide(&cover, &Note::text("a"), PW, &opts).unwrap();
    assert_eq!(avif.report.quality, Some(70));
    assert_eq!(reveal(&avif.bytes, PW).unwrap().mode, Mode::Meta);
}

#[test]
fn meta_holds_a_note_far_larger_than_the_pixels_could() {
    let cover = png(32, 32);
    let note = Note::file("big.bin", noise(200_000));
    let hidden = hide(
        &cover,
        &note,
        PW,
        &HideOptions {
            mode: Mode::Meta,
            ..fast()
        },
    )
    .unwrap();
    assert_eq!(reveal(&hidden.bytes, PW).unwrap().note, note);
}

#[test]
fn hiding_again_in_meta_replaces_or_supersedes_the_old_note() {
    for format in Format::ALL {
        let opts = HideOptions {
            format,
            mode: Mode::Meta,
            ..fast()
        };
        let first = hide(&png(64, 64), &Note::text("first"), PW, &opts).unwrap();
        let second = hide(&first.bytes, &Note::text("second"), PW, &opts).unwrap();
        assert_eq!(
            reveal(&second.bytes, PW).unwrap().note.as_text(),
            Some("second"),
            "{format:?}"
        );
    }
    // WebP replaces the chunk outright, so the file does not grow per note.
    let opts = HideOptions {
        mode: Mode::Meta,
        ..fast()
    };
    let first = hide(&png(64, 64), &Note::text("first"), PW, &opts).unwrap();
    let second = hide(&first.bytes, &Note::text("other"), PW, &opts).unwrap();
    assert_eq!(first.bytes.len(), second.bytes.len());
}

#[test]
fn a_meta_note_under_another_password_is_not_mistaken_for_ours() {
    let opts = HideOptions {
        mode: Mode::Meta,
        ..fast()
    };
    let hidden = hide(&png(64, 64), &Note::text("x"), PW, &opts).unwrap();
    assert!(matches!(
        reveal(&hidden.bytes, b"other"),
        Err(Error::NothingFound)
    ));
}

#[test]
fn stego_images_open_in_an_independent_decoder() {
    // `image` is the decoder here too, but it shares nothing with the chunk
    // and box writers under test: a malformed container fails this.
    let cover = png(96, 64);
    for format in Format::ALL {
        let opts = HideOptions {
            format,
            mode: Mode::Meta,
            ..fast()
        };
        let hidden = hide(&cover, &Note::file("n", noise(999)), PW, &opts).unwrap();
        let img = image::load_from_memory(&hidden.bytes).unwrap();
        assert_eq!((img.width(), img.height()), (96, 64), "{format:?}");
    }
}
