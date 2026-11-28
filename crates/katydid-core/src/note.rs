//! The note (what gets hidden) and the frame (how its bytes are laid out).
//!
//! A **note** is text or a named file. Its plaintext encoding is
//! `flags | type | name_len | name | data`, where `type` says what kind of
//! data it is (see `media`), `data` is compressed as the user chose (see
//! `compress`), and `flags` records how.
//!
//! A **frame** wraps the (possibly encrypted) note for a carrier:
//!
//! ```text
//! "KTYD" | version | cipher | body_len (u32 LE) | body | crc32
//! ```
//!
//! The first six bytes are the AEAD's associated data, so a note cannot be
//! relabelled as a different cipher or version. The CRC covers header and
//! body: it is the integrity check for unencrypted notes and a cheap "the
//! carrier read cleanly" check for encrypted ones. Carriers whiten the whole
//! frame with the stego key before embedding, so none of this structure is
//! visible in the image.

use crate::compress::{self, Compression};
use crate::crypto::{self, Cipher, KdfCost};
use crate::error::{Error, Result};
use crate::media::MediaType;

/// What kind of thing a note holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteKind {
    /// UTF-8 text.
    Text,
    /// A file, with the name to restore it under.
    File {
        /// File name only, never a path.
        name: String,
    },
}

/// A note to hide, or one that was revealed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// Text or file.
    pub kind: NoteKind,
    /// The content bytes.
    pub data: Vec<u8>,
}

impl Note {
    /// A text note.
    pub fn text(s: impl Into<String>) -> Self {
        Note {
            kind: NoteKind::Text,
            data: s.into().into_bytes(),
        }
    }

    /// A file note. Any directory part of `name` is dropped: a revealed note
    /// must never be able to choose where it is written.
    pub fn file(name: &str, data: Vec<u8>) -> Self {
        Note {
            kind: NoteKind::File {
                name: sanitize_name(name),
            },
            data,
        }
    }

    /// The text, if this is a text note holding valid UTF-8.
    pub fn as_text(&self) -> Option<&str> {
        match self.kind {
            NoteKind::Text => std::str::from_utf8(&self.data).ok(),
            NoteKind::File { .. } => None,
        }
    }

    /// The file name, if this is a file note.
    pub fn file_name(&self) -> Option<&str> {
        match &self.kind {
            NoteKind::File { name } => Some(name),
            NoteKind::Text => None,
        }
    }

    /// Encode for sealing. `media_type` is the user's statement of what the
    /// note holds; without one it is detected from the content and name.
    fn encode(
        &self,
        compression: Compression,
        media_type: Option<&MediaType>,
    ) -> (Vec<u8>, Packing) {
        let name = self.file_name().unwrap_or("");
        let media_type = match media_type {
            Some(stated) => stated.clone(),
            None => MediaType::detect(&self.data, self.file_name()),
        };
        let (used, data) = compress::pack(&self.data, compression);
        let mut flags = FLAG_TYPED | (used.code() << CODEC_SHIFT);
        if matches!(self.kind, NoteKind::File { .. }) {
            flags |= FLAG_FILE;
        }
        let mut out = Vec::with_capacity(8 + name.len() + data.len());
        out.push(flags);
        media_type.encode(&mut out);
        out.push(name.len() as u8);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&data);
        let packing = Packing {
            compression: used,
            original_bytes: self.data.len(),
            packed_bytes: data.len(),
            media_type,
        };
        (out, packing)
    }

    fn decode(bytes: &[u8]) -> Result<(Self, Compression, MediaType)> {
        let bad = || Error::Malformed("note encoding is truncated".into());
        let (&flags, mut rest) = bytes.split_first().ok_or_else(bad)?;
        if flags & !(FLAG_FILE | CODEC_MASK | FLAG_TYPED) != 0 {
            return Err(Error::Malformed("unknown note flags".into()));
        }
        let codec = Compression::from_code((flags & CODEC_MASK) >> CODEC_SHIFT)
            .ok_or_else(|| Error::Malformed("unknown note compression".into()))?;
        let stored_type = if flags & FLAG_TYPED != 0 {
            let (media_type, used) = MediaType::decode(rest)?;
            rest = &rest[used..];
            Some(media_type)
        } else {
            None
        };
        let (&name_len, rest) = rest.split_first().ok_or_else(bad)?;
        if rest.len() < name_len as usize {
            return Err(bad());
        }
        let (name, data) = rest.split_at(name_len as usize);
        let data = compress::unpack(codec, data)?;
        let kind = if flags & FLAG_FILE != 0 {
            let name = std::str::from_utf8(name)
                .map_err(|_| Error::Malformed("file name is not UTF-8".into()))?;
            NoteKind::File {
                name: sanitize_name(name),
            }
        } else {
            NoteKind::Text
        };
        let note = Note { kind, data };
        // A note written before types were recorded: work it out now.
        let media_type =
            stored_type.unwrap_or_else(|| MediaType::detect(&note.data, note.file_name()));
        Ok((note, codec, media_type))
    }
}

const FLAG_FILE: u8 = 1;
/// Bits 1 to 3 of the flags hold the compression code. Code 1 (deflate) is
/// bit 1 alone, which is exactly the "deflated" flag of notes written before
/// the algorithm was a choice, so those still read.
const CODEC_SHIFT: u8 = 1;
const CODEC_MASK: u8 = 0b0000_1110;
/// The note carries its media type, right after the flags.
const FLAG_TYPED: u8 = 0b0001_0000;

/// What compression did to a note's content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packing {
    /// The algorithm the note is stored in (never `Auto`).
    pub compression: Compression,
    /// Content size before compression.
    pub original_bytes: usize,
    /// Content size as stored, before encryption and framing.
    pub packed_bytes: usize,
    /// What the note holds, as stated or detected.
    pub media_type: MediaType,
}

/// A frame, opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    /// The note.
    pub note: Note,
    /// The cipher it was protected with.
    pub cipher: Cipher,
    /// The compression it was stored in.
    pub compression: Compression,
    /// What it holds: as recorded, or detected for a note with no record.
    pub media_type: MediaType,
}

/// Reduce a name to a safe final path component of at most 255 bytes.
fn sanitize_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    // Control characters, and the bidirectional controls that can make
    // `invoice<RLO>fdp.exe` display as `invoiceexe.pdf`.
    let mut clean: String = base
        .chars()
        .filter(|&c| !c.is_control() && !crate::report::is_bidi_control(c))
        .collect();
    while clean.len() > 255 {
        clean.pop();
    }
    if clean.is_empty() || clean == "." || clean == ".." {
        "note.bin".to_string()
    } else {
        clean
    }
}

/// Frame magic.
pub const MAGIC: [u8; 4] = *b"KTYD";
/// Frame format version.
pub const VERSION: u8 = 1;
/// Bytes before the body.
pub const HEADER_LEN: usize = 10;
/// Bytes after the body (the CRC).
pub const TRAILER_LEN: usize = 4;
/// Bytes of the header that are bound as associated data.
const AAD_LEN: usize = 6;

/// A parsed frame header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// The cipher protecting the body.
    pub cipher: Cipher,
    /// Body length in bytes.
    pub body_len: usize,
}

impl Header {
    /// Parse a header. `None` means "not a katydid frame": under the wrong
    /// stego key the bytes are noise, and this is where that is noticed.
    pub fn parse(bytes: &[u8]) -> Option<Header> {
        if bytes.len() < HEADER_LEN || bytes[..4] != MAGIC || bytes[4] != VERSION {
            return None;
        }
        let cipher = Cipher::from_code(bytes[5])?;
        let body_len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
        Some(Header { cipher, body_len })
    }

    /// Bytes that follow the header: the body and the CRC.
    pub fn rest_len(&self) -> usize {
        self.body_len + TRAILER_LEN
    }
}

/// Build the frame for `note`: encode, encrypt, wrap.
pub fn seal_frame(
    note: &Note,
    cipher: Cipher,
    password: &[u8],
    cost: KdfCost,
    compression: Compression,
    media_type: Option<&MediaType>,
) -> Result<(Vec<u8>, Packing)> {
    let mut frame = Vec::new();
    frame.extend_from_slice(&MAGIC);
    frame.push(VERSION);
    frame.push(cipher.code());
    let (plain, packing) = note.encode(compression, media_type);
    let body = crypto::seal(cipher, password, cost, &frame[..AAD_LEN], &plain)?;
    let len = u32::try_from(body.len())
        .map_err(|_| Error::InvalidOption("note is larger than 4 GiB".into()))?;
    frame.extend_from_slice(&len.to_le_bytes());
    frame.extend_from_slice(&body);
    let crc = crc32fast::hash(&frame);
    frame.extend_from_slice(&crc.to_le_bytes());
    Ok((frame, packing))
}

/// Open a complete frame (header, body, CRC) recovered by a carrier.
pub fn open_frame(frame: &[u8], password: &[u8]) -> Result<Opened> {
    let header = Header::parse(frame).ok_or(Error::NothingFound)?;
    if frame.len() != HEADER_LEN + header.rest_len() {
        return Err(Error::Malformed(
            "frame length does not match its header".into(),
        ));
    }
    let (signed, crc) = frame.split_at(frame.len() - TRAILER_LEN);
    if crc32fast::hash(signed).to_le_bytes() != crc {
        return Err(Error::Malformed(
            "checksum mismatch: the image was altered".into(),
        ));
    }
    let plain = crypto::open(
        header.cipher,
        password,
        &frame[..AAD_LEN],
        &signed[HEADER_LEN..],
    )?;
    let (note, compression, media_type) = Note::decode(&plain)?;
    Ok(Opened {
        note,
        cipher: header.cipher,
        compression,
        media_type,
    })
}
