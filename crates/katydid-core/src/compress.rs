//! Compression of a note's content before it is encrypted.
//!
//! A smaller note changes fewer pixels and leaves more room, so a note is
//! compressed unless the user says otherwise. [`Compression`] is the choice:
//!
//! - **Default** runs one algorithm, Brotli, and keeps the result only if it
//!   is smaller. Already-compressed data (a JPEG, a zip, ciphertext) comes
//!   out no smaller and is stored as it is.
//! - **None** stores the bytes untouched.
//! - **Deflate**, **Zstandard** and **Brotli** use exactly that algorithm,
//!   as asked, even when it makes the note a little larger. An explicit
//!   choice is honoured rather than second-guessed; the report shows the
//!   sizes so the cost is visible.
//!
//! There is deliberately no "try them all and keep the best": that is three
//! times the work to save, typically, a handful of bytes. Someone who needs
//! those bytes can name the algorithm.
//!
//! Brotli is the default because notes are mostly short text, which is what
//! its built-in dictionary is for. Each algorithm runs at its strongest
//! setting: notes are small and the Argon2id step dominates the time.
//!
//! The algorithm used is recorded inside the encrypted note, so revealing
//! needs no option. Decompression is capped: the size a note inflates to is
//! chosen by whoever wrote it, and must not be allowed to exhaust memory.

use std::io::{Read, Write};

use crate::error::{Error, Result};

/// How a note's content is compressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Compression {
    /// One pass of the default algorithm (Brotli), kept if it helps.
    #[default]
    Default,
    /// Store the bytes as they are.
    None,
    /// DEFLATE (RFC 1951), the algorithm inside zip and gzip.
    Deflate,
    /// Zstandard.
    Zstd,
    /// Brotli. Usually the smallest for short text.
    Brotli,
}

/// The algorithm [`Compression::Default`] runs.
pub const DEFAULT_ALGORITHM: Compression = Compression::Brotli;

/// Ceiling on a decompressed note, so a crafted note cannot be a zip bomb.
const MAX_NOTE_BYTES: u64 = 256 * 1024 * 1024;

impl Compression {
    /// Every choice, in menu order.
    pub const ALL: [Compression; 5] = [
        Compression::Default,
        Compression::None,
        Compression::Deflate,
        Compression::Zstd,
        Compression::Brotli,
    ];

    /// The name used on the command line.
    pub fn id(self) -> &'static str {
        match self {
            Compression::Default => "default",
            Compression::None => "none",
            Compression::Deflate => "deflate",
            Compression::Zstd => "zstd",
            Compression::Brotli => "brotli",
        }
    }

    /// A label for menus.
    pub fn label(self) -> &'static str {
        match self {
            Compression::Default => "Default (Brotli)",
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
            "default" => Compression::Default,
            "none" | "off" | "store" => Compression::None,
            "deflate" | "zlib" | "gzip" => Compression::Deflate,
            "zstd" | "zstandard" => Compression::Zstd,
            "brotli" | "br" => Compression::Brotli,
            _ => return None,
        })
    }

    /// The code stored in the note's flags. `Default` is a way of choosing,
    /// not a stored form, so it has none.
    pub(crate) fn code(self) -> u8 {
        match self {
            Compression::Default | Compression::None => 0,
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
/// (never `Default`) and the bytes to store.
pub fn pack(data: &[u8], choice: Compression) -> (Compression, Vec<u8>) {
    let stored = || (Compression::None, data.to_vec());
    match choice {
        Compression::None => stored(),
        // One pass, kept only if it is strictly smaller.
        Compression::Default => match compress(DEFAULT_ALGORITHM, data) {
            Some(packed) if packed.len() < data.len() => (DEFAULT_ALGORITHM, packed),
            _ => stored(),
        },
        algorithm => match compress(algorithm, data) {
            Some(packed) => (algorithm, packed),
            // An encoder failing on in-memory data is not expected; store
            // the note rather than lose it.
            None => stored(),
        },
    }
}

/// The algorithm `choice` would use on `data` and the size it would store,
/// for showing an estimate before hiding.
pub fn packed_len(data: &[u8], choice: Compression) -> (Compression, usize) {
    let (used, packed) = pack(data, choice);
    (used, packed.len())
}

/// Undo [`pack`], refusing anything that would inflate past the 256 MiB cap.
pub fn unpack(algorithm: Compression, data: &[u8]) -> Result<Vec<u8>> {
    unpack_within(algorithm, data, MAX_NOTE_BYTES)
}

/// [`unpack`] with the cap as a parameter: at most `limit` bytes come out,
/// and input that would produce more is refused without being fully
/// inflated. `unpack` is this at the real cap; the parameter exists so the
/// cap's behaviour can be tested without a quarter-gigabyte fixture.
pub fn unpack_within(algorithm: Compression, data: &[u8], limit: u64) -> Result<Vec<u8>> {
    let bad = |_| Error::Malformed(format!("note data is not valid {}", algorithm.id()));
    let too_large = || Error::Malformed("note is implausibly large".into());
    let mut out = Vec::new();
    // One byte past the limit is enough to know it was exceeded.
    let read_limit = limit.saturating_add(1);
    match algorithm {
        Compression::None | Compression::Default => {
            return if data.len() as u64 > limit {
                Err(too_large())
            } else {
                Ok(data.to_vec())
            };
        }
        Compression::Deflate => flate2::read::DeflateDecoder::new(data)
            .take(read_limit)
            .read_to_end(&mut out)
            .map_err(bad)?,
        Compression::Zstd => zstd::stream::read::Decoder::new(data)
            .map_err(bad)?
            .take(read_limit)
            .read_to_end(&mut out)
            .map_err(bad)?,
        Compression::Brotli => brotli::Decompressor::new(data, 4096)
            .take(read_limit)
            .read_to_end(&mut out)
            .map_err(bad)?,
    };
    if out.len() as u64 > limit {
        return Err(too_large());
    }
    Ok(out)
}

fn compress(algorithm: Compression, data: &[u8]) -> Option<Vec<u8>> {
    match algorithm {
        Compression::Default | Compression::None => Some(data.to_vec()),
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
