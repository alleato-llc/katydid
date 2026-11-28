//! AVIF: lossy AV1 via `ravif` (rav1e), decoded by the system dav1d through
//! `image`, and an ISOBMFF `free` box for container embedding.
//!
//! There is no lossless encode: rav1e does not implement AV1's lossless mode,
//! and `ravif` at quality 100 still moves pixel values by one. Exact-LSB
//! embedding is therefore not offered for AVIF.

use image::RgbaImage;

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
        let mut found = Vec::new();
        let mut pos = 0usize;
        while pos + 8 <= file.len() {
            let size32 = u32::from_be_bytes(file[pos..pos + 4].try_into().unwrap()) as u64;
            let kind = &file[pos + 4..pos + 8];
            let (header, size) = match size32 {
                // 0: the box runs to the end of the file.
                0 => (8, (file.len() - pos) as u64),
                // 1: a 64-bit size follows the type.
                1 => {
                    let Some(big) = file.get(pos + 8..pos + 16) else {
                        break;
                    };
                    (16, u64::from_be_bytes(big.try_into().unwrap()))
                }
                n => (8, n),
            };
            let Some(end) = (pos as u64)
                .checked_add(size)
                .filter(|&e| e <= file.len() as u64 && size >= header)
            else {
                break;
            };
            if kind == b"free" {
                found.push(file[pos + header as usize..end as usize].to_vec());
            }
            pos = end as usize;
        }
        found.reverse();
        found
    }
}
