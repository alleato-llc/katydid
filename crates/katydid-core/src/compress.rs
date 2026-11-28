//! Compression of a note's content before it is encrypted.
//!
//! A smaller note changes fewer pixels and leaves more room, so compressing
//! is nearly always right; but which algorithm wins depends on the data, and
//! the choice is the user's to make. [`Compression`] is that choice:
//!
//! - **Auto** (the default) tries every algorithm and keeps whichever result
//!   is smallest, including "none" when nothing helps. Already-compressed
//!   data (a JPEG, a zip, ciphertext) ends up stored as it is.
//! - **None** stores the bytes untouched.
//! - **Deflate**, **Zstandard** and **Brotli** use exactly that algorithm,
//!   as asked, even when it makes the note a little larger. An explicit
//!   choice is honoured rather than second-guessed; the report shows the
//!   sizes so the cost is visible.
//!
//! Each algorithm runs at its strongest setting. Notes are small and the
//! Argon2id step dominates the time, so there is nothing to gain from a
//! faster, weaker level.
//!
//! The algorithm used is recorded inside the encrypted note, so revealing
//! needs no option. Decompression is capped: the size a note inflates to is
//! chosen by whoever wrote it, and must not be allowed to exhaust memory.

use std::io::{Read, Write};

use crate::error::{Error, Result};

/// How a note's content is compressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Compression {
    /// Try everything and keep the smallest result.
    #[default]
    Auto,
    /// Store the bytes as they are.
    None,
    /// DEFLATE (RFC 1951), the algorithm inside zip and gzip.
    Deflate,
    /// Zstandard.
    Zstd,
    /// Brotli. Usually the smallest for short text.
    Brotli,
}

/// Ceiling on a decompressed note, so a crafted note cannot be a zip bomb.
const MAX_NOTE_BYTES: u64 = 256 * 1024 * 1024;

/// Above this, Auto leaves Brotli out. At its strongest setting Brotli
/// compresses around a megabyte a second, which is a long wait on a large
/// file for a result Zstandard usually comes close to.
const AUTO_BROTLI_LIMIT: usize = 8 * 1024 * 1024;

impl Compression {
    /// Every choice, in menu order.
    pub const ALL: [Compression; 5] = [
        Compression::Auto,
        Compression::None,
        Compression::Deflate,
        Compression::Zstd,
        Compression::Brotli,
    ];

    /// The algorithms themselves: what a stored note can actually be in.
    const ALGORITHMS: [Compression; 3] =
        [Compression::Deflate, Compression::Zstd, Compression::Brotli];

    /// The name used on the command line.
    pub fn id(self) -> &'static str {
        match self {
            Compression::Auto => "auto",
            Compression::None => "none",
            Compression::Deflate => "deflate",
            Compression::Zstd => "zstd",
            Compression::Brotli => "brotli",
        }
    }

    /// A label for menus.
    pub fn label(self) -> &'static str {
        match self {
            Compression::Auto => "Auto (smallest)",
            Compression::None => "None",
            Compression::Deflate => "Deflate",
            Compression::Zstd => "Zstandard",
            Compression::Brotli => "Brotli",
        }
    }

    /// Parse a command-line name.
    pub fn parse(s: &str) -> Option<Compression> {
        let s = s.to_ascii_lowercase();
        Some(match s.as_str() {
            "auto" | "best" | "smallest" => Compression::Auto,
            "none" | "off" | "store" => Compression::None,
            "deflate" | "zlib" | "gzip" => Compression::Deflate,
            "zstd" | "zstandard" => Compression::Zstd,
            "brotli" | "br" => Compression::Brotli,
            _ => return None,
        })
    }

    /// The code stored in the note's flags. `Auto` is a way of choosing, not
    /// a stored form, so it has none.
    pub(crate) fn code(self) -> u8 {
        match self {
            Compression::Auto | Compression::None => 0,
            Compression::Deflate => 1,
            Compression::Zstd => 2,
            Compression::Brotli => 3,
        }
    }

    /// Inverse of [`Compression::code`].
    pub(crate) fn from_code(code: u8) -> Option<Compression> {
        Some(match code {
            0 => Compression::None,
            1 => Compression::Deflate,
            2 => Compression::Zstd,
            3 => Compression::Brotli,
            _ => return None,
        })
    }
}

impl std::fmt::Display for Compression {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Compress `data` as `choice` asks. Returns the algorithm actually used
/// (never `Auto`) and the bytes to store.
pub fn pack(data: &[u8], choice: Compression) -> (Compression, Vec<u8>) {
    match choice {
        Compression::None => (Compression::None, data.to_vec()),
        Compression::Auto => {
            let mut best = (Compression::None, data.to_vec());
            for algorithm in Compression::ALGORITHMS {
                if algorithm == Compression::Brotli && data.len() > AUTO_BROTLI_LIMIT {
                    continue;
                }
                // Strictly smaller, so ties go to the earlier, plainer form.
                if let Some(packed) = compress(algorithm, data).filter(|p| p.len() < best.1.len()) {
                    best = (algorithm, packed);
                }
            }
            best
        }
        algorithm => match compress(algorithm, data) {
            Some(packed) => (algorithm, packed),
            // An encoder failing on in-memory data is not expected; store
            // the note rather than lose it.
            None => (Compression::None, data.to_vec()),
        },
    }
}

/// The algorithm `choice` would use on `data` and the size it would store,
/// for showing an estimate before hiding.
pub fn packed_len(data: &[u8], choice: Compression) -> (Compression, usize) {
    let (used, packed) = pack(data, choice);
    (used, packed.len())
}

/// Undo [`pack`].
pub fn unpack(algorithm: Compression, data: &[u8]) -> Result<Vec<u8>> {
    let bad = |_| Error::Malformed(format!("note data is not valid {}", algorithm.id()));
    let mut out = Vec::new();
    let limit = MAX_NOTE_BYTES + 1;
    match algorithm {
        Compression::None | Compression::Auto => return Ok(data.to_vec()),
        Compression::Deflate => flate2::read::DeflateDecoder::new(data)
            .take(limit)
            .read_to_end(&mut out)
            .map_err(bad)?,
        Compression::Zstd => zstd::stream::read::Decoder::new(data)
            .map_err(bad)?
            .take(limit)
            .read_to_end(&mut out)
            .map_err(bad)?,
        Compression::Brotli => brotli::Decompressor::new(data, 4096)
            .take(limit)
            .read_to_end(&mut out)
            .map_err(bad)?,
    };
    if out.len() as u64 > MAX_NOTE_BYTES {
        return Err(Error::Malformed("note is implausibly large".into()));
    }
    Ok(out)
}

fn compress(algorithm: Compression, data: &[u8]) -> Option<Vec<u8>> {
    match algorithm {
        Compression::Auto | Compression::None => Some(data.to_vec()),
        Compression::Deflate => {
            let mut encoder =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
            encoder.write_all(data).ok()?;
            encoder.finish().ok()
        }
        // Level 19 is zstd's strongest ordinary level; 20 and up need a
        // window the decoder would have to be told to allow.
        Compression::Zstd => zstd::bulk::compress(data, 19).ok(),
        Compression::Brotli => {
            let mut out = Vec::new();
            {
                // Quality 11 (the maximum) and a 4 MiB window.
                let mut encoder = brotli::CompressorWriter::new(&mut out, 4096, 11, 22);
                encoder.write_all(data).ok()?;
            }
            Some(out)
        }
    }
}
