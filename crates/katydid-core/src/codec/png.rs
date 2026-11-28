//! PNG: lossless only, with a private ancillary chunk for container
//! embedding. There is no lossy PNG, so the `robust` mode is unavailable.

use image::{ExtendedColorType, ImageEncoder, RgbaImage};

use super::Codec;
use crate::error::{Error, Result};

pub struct Png;

const SIGNATURE: [u8; 8] = *b"\x89PNG\r\n\x1a\n";

/// The chunk that carries a note. The case of each letter is meaningful in
/// PNG: ancillary (a decoder may skip it), private (not a registered type),
/// the reserved bit clear, and safe to copy (an editor that does not know it
/// may keep it). Anyone listing the chunks will see it.
const NOTE_CHUNK: [u8; 4] = *b"ktYd";

impl Codec for Png {
    fn id(&self) -> &'static str {
        "png"
    }
    fn label(&self) -> &'static str {
        "PNG"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["png"]
    }
    fn sniff(&self, bytes: &[u8]) -> bool {
        bytes.starts_with(&SIGNATURE)
    }
    fn has_lossless(&self) -> bool {
        true
    }

    fn encode_lossless(&self, img: &RgbaImage) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out).write_image(
            img,
            img.width(),
            img.height(),
            ExtendedColorType::Rgba8,
        )?;
        Ok(out)
    }

    fn attach(&self, file: &[u8], blob: &[u8]) -> Result<Vec<u8>> {
        let chunks = chunks(file).ok_or_else(|| Error::Image("not a valid PNG file".into()))?;
        // A chunk's length field is 31 bits.
        if blob.len() > i32::MAX as usize {
            return Err(Error::TooLarge {
                needed: blob.len(),
                capacity: i32::MAX as usize,
            });
        }
        let mut out = Vec::with_capacity(file.len() + blob.len() + 12);
        out.extend_from_slice(&SIGNATURE);
        let mut placed = false;
        for c in chunks.iter().filter(|c| c.kind != NOTE_CHUNK) {
            // IEND must stay last, so the note goes just before it.
            if c.kind == *b"IEND" && !placed {
                push_chunk(&mut out, NOTE_CHUNK, blob);
                placed = true;
            }
            out.extend_from_slice(&file[c.start..c.end]);
        }
        if !placed {
            return Err(Error::Image("not a valid PNG file (no IEND)".into()));
        }
        Ok(out)
    }

    fn attached(&self, file: &[u8]) -> Vec<Vec<u8>> {
        chunks(file)
            .unwrap_or_default()
            .iter()
            .rev()
            .filter(|c| c.kind == NOTE_CHUNK)
            .map(|c| file[c.data..c.data_end].to_vec())
            .collect()
    }

    fn detach(&self, file: &[u8], ours: &dyn Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
        let chunks = chunks(file)?;
        let is_ours = |c: &Chunk| c.kind == NOTE_CHUNK && ours(&file[c.data..c.data_end]);
        if !chunks.iter().any(is_ours) {
            return None;
        }
        let mut out = Vec::with_capacity(file.len());
        out.extend_from_slice(&SIGNATURE);
        for c in chunks.iter().filter(|c| !is_ours(c)) {
            out.extend_from_slice(&file[c.start..c.end]);
        }
        // Whatever follows the last well-formed chunk is not ours to drop.
        out.extend_from_slice(&file[chunks.last().map_or(SIGNATURE.len(), |c| c.end)..]);
        Some(out)
    }
}

/// One chunk: the whole of it (`start..end`, length through CRC) and its
/// data (`data..data_end`).
struct Chunk {
    kind: [u8; 4],
    start: usize,
    data: usize,
    data_end: usize,
    end: usize,
}

/// The chunks of a PNG file, or `None` if it does not start like one. A
/// chunk that claims to run past the end of the file ends the walk. CRCs are
/// not checked here: chunks other than ours are copied through as they are.
fn chunks(file: &[u8]) -> Option<Vec<Chunk>> {
    if !file.starts_with(&SIGNATURE) {
        return None;
    }
    let mut out = Vec::new();
    let mut pos = SIGNATURE.len();
    while pos + 12 <= file.len() {
        let len = u32::from_be_bytes(file[pos..pos + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = file[pos + 4..pos + 8].try_into().unwrap();
        let data = pos + 8;
        let Some(end) = data
            .checked_add(len)
            .and_then(|e| e.checked_add(4))
            .filter(|&e| e <= file.len())
        else {
            break;
        };
        out.push(Chunk {
            kind,
            start: pos,
            data,
            data_end: end - 4,
            end,
        });
        pos = end;
    }
    Some(out)
}

fn push_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc = crc32fast::Hasher::new();
    crc.update(&kind);
    crc.update(data);
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.finalize().to_be_bytes());
}
