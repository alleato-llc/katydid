//! Compression: the user's choice is honoured, reported, and read back.

mod common;

use common::{fast, noise, png, prose};
use katydid_core::compress::{self, Compression};
use katydid_core::crypto::KdfCost;
use katydid_core::note::{self, Note};
use katydid_core::{hide, reveal, Cipher, Error, HideOptions};

const PW: &[u8] = b"correct horse";
const ALGORITHMS: [Compression; 3] = [Compression::Deflate, Compression::Zstd, Compression::Brotli];

/// A frame around `note`, unencrypted, so the note's own bytes are visible.
fn plain_frame(note: &Note, compression: Compression) -> Vec<u8> {
    note::seal_frame(note, Cipher::None, b"", KdfCost::LIGHT, compression, None)
        .unwrap()
        .0
}

/// Recompute the CRC after editing a frame, so only the edit is under test.
fn reseal(frame: &mut [u8]) {
    let end = frame.len() - 4;
    let crc = crc32fast::hash(&frame[..end]).to_le_bytes();
    frame[end..].copy_from_slice(&crc);
}

#[test]
fn every_choice_round_trips_and_is_reported_both_ways() {
    let cover = png(160, 120);
    let note = Note::text(prose());
    for compression in Compression::ALL {
        let opts = HideOptions {
            compression,
            ..fast()
        };
        let hidden =
            hide(&cover, &note, PW, &opts).unwrap_or_else(|e| panic!("{compression:?}: {e}"));
        let report = &hidden.report;
        assert_ne!(
            report.compression,
            Compression::Default,
            "the report names what was used"
        );
        assert_eq!(report.note_bytes, note.data.len());
        if compression != Compression::Default {
            assert_eq!(
                report.compression, compression,
                "an explicit choice is used as asked"
            );
        }
        let found = reveal(&hidden.bytes, PW).unwrap();
        assert_eq!(found.note, note, "{compression:?}");
        assert_eq!(
            found.compression, report.compression,
            "reveal reports what hide used"
        );
    }
}

#[test]
fn each_algorithm_really_shrinks_text_and_none_does_not() {
    let note = Note::text(prose());
    let cover = png(160, 120);
    let size = |compression| {
        let opts = HideOptions {
            compression,
            cipher: Cipher::None,
            ..fast()
        };
        hide(&cover, &note, b"", &opts).unwrap().report
    };
    let none = size(Compression::None);
    assert_eq!(none.packed_bytes, none.note_bytes);
    for algorithm in ALGORITHMS {
        let report = size(algorithm);
        assert!(
            report.packed_bytes * 4 < report.note_bytes,
            "{algorithm:?}: {}",
            report.packed_bytes
        );
        assert!(report.embedded_bytes < none.embedded_bytes);
    }
}

#[test]
fn the_default_is_one_pass_of_brotli_kept_only_if_it_helps() {
    // On text it is Brotli, and exactly what asking for Brotli gives.
    let text = prose();
    let (used, packed) = compress::pack(text.as_bytes(), Compression::Default);
    assert_eq!(used, Compression::Brotli);
    assert_eq!(compress::DEFAULT_ALGORITHM, Compression::Brotli);
    assert_eq!(
        packed,
        compress::pack(text.as_bytes(), Compression::Brotli).1
    );

    // And it is reported as the algorithm it used, not as "default".
    let opts = HideOptions {
        cipher: Cipher::None,
        ..fast()
    };
    assert_eq!(opts.compression, Compression::Default);
    let report = hide(&png(160, 120), &Note::text(text), b"", &opts)
        .unwrap()
        .report;
    assert_eq!(report.compression, Compression::Brotli);
}

#[test]
fn the_default_stores_incompressible_data_as_it_is() {
    // Where naming an algorithm would grow the note, the default does not.
    let data = noise(4000);
    assert!(compress::pack(&data, Compression::Brotli).1.len() > data.len());
    assert_eq!(
        compress::pack(&data, Compression::Default),
        (Compression::None, data)
    );

    // And an empty note has nothing to gain either.
    assert_eq!(
        compress::pack(b"", Compression::Default),
        (Compression::None, Vec::new())
    );
}

#[test]
fn an_explicit_algorithm_is_honoured_even_when_it_costs_bytes() {
    // The user asked for this algorithm; the report shows what it cost.
    let data = noise(4000);
    let cover = png(160, 120);
    for algorithm in ALGORITHMS {
        let opts = HideOptions {
            compression: algorithm,
            cipher: Cipher::None,
            ..fast()
        };
        let hidden = hide(&cover, &Note::file("n", data.clone()), b"", &opts).unwrap();
        assert_eq!(hidden.report.compression, algorithm);
        assert!(
            hidden.report.packed_bytes > hidden.report.note_bytes,
            "{algorithm:?}"
        );
        assert_eq!(reveal(&hidden.bytes, b"").unwrap().note.data, data);
    }
}

#[test]
fn the_report_sizes_add_up() {
    let cover = png(160, 120);
    let note = Note::file("ledger.txt", prose().into_bytes());
    for compression in Compression::ALL {
        for cipher in [Cipher::None, Cipher::Aes256Gcm] {
            let password: &[u8] = if cipher.needs_password() { PW } else { b"" };
            let opts = HideOptions {
                compression,
                cipher,
                ..fast()
            };
            let report = hide(&cover, &note, password, &opts).unwrap().report;
            // Framing and cipher overhead, the file name, then the packed content.
            let expected =
                katydid_core::overhead(cipher) + "ledger.txt".len() + report.packed_bytes;
            assert_eq!(
                report.embedded_bytes, expected,
                "{compression:?} {cipher:?}"
            );
        }
    }
}

#[test]
fn the_estimate_matches_what_hide_then_does() {
    let data = prose().into_bytes();
    let cover = png(160, 120);
    for compression in Compression::ALL {
        let (used, len) = compress::packed_len(&data, compression);
        let opts = HideOptions {
            compression,
            cipher: Cipher::None,
            ..fast()
        };
        let report = hide(&cover, &Note::text(prose()), b"", &opts)
            .unwrap()
            .report;
        assert_eq!(
            (report.compression, report.packed_bytes),
            (used, len),
            "{compression:?}"
        );
    }
}

#[test]
fn every_algorithm_round_trips_awkward_inputs() {
    let inputs: Vec<Vec<u8>> = vec![
        vec![],
        vec![0],
        b"a".to_vec(),
        vec![0xFF; 70_000],
        noise(70_000),
        (0..=255u8).cycle().take(3000).collect(),
    ];
    for algorithm in Compression::ALL {
        for input in &inputs {
            let (used, packed) = compress::pack(input, algorithm);
            assert_eq!(
                &compress::unpack(used, &packed).unwrap(),
                input,
                "{algorithm:?} len {}",
                input.len()
            );
        }
    }
}

#[test]
fn notes_written_before_compression_was_a_choice_still_read() {
    // Those notes had a single "deflated" flag: bit 1 of the flags byte, with
    // raw DEFLATE data after it. Deflate must keep exactly that encoding.
    // The compression code sits in bits 1 to 3 whatever else the flags say.
    let codec = |frame: &[u8]| (frame[note::HEADER_LEN] >> 1) & 0b111;
    let frame = plain_frame(&Note::text(prose()), Compression::Deflate);
    assert_eq!(
        codec(&frame),
        1,
        "deflate is code 1: the old flag, bit 1 alone"
    );
    assert_eq!(codec(&plain_frame(&Note::text("x"), Compression::None)), 0);
    assert_eq!(
        codec(&plain_frame(&Note::text(prose()), Compression::Zstd)),
        2
    );
    assert_eq!(
        codec(&plain_frame(&Note::text(prose()), Compression::Brotli)),
        3
    );

    // An old-style frame built by hand reads back.
    let mut body = vec![0b0000_0010, 0];
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::Write::write_all(&mut encoder, b"written by an older katydid").unwrap();
    body.extend(encoder.finish().unwrap());
    let mut old = b"KTYD".to_vec();
    old.extend([note::VERSION, Cipher::None.code()]);
    old.extend((body.len() as u32).to_le_bytes());
    old.extend(&body);
    old.extend([0; 4]);
    reseal(&mut old);
    let opened = note::open_frame(&old, b"").unwrap();
    assert_eq!(opened.note.as_text(), Some("written by an older katydid"));
    assert_eq!(opened.compression, Compression::Deflate);
    // It carries no type, so one is worked out on the way in.
    assert_eq!(opened.media_type.mime(), "text/plain");
}

#[test]
fn an_unknown_algorithm_code_or_flag_is_refused() {
    let frame = plain_frame(&Note::text("x"), Compression::None);
    // Codes 4 to 7 are unassigned; bits 5 to 7 are not flags at all.
    for flags in [4u8 << 1, 7 << 1, 0b0010_0000, 0b1000_0000] {
        let mut forged = frame.clone();
        forged[note::HEADER_LEN] = flags;
        reseal(&mut forged);
        assert!(
            matches!(note::open_frame(&forged, b""), Err(Error::Malformed(_))),
            "flags {flags:#010b}"
        );
    }
}

#[test]
fn damaged_compressed_data_is_an_error_not_a_panic() {
    // Catching damage is the checksum's and the cipher's job, not the
    // decompressor's (a flipped bit can land somewhere harmless). What the
    // decompressor owes is to fail cleanly: every corruption either decodes
    // or is reported as malformed, and none of them panics.
    for algorithm in ALGORITHMS {
        let frame = plain_frame(&Note::text(prose()), algorithm);
        let mut rejected = 0;
        // Past the flags, type and name length: the compressed data itself.
        for i in note::HEADER_LEN + 3..frame.len() - 4 {
            let mut bad = frame.clone();
            bad[i] ^= 0x5A;
            reseal(&mut bad);
            match note::open_frame(&bad, b"") {
                Ok(_) => {}
                Err(Error::Malformed(_)) => rejected += 1,
                Err(other) => panic!("{algorithm:?} byte {i}: {other}"),
            }
        }
        assert!(rejected > 0, "{algorithm:?} never noticed any corruption");
        assert!(
            compress::unpack(algorithm, b"\xff\xff definitely not compressed data").is_err(),
            "{algorithm:?}"
        );
    }
}

#[test]
fn names_parse_and_print() {
    for compression in Compression::ALL {
        assert_eq!(Compression::parse(compression.id()), Some(compression));
        assert!(!compression.label().is_empty());
    }
    assert_eq!(Compression::parse("ZSTD"), Some(Compression::Zstd));
    assert_eq!(Compression::parse("br"), Some(Compression::Brotli));
    assert_eq!(Compression::parse("off"), Some(Compression::None));
    assert_eq!(Compression::parse("lzma"), None);
    assert_eq!(Compression::default(), Compression::Default);
    assert_eq!(Compression::parse("default"), Some(Compression::Default));
    // There is no try-them-all mode.
    assert_eq!(Compression::parse("auto"), None);
    assert_eq!(Compression::ALL.len(), 5);
    assert_eq!(Compression::Brotli.to_string(), "Brotli");
}
