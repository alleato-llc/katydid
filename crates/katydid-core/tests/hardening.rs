//! What an attacker without the password must not be able to do.
//!
//! Each test here is one way an earlier format gave something away: a guess
//! that cost less than the user paid for, a key shared by every image, a
//! keystream shared by every note, a grid anyone could test block means
//! against, and an image that made its viewer pay for an Argon2id run.

mod common;

use common::{fast, pixels};
use katydid_core::carrier::{lsb, meta, robust};
use katydid_core::codec::{self, Format};
use katydid_core::keystream::{Salt, StegoKey};
use katydid_core::note::{self, Note};
use katydid_core::{
    hide, probe, reveal, Cipher, Compression, Error, HideOptions, KdfCost, Mode, Probe,
};

const PW: &[u8] = b"correct horse";

fn meta_blob(image: &[u8]) -> Vec<u8> {
    let blobs = Format::Png.codec().attached(image);
    assert_eq!(blobs.len(), 1);
    blobs.into_iter().next().unwrap()
}

#[test]
fn a_guess_costs_what_the_user_chose() {
    // Finding a frame confirms a guess, and finding one takes only the
    // stego key, so the stego key has to carry the chosen cost: a cheaper
    // key under the same salt finds nothing.
    let opts = HideOptions {
        format: Format::Png,
        mode: Mode::Meta,
        kdf: KdfCost::STRONG,
        ..fast()
    };
    let image = hide(&common::png(64, 48), &Note::text("x"), PW, &opts)
        .unwrap()
        .bytes;
    let blob = meta_blob(&image);
    let salt = Salt::meta(meta::salt_of(&blob).unwrap());
    for cheaper in [KdfCost::LIGHT, KdfCost::STANDARD] {
        let key = StegoKey::derive(PW, &salt, cheaper).unwrap();
        assert!(meta::open(&blob, &key).is_none(), "{cheaper:?}");
    }
    let key = StegoKey::derive(PW, &salt, KdfCost::STRONG).unwrap();
    assert!(meta::open(&blob, &key).is_some());
    // And the reader needs no hint to get there.
    assert_eq!(reveal(&image, PW).unwrap().note.as_text(), Some("x"));
}

#[test]
fn the_stego_key_cannot_be_given_a_cost_the_reader_would_not_try() {
    let custom = KdfCost {
        memory_kib: 12 * 1024,
        time: 1,
        parallelism: 1,
    };
    let salt = Salt::robust(1, 1);
    assert!(StegoKey::derive(PW, &salt, custom).is_err());
    // Without a password the key is public, so only the cheapest is used.
    assert!(StegoKey::derive(b"", &salt, KdfCost::STANDARD).is_err());
    let opts = HideOptions {
        kdf: custom,
        ..fast()
    };
    assert!(matches!(
        hide(&common::png(64, 48), &Note::text("x"), PW, &opts),
        Err(Error::InvalidOption(_))
    ));
}

#[test]
fn the_lsb_salt_belongs_to_the_image_and_survives_embedding() {
    let (a, b) = (pixels(160, 120), pixels(161, 120));
    assert_ne!(Salt::lsb(&a), Salt::lsb(&b));
    let mut changed = a.clone();
    changed.get_pixel_mut(5, 5).0[0] ^= 0x40;
    assert_ne!(Salt::lsb(&a), Salt::lsb(&changed));
    // Both LSB settings leave it as it was: that is what lets the reader
    // derive the writer's key.
    for bits in [1, 2] {
        let key = StegoKey::derive(PW, &Salt::lsb(&a), KdfCost::LIGHT).unwrap();
        let mut marked = a.clone();
        let (frame, _) = note::seal_frame(
            &Note::text("salt"),
            Cipher::None,
            b"",
            KdfCost::LIGHT,
            Compression::None,
            None,
        )
        .unwrap();
        lsb::embed(&mut marked, &key, bits, &frame).unwrap();
        assert_ne!(marked, a);
        assert_eq!(Salt::lsb(&marked), Salt::lsb(&a), "{bits} bits");
    }
}

#[test]
fn two_notes_under_one_password_share_no_keystream() {
    // If the whitening depended on the password alone, two container blobs
    // under one password would begin with the same bytes.
    let opts = HideOptions {
        format: Format::Png,
        mode: Mode::Meta,
        ..fast()
    };
    let cover = common::png(64, 48);
    let blobs: Vec<Vec<u8>> = ["one", "two"]
        .into_iter()
        .map(|text| meta_blob(&hide(&cover, &Note::text(text), PW, &opts).unwrap().bytes))
        .collect();
    let (a, b) = (&blobs[0], &blobs[1]);
    assert_ne!(meta::salt_of(a), meta::salt_of(b));
    // The whitened header: the same magic, version, cipher and length in
    // both, so equal bytes here would mean an equal keystream.
    let header = 16..16 + note::HEADER_LEN;
    assert_ne!(a[header.clone()], b[header]);
}

/// The share of `block` x `block` means within a tenth of a grid step of the
/// public grid (multiples of `step / 2`). On an ordinary image it is about
/// a fifth; blocks pushed onto that grid raise it.
fn on_public_grid(img: &image::RgbaImage, block: u32, step: f64) -> f64 {
    let half = step / 2.0;
    let (mut near, mut total) = (0u32, 0u32);
    for by in 0..img.height() / block {
        for bx in 0..img.width() / block {
            let mut sum = 0.0;
            for y in 0..block {
                for x in 0..block {
                    let p = img.get_pixel(bx * block + x, by * block + y).0;
                    sum +=
                        0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
                }
            }
            let m = sum / f64::from(block * block) / half;
            near += u32::from((m - m.round()).abs() < 0.1);
            total += 1;
        }
    }
    f64::from(near) / f64::from(total)
}

#[test]
fn the_robust_grid_cannot_be_tested_without_the_key() {
    let cover = pixels(320, 240);
    let level = robust::LEVELS[0];
    let codec = Format::WebP.codec();
    // A note filling most of what the gentlest strength holds.
    let room = robust::capacity_bytes(cover.width(), cover.height(), level);
    let text: String = "the old oak at noon "
        .chars()
        .cycle()
        .take(room - 40)
        .collect();
    let (frame, _) = note::seal_frame(
        &Note::text(text),
        Cipher::None,
        b"",
        KdfCost::LIGHT,
        Compression::None,
        None,
    )
    .unwrap();
    let encoded =
        |img: &image::RgbaImage| codec::decode(&codec.encode_lossy(img, 90).unwrap()).unwrap();
    let key = StegoKey::derive(PW, &Salt::robust(320, 240), KdfCost::LIGHT).unwrap();
    let mut marked = cover.clone();
    robust::embed(&mut marked, &key, level, &frame).unwrap();
    let back = encoded(&marked);
    assert!(robust::extract(&back, &key, level).is_some());
    let shifted = on_public_grid(&back, level.block, level.step);
    let plain = codec::decode(&codec.encode_lossy(&cover, 90).unwrap()).unwrap();
    let baseline = on_public_grid(&plain, level.block, level.step);

    // The detector works: push a like share of blocks onto the public grid,
    // as an unkeyed carrier would, and it shows through the encode.
    let mut unkeyed = cover.clone();
    let across = cover.width() / level.block;
    let blocks = across * (cover.height() / level.block);
    // Each frame bit takes a block, and the error correction roughly
    // doubles the bits.
    let used = (frame.len() as u32 * 16).min(blocks);
    for b in (0..blocks).step_by((blocks / used).max(1) as usize) {
        let (x0, y0) = ((b % across) * level.block, (b / across) * level.block);
        let mut sum = 0.0;
        for y in y0..y0 + level.block {
            for x in x0..x0 + level.block {
                let p = unkeyed.get_pixel(x, y).0;
                sum += 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
            }
        }
        let m = sum / f64::from(level.block * level.block);
        let half = level.step / 2.0;
        let shift = ((m / half).round() * half - m).round() as i32;
        for y in y0..y0 + level.block {
            for x in x0..x0 + level.block {
                let p = unkeyed.get_pixel_mut(x, y);
                for c in 0..3 {
                    p.0[c] = (i32::from(p.0[c]) + shift).clamp(0, 255) as u8;
                }
            }
        }
    }
    let on_grid = on_public_grid(&encoded(&unkeyed), level.block, level.step);
    assert!(
        on_grid > baseline + 0.1,
        "detector found nothing: {on_grid:.3} vs {baseline:.3}"
    );
    // The keyed grid does not show.
    assert!(
        (shifted - baseline).abs() < 0.03,
        "the keyed grid shows: {shifted:.3} vs {baseline:.3}"
    );
}

#[test]
fn an_image_cannot_make_its_viewer_pay_for_argon2id() {
    // A frame claiming a cipher, under the key an empty password gives, and
    // asking for the old reader's ceiling: 1 GiB and 16 passes. Looking at
    // it (probe, which the GUI runs on every image shown) or revealing it
    // with no password must not pay for that.
    let (mut frame, _) = note::seal_frame(
        &Note::text("x"),
        Cipher::Aes256Gcm,
        PW,
        KdfCost::LIGHT,
        Compression::None,
        None,
    )
    .unwrap();
    let body = note::HEADER_LEN;
    frame[body..body + 4].copy_from_slice(&(1024u32 * 1024).to_le_bytes());
    frame[body + 4..body + 8].copy_from_slice(&16u32.to_le_bytes());
    let crc_at = frame.len() - note::TRAILER_LEN;
    let crc = crc32fast::hash(&frame[..crc_at]);
    frame[crc_at..].copy_from_slice(&crc.to_le_bytes());

    let mut img = pixels(160, 120);
    let key = StegoKey::derive(b"", &Salt::lsb(&img), KdfCost::LIGHT).unwrap();
    lsb::embed(&mut img, &key, 1, &frame).unwrap();
    let image = Format::Png.codec().encode_lossless(&img).unwrap();

    let started = std::time::Instant::now();
    assert_eq!(probe(&image).unwrap(), Probe::NoSign);
    assert!(matches!(reveal(&image, b""), Err(Error::NothingFound)));
    assert!(
        started.elapsed().as_secs() < 3,
        "paid for it: {:?}",
        started.elapsed()
    );
}
