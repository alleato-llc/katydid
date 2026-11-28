//! TIFF: lossless only (written uncompressed), with a private tag in the
//! first image directory for container embedding. No lossy mode, so no
//! `robust`.

use std::io::Cursor;

use image::{ExtendedColorType, ImageEncoder, RgbaImage};

use super::Codec;
use crate::error::{Error, Result};

pub struct Tiff;

/// The tag that carries a note. 65000 and up are free for private use
/// without registration; readers skip tags they do not know. Anyone listing
/// the tags will see it.
const NOTE_TAG: u16 = 65210;
/// Field type UNDEFINED: opaque bytes.
const UNDEFINED: u16 = 7;
const ENTRY: usize = 12;

impl Codec for Tiff {
    fn id(&self) -> &'static str {
        "tiff"
    }
    fn label(&self) -> &'static str {
        "TIFF"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["tiff", "tif"]
    }
    fn sniff(&self, bytes: &[u8]) -> bool {
        bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*")
    }
    fn has_lossless(&self) -> bool {
        true
    }

    fn encode_lossless(&self, img: &RgbaImage) -> Result<Vec<u8>> {
        let mut out = Cursor::new(Vec::new());
        image::codecs::tiff::TiffEncoder::new(&mut out).write_image(
            img,
            img.width(),
            img.height(),
            ExtendedColorType::Rgba8,
        )?;
        Ok(out.into_inner())
    }

    fn attach(&self, file: &[u8], blob: &[u8]) -> Result<Vec<u8>> {
        // One note at most: an earlier one goes first.
        let cleared = self.detach(file, &|_| true);
        let file = cleared.as_deref().unwrap_or(file);
        let dir =
            Directory::read(file).ok_or_else(|| Error::Image("not a valid TIFF file".into()))?;
        let too_large = || Error::TooLarge {
            needed: blob.len(),
            capacity: u32::MAX as usize,
        };

        // Everything already in the file keeps its offset: the note and a
        // new, longer directory go on the end, and the header is pointed at
        // the new directory. The old one is left where it was, unused.
        let mut out = file.to_vec();
        pad(&mut out);
        let mut value = [0u8; 4];
        if blob.len() <= 4 {
            value[..blob.len()].copy_from_slice(blob);
        } else {
            let at = u32::try_from(out.len()).map_err(|_| too_large())?;
            value = dir.order.u32(at);
            out.extend_from_slice(blob);
            pad(&mut out);
        }
        let mut entry = [0u8; ENTRY];
        entry[..2].copy_from_slice(&dir.order.u16(NOTE_TAG));
        entry[2..4].copy_from_slice(&dir.order.u16(UNDEFINED));
        let count = u32::try_from(blob.len()).map_err(|_| too_large())?;
        entry[4..8].copy_from_slice(&dir.order.u32(count));
        entry[8..].copy_from_slice(&value);

        // Entries are kept in ascending tag order, as the format requires.
        let mut entries = dir.entries.clone();
        let at = entries.partition_point(|e| dir.order.tag(e) < NOTE_TAG);
        entries.insert(at, entry);
        let start = u32::try_from(out.len()).map_err(|_| too_large())?;
        dir.write(&mut out, &entries).ok_or_else(too_large)?;
        u32::try_from(out.len()).map_err(|_| too_large())?;
        out[4..8].copy_from_slice(&dir.order.u32(start));
        Ok(out)
    }

    fn attached(&self, file: &[u8]) -> Vec<Vec<u8>> {
        Directory::read(file)
            .and_then(|dir| dir.note(file))
            .map(|note| file[note.data.clone()].to_vec())
            .into_iter()
            .collect()
    }

    fn detach(&self, file: &[u8], ours: &dyn Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
        let dir = Directory::read(file)?;
        let note = dir.note(file)?;
        if !ours(&file[note.data.clone()]) {
            return None;
        }
        let mut entries = dir.entries.clone();
        entries.remove(note.index);

        // As `attach` wrote it, the note and the directory are the last
        // things in the file, and both can simply be cut off and the
        // shorter directory written in their place.
        let cut = if note.inline {
            dir.start
        } else {
            note.data.start
        };
        let note_end = note.data.end + (note.data.end & 1);
        if dir.end == file.len() && (note.inline || note_end == dir.start) && cut >= 8 {
            let mut out = file[..cut].to_vec();
            dir.write(&mut out, &entries)?;
            out[4..8].copy_from_slice(&dir.order.u32(cut as u32));
            return Some(out);
        }
        // Otherwise something else has arranged the file, and nothing may
        // move: the note's bytes are zeroed where they lie, and the
        // directory is rewritten in place, one entry shorter.
        let mut out = file.to_vec();
        if !note.inline {
            out[note.data.clone()].fill(0);
        }
        let mut shorter = Vec::with_capacity(dir.end - dir.start);
        dir.write(&mut shorter, &entries)?;
        shorter.resize(dir.end - dir.start, 0);
        out[dir.start..dir.end].copy_from_slice(&shorter);
        Some(out)
    }
}

/// Offsets in a TIFF point at even positions.
fn pad(out: &mut Vec<u8>) {
    if out.len() % 2 == 1 {
        out.push(0);
    }
}

#[derive(Clone, Copy)]
enum Order {
    Little,
    Big,
}

impl Order {
    fn u16(self, v: u16) -> [u8; 2] {
        match self {
            Order::Little => v.to_le_bytes(),
            Order::Big => v.to_be_bytes(),
        }
    }
    fn u32(self, v: u32) -> [u8; 4] {
        match self {
            Order::Little => v.to_le_bytes(),
            Order::Big => v.to_be_bytes(),
        }
    }
    fn get16(self, b: &[u8]) -> u16 {
        let b = [b[0], b[1]];
        match self {
            Order::Little => u16::from_le_bytes(b),
            Order::Big => u16::from_be_bytes(b),
        }
    }
    fn get32(self, b: &[u8]) -> u32 {
        let b = [b[0], b[1], b[2], b[3]];
        match self {
            Order::Little => u32::from_le_bytes(b),
            Order::Big => u32::from_be_bytes(b),
        }
    }
    fn tag(self, entry: &[u8; ENTRY]) -> u16 {
        self.get16(entry)
    }
}

/// The first image directory of a TIFF file.
struct Directory {
    order: Order,
    /// Where the directory lies in the file, count through next-pointer.
    start: usize,
    end: usize,
    entries: Vec<[u8; ENTRY]>,
    /// The offset of the next directory (another page), kept as it is.
    next: [u8; 4],
}

/// Where the note is: which entry, and its bytes.
struct NoteAt {
    index: usize,
    data: std::ops::Range<usize>,
    /// Four bytes or fewer live inside the entry itself.
    inline: bool,
}

impl Directory {
    /// `None` unless `file` is a classic TIFF whose first directory lies
    /// wholly inside it. (BigTIFF, with 64-bit offsets, is not handled.)
    fn read(file: &[u8]) -> Option<Directory> {
        let order = match file.get(..4)? {
            b"II*\0" => Order::Little,
            b"MM\0*" => Order::Big,
            _ => return None,
        };
        let start = order.get32(file.get(4..8)?) as usize;
        let count = usize::from(order.get16(file.get(start..start.checked_add(2)?)?));
        let table = start + 2;
        let end = table + count * ENTRY + 4;
        let body = file.get(table..end)?;
        let (entries, next) = body.split_at(count * ENTRY);
        Some(Directory {
            order,
            start,
            end,
            entries: entries.as_chunks::<ENTRY>().0.to_vec(),
            next: next.try_into().unwrap(),
        })
    }

    fn note(&self, file: &[u8]) -> Option<NoteAt> {
        let index = self
            .entries
            .iter()
            .position(|e| self.order.tag(e) == NOTE_TAG)?;
        let entry = &self.entries[index];
        // BYTE and UNDEFINED are both one byte per count.
        if !matches!(self.order.get16(&entry[2..]), 1 | UNDEFINED) {
            return None;
        }
        let len = self.order.get32(&entry[4..]) as usize;
        if len <= 4 {
            let at = self.start + 2 + index * ENTRY + 8;
            return Some(NoteAt {
                index,
                data: at..at + len,
                inline: true,
            });
        }
        let at = self.order.get32(&entry[8..]) as usize;
        let end = at.checked_add(len).filter(|&e| e <= file.len())?;
        Some(NoteAt {
            index,
            data: at..end,
            inline: false,
        })
    }

    /// Append a directory holding `entries`. `None` if there are too many
    /// for the 16-bit count.
    fn write(&self, out: &mut Vec<u8>, entries: &[[u8; ENTRY]]) -> Option<()> {
        out.extend_from_slice(&self.order.u16(u16::try_from(entries.len()).ok()?));
        for entry in entries {
            out.extend_from_slice(entry);
        }
        out.extend_from_slice(&self.next);
        Some(())
    }
}
