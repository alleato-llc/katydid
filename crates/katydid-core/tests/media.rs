//! What a note holds: detected, stated, stored, and read back.

mod common;

use common::{fast, png};
use katydid_core::crypto::KdfCost;
use katydid_core::note::{self, Note};
use katydid_core::{hide, reveal, Cipher, Compression, Error, HideOptions, MediaType};

fn detect(data: &[u8], name: Option<&str>) -> String {
    MediaType::detect(data, name).mime().to_string()
}

#[test]
fn binary_formats_are_recognised_by_their_signature() {
    let cases: [(&[u8], &str); 12] = [
        (b"\x89PNG\r\n\x1a\n....", "image/png"),
        (b"\xff\xd8\xff\xe0....", "image/jpeg"),
        (b"GIF89a....", "image/gif"),
        (b"RIFF\x10\0\0\0WEBPVP8 ", "image/webp"),
        (b"\0\0\0\x1cftypavif\0\0\0\0", "image/avif"),
        (b"\0\0\0\x18ftypisom\0\0\0\0", "video/mp4"),
        (b"%PDF-1.7\n", "application/pdf"),
        (b"PK\x03\x04....", "application/zip"),
        (b"\x1f\x8b\x08\0....", "application/gzip"),
        (b"\0asm\x01\0\0\0", "application/wasm"),
        (b"SQLite format 3\0....", "application/vnd.sqlite3"),
        (b"\x00\x01\x02\xfe\xff", "application/octet-stream"),
    ];
    for (data, expected) in cases {
        assert_eq!(detect(data, None), expected);
    }
    // Real files from the codecs, not just hand-written headers.
    assert_eq!(detect(&png(8, 8), None), "image/png");
    let img = common::pixels(16, 16);
    let webp = katydid_core::Format::WebP
        .codec()
        .encode_lossless(&img)
        .unwrap();
    assert_eq!(detect(&webp, None), "image/webp");
    let avif = katydid_core::Format::Avif
        .codec()
        .encode_lossy(&img, 80)
        .unwrap();
    assert_eq!(detect(&avif, None), "image/avif");
}

#[test]
fn text_is_examined_for_what_kind_it_is() {
    let cases = [
        ("meet at noon", "text/plain"),
        ("", "text/plain"),
        (
            r#"{"to": "oak", "at": 12, "bring": ["ledger", null, true]}"#,
            "application/json",
        ),
        ("  [1, 2.5e3, -0.1, \"x\\u00e9\"]\n", "application/json"),
        (
            "-----BEGIN PUBLIC KEY-----\nMFkw\n-----END PUBLIC KEY-----\n",
            "application/x-pem-file",
        ),
        ("<?xml version=\"1.0\"?><note/>", "application/xml"),
        (
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            "image/svg+xml",
        ),
        ("<!DOCTYPE html><title>x</title>", "text/html"),
        (
            "TWVldCBhdCB0aGUgb2xkIG9hayBhdCBub29uLg==",
            "application/x-base64",
        ),
        (
            "SGVsbG8sIHdvcmxkISBUaGlzIGlzIGJhc2U2NC4=\n",
            "application/x-base64",
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(detect(text.as_bytes(), None), expected, "{text:?}");
    }
}

#[test]
fn near_misses_stay_plain_text() {
    for text in [
        "{not json at all}",
        "[1, 2,]",
        "{\"a\": 01}",
        "{\"unterminated\": \"",
        "42", // valid JSON, but calling a number JSON would be absurd
        "\"just a string\"",
        "Hello",                               // fits the base64 alphabet, but is a word
        "Thisisalongwordwithoutdigitsorpunct", // letters only
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345678", // not a multiple of four
        "-----not a pem header",
    ] {
        assert_eq!(detect(text.as_bytes(), None), "text/plain", "{text:?}");
    }
    // Deeply nested brackets must not blow the stack, whatever they are called.
    let deep = "[".repeat(100_000);
    assert_eq!(detect(deep.as_bytes(), None), "text/plain");
}

#[test]
fn the_file_name_decides_between_kinds_that_look_alike() {
    let prose = b"# Plans\n\n- oak\n- noon\n";
    assert_eq!(detect(prose, Some("plans.md")), "text/markdown");
    assert_eq!(detect(prose, Some("plans.yaml")), "application/yaml");
    assert_eq!(detect(prose, Some("PLANS.TOML")), "application/toml");
    assert_eq!(detect(b"a,b\n1,2\n", Some("t.csv")), "text/csv");
    assert_eq!(detect(prose, Some("plans")), "text/plain");
    assert_eq!(detect(prose, Some("plans.unknownext")), "text/plain");
}

#[test]
fn the_content_outranks_a_misleading_name() {
    // A PNG called notes.txt is a PNG.
    assert_eq!(detect(&png(8, 8), Some("notes.txt")), "image/png");
    // A name cannot turn binary into text, or text into an image.
    assert_eq!(
        detect(b"\x00\xff\xfe\x01", Some("notes.md")),
        "application/octet-stream"
    );
    assert_eq!(detect(b"just words", Some("photo.png")), "text/plain");
}

#[test]
fn stated_types_are_validated_and_normalised() {
    assert_eq!(
        MediaType::parse("Application/JSON").unwrap().mime(),
        "application/json"
    );
    assert_eq!(
        MediaType::parse(" text/x-shellscript ").unwrap().mime(),
        "text/x-shellscript"
    );
    assert_eq!(
        MediaType::parse("application/vnd.api+json").unwrap().mime(),
        "application/vnd.api+json"
    );
    for bad in [
        "",
        "json",
        "text/",
        "/plain",
        "text/plain; charset=utf-8",
        "te xt/plain",
        "a/b/c",
        "text/pl\nain",
    ] {
        assert!(
            matches!(MediaType::parse(bad), Err(Error::InvalidOption(_))),
            "{bad:?}"
        );
    }
    let long = format!("application/{}", "x".repeat(200));
    assert!(MediaType::parse(&long).is_err());
}

#[test]
fn labels_and_extensions() {
    let json = MediaType::parse("application/json").unwrap();
    assert_eq!((json.label(), json.extension()), ("JSON", Some("json")));
    assert_eq!(MediaType::TEXT.extension(), Some("txt"));
    assert_eq!(MediaType::BINARY.label(), "binary data");
    // A type katydid has no name for is shown as itself and suggests nothing.
    let custom = MediaType::parse("application/x-custom").unwrap();
    assert_eq!(
        (custom.label(), custom.extension()),
        ("application/x-custom", None)
    );
    assert_eq!(json.to_string(), "application/json");
}

#[test]
fn the_type_is_detected_stored_and_revealed() {
    let cover = png(160, 120);
    let cases: Vec<(Note, &str)> = vec![
        (Note::text("meet at noon"), "text/plain"),
        (Note::text(r#"{"to":"oak","at":12}"#), "application/json"),
        (
            Note::file("plans.md", b"# Plans\n".to_vec()),
            "text/markdown",
        ),
        (Note::file("cover.png", png(8, 8)), "image/png"),
        (
            Note::file("blob", vec![0, 159, 146, 150]),
            "application/octet-stream",
        ),
    ];
    for (note, expected) in cases {
        let hidden = hide(&cover, &note, b"pw", &fast()).unwrap();
        assert_eq!(hidden.report.media_type.mime(), expected);
        let found = reveal(&hidden.bytes, b"pw").unwrap();
        assert_eq!(found.media_type.mime(), expected);
        assert_eq!(
            found.note, note,
            "recording a type must not change the note"
        );
    }
}

#[test]
fn a_stated_type_overrides_detection_and_survives_the_round_trip() {
    let cover = png(160, 120);
    let note = Note::text("key: value\n");
    for stated in ["application/yaml", "application/x-custom-thing"] {
        let opts = HideOptions {
            media_type: Some(MediaType::parse(stated).unwrap()),
            ..fast()
        };
        let hidden = hide(&cover, &note, b"pw", &opts).unwrap();
        assert_eq!(hidden.report.media_type.mime(), stated);
        assert_eq!(
            reveal(&hidden.bytes, b"pw").unwrap().media_type.mime(),
            stated
        );
    }
}

#[test]
fn a_known_type_costs_one_byte_and_a_custom_one_its_spelling() {
    let cover = png(160, 120);
    let note = Note::text("x");
    let size = |media_type: Option<&str>| {
        let opts = HideOptions {
            media_type: media_type.map(|m| MediaType::parse(m).unwrap()),
            cipher: Cipher::None,
            compression: Compression::None,
            ..fast()
        };
        hide(&cover, &note, b"", &opts)
            .unwrap()
            .report
            .embedded_bytes
    };
    let detected = size(None);
    assert_eq!(
        detected,
        katydid_core::overhead(Cipher::None) + 1,
        "overhead() counts the type byte"
    );
    assert_eq!(
        size(Some("application/json")),
        detected,
        "any known type is one byte"
    );
    let custom = "application/x-custom";
    assert_eq!(
        size(Some(custom)),
        detected + 1 + custom.len(),
        "marker and length replace the code, plus the text"
    );
}

#[test]
fn the_type_is_inside_the_encryption() {
    // Unencrypted, the spelled-out type is there to be read; encrypted, it is not.
    let note = Note::text("x");
    let custom = MediaType::parse("application/x-findme").unwrap();
    let contains = |frame: &[u8]| frame.windows(8).any(|w| w == b"x-findme");
    let plain = note::seal_frame(
        &note,
        Cipher::None,
        b"",
        KdfCost::LIGHT,
        Compression::None,
        Some(&custom),
    )
    .unwrap()
    .0;
    assert!(contains(&plain));
    for cipher in [
        Cipher::Aes256Gcm,
        Cipher::XChaCha20Poly1305,
        Cipher::Threefish256,
    ] {
        let sealed = note::seal_frame(
            &note,
            cipher,
            b"pw",
            KdfCost::LIGHT,
            Compression::None,
            Some(&custom),
        )
        .unwrap()
        .0;
        assert!(!contains(&sealed), "{cipher:?} leaked the type");
    }
}

#[test]
fn a_corrupt_or_unknown_stored_type_is_refused() {
    let frame = note::seal_frame(
        &Note::text("x"),
        Cipher::None,
        b"",
        KdfCost::LIGHT,
        Compression::None,
        None,
    )
    .unwrap()
    .0;
    let reseal = |frame: &mut Vec<u8>| {
        let end = frame.len() - 4;
        let crc = crc32fast::hash(&frame[..end]).to_le_bytes();
        frame[end..].copy_from_slice(&crc);
    };
    let type_byte = note::HEADER_LEN + 1;
    // Code 0 is reserved and 200 is unassigned.
    for code in [0u8, 200] {
        let mut forged = frame.clone();
        forged[type_byte] = code;
        reseal(&mut forged);
        assert!(
            matches!(note::open_frame(&forged, b""), Err(Error::Malformed(_))),
            "code {code}"
        );
    }
    // A spelled-out type that runs off the end, or is not a media type.
    for tail in [
        &[255u8, 50][..],
        &[255, 3, b'a', b'/', b' '],
        &[255, 2, 0xff, 0xfe],
    ] {
        let mut forged = frame[..type_byte].to_vec();
        forged.extend_from_slice(tail);
        forged.extend([0; 4]);
        let len = (forged.len() - note::HEADER_LEN - 4) as u32;
        forged[6..10].copy_from_slice(&len.to_le_bytes());
        reseal(&mut forged);
        assert!(
            matches!(note::open_frame(&forged, b""), Err(Error::Malformed(_))),
            "{tail:?}"
        );
    }
}

#[test]
fn a_text_note_is_saved_under_its_types_extension() {
    let dir = tempfile::tempdir().unwrap();
    let cover = png(160, 120);
    for (text, expected) in [
        ("meet at noon", "note.txt"),
        (r#"{"to":"oak"}"#, "note.json"),
        (
            "-----BEGIN PUBLIC KEY-----\nMFkw\n-----END PUBLIC KEY-----\n",
            "note.pem",
        ),
    ] {
        let hidden = hide(&cover, &Note::text(text), b"pw", &fast()).unwrap();
        let found = reveal(&hidden.bytes, b"pw").unwrap();
        let saved = katydid_core::files::save_note(&found, None, dir.path(), false).unwrap();
        assert_eq!(saved, dir.path().join(expected));
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), text);
    }
    // A type with no known extension falls back to .txt, and a file note
    // keeps its own name whatever its type says.
    let opts = HideOptions {
        media_type: Some(MediaType::parse("application/x-custom").unwrap()),
        ..fast()
    };
    let hidden = hide(&cover, &Note::text("custom"), b"pw", &opts).unwrap();
    let found = reveal(&hidden.bytes, b"pw").unwrap();
    assert!(
        katydid_core::files::save_note(&found, None, dir.path(), false).is_err(),
        "note.txt is taken"
    );
    let hidden = hide(&cover, &Note::file("data.bin", png(8, 8)), b"pw", &fast()).unwrap();
    let found = reveal(&hidden.bytes, b"pw").unwrap();
    assert_eq!(found.media_type.mime(), "image/png");
    assert_eq!(
        katydid_core::files::save_note(&found, None, dir.path(), false).unwrap(),
        dir.path().join("data.bin")
    );
}
