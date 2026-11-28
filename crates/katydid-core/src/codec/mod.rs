//! Image formats.
//!
//! Everything format-specific sits behind [`Codec`]: turning bytes into pixels
//! and back, and tucking an opaque blob into the container. The carriers (in
//! `carrier`) only ever see pixels or a `&dyn Codec`, so they know nothing
//! about any one format.
//!
//! **Adding a format**: add a [`Format`] variant, implement
//! [`Codec`] for it in a new file here, and return it from [`Format::codec`].
//! A codec that cannot do something (JPEG has no lossless encode) leaves the
//! default method, which reports `Unsupported`; the modes that need it then
//! become unavailable for that format with no other change.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::RgbaImage;

use crate::error::{Error, Result};

mod avif;
mod isobmff;
mod jpeg;
mod jxl;
mod png;
mod tiff;
mod webp;

/// An output format katydid can write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Format {
    /// WebP (lossless VP8L or lossy VP8).
    #[default]
    WebP,
    /// AVIF (lossy AV1).
    Avif,
    /// PNG (lossless).
    Png,
    /// JPEG (lossy).
    Jpeg,
    /// TIFF (lossless, uncompressed).
    Tiff,
    /// JPEG XL (lossless or lossy). Always readable; writable when libjxl
    /// is found at run time.
    Jxl,
}

impl Format {
    /// Every format, in menu order.
    pub const ALL: [Format; 6] = [
        Format::WebP,
        Format::Avif,
        Format::Png,
        Format::Jpeg,
        Format::Tiff,
        Format::Jxl,
    ];

    /// The formats that can be written on this machine, in menu order: all
    /// of them, less any whose encoder is a library that was not found.
    /// This is what a frontend offers as an output format.
    pub fn writable() -> Vec<Format> {
        Format::ALL
            .into_iter()
            .filter(|f| f.codec().missing().is_none())
            .collect()
    }

    /// The codec implementing this format.
    pub fn codec(self) -> &'static dyn Codec {
        match self {
            Format::WebP => &webp::WebP,
            Format::Avif => &avif::Avif,
            Format::Png => &png::Png,
            Format::Jpeg => &jpeg::Jpeg,
            Format::Tiff => &tiff::Tiff,
            Format::Jxl => &jxl::Jxl,
        }
    }

    /// The name used on the command line.
    pub fn id(self) -> &'static str {
        self.codec().id()
    }

    /// Parse a command-line name or file extension.
    pub fn parse(s: &str) -> Option<Format> {
        let s = s.trim_start_matches('.').to_ascii_lowercase();
        Format::ALL
            .into_iter()
            .find(|f| f.codec().extensions().contains(&s.as_str()))
    }

    /// The format a path's extension names.
    pub fn from_path(path: &std::path::Path) -> Option<Format> {
        Format::parse(path.extension()?.to_str()?)
    }

    /// The format these bytes are in, if it is one katydid writes.
    pub fn sniff(bytes: &[u8]) -> Option<Format> {
        Format::ALL.into_iter().find(|f| f.codec().sniff(bytes))
    }
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.codec().label())
    }
}

/// One image format's pixel and container operations.
pub trait Codec: Sync {
    /// Command-line name, e.g. `webp`.
    fn id(&self) -> &'static str;
    /// Display name, e.g. `WebP`.
    fn label(&self) -> &'static str;
    /// File extensions, lowercase, the preferred one first.
    fn extensions(&self) -> &'static [&'static str];
    /// Whether `bytes` look like this format.
    fn sniff(&self, bytes: &[u8]) -> bool;

    /// Whether [`Codec::encode_lossless`] is implemented.
    fn has_lossless(&self) -> bool {
        false
    }
    /// Whether [`Codec::encode_lossy`] is implemented.
    fn has_lossy(&self) -> bool {
        false
    }

    /// Why this format cannot be written on this machine, if it cannot: its
    /// encoder is a library that is looked for at run time and was not
    /// found. `None` for every format whose encoder is built in.
    fn missing(&self) -> Option<String> {
        None
    }

    /// Decode a file of this format to RGBA.
    fn decode(&self, bytes: &[u8]) -> Result<RgbaImage> {
        Ok(image::load_from_memory(bytes)?.to_rgba8())
    }

    /// Encode so that decoding returns exactly these pixels.
    fn encode_lossless(&self, _img: &RgbaImage) -> Result<Vec<u8>> {
        Err(Error::Unsupported(format!(
            "{} has no lossless encoder here",
            self.label()
        )))
    }

    /// Encode lossily at `quality` (1 to 100).
    fn encode_lossy(&self, _img: &RgbaImage, _quality: u8) -> Result<Vec<u8>> {
        Err(Error::Unsupported(format!(
            "{} has no lossy encoder here",
            self.label()
        )))
    }

    /// Return `file` with `blob` stored in the container, where image viewers
    /// ignore it. The pixels must be untouched. Any blob a previous call
    /// stored may be replaced.
    fn attach(&self, file: &[u8], blob: &[u8]) -> Result<Vec<u8>>;

    /// Blobs that [`Codec::attach`] may have stored, newest first. Returns
    /// candidates only; the caller decides whether one is really a note.
    fn attached(&self, file: &[u8]) -> Vec<Vec<u8>>;

    /// Return `file` without the stored blobs for which `ours` is true, or
    /// `None` if there are none. The image data must be untouched, and so
    /// must every blob `ours` rejects: a file can carry something stored by
    /// someone else, and removing a note is not licence to remove that.
    fn detach(&self, file: &[u8], ours: &dyn Fn(&[u8]) -> bool) -> Option<Vec<u8>>;
}

/// Decode any supported image to RGBA.
///
/// The bytes are untrusted, and a decoder handed damaged data can run
/// without end (the AVIF decoder has been seen to). So decoding is given a
/// deadline, [`decode_deadline`], and abandoned when it passes.
pub fn decode(bytes: &[u8]) -> Result<RgbaImage> {
    decode_within(bytes, decode_deadline())
}

/// [`decode`] with the deadline given: `None` waits for as long as it takes.
///
/// With a deadline the decoder runs on a thread of its own. A thread cannot
/// be stopped from outside, so one that overruns is left behind, still
/// working, until the program exits; the caller gets an error and carries
/// on. That costs a processor core for the rest of a long-lived session,
/// which is the price of not hanging.
pub fn decode_within(bytes: &[u8], deadline: Option<Duration>) -> Result<RgbaImage> {
    let Some(deadline) = deadline else {
        return decode_now(bytes);
    };
    let owned = bytes.to_vec();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("katydid-decode".into())
        .spawn(move || {
            let _ = tx.send(decode_now(&owned));
        })
        .map_err(|e| Error::Image(format!("could not start the decoder: {e}")))?;
    match rx.recv_timeout(deadline) {
        Ok(result) => result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(Error::Image(format!(
            "decoding took longer than {} seconds and was abandoned; the file may be damaged \
             (the limit is {DECODE_DEADLINE_ENV}, in seconds; 0 for none)",
            deadline.as_secs_f64()
        ))),
        // The decoder panicked. That is its bug, on someone else's bytes,
        // and not a reason to take the program down.
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Err(Error::Image("the image decoder failed".into()))
        }
    }
}

fn decode_now(bytes: &[u8]) -> Result<RgbaImage> {
    match Format::sniff(bytes) {
        Some(format) => format.codec().decode(bytes),
        None => Ok(image::load_from_memory(bytes)?.to_rgba8()),
    }
}

/// The environment variable that sets the decode deadline, in seconds
/// (fractions allowed). `0` means no deadline.
pub const DECODE_DEADLINE_ENV: &str = "KATYDID_DECODE_TIMEOUT";

/// The deadline when nothing sets one: far longer than any real image
/// takes, short enough that a hung decoder is noticed.
pub const DEFAULT_DECODE_DEADLINE: Duration = Duration::from_secs(30);

/// The deadline in milliseconds, once known. `UNSET` until first asked.
static DECODE_DEADLINE_MS: AtomicU64 = AtomicU64::new(UNSET);
const UNSET: u64 = u64::MAX;
const NO_DEADLINE: u64 = 0;

/// How long [`decode`] waits: what [`set_decode_deadline`] last said, or
/// else [`DECODE_DEADLINE_ENV`], or else [`DEFAULT_DECODE_DEADLINE`].
/// `None` means no deadline.
pub fn decode_deadline() -> Option<Duration> {
    let mut ms = DECODE_DEADLINE_MS.load(Ordering::Relaxed);
    if ms == UNSET {
        let from_env = std::env::var(DECODE_DEADLINE_ENV)
            .ok()
            .and_then(|s| parse_deadline(&s).ok());
        ms = to_ms(from_env.unwrap_or(Some(DEFAULT_DECODE_DEADLINE)));
        DECODE_DEADLINE_MS.store(ms, Ordering::Relaxed);
    }
    (ms != NO_DEADLINE).then(|| Duration::from_millis(ms))
}

/// Set the decode deadline for the rest of the program; `None` for none.
pub fn set_decode_deadline(deadline: Option<Duration>) {
    DECODE_DEADLINE_MS.store(to_ms(deadline), Ordering::Relaxed);
}

/// Parse a deadline as the user writes it: seconds, fractions allowed, `0`
/// for no deadline.
pub fn parse_deadline(s: &str) -> std::result::Result<Option<Duration>, String> {
    let seconds = s.trim().parse::<f64>().unwrap_or(f64::NAN);
    if seconds == 0.0 {
        return Ok(None);
    }
    match seconds {
        seconds if seconds > 0.0 && seconds.is_finite() => {
            Ok(Some(Duration::from_secs_f64(seconds.min(86_400.0))))
        }
        _ => Err(format!("{s:?} is not a number of seconds (0 for no limit)")),
    }
}

fn to_ms(deadline: Option<Duration>) -> u64 {
    match deadline {
        None => NO_DEADLINE,
        // At least a millisecond, and never the two reserved values.
        Some(d) => (d.as_millis() as u64).clamp(1, UNSET - 1),
    }
}

/// A short name for the format of `bytes`, for display.
pub fn describe(bytes: &[u8]) -> &'static str {
    if let Some(f) = Format::sniff(bytes) {
        return f.codec().label();
    }
    match image::guess_format(bytes) {
        Ok(_) => "other",
        Err(_) => "unknown",
    }
}
