//! WebP: lossless (VP8L) via the pure-Rust encoder in `image`, lossy (VP8) via
//! libwebp, and a private RIFF chunk for container embedding.

use std::io::Cursor;

use image::{ExtendedColorType, ImageDecoder, ImageEncoder, RgbaImage};

use super::Codec;
use crate::error::{Error, Result};

pub struct WebP;

/// FourCC of the chunk that carries a note. Unknown chunks are skipped by
/// every WebP reader; anyone listing the chunks will see this one.
const NOTE_CHUNK: [u8; 4] = *b"ktyD";

impl Codec for WebP {
    fn id(&self) -> &'static str {
        "webp"
    }
    fn label(&self) -> &'static str {
        "WebP"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["webp"]
    }
    fn sniff(&self, bytes: &[u8]) -> bool {
        bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP"
    }
    fn has_lossless(&self) -> bool {
        true
    }
    fn has_lossy(&self) -> bool {
        true
    }

    fn encode_lossless(&self, img: &RgbaImage) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut out).write_image(
            img,
            img.width(),
            img.height(),
            ExtendedColorType::Rgba8,
        )?;
        Ok(out)
    }

    fn encode_lossy(&self, img: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
        if img.width() > 16383 || img.height() > 16383 {
            return Err(Error::Image(
                "WebP is limited to 16383 pixels per side".into(),
            ));
        }
        let mem = webp::Encoder::from_rgba(img, img.width(), img.height())
            .encode(f32::from(quality.clamp(1, 100)));
        Ok(mem.to_vec())
    }

    fn attach(&self, file: &[u8], blob: &[u8]) -> Result<Vec<u8>> {
        let chunks = chunks(file).ok_or_else(|| Error::Image("not a valid WebP file".into()))?;
        let mut body = Vec::with_capacity(file.len() + blob.len() + 32);
        body.extend_from_slice(b"WEBP");
        // Extra chunks are only defined for the extended layout, so a simple
        // file (a bare VP8/VP8L chunk) is promoted by giving it a VP8X header.
        if chunks.first().map(|c| c.fourcc) != Some(*b"VP8X") {
            let decoder = image::codecs::webp::WebPDecoder::new(Cursor::new(file))?;
            let (w, h) = decoder.dimensions();
            let alpha = decoder.color_type().has_alpha();
            let mut vp8x = [0u8; 10];
            vp8x[0] = if alpha { 0x10 } else { 0 };
            vp8x[4..7].copy_from_slice(&(w - 1).to_le_bytes()[..3]);
            vp8x[7..10].copy_from_slice(&(h - 1).to_le_bytes()[..3]);
            push_chunk(&mut body, *b"VP8X", &vp8x);
        }
        for c in chunks.iter().filter(|c| c.fourcc != NOTE_CHUNK) {
            push_chunk(&mut body, c.fourcc, c.data);
        }
        push_chunk(&mut body, NOTE_CHUNK, blob);

        let size = u32::try_from(body.len()).map_err(|_| Error::TooLarge {
            needed: blob.len(),
            capacity: u32::MAX as usize,
        })?;
        let mut out = Vec::with_capacity(body.len() + 8);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&body);
        Ok(out)
    }

    fn attached(&self, file: &[u8]) -> Vec<Vec<u8>> {
        chunks(file)
            .unwrap_or_default()
            .iter()
            .rev()
            .filter(|c| c.fourcc == NOTE_CHUNK)
            .map(|c| c.data.to_vec())
            .collect()
    }

    fn detach(&self, file: &[u8], ours: &dyn Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
        let chunks = chunks(file)?;
        let is_ours = |c: &Chunk<'_>| c.fourcc == NOTE_CHUNK && ours(c.data);
        if !chunks.iter().any(is_ours) {
            return None;
        }
        // Everything else is copied through in order, including a VP8X
        // header an earlier attach may have added: it describes the image
        // correctly with or without a note chunk after it.
        let mut body = b"WEBP".to_vec();
        for c in chunks.iter().filter(|c| !is_ours(c)) {
            push_chunk(&mut body, c.fourcc, c.data);
        }
        let mut out = Vec::with_capacity(body.len() + 8);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        Some(out)
    }
}

struct Chunk<'a> {
    fourcc: [u8; 4],
    data: &'a [u8],
}

/// The chunks inside a RIFF/WEBP file, or `None` if it is not one. A chunk
/// that claims to run past the end of the file ends the walk (tolerating a
/// truncated tail, like decoders do).
fn chunks(file: &[u8]) -> Option<Vec<Chunk<'_>>> {
    if file.len() < 12 || &file[..4] != b"RIFF" || &file[8..12] != b"WEBP" {
        return None;
    }
    let mut out = Vec::new();
    let mut pos = 12usize;
    while pos + 8 <= file.len() {
        let fourcc: [u8; 4] = file[pos..pos + 4].try_into().unwrap();
        let len = u32::from_le_bytes(file[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let start = pos + 8;
        let Some(end) = start.checked_add(len).filter(|&e| e <= file.len()) else {
            break;
        };
        out.push(Chunk {
            fourcc,
            data: &file[start..end],
        });
        // Chunks are padded to an even length.
        pos = end + (len & 1);
    }
    Some(out)
}

fn push_chunk(out: &mut Vec<u8>, fourcc: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&fourcc);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}
