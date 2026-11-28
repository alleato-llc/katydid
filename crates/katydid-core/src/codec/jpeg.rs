//! JPEG: lossy only, with application segments for container embedding.
//! There is no lossless JPEG here, so the `lsb` mode is unavailable.

use image::{ExtendedColorType, ImageEncoder, RgbImage, RgbaImage};

use super::Codec;
use crate::error::{Error, Result};

pub struct Jpeg;

/// The marker of the segments that carry a note: APP15, which no common
/// metadata standard claims.
const NOTE_MARKER: u8 = 0xEF;
/// What those segments start with, to tell them from another tool's APP15.
/// Anyone listing the segments will see it.
const NOTE_TAG: [u8; 4] = *b"ktyD";
/// A segment's length field is 16 bits and counts itself, so this is the
/// most of a note one segment holds. A longer note spans several.
const PIECE: usize = 0xFFFF - 2 - NOTE_TAG.len();

impl Codec for Jpeg {
    fn id(&self) -> &'static str {
        "jpeg"
    }
    fn label(&self) -> &'static str {
        "JPEG"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["jpg", "jpeg"]
    }
    fn sniff(&self, bytes: &[u8]) -> bool {
        bytes.starts_with(&[0xFF, 0xD8, 0xFF])
    }
    fn has_lossy(&self) -> bool {
        true
    }

    fn encode_lossy(&self, img: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
        if img.width() > 65535 || img.height() > 65535 {
            return Err(Error::Image(
                "JPEG is limited to 65535 pixels per side".into(),
            ));
        }
        let rgb = flatten(img);
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100))
            .write_image(&rgb, rgb.width(), rgb.height(), ExtendedColorType::Rgb8)?;
        Ok(out)
    }

    fn attach(&self, file: &[u8], blob: &[u8]) -> Result<Vec<u8>> {
        let (segments, rest) =
            segments(file).ok_or_else(|| Error::Image("not a valid JPEG file".into()))?;
        let kept: Vec<&Segment> = segments.iter().filter(|s| !s.is_note(file)).collect();
        // After the application segments already at the head (JFIF's must
        // come first, and Exif readers expect theirs early), before the
        // tables.
        let lead = kept
            .iter()
            .take_while(|s| (0xE0..=0xEF).contains(&s.marker))
            .count();
        let mut out = Vec::with_capacity(file.len() + blob.len() + 16);
        out.extend_from_slice(&file[..2]);
        for s in &kept[..lead] {
            out.extend_from_slice(&file[s.start..s.end]);
        }
        // An empty blob still gets a segment, so it reads back as attached.
        let mut pieces = blob.chunks(PIECE);
        let mut piece = pieces.next().unwrap_or(&[]);
        loop {
            out.extend_from_slice(&[0xFF, NOTE_MARKER]);
            out.extend_from_slice(&((2 + NOTE_TAG.len() + piece.len()) as u16).to_be_bytes());
            out.extend_from_slice(&NOTE_TAG);
            out.extend_from_slice(piece);
            match pieces.next() {
                Some(next) => piece = next,
                None => break,
            }
        }
        for s in &kept[lead..] {
            out.extend_from_slice(&file[s.start..s.end]);
        }
        out.extend_from_slice(&file[rest..]);
        Ok(out)
    }

    fn attached(&self, file: &[u8]) -> Vec<Vec<u8>> {
        note(file).into_iter().collect()
    }

    fn detach(&self, file: &[u8], ours: &dyn Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
        if !ours(&note(file)?) {
            return None;
        }
        let (segments, rest) = segments(file)?;
        let mut out = Vec::with_capacity(file.len());
        out.extend_from_slice(&file[..2]);
        for s in segments.iter().filter(|s| !s.is_note(file)) {
            out.extend_from_slice(&file[s.start..s.end]);
        }
        out.extend_from_slice(&file[rest..]);
        Some(out)
    }
}

/// JPEG has no transparency, so the image is laid over white, as a viewer
/// would show it on a page.
fn flatten(img: &RgbaImage) -> RgbImage {
    let mut rgb = RgbImage::new(img.width(), img.height());
    for (from, to) in img.pixels().zip(rgb.pixels_mut()) {
        let alpha = u32::from(from[3]);
        for c in 0..3 {
            to[c] = ((u32::from(from[c]) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        }
    }
    rgb
}

/// One marker segment before the image data: all of it (`start..end`) and
/// where its payload begins.
struct Segment {
    marker: u8,
    start: usize,
    payload: usize,
    end: usize,
}

impl Segment {
    fn is_note(&self, file: &[u8]) -> bool {
        self.marker == NOTE_MARKER && file[self.payload..self.end].starts_with(&NOTE_TAG)
    }
}

/// The note pieces in `file`, joined in order, or `None` if there are none.
fn note(file: &[u8]) -> Option<Vec<u8>> {
    let (segments, _) = segments(file)?;
    let mut pieces = segments.iter().filter(|s| s.is_note(file)).peekable();
    pieces.peek()?;
    Some(
        pieces
            .flat_map(|s| &file[s.payload + NOTE_TAG.len()..s.end])
            .copied()
            .collect(),
    )
}

/// The marker segments between the start-of-image marker and the image data,
/// and the offset where the image data (or the end marker) begins; everything
/// from there on is copied through untouched. `None` if the file does not
/// have that shape.
fn segments(file: &[u8]) -> Option<(Vec<Segment>, usize)> {
    if !file.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut out = Vec::new();
    let mut pos = 2usize;
    loop {
        if *file.get(pos)? != 0xFF {
            return None;
        }
        let marker = *file.get(pos + 1)?;
        match marker {
            // A fill byte before a marker: part of whatever comes next.
            0xFF => {
                pos += 1;
                continue;
            }
            // Start of scan, or end of image: the header is over.
            0xDA | 0xD9 => return Some((out, pos)),
            // Markers that stand alone have no place in a header.
            0x00 | 0x01 | 0xD0..=0xD8 => return None,
            _ => {}
        }
        let len = usize::from(u16::from_be_bytes([
            *file.get(pos + 2)?,
            *file.get(pos + 3)?,
        ]));
        let end = pos + 2 + len;
        if len < 2 || end > file.len() {
            return None;
        }
        out.push(Segment {
            marker,
            start: pos,
            payload: pos + 4,
            end,
        });
        pos = end;
    }
}
