//! Image formats.
//!
//! Everything format-specific sits behind [`Codec`]: turning bytes into pixels
//! and back, and tucking an opaque blob into the container. The carriers (in
//! `carrier`) only ever see pixels or a `&dyn Codec`, so they know nothing
//! about WebP or AVIF.
//!
//! **Adding a format** (PNG, JPEG, ...): add a [`Format`] variant, implement
//! [`Codec`] for it in a new file here, and return it from [`Format::codec`].
//! A codec that cannot do something (JPEG has no lossless encode) leaves the
//! default method, which reports `Unsupported`; the modes that need it then
//! become unavailable for that format with no other change.

use image::RgbaImage;

use crate::error::{Error, Result};

mod avif;
mod webp;

/// An output format katydid can write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Format {
    /// WebP (lossless VP8L or lossy VP8).
    #[default]
    WebP,
    /// AVIF (lossy AV1).
    Avif,
}

impl Format {
    /// Every format, in menu order.
    pub const ALL: [Format; 2] = [Format::WebP, Format::Avif];

    /// The codec implementing this format.
    pub fn codec(self) -> &'static dyn Codec {
        match self {
            Format::WebP => &webp::WebP,
            Format::Avif => &avif::Avif,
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
}

/// Decode any supported image (the writable formats, plus PNG and JPEG as
/// cover sources) to RGBA.
pub fn decode(bytes: &[u8]) -> Result<RgbaImage> {
    Ok(image::load_from_memory(bytes)?.to_rgba8())
}

/// A short name for the format of `bytes`, for display.
pub fn describe(bytes: &[u8]) -> &'static str {
    if let Some(f) = Format::sniff(bytes) {
        return f.codec().label();
    }
    match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => "PNG",
        Ok(image::ImageFormat::Jpeg) => "JPEG",
        Ok(_) => "other",
        Err(_) => "unknown",
    }
}
