//! Randomized tests of the code that reads bytes it did not write.
//!
//! An image handed to `reveal` is untrusted, and so is everything inside it:
//! the container, the frame, the cipher's parameters, the compressed data,
//! the recorded type. The example-based suites check chosen cases; these
//! check that *no* input makes those readers panic, hang or over-allocate,
//! and that everything written reads back.

mod common;

use std::collections::HashSet;

use katydid_core::carrier::meta;
use katydid_core::codec::Format;
use katydid_core::compress::{self, Compression};
use katydid_core::crypto::{self, KdfCost};
use katydid_core::keystream::{Domain, Salt, SlotPicker, StegoKey};
use katydid_core::note::{self, Header, Note};
use katydid_core::{ecc, Cipher, Error, MediaType};
use proptest::prelude::*;

fn bytes(max: usize) -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..max)
}

/// Data with structure, so the compressors have something to chew on: runs,
/// repeats and noise mixed.
fn lumpy(max: usize) -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(
        prop_oneof![
            (any::<u8>(), 1..200usize).prop_map(|(b, n)| vec![b; n]),
            prop::collection::vec(any::<u8>(), 0..64),
            "[a-z ]{0,40}".prop_map(String::into_bytes),
        ],
        0..12,
    )
    .prop_map(move |parts| {
        let mut out: Vec<u8> = parts.concat();
        out.truncate(max);
        out
    })
}

fn compression() -> impl Strategy<Value = Compression> {
    prop::sample::select(Compression::ALL.to_vec())
}

fn any_note() -> impl Strategy<Value = Note> {
    prop_oneof![
        ".{0,200}".prop_map(Note::text),
        (".{0,300}", lumpy(2000)).prop_map(|(name, data)| Note::file(&name, data)),
    ]
}

/// Recompute a frame's CRC, so a mutation is judged on its own merits rather
/// than caught by the checksum.
fn reseal(frame: &mut [u8]) {
    if frame.len() >= 4 {
        let end = frame.len() - 4;
        let crc = crc32fast::hash(&frame[..end]).to_le_bytes();
        frame[end..].copy_from_slice(&crc);
    }
}

proptest! {
    // ---- compression ------------------------------------------------------

    #[test]
    fn whatever_is_packed_unpacks_to_the_same_bytes(data in lumpy(6000), choice in compression()) {
        let (used, packed) = compress::pack(&data, choice);
        prop_assert_ne!(used, Compression::Default);
        prop_assert_eq!(compress::unpack(used, &packed).unwrap(), data);
    }

    #[test]
    fn the_default_never_makes_a_note_larger(data in lumpy(3000)) {
        let (used, len) = compress::packed_len(&data, Compression::Default);
        prop_assert!(len <= data.len());
        // It is the default algorithm or nothing, never a third thing.
        prop_assert!(used == compress::DEFAULT_ALGORITHM || used == Compression::None);
        if used == Compression::None {
            prop_assert_eq!(len, data.len());
        }
    }

    #[test]
    fn decompressing_arbitrary_bytes_never_panics(data in bytes(600)) {
        for algorithm in Compression::ALL {
            let _ = compress::unpack(algorithm, &data);
        }
    }

    /// The decompression cap, at a size a test can afford: output up to the
    /// limit is returned, and one byte more is refused, for every algorithm.
    #[test]
    fn the_decompression_cap_is_exact(data in lumpy(4000), slack in 0..3u64) {
        for algorithm in Compression::ALL {
            let (used, packed) = compress::pack(&data, algorithm);
            let len = data.len() as u64;
            // Room to spare, or exactly enough: fine.
            prop_assert_eq!(compress::unpack_within(used, &packed, len + slack).unwrap(), data.clone());
            // One byte short: refused, and as "too large", not as corrupt.
            if len > 0 {
                match compress::unpack_within(used, &packed, len - 1) {
                    Err(Error::Malformed(why)) => prop_assert!(why.contains("implausibly large"), "{}", why),
                    other => prop_assert!(false, "{:?} over the cap gave {:?}", used, other.map(|v| v.len())),
                }
            }
        }
    }

    // ---- note type --------------------------------------------------------

    #[test]
    fn detecting_a_type_never_panics_and_always_answers(data in bytes(400), name in proptest::option::of(".{0,40}")) {
        let detected = MediaType::detect(&data, name.as_deref());
        // Whatever it concluded is itself a well-formed media type.
        prop_assert!(MediaType::parse(detected.mime()).is_ok(), "{}", detected);
    }

    #[test]
    fn text_shaped_like_json_or_base64_never_panics(text in r#"[\[\]{}",:0-9a-zA-Z+/=\\. \n-]{0,300}"#) {
        let _ = MediaType::detect(text.as_bytes(), None);
    }

    #[test]
    fn parsing_a_type_never_panics_and_accepted_ones_are_stable(text in ".{0,160}") {
        if let Ok(parsed) = MediaType::parse(&text) {
            // Parsing its own output changes nothing.
            prop_assert_eq!(MediaType::parse(parsed.mime()).unwrap(), parsed);
        }
    }

    // ---- frames -----------------------------------------------------------

    #[test]
    fn any_note_survives_a_frame(note in any_note(), choice in compression(), stated in proptest::option::of("[a-z]{1,12}/[a-z0-9.+-]{1,24}")) {
        let stated = stated.map(|s| MediaType::parse(&s).unwrap());
        let (frame, packing) = note::seal_frame(&note, Cipher::None, b"", KdfCost::LIGHT, choice, stated.as_ref()).unwrap();
        let header = Header::parse(&frame).unwrap();
        prop_assert_eq!(frame.len(), note::HEADER_LEN + header.rest_len());
        let opened = note::open_frame(&frame, b"").unwrap();
        prop_assert_eq!(&opened.note, &note);
        prop_assert_eq!(opened.compression, packing.compression);
        prop_assert_eq!(&opened.media_type, &packing.media_type);
        if let Some(stated) = stated {
            prop_assert_eq!(opened.media_type, stated, "a stated type is kept");
        }
    }

    #[test]
    fn opening_arbitrary_bytes_never_panics(data in bytes(400)) {
        let _ = note::open_frame(&data, b"");
        let _ = Header::parse(&data);
    }

    /// The interesting inputs are almost-valid frames: a real one with a few
    /// bytes changed, cut short, or extended, and its checksum fixed up so
    /// the parser underneath is what gets exercised.
    #[test]
    fn a_mutated_frame_is_read_or_refused_but_never_panics(
        note in any_note(),
        choice in compression(),
        edits in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..6),
        cut in any::<prop::sample::Index>(),
        truncate in any::<bool>(),
    ) {
        let (mut frame, _) = note::seal_frame(&note, Cipher::None, b"", KdfCost::LIGHT, choice, None).unwrap();
        for (index, byte) in edits {
            let i = note::HEADER_LEN + index.index(frame.len() - note::HEADER_LEN);
            frame[i] = byte;
        }
        if truncate {
            frame.truncate(cut.index(frame.len() + 1));
        }
        // Keep the declared length honest so the body is what is parsed.
        if frame.len() >= note::HEADER_LEN + 4 {
            let body = (frame.len() - note::HEADER_LEN - 4) as u32;
            frame[6..10].copy_from_slice(&body.to_le_bytes());
            reseal(&mut frame);
        }
        match note::open_frame(&frame, b"") {
            Ok(_) | Err(Error::Malformed(_)) | Err(Error::NothingFound) => {}
            Err(other) => prop_assert!(false, "unexpected error kind: {}", other),
        }
    }

    // ---- ciphers ----------------------------------------------------------

    #[test]
    fn opening_an_arbitrary_cipher_body_never_panics(data in bytes(300), which in 0..Cipher::ALL.len()) {
        let cipher = Cipher::ALL[which];
        // Pin the Argon2id cost words to the cheapest valid values, so a
        // random body cannot ask this test for a gigabyte of memory. (That
        // an out-of-range cost is refused has its own test.)
        let mut body = data;
        if body.len() >= 12 {
            body[..4].copy_from_slice(&8u32.to_le_bytes());
            body[4..8].copy_from_slice(&1u32.to_le_bytes());
            body[8..12].copy_from_slice(&1u32.to_le_bytes());
        }
        match crypto::open(cipher, b"pw", b"aad", &body) {
            Ok(plain) => prop_assert_eq!(cipher, Cipher::None, "only None can accept noise: {} bytes", plain.len()),
            Err(Error::AuthFailed) | Err(Error::Malformed(_)) => {}
            Err(other) => prop_assert!(false, "{:?}: unexpected error kind: {}", cipher, other),
        }
    }

    // ---- containers -------------------------------------------------------

    /// No bytes stored as a blob make reading it panic, and a frame attached
    /// under a key reads back under it and no other.
    #[test]
    fn a_meta_blob_never_panics_and_reads_back(data in bytes(200), note in "[ -~]{0,40}") {
        let (other, v2) = (other_key(), key());

        let _ = meta::open(&data, &v2);
        let _ = meta::salt_of(&data);

        let (frame, _) = note::seal_frame(&Note::text(note), Cipher::None, b"", KdfCost::LIGHT, Compression::None, None).unwrap();
        let salt = [7u8; 16];
        let file = Format::Png.codec().encode_lossless(&image::RgbaImage::new(2, 2)).unwrap();
        let with = meta::embed(Format::Png.codec(), &file, &v2, &salt, &frame).unwrap();
        let blobs = Format::Png.codec().attached(&with);
        prop_assert_eq!(meta::salt_of(&blobs[0]), Some(&salt));
        prop_assert_eq!(meta::open(&blobs[0], &v2), Some(frame));
        prop_assert_eq!(meta::open(&blobs[0], &other), None);
    }

    /// Whatever a note holds, what is shown on a terminal carries no
    /// control character but newline and tab, and no bidirectional override.
    #[test]
    fn a_note_shown_on_a_terminal_cannot_drive_it(data in bytes(300), text in "\\PC{0,40}") {
        for input in [data, text.into_bytes()] {
            let shown = katydid_core::report::for_terminal(&input);
            prop_assert!(shown.chars().all(|c| c == '\n' || c == '\t' || !c.is_control()), "{:?}", shown);
            let overrides = |c: char| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
            prop_assert!(!shown.chars().any(overrides), "a bidirectional override got through: {:?}", shown);
            // Printable text without escapes is shown as it is.
            if let Ok(plain) = std::str::from_utf8(&input) {
                if !plain.chars().any(|c| c.is_control() || ('\u{200e}'..='\u{2069}').contains(&c) || c == '\u{061c}') {
                    prop_assert_eq!(&shown, plain);
                }
            }
        }
    }

    #[test]
    fn walking_an_arbitrary_container_never_panics(data in bytes(600)) {
        for format in Format::ALL {
            let codec = format.codec();
            let _ = codec.sniff(&data);
            let _ = codec.attached(&data);
            let _ = codec.attach(&data, b"blob");
            let _ = codec.detach(&data, &|_| true);
        }
        let _ = Format::sniff(&data);
        let _ = katydid_core::codec::describe(&data);
    }

    /// Bytes that begin like the real thing get past the sniff and into the
    /// chunk and box walkers, which is where a bad length could do harm.
    #[test]
    fn walking_a_container_with_a_valid_start_and_a_hostile_tail_never_panics(tail in bytes(300)) {
        let mut webp = b"RIFF\x00\x00\x00\x00WEBP".to_vec();
        webp.extend(&tail);
        let mut avif = b"\x00\x00\x00\x10ftypavif\x00\x00\x00\x00".to_vec();
        avif.extend(&tail);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(&tail);
        // A TIFF whose directory is the tail itself, in each byte order.
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend(&tail);
        let mut tiff_big = b"MM\0*\0\0\0\x08".to_vec();
        tiff_big.extend(&tail);
        let mut jxl = b"\0\0\0\x0cJXL \r\n\x87\n".to_vec();
        jxl.extend(&tail);
        let mut jpeg = b"\xff\xd8".to_vec();
        jpeg.extend(&tail);
        // A JPEG header made only of well-formed segments, with the tail's
        // bytes as their markers and lengths.
        let mut segmented = b"\xff\xd8".to_vec();
        for pair in tail.chunks(2) {
            segmented.extend([0xff, pair[0] | 0xe0, 0, 2 + (pair.len() as u8 - 1)]);
            segmented.extend(&pair[1..]);
        }
        segmented.extend(b"\xff\xda");
        for (format, file) in [
            (Format::WebP, webp),
            (Format::Avif, avif),
            (Format::Png, png),
            (Format::Jpeg, jpeg),
            (Format::Jpeg, segmented),
            (Format::Tiff, tiff),
            (Format::Tiff, tiff_big),
            (Format::Jxl, jxl),
        ] {
            let codec = format.codec();
            for blob in codec.attached(&file) {
                prop_assert!(blob.len() <= file.len(), "a blob cannot be larger than its file");
            }
            let _ = codec.attach(&file, &tail);
            if let Some(without) = codec.detach(&file, &|_| true) {
                prop_assert!(without.len() <= file.len(), "detaching cannot grow a file");
            }
        }
    }

    /// What a codec attaches reads back, whatever the bytes and however
    /// many segments or chunks they need, and detaching it gives a file
    /// with nothing attached and the same pixels.
    #[test]
    fn an_attached_blob_reads_back_and_detaches_in_every_format(
        blob in bytes(400),
        // JPEG splits a blob across segments at 65529 bytes.
        long in prop_oneof![Just(0usize), Just(65_529), Just(65_530), Just(140_000)],
    ) {
        let mut blob = blob;
        blob.resize(blob.len() + long, 0xA5);
        for (format, base) in base_images() {
            let codec = format.codec();
            let with = codec.attach(base, &blob).unwrap();
            prop_assert_eq!(Format::sniff(&with), Some(*format));
            let found = codec.attached(&with);
            prop_assert_eq!(found.first(), Some(&blob), "{:?}", format);
            // Attaching again replaces or adds; the newest is still first.
            let again = codec.attach(&with, b"second").unwrap();
            let newest = codec.attached(&again);
            prop_assert_eq!(newest.first().map(Vec::as_slice), Some(&b"second"[..]));
            let without = codec.detach(&with, &|b| b == blob.as_slice()).unwrap();
            prop_assert!(codec.attached(&without).is_empty());
            prop_assert_eq!(
                katydid_core::codec::decode(&without).unwrap(),
                katydid_core::codec::decode(base).unwrap()
            );
        }
    }

    // ---- error correction and slot order ----------------------------------

    #[test]
    fn error_correction_repairs_what_it_promises(data in bytes(700), damage in prop::collection::vec((any::<prop::sample::Index>(), 1..=255u8), 0..24)) {
        let coded = ecc::encode_body(&data);
        prop_assert_eq!(coded.len(), ecc::encoded_len(data.len()));
        // Up to 24 bad bytes can land in one codeword, which is the limit.
        let mut damaged = coded.clone();
        if let Some(first) = damaged.chunks_mut(255).next() {
            for (index, flip) in &damage {
                let i = index.index(first.len());
                first[i] ^= flip;
            }
            // The same position hit twice may cancel; either way at most 24 differ.
        }
        if !data.is_empty() {
            prop_assert_eq!(ecc::decode_body(&damaged, data.len()), Some(data));
        }
    }

    #[test]
    fn decoding_arbitrary_codewords_never_panics(data in bytes(600), n in 0..700usize) {
        let _ = ecc::decode_body(&data, n);
        let _ = ecc::decode_header(&data);
    }

    #[test]
    fn the_slot_order_is_always_a_permutation(total in 0..3000u64, take in 0..3000usize) {
        // One fixed key: deriving one costs an Argon2id run.
        let key = key();
        let drawn: Vec<u64> = SlotPicker::new(&key, Domain::RobustSlots, total).take(take).collect();
        prop_assert_eq!(drawn.len() as u64, total.min(take as u64));
        prop_assert!(drawn.iter().all(|&slot| slot < total));
        prop_assert_eq!(drawn.iter().collect::<HashSet<_>>().len(), drawn.len(), "a slot was handed out twice");
    }
}

fn other_key() -> StegoKey {
    use std::sync::OnceLock;
    static KEY: OnceLock<StegoKey> = OnceLock::new();
    KEY.get_or_init(|| StegoKey::derive(b"another", &Salt::robust(1, 1), KdfCost::LIGHT).unwrap())
        .clone()
}

fn key() -> StegoKey {
    use std::sync::OnceLock;
    static KEY: OnceLock<StegoKey> = OnceLock::new();
    KEY.get_or_init(|| {
        StegoKey::derive(b"properties", &Salt::robust(1, 1), KdfCost::LIGHT).unwrap()
    })
    .clone()
}

// The whole-image path costs an Argon2id run per case, so it gets fewer.
proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// A real stego image with bytes changed or its end cut off: `reveal`
    /// must come back with a note or an error, for every format and mode.
    #[test]
    fn revealing_a_damaged_image_never_panics(
        which in any::<prop::sample::Index>(),
        edits in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..12),
        cut in proptest::option::of(any::<prop::sample::Index>()),
    ) {
        // A damaged AVIF can hang its decoder; this is what the deadline is
        // for, and a short one keeps such a case from stalling the suite.
        katydid_core::codec::set_decode_deadline(Some(std::time::Duration::from_secs(2)));
        let images = stego_images();
        let mut image = images[which.index(images.len())].clone();
        for (index, byte) in edits {
            let i = index.index(image.len());
            image[i] = byte;
        }
        if let Some(cut) = cut {
            image.truncate(cut.index(image.len()));
        }
        // The notes are open ones, so the damaged frame is really read.
        let _ = katydid_core::reveal(&image, b"");
        let _ = katydid_core::inspect(&image);
        // Removal walks the same untrusted bytes, and rewrites them.
        let _ = katydid_core::remove(&image, b"", 90);
    }
}

/// One small plain image per format, made once.
fn base_images() -> &'static [(Format, Vec<u8>)] {
    use std::sync::OnceLock;
    static IMAGES: OnceLock<Vec<(Format, Vec<u8>)>> = OnceLock::new();
    IMAGES.get_or_init(|| {
        let img = common::pixels(40, 32);
        Format::writable()
            .into_iter()
            // JPEG XL comes from the fixtures' own encoder, so its container
            // code is exercised whether or not libjxl is installed.
            .filter(|&f| f != Format::Jxl)
            .map(|format| {
                let codec = format.codec();
                let bytes = if codec.has_lossless() {
                    codec.encode_lossless(&img)
                } else {
                    codec.encode_lossy(&img, 80)
                };
                (format, bytes.unwrap())
            })
            .chain([(Format::Jxl, katydid_fixtures::jxl(&img))])
            .collect()
    })
}

/// One stego image per supported format and mode, made once.
fn stego_images() -> &'static [Vec<u8>] {
    use katydid_core::{hide, HideOptions, Mode};
    use std::sync::OnceLock;
    static IMAGES: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
    IMAGES.get_or_init(|| {
        // Large enough for the lossy mode to hold a short note.
        let cover = common::png(256, 192);
        let note = Note::text("a note to damage");
        let mut cases = vec![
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
        // JPEG XL where libjxl was found, so its decoder meets damage too.
        if Format::Jxl.codec().missing().is_none() {
            cases.extend(Mode::ALL.map(|mode| (Format::Jxl, mode)));
        }
        cases
            .into_iter()
            .map(|(format, mode)| {
                let opts = HideOptions {
                    format,
                    mode,
                    cipher: Cipher::None,
                    ..common::fast()
                };
                hide(&cover, &note, b"", &opts).unwrap().bytes
            })
            .collect()
    })
}

/// The real cap, once: a note that would inflate past 256 MiB is refused
/// without the memory being spent. Each algorithm gets a few kilobytes that
/// claim to be over a quarter of a gigabyte of zeros.
#[test]
fn a_decompression_bomb_is_refused_at_the_real_cap() {
    const OVER: usize = 256 * 1024 * 1024 + 1;
    // Built with the fastest levels: the point is the decoder, not the encoder.
    let zeros = vec![0u8; OVER];
    let deflate = {
        use std::io::Write;
        let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(&zeros).unwrap();
        e.finish().unwrap()
    };
    let zstd = zstd::bulk::compress(&zeros, 1).unwrap();
    drop(zeros);
    for (algorithm, bomb) in [(Compression::Deflate, deflate), (Compression::Zstd, zstd)] {
        assert!(
            bomb.len() < 2 * 1024 * 1024,
            "{algorithm:?} bomb is {} bytes",
            bomb.len()
        );
        match compress::unpack(algorithm, &bomb) {
            Err(Error::Malformed(why)) => assert!(why.contains("implausibly large"), "{why}"),
            other => panic!(
                "{algorithm:?} bomb was not refused: {:?}",
                other.map(|v| v.len())
            ),
        }
    }
}
