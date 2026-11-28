//! The note (what gets hidden) and the frame (how its bytes are laid out).
//!
//! A **note** is text or a named file. Its plaintext encoding is
//! `flags | name_len | name | data`, where `data` is deflated when that makes
//! it smaller (small covers and the lossy carrier are tight on space).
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

use std::io::{Read, Write};

use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;

use crate::crypto::{self, Cipher, KdfCost};
use crate::error::{Error, Result};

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

    fn encode(&self) -> Vec<u8> {
        let name = self.file_name().unwrap_or("").as_bytes();
        let packed = deflate(&self.data);
        let (deflated, data) = match &packed {
            Some(p) if p.len() < self.data.len() => (true, p.as_slice()),
            _ => (false, self.data.as_slice()),
        };
        let mut flags = 0u8;
        if matches!(self.kind, NoteKind::File { .. }) {
            flags |= FLAG_FILE;
        }
        if deflated {
            flags |= FLAG_DEFLATED;
        }
        let mut out = Vec::with_capacity(2 + name.len() + data.len());
        out.push(flags);
        out.push(name.len() as u8);
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        out
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        let bad = || Error::Malformed("note encoding is truncated".into());
        let (&flags, rest) = bytes.split_first().ok_or_else(bad)?;
        let (&name_len, rest) = rest.split_first().ok_or_else(bad)?;
        if flags & !(FLAG_FILE | FLAG_DEFLATED) != 0 {
            return Err(Error::Malformed("unknown note flags".into()));
        }
        if rest.len() < name_len as usize {
            return Err(bad());
        }
        let (name, data) = rest.split_at(name_len as usize);
        let data = if flags & FLAG_DEFLATED != 0 {
            inflate(data)?
        } else {
            data.to_vec()
        };
        let kind = if flags & FLAG_FILE != 0 {
            let name = std::str::from_utf8(name)
                .map_err(|_| Error::Malformed("file name is not UTF-8".into()))?;
            NoteKind::File {
                name: sanitize_name(name),
            }
        } else {
            NoteKind::Text
        };
        Ok(Note { kind, data })
    }
}

const FLAG_FILE: u8 = 1;
const FLAG_DEFLATED: u8 = 2;
/// Ceiling on an inflated note, so a crafted note cannot be a zip bomb.
const MAX_NOTE_BYTES: u64 = 256 * 1024 * 1024;

/// Reduce a name to a safe final path component of at most 255 bytes.
fn sanitize_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut clean: String = base.chars().filter(|c| !c.is_control()).collect();
    while clean.len() > 255 {
        clean.pop();
    }
    if clean.is_empty() || clean == "." || clean == ".." {
        "note.bin".to_string()
    } else {
        clean
    }
}

fn deflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
    enc.write_all(data).ok()?;
    enc.finish().ok()
}

fn inflate(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    DeflateDecoder::new(data)
        .take(MAX_NOTE_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|_| Error::Malformed("note data does not inflate".into()))?;
    if out.len() as u64 > MAX_NOTE_BYTES {
        return Err(Error::Malformed("note is implausibly large".into()));
    }
    Ok(out)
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
pub fn seal_frame(note: &Note, cipher: Cipher, password: &[u8], cost: KdfCost) -> Result<Vec<u8>> {
    let mut frame = Vec::new();
    frame.extend_from_slice(&MAGIC);
    frame.push(VERSION);
    frame.push(cipher.code());
    let body = crypto::seal(cipher, password, cost, &frame[..AAD_LEN], &note.encode())?;
    let len = u32::try_from(body.len())
        .map_err(|_| Error::InvalidOption("note is larger than 4 GiB".into()))?;
    frame.extend_from_slice(&len.to_le_bytes());
    frame.extend_from_slice(&body);
    let crc = crc32fast::hash(&frame);
    frame.extend_from_slice(&crc.to_le_bytes());
    Ok(frame)
}

/// Open a complete frame (header, body, CRC) recovered by a carrier.
pub fn open_frame(frame: &[u8], password: &[u8]) -> Result<(Note, Cipher)> {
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
    Ok((Note::decode(&plain)?, header.cipher))
}
