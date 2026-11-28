//! JPEG XL: lossless and lossy, with a private box for container embedding.
//!
//! Reading and the container work are pure Rust and always available.
//! Writing pixels goes through libjxl, which is looked for when the program
//! runs (see the `katydid-jxl` crate): without it this codec reports that it
//! can encode neither way, and the modes that need an encoder disable
//! themselves like they do for any format.

use std::io::Cursor;

use image::RgbaImage;
use katydid_jxl::Fidelity;

use super::isobmff::{boxes, push_box, TopBox};
use super::Codec;
use crate::error::{Error, Result};

pub struct Jxl;

/// A bare codestream starts with this.
const CODESTREAM: [u8; 2] = [0xFF, 0x0A];
/// A container starts with this signature box.
const SIGNATURE: [u8; 12] = *b"\0\0\0\x0cJXL \r\n\x87\n";
/// The file-type box that follows it.
const FILE_TYPE: [u8; 20] = *b"\0\0\0\x14ftypjxl \0\0\0\0jxl ";
/// The box that carries a note. Readers skip box types they do not know;
/// anyone listing the boxes will see this one.
const NOTE_BOX: [u8; 4] = *b"ktyD";

impl Codec for Jxl {
    fn id(&self) -> &'static str {
        "jxl"
    }
    fn label(&self) -> &'static str {
        "JPEG XL"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["jxl"]
    }
    fn sniff(&self, bytes: &[u8]) -> bool {
        bytes.starts_with(&CODESTREAM) || bytes.starts_with(&SIGNATURE)
    }
    fn has_lossless(&self) -> bool {
        katydid_jxl::status().is_ok()
    }
    fn has_lossy(&self) -> bool {
        katydid_jxl::status().is_ok()
    }
    fn missing(&self) -> Option<String> {
        katydid_jxl::status().err().map(|why| {
            format!(
                "JPEG XL can be read here but not written: {why}. Install libjxl, or set {} to its path",
                katydid_jxl::OVERRIDE
            )
        })
    }

    fn decode(&self, bytes: &[u8]) -> Result<RgbaImage> {
        let decoder = jxl_oxide::integration::JxlDecoder::new(Cursor::new(bytes))?;
        Ok(image::DynamicImage::from_decoder(decoder)?.to_rgba8())
    }

    fn encode_lossless(&self, img: &RgbaImage) -> Result<Vec<u8>> {
        self.encode(img, Fidelity::Lossless)
    }

    fn encode_lossy(&self, img: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
        self.encode(img, Fidelity::Distance(distance(quality)))
    }

    fn attach(&self, file: &[u8], blob: &[u8]) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(file.len() + blob.len() + 64);
        // A bare codestream has nowhere to put a box, so it is wrapped in
        // the container first: signature, file type, then the codestream
        // whole in one box.
        if file.starts_with(&CODESTREAM) {
            out.extend_from_slice(&SIGNATURE);
            out.extend_from_slice(&FILE_TYPE);
            push_box(&mut out, NOTE_BOX, blob);
            push_box(&mut out, *b"jxlc", file);
            return Ok(out);
        }
        let invalid = || Error::Image("not a valid JPEG XL file".into());
        if !file.starts_with(&SIGNATURE) {
            return Err(invalid());
        }
        let boxes = boxes(file);
        // Before the image data, not after: the last box of a file may be
        // one that runs "to the end", and anything put after it would be
        // read as part of it.
        let image = boxes.iter().position(is_image).ok_or_else(invalid)?;
        for (i, b) in boxes.iter().enumerate() {
            if i == image {
                push_box(&mut out, NOTE_BOX, blob);
            }
            if b.kind != NOTE_BOX {
                out.extend_from_slice(&file[b.start..b.end]);
            }
        }
        out.extend_from_slice(&file[boxes.last().map_or(0, |b| b.end)..]);
        Ok(out)
    }

    fn attached(&self, file: &[u8]) -> Vec<Vec<u8>> {
        if !file.starts_with(&SIGNATURE) {
            return Vec::new();
        }
        boxes(file)
            .iter()
            .rev()
            .filter(|b| b.kind == NOTE_BOX)
            .map(|b| file[b.payload..b.end].to_vec())
            .collect()
    }

    fn detach(&self, file: &[u8], ours: &dyn Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
        if !file.starts_with(&SIGNATURE) {
            return None;
        }
        let boxes = boxes(file);
        let is_ours = |b: &TopBox| b.kind == NOTE_BOX && ours(&file[b.payload..b.end]);
        if !boxes.iter().any(is_ours) {
            return None;
        }
        // Nothing in this container is addressed by file offset, so a box
        // can simply be left out. The container stays, even if the file
        // began as a bare codestream: it is the same image either way.
        let mut out = Vec::with_capacity(file.len());
        for b in boxes.iter().filter(|b| !is_ours(b)) {
            out.extend_from_slice(&file[b.start..b.end]);
        }
        out.extend_from_slice(&file[boxes.last().map_or(0, |b| b.end)..]);
        Some(out)
    }
}

impl Jxl {
    fn encode(&self, img: &RgbaImage, fidelity: Fidelity) -> Result<Vec<u8>> {
        if let Some(why) = self.missing() {
            return Err(Error::Unsupported(why));
        }
        // An opaque image is written without an alpha channel; it decodes
        // to the same pixels.
        let encoded = if img.pixels().all(|p| p[3] == 255) {
            let rgb: Vec<u8> = img.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
            katydid_jxl::encode(&rgb, img.width(), img.height(), 3, fidelity)
        } else {
            katydid_jxl::encode(img, img.width(), img.height(), 4, fidelity)
        };
        encoded.map_err(Error::Image)
    }
}

/// The codestream, whole (`jxlc`) or in parts (`jxlp`).
fn is_image(b: &TopBox) -> bool {
    b.kind == *b"jxlc" || b.kind == *b"jxlp"
}

/// libjxl's own mapping from a 1 to 100 quality to its distance setting,
/// held just above zero: distance zero is lossless, and this is the lossy
/// encoder.
fn distance(quality: u8) -> f32 {
    let q = f32::from(quality.clamp(1, 100));
    let d = if q >= 30.0 {
        0.1 + (100.0 - q) * 0.09
    } else {
        53.0 / 3000.0 * q * q - 23.0 / 20.0 * q + 25.0
    };
    d.max(0.1)
}
