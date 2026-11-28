//! Every option, in every format that offers it, through hide and reveal.
//!
//! For each format and each mode it supports: every cipher, every
//! compression choice, every setting of the mode's own control, and both
//! kinds of note. Each case hides, checks the output is an image of that
//! format, and reveals with the right password. A wrong one is tried once
//! per format and mode: whether it finds anything depends on the password
//! and the carrier, not on the cipher or compression inside the frame, and
//! each try walks every Argon2id preset for every salt, about a second.
//! Run with `--nocapture` for the table.

mod common;

use common::{fast, png, prose};
use katydid_core::codec;
use katydid_core::{
    check_supported, hide, reveal, Cipher, Compression, Error, Format, HideOptions, Mode, Note,
};

const PW: &[u8] = b"correct horse";

/// Hide and reveal once; panic with the case's name if anything is off.
fn round_trip(what: &str, cover: &[u8], note: &Note, opts: &HideOptions, wrong_too: bool) {
    let password: &[u8] = if opts.cipher == Cipher::None { b"" } else { PW };
    let hidden = hide(cover, note, password, opts).unwrap_or_else(|e| panic!("{what}: hide: {e}"));
    assert_eq!(Format::sniff(&hidden.bytes), Some(opts.format), "{what}");
    let decoded = codec::decode(&hidden.bytes).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(decoded.dimensions(), (640, 480), "{what}");

    let found = reveal(&hidden.bytes, password).unwrap_or_else(|e| panic!("{what}: reveal: {e}"));
    assert_eq!(&found.note, note, "{what}: the note changed");
    assert_eq!(
        (found.mode, found.cipher),
        (opts.mode, opts.cipher),
        "{what}"
    );
    assert_eq!(found.compression, hidden.report.compression, "{what}");
    if !wrong_too {
        return;
    }
    assert!(
        matches!(
            reveal(&hidden.bytes, b"not the password"),
            Err(Error::NothingFound)
        ),
        "{what}: a wrong password found something"
    );
}

#[test]
fn every_option_each_format_offers_hides_and_reveals() {
    let cover = png(640, 480);
    let text = Note::text("Meet at the old oak at noon. Bring the ledger.");
    // Compressible, so every algorithm has something to do; short enough
    // to fit the lossy mode uncompressed.
    let file = Note::file("ledger.txt", prose().into_bytes()[..400].to_vec());
    let mut table = Vec::new();
    let mut cases = 0;

    for format in Format::writable() {
        for mode in Mode::ALL {
            if check_supported(format, mode).is_err() {
                table.push(format!(
                    "{:<8} {:<7} not offered",
                    format.to_string(),
                    mode.id()
                ));
                continue;
            }
            let base = HideOptions {
                format,
                mode,
                ..fast()
            };
            let name = |detail: String| format!("{format} {} {detail}", mode.id());

            for cipher in Cipher::ALL {
                let opts = HideOptions {
                    cipher,
                    ..base.clone()
                };
                round_trip(
                    &name(format!("cipher {}", cipher.id())),
                    &cover,
                    &text,
                    &opts,
                    cipher == Cipher::default(),
                );
                cases += 1;
            }
            for compression in Compression::ALL {
                let opts = HideOptions {
                    compression,
                    ..base.clone()
                };
                round_trip(
                    &name(format!("compress {}", compression.id())),
                    &cover,
                    &file,
                    &opts,
                    false,
                );
                cases += 1;
            }
            let own = match mode {
                Mode::Lsb => {
                    for lsb_bits in [1, 2] {
                        let opts = HideOptions {
                            lsb_bits,
                            ..base.clone()
                        };
                        round_trip(
                            &name(format!("bits {lsb_bits}")),
                            &cover,
                            &file,
                            &opts,
                            false,
                        );
                        cases += 1;
                    }
                    "bits 1-2"
                }
                Mode::Robust => {
                    for strength in [1, 2, 3] {
                        for quality in [75, 95] {
                            // The strongest setting holds 80 bytes in a cover
                            // this size, so these cases carry a short note
                            // with no cipher's overhead; the ciphers are
                            // covered above.
                            let opts = HideOptions {
                                strength,
                                quality,
                                cipher: Cipher::None,
                                ..base.clone()
                            };
                            round_trip(
                                &name(format!("strength {strength} quality {quality}")),
                                &cover,
                                &Note::text("noon, the old oak"),
                                &opts,
                                false,
                            );
                            cases += 1;
                        }
                    }
                    "strength 1-3 x quality 75, 95"
                }
                // The container mode has no control of its own; quality only
                // matters when the cover has to be encoded lossily first.
                Mode::Meta => "no control of its own",
            };
            table.push(format!(
                "{:<8} {:<7} {} ciphers, {} compression choices, text and file, {own}",
                format.to_string(),
                mode.id(),
                Cipher::ALL.len(),
                Compression::ALL.len(),
            ));
        }
    }
    for format in Format::ALL {
        if let Some(why) = format.codec().missing() {
            table.push(format!(
                "{:<8} not written on this machine: {why}",
                format.to_string()
            ));
        }
    }
    println!(
        "\n{}\n{cases} hide-and-reveal cases passed",
        table.join("\n")
    );
}
