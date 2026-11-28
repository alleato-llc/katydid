//! AVIF: lossy AV1 via `ravif` (rav1e), decoded by the system dav1d through
//! `image`, and an ISOBMFF `free` box for container embedding.
//!
//! There is no lossless encode: rav1e does not implement AV1's lossless mode,
//! and `ravif` at quality 100 still moves pixel values by one. Exact-LSB
//! embedding is therefore not offered for AVIF.

use image::RgbaImage;

use super::isobmff::{boxes, TopBox};
use super::Codec;
use crate::error::{Error, Result};

pub struct Avif;

/// rav1e speed preset (1 slowest/best to 10 fastest). The robust carrier may
/// encode a cover several times while it searches for a setting that
/// survives, so this leans fast.
const SPEED: u8 = 7;

impl Codec for Avif {
    fn id(&self) -> &'static str {
        "avif"
    }
    fn label(&self) -> &'static str {
        "AVIF"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["avif"]
    }
    fn sniff(&self, bytes: &[u8]) -> bool {
        // An `ftyp` box whose major or compatible brands include an AVIF one.
        if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
            return false;
        }
        let size = (u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize).min(bytes.len());
        let major = bytes[8..12].as_chunks::<4>().0;
        let compatible = bytes.get(16..size).unwrap_or(&[]).as_chunks::<4>().0;
        let mut brands = major.iter().chain(compatible);
        brands.any(|b| b == b"avif" || b == b"avis")
    }
    fn has_lossy(&self) -> bool {
        true
    }

    fn encode_lossy(&self, img: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
        let pixels: Vec<rgb::RGBA8> = img
            .pixels()
            .map(|p| rgb::RGBA8::new(p[0], p[1], p[2], p[3]))
            .collect();
        let q = f32::from(quality.clamp(1, 100));
        let encoded = ravif::Encoder::new()
            .with_quality(q)
            .with_alpha_quality(q)
            .with_speed(SPEED)
            .encode_rgba(ravif::Img::new(
                pixels.as_slice(),
                img.width() as usize,
                img.height() as usize,
            ))
            .map_err(|e| Error::Image(format!("AVIF encode: {e}")))?;
        Ok(encoded.avif_file)
    }

    fn attach(&self, file: &[u8], blob: &[u8]) -> Result<Vec<u8>> {
        if !self.sniff(file) {
            return Err(Error::Image("not a valid AVIF file".into()));
        }
        let size = u32::try_from(blob.len() + 8).map_err(|_| Error::TooLarge {
            needed: blob.len(),
            capacity: u32::MAX as usize - 8,
        })?;
        // Item locations in AVIF are absolute file offsets, so a box appended
        // after everything else moves nothing. `free` is the standard
        // "ignore this space" box.
        let mut out = Vec::with_capacity(file.len() + blob.len() + 8);
        out.extend_from_slice(file);
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(b"free");
        out.extend_from_slice(blob);
        Ok(out)
    }

    fn attached(&self, file: &[u8]) -> Vec<Vec<u8>> {
        let mut found: Vec<Vec<u8>> = boxes(file)
            .into_iter()
            .filter(|b| b.is_free())
            .map(|b| file[b.payload..b.end].to_vec())
            .collect();
        found.reverse();
        found
    }

    fn detach(&self, file: &[u8], ours: &dyn Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
        if !self.sniff(file) {
            return None;
        }
        let boxes = boxes(file);
        let is_ours = |b: &TopBox| b.is_free() && ours(&file[b.payload..b.end]);
        if !boxes.iter().any(is_ours) {
            return None;
        }
        // An AVIF locates its image data by absolute file offset, so a box
        // can only be cut out if nothing that is addressed that way comes
        // after it. Past the last real box there are only `free` boxes, and
        // those can go. One of ours that sits before real data (which this
        // tool never writes, but a file may have been rearranged) keeps its
        // place and size and has its contents zeroed instead.
        let tail = boxes
            .iter()
            .rposition(|b| !b.is_free())
            .map_or(0, |i| i + 1);
        let mut out = Vec::with_capacity(file.len());
        for (i, b) in boxes.iter().enumerate() {
            if !is_ours(b) {
                out.extend_from_slice(&file[b.start..b.end]);
            } else if i < tail {
                out.extend_from_slice(&file[b.start..b.payload]);
                out.resize(out.len() + (b.end - b.payload), 0);
            }
        }
        // Anything after the last well-formed box is not ours to drop.
        out.extend_from_slice(&file[boxes.last().map_or(0, |b| b.end)..]);
        Some(out)
    }
}
