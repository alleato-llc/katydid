//! The building blocks, tested directly.

mod common;

use std::collections::HashSet;

use katydid_core::codec::Format;
use katydid_core::crypto::{self, Cipher, KdfCost};
use katydid_core::keystream::{Domain, Salt, SlotPicker, StegoKey};
use katydid_core::note::{self, Header, Note};
use katydid_core::{ecc, Compression, Error, Mode};

// --- keystream -------------------------------------------------------------

/// A stego key under a fixed salt, for tests of the keystream itself.
fn key(password: &[u8]) -> StegoKey {
    StegoKey::derive(password, &Salt::robust(1, 1), KdfCost::LIGHT).unwrap()
}

#[test]
fn the_stego_key_is_deterministic_and_password_dependent() {
    let a: Vec<u64> = SlotPicker::new(&key(b"pw"), Domain::LsbSlots, 1000)
        .take(20)
        .collect();
    let b: Vec<u64> = SlotPicker::new(&key(b"pw"), Domain::LsbSlots, 1000)
        .take(20)
        .collect();
    let c: Vec<u64> = SlotPicker::new(&key(b"pW"), Domain::LsbSlots, 1000)
        .take(20)
        .collect();
    assert_eq!(a, b);
    assert_ne!(a, c);
}

#[test]
fn the_slot_picker_visits_every_slot_exactly_once() {
    let key = key(b"pw");
    for total in [0u64, 1, 2, 7, 1000] {
        let seen: Vec<u64> = SlotPicker::new(&key, Domain::LsbSlots, total).collect();
        assert_eq!(seen.len() as u64, total);
        assert_eq!(
            seen.iter().copied().collect::<HashSet<_>>().len() as u64,
            total
        );
        assert!(seen.iter().all(|&s| s < total));
    }
    // And it is a real shuffle, not the identity.
    let order: Vec<u64> = SlotPicker::new(&key, Domain::LsbSlots, 1000).collect();
    assert_ne!(order, (0..1000).collect::<Vec<_>>());
}

#[test]
fn domains_do_not_share_keystream() {
    let key = key(b"pw");
    let a: Vec<u64> = SlotPicker::new(&key, Domain::LsbSlots, 1 << 40)
        .take(8)
        .collect();
    let b: Vec<u64> = SlotPicker::new(&key, Domain::RobustSlots, 1 << 40)
        .take(8)
        .collect();
    assert_ne!(a, b);
}

#[test]
fn whitening_is_its_own_inverse_and_hides_the_magic() {
    let key = key(b"pw");
    let mut data = b"KTYD and then some plaintext".to_vec();
    key.whiten(Domain::MetaWhiten, &mut data);
    assert_ne!(&data[..4], b"KTYD");
    key.whiten(Domain::MetaWhiten, &mut data);
    assert_eq!(data, b"KTYD and then some plaintext");
}

// --- crypto ----------------------------------------------------------------

#[test]
fn cipher_codes_ids_and_aliases_round_trip() {
    for cipher in Cipher::ALL {
        assert_eq!(Cipher::from_code(cipher.code()), Some(cipher));
        assert_eq!(Cipher::parse(cipher.id()), Some(cipher));
    }
    assert_eq!(Cipher::from_code(200), None);
    assert_eq!(Cipher::parse("aes"), Some(Cipher::Aes256Gcm));
    assert_eq!(Cipher::parse("FOXTROT"), Some(Cipher::XChaCha20Poly1305));
    assert_eq!(Cipher::parse("dorado"), Some(Cipher::Threefish256));
    assert_eq!(Cipher::parse("rot13"), None);
}

#[test]
fn sealing_twice_gives_different_ciphertext() {
    for cipher in Cipher::ALL.into_iter().filter(|c| c.needs_password()) {
        let a = crypto::seal(cipher, b"pw", KdfCost::LIGHT, b"aad", b"same").unwrap();
        let b = crypto::seal(cipher, b"pw", KdfCost::LIGHT, b"aad", b"same").unwrap();
        assert_ne!(a, b, "{cipher:?} reused a salt or nonce");
    }
}

#[test]
fn the_associated_data_is_bound() {
    for cipher in Cipher::ALL.into_iter().filter(|c| c.needs_password()) {
        let body = crypto::seal(cipher, b"pw", KdfCost::LIGHT, b"aad-1", b"msg").unwrap();
        assert_eq!(
            crypto::open(cipher, b"pw", b"aad-1", &body).unwrap(),
            b"msg"
        );
        assert!(
            crypto::open(cipher, b"pw", b"aad-2", &body).is_err(),
            "{cipher:?}"
        );
        assert!(
            matches!(
                crypto::open(cipher, b"no", b"aad-1", &body),
                Err(Error::AuthFailed)
            ),
            "{cipher:?}"
        );
    }
}

#[test]
fn every_byte_of_an_aead_body_is_authenticated() {
    for cipher in [
        Cipher::Aes256Gcm,
        Cipher::XChaCha20Poly1305,
        Cipher::ChaCha20Poly1305,
    ] {
        let body = crypto::seal(cipher, b"pw", KdfCost::LIGHT, b"aad", b"message").unwrap();
        // Skip the cost words: flipping those is rejected too, but may first
        // ask Argon2 for a very different amount of memory.
        for i in 12..body.len() {
            let mut bad = body.clone();
            bad[i] ^= 0x01;
            assert!(
                matches!(
                    crypto::open(cipher, b"pw", b"aad", &bad),
                    Err(Error::AuthFailed)
                ),
                "{cipher:?} byte {i}"
            );
        }
    }
}

#[test]
fn the_argon2id_cost_travels_with_the_note() {
    // Sealed at a preset other than the default, opened with no cost given.
    for cipher in Cipher::ALL.into_iter().filter(|c| c.needs_password()) {
        let body = crypto::seal(cipher, b"pw", KdfCost::LIGHT, b"", b"msg").unwrap();
        assert_eq!(
            crypto::open(cipher, b"pw", b"", &body).unwrap(),
            b"msg",
            "{cipher:?}"
        );
    }
}

#[test]
fn only_the_presets_are_written_or_read() {
    // The reader tries the presets for the stego key, so a cost outside them
    // could never be found: it is refused when writing...
    let odd = KdfCost {
        memory_kib: 9 * 1024,
        time: 1,
        parallelism: 2,
    };
    for cipher in Cipher::ALL.into_iter().filter(|c| c.needs_password()) {
        assert!(
            crypto::seal(cipher, b"pw", odd, b"", b"msg").is_err(),
            "{cipher:?}"
        );
    }
    // ...and a body claiming one is not ours.
    let mut body = crypto::seal(Cipher::Aes256Gcm, b"pw", KdfCost::LIGHT, b"", b"msg").unwrap();
    body[..4].copy_from_slice(&(9u32 * 1024).to_le_bytes());
    assert!(matches!(
        crypto::open(Cipher::Aes256Gcm, b"pw", b"", &body),
        Err(Error::AuthFailed)
    ));
}

#[test]
fn an_encrypted_body_is_never_opened_under_an_empty_password() {
    // katydid never writes one, so one is a crafted file; refusing it before
    // the Argon2id means such a file costs nothing to look at.
    let mut body = crypto::seal(Cipher::Aes256Gcm, b"pw", KdfCost::LIGHT, b"", b"msg").unwrap();
    body[..4].copy_from_slice(&(1024u32 * 1024).to_le_bytes()); // 1 GiB
    body[4..8].copy_from_slice(&16u32.to_le_bytes());
    for cipher in Cipher::ALL.into_iter().filter(|c| c.needs_password()) {
        let started = std::time::Instant::now();
        assert!(matches!(
            crypto::open(cipher, b"", b"", &body),
            Err(Error::NothingFound)
        ));
        assert!(
            started.elapsed().as_millis() < 500,
            "{cipher:?} paid for it"
        );
    }
}

#[test]
fn an_absurd_argon2id_cost_in_a_note_is_refused_before_it_is_paid() {
    let mut body = crypto::seal(Cipher::Aes256Gcm, b"pw", KdfCost::LIGHT, b"", b"msg").unwrap();
    body[..4].copy_from_slice(&u32::MAX.to_le_bytes()); // 4 TiB of memory
    let started = std::time::Instant::now();
    assert!(matches!(
        crypto::open(Cipher::Aes256Gcm, b"pw", b"", &body),
        Err(Error::AuthFailed)
    ));
    assert!(started.elapsed().as_secs() < 2);

    let huge = KdfCost {
        memory_kib: u32::MAX,
        time: 1,
        parallelism: 1,
    };
    assert!(crypto::seal(Cipher::Aes256Gcm, b"pw", huge, b"", b"msg").is_err());
}

#[test]
fn kdf_presets_have_names() {
    assert_eq!(KdfCost::preset("standard"), Some(KdfCost::STANDARD));
    assert_eq!(KdfCost::preset("STRONG"), Some(KdfCost::STRONG));
    assert_eq!(KdfCost::preset("ludicrous"), None);
    assert_eq!(KdfCost::LIGHT.name(), "light");
    assert_eq!(KdfCost::default(), KdfCost::STANDARD);
    assert_eq!(
        KdfCost {
            memory_kib: 1234,
            time: 1,
            parallelism: 1
        }
        .name(),
        "custom"
    );
}

#[test]
fn truncated_bodies_are_errors_not_panics() {
    for cipher in Cipher::ALL.into_iter().filter(|c| c.needs_password()) {
        let body = crypto::seal(cipher, b"pw", KdfCost::LIGHT, b"", b"msg").unwrap();
        for len in [0, 1, 11, 12, 30, body.len() - 1] {
            assert!(
                crypto::open(cipher, b"pw", b"", &body[..len]).is_err(),
                "{cipher:?} at {len}"
            );
        }
    }
}

// --- note & frame ----------------------------------------------------------

#[test]
fn frames_round_trip_and_reject_corruption() {
    let note = Note::file("a.txt", b"hello hello hello hello hello hello".to_vec());
    let frame = note::seal_frame(
        &note,
        Cipher::None,
        b"",
        KdfCost::LIGHT,
        Compression::Default,
        None,
    )
    .unwrap()
    .0;
    assert_eq!(&frame[..4], b"KTYD");
    let header = Header::parse(&frame).unwrap();
    assert_eq!(header.cipher, Cipher::None);
    assert_eq!(frame.len(), note::HEADER_LEN + header.rest_len());
    let opened = note::open_frame(&frame, b"").unwrap();
    assert_eq!((opened.note, opened.cipher), (note, Cipher::None));
    assert_ne!(
        opened.compression,
        Compression::Default,
        "a stored note names a real algorithm"
    );
    assert_eq!(
        opened.media_type.mime(),
        "text/plain",
        "a.txt holding prose"
    );

    for i in 0..frame.len() {
        let mut bad = frame.clone();
        bad[i] ^= 0x40;
        assert!(note::open_frame(&bad, b"").is_err(), "flip at {i} accepted");
    }
    assert!(note::open_frame(&frame[..frame.len() - 1], b"").is_err());
    assert!(matches!(
        note::open_frame(b"", b""),
        Err(Error::NothingFound)
    ));
}

#[test]
fn a_frame_cannot_be_relabelled_as_another_cipher() {
    let frame = note::seal_frame(
        &Note::text("x"),
        Cipher::ChaCha20Poly1305,
        b"pw",
        KdfCost::LIGHT,
        Compression::Default,
        None,
    )
    .unwrap()
    .0;
    // Same body layout, different cipher id; fix the CRC so only the AEAD's
    // binding of the header stands in the way.
    let mut forged = frame.clone();
    forged[5] = Cipher::Aes256Gcm.code();
    let end = forged.len() - 4;
    let crc = crc32fast::hash(&forged[..end]).to_le_bytes();
    forged[end..].copy_from_slice(&crc);
    assert!(matches!(
        note::open_frame(&forged, b"pw"),
        Err(Error::AuthFailed)
    ));
}

#[test]
fn headers_reject_bad_magic_version_and_cipher() {
    let good = note::seal_frame(
        &Note::text("x"),
        Cipher::None,
        b"",
        KdfCost::LIGHT,
        Compression::Default,
        None,
    )
    .unwrap()
    .0;
    assert!(Header::parse(&good).is_some());
    assert!(Header::parse(&good[..9]).is_none());
    for (i, v) in [(0usize, b'X'), (4, 9), (5, 99)] {
        let mut bad = good.clone();
        bad[i] = v;
        assert!(Header::parse(&bad).is_none(), "byte {i}");
    }
}

#[test]
fn text_and_file_accessors() {
    let text = Note::text("hi");
    assert_eq!((text.as_text(), text.file_name()), (Some("hi"), None));
    let file = Note::file("dir/sub/name.bin", vec![0xff]);
    assert_eq!((file.as_text(), file.file_name()), (None, Some("name.bin")));
    let long = Note::file(&"x".repeat(400), vec![]);
    assert_eq!(long.file_name().unwrap().len(), 255);
}

// --- ecc -------------------------------------------------------------------

#[test]
fn ecc_lengths_agree_with_each_other() {
    for n in [0usize, 1, 206, 207, 208, 414, 415, 5000] {
        let data: Vec<u8> = (0..n).map(|i| i as u8).collect();
        let coded = ecc::encode_body(&data);
        assert_eq!(coded.len(), ecc::encoded_len(n), "n={n}");
        assert_eq!(ecc::decode_body(&coded, n).unwrap(), data);
        assert!(ecc::max_data_len(coded.len()) >= n);
    }
    for coded in [0usize, 10, 48, 49, 255, 256, 300, 1000] {
        let n = ecc::max_data_len(coded);
        assert!(ecc::encoded_len(n) <= coded, "coded={coded}");
        assert!(ecc::encoded_len(n + 1) > coded, "coded={coded}");
    }
}

#[test]
fn ecc_corrects_scattered_errors_and_gives_up_cleanly_on_too_many() {
    let data: Vec<u8> = (0..600u32).map(|i| (i * 31) as u8).collect();
    let coded = ecc::encode_body(&data);

    let mut damaged = coded.clone();
    for i in (0..damaged.len()).step_by(12) {
        damaged[i] ^= 0xA5; // ~21 bad bytes per 255-byte codeword; 24 is the limit
    }
    assert_eq!(ecc::decode_body(&damaged, data.len()).unwrap(), data);

    let mut ruined = coded.clone();
    for b in ruined.iter_mut().take(120) {
        *b ^= 0xFF;
    }
    assert_ne!(ecc::decode_body(&ruined, data.len()), Some(data.clone()));
    assert!(ecc::decode_body(&coded[1..], data.len()).is_none());

    let header = [7u8; note::HEADER_LEN];
    let mut coded = ecc::encode_header(&header);
    assert_eq!(coded.len(), ecc::HEADER_CODEWORD);
    for b in coded.iter_mut().take(11) {
        *b ^= 0x55;
    }
    assert_eq!(ecc::decode_header(&coded).unwrap(), header);
    assert!(ecc::decode_header(&coded[..10]).is_none());
}

// --- codecs ----------------------------------------------------------------

#[test]
fn formats_parse_sniff_and_name_themselves() {
    assert_eq!(Format::parse("webp"), Some(Format::WebP));
    assert_eq!(Format::parse(".AVIF"), Some(Format::Avif));
    assert_eq!(Format::parse("png"), Some(Format::Png));
    assert_eq!(Format::parse("jpg"), Some(Format::Jpeg));
    assert_eq!(Format::parse("JPEG"), Some(Format::Jpeg));
    assert_eq!(Format::parse("gif"), None);
    assert_eq!(Format::Jpeg.codec().extensions()[0], "jpg");
    assert_eq!(
        Format::from_path("a/b/photo.WebP".as_ref()),
        Some(Format::WebP)
    );
    assert_eq!(Format::from_path("photo".as_ref()), None);
    assert_eq!(Format::sniff(&common::png(8, 8)), Some(Format::Png));
    assert_eq!(
        Format::sniff(&common::encode(
            &common::pixels(8, 8),
            image::ImageFormat::Jpeg
        )),
        Some(Format::Jpeg)
    );
    assert_eq!(Format::sniff(b""), None);
    assert_eq!(Format::WebP.to_string(), "WebP");
    assert_eq!(katydid_core::codec::describe(&common::png(8, 8)), "PNG");
    assert_eq!(katydid_core::codec::describe(b"junk"), "unknown");
    for mode in Mode::ALL {
        assert_eq!(Mode::parse(mode.id()), Some(mode));
    }
    assert_eq!(Mode::parse("lossy"), Some(Mode::Robust));
    assert_eq!(Mode::parse("nope"), None);
}

#[test]
fn every_codec_keeps_its_contract() {
    let img = common::pixels(48, 40);
    for format in Format::writable() {
        let codec = format.codec();
        assert!(codec.has_lossy() || codec.has_lossless());
        if codec.has_lossless() {
            let bytes = codec.encode_lossless(&img).unwrap();
            assert!(codec.sniff(&bytes));
            assert_eq!(
                katydid_core::codec::decode(&bytes).unwrap(),
                img,
                "{format:?} is not lossless"
            );
        } else {
            assert!(matches!(
                codec.encode_lossless(&img),
                Err(Error::Unsupported(_))
            ));
        }
        if !codec.has_lossy() {
            assert!(matches!(
                codec.encode_lossy(&img, 80),
                Err(Error::Unsupported(_))
            ));
        }
        let file = if codec.has_lossy() {
            codec.encode_lossy(&img, 80).unwrap()
        } else {
            codec.encode_lossless(&img).unwrap()
        };
        assert!(codec.sniff(&file));
        assert_eq!(Format::sniff(&file), Some(format));
        assert!(
            codec.attached(&file).is_empty(),
            "{format:?}: a fresh file has no blob"
        );

        // Odd and even lengths (WebP pads chunks), and empty.
        for blob in [&b""[..], b"x", b"odd", b"even"] {
            let with = codec.attach(&file, blob).unwrap();
            assert_eq!(
                codec.attached(&with).first().map(Vec::as_slice),
                Some(blob),
                "{format:?}"
            );
            assert_eq!(
                katydid_core::codec::decode(&with).unwrap(),
                katydid_core::codec::decode(&file).unwrap(),
                "{format:?}: attach changed the pixels"
            );
        }
        assert!(codec.attach(b"not this format", b"x").is_err());
        assert!(codec.attached(b"not this format").is_empty());
        // Truncated files must not panic the box/chunk walkers.
        for cut in 0..file.len().min(64) {
            let _ = codec.attached(&file[..cut]);
        }
    }
}
