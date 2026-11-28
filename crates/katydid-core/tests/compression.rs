//! Compression: the user's choice is honoured, reported, and read back.

mod common;

use common::{fast, png};
use katydid_core::compress::{self, Compression};
use katydid_core::crypto::KdfCost;
use katydid_core::note::{self, Note};
use katydid_core::{hide, reveal, Cipher, Error, HideOptions};

const PW: &[u8] = b"correct horse";
const ALGORITHMS: [Compression; 3] = [Compression::Deflate, Compression::Zstd, Compression::Brotli];

fn prose() -> String {
    "It was the best of times, it was the worst of times, it was the age of wisdom. ".repeat(40)
}

/// Bytes no algorithm can shrink.
fn noise(n: usize) -> Vec<u8> {
    let mut s = 0x9E37_79B9_u32;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s >> 24) as u8
        })
        .collect()
}

/// A frame around `note`, unencrypted, so the note's own bytes are visible.
fn plain_frame(note: &Note, compression: Compression) -> Vec<u8> {
    note::seal_frame(note, Cipher::None, b"", KdfCost::LIGHT, compression)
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
            Compression::Auto,
            "the report names what was used"
        );
        assert_eq!(report.note_bytes, note.data.len());
        if compression != Compression::Auto {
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
fn auto_keeps_the_smallest_result() {
    let cover = png(160, 120);
    let note = Note::text(prose());
    let report = |compression| {
        let opts = HideOptions {
            compression,
            cipher: Cipher::None,
            ..fast()
        };
        hide(&cover, &note, b"", &opts).unwrap().report
    };
    let auto = report(Compression::Auto);
    let smallest = ALGORITHMS
        .map(|a| report(a).packed_bytes)
        .into_iter()
        .min()
        .unwrap();
    assert_eq!(auto.packed_bytes, smallest);
    assert!(ALGORITHMS.contains(&auto.compression));
}

#[test]
fn auto_stores_incompressible_data_as_it_is() {
    let data = noise(4000);
    let (used, packed) = compress::pack(&data, Compression::Auto);
    assert_eq!(used, Compression::None);
    assert_eq!(packed, data);

    // And an empty note has nothing to gain either.
    assert_eq!(
        compress::pack(b"", Compression::Auto),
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
    let frame = plain_frame(&Note::text(prose()), Compression::Deflate);
    assert_eq!(frame[note::HEADER_LEN], 0b0000_0010, "text note, deflate");
    let file = plain_frame(&Note::file("n", prose().into_bytes()), Compression::Deflate);
    assert_eq!(file[note::HEADER_LEN], 0b0000_0011, "file note, deflate");
    let stored = plain_frame(&Note::text("x"), Compression::None);
    assert_eq!(stored[note::HEADER_LEN], 0, "text note, stored");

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
    let (opened, _, compression) = note::open_frame(&old, b"").unwrap();
    assert_eq!(opened.as_text(), Some("written by an older katydid"));
    assert_eq!(compression, Compression::Deflate);
}

#[test]
fn an_unknown_algorithm_code_or_flag_is_refused() {
    let frame = plain_frame(&Note::text("x"), Compression::None);
    // Codes 4 to 7 are unassigned; bits 4 to 7 are not flags at all.
    for flags in [4u8 << 1, 7 << 1, 0b0001_0000, 0b1000_0000] {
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
        for i in note::HEADER_LEN + 2..frame.len() - 4 {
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
    assert_eq!(Compression::default(), Compression::Auto);
    assert_eq!(Compression::Brotli.to_string(), "Brotli");
}
