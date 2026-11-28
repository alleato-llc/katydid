//! What kind of data a note holds.
//!
//! A note records whether it is text or a file; this records what is *in*
//! it: JSON, a PNG, a PEM key, plain prose. The type is worked out when the
//! note is hidden (from the content's own signature, then the file name, then
//! a look at the text), or stated by the user, and is stored inside the
//! encrypted note as a media type such as `application/json`.
//!
//! On reveal it is reported, and it names the file a text note is saved to
//! (`note.json` rather than `note.txt`).
//!
//! It is a label, not a guarantee. The type is whatever the person who hid
//! the note said or whatever detection concluded, and nothing here opens,
//! renders or runs a note because of it.
//!
//! Stored compactly: one byte for a type in [`KNOWN`], or a marker byte and
//! the media type spelled out for anything else.

use std::borrow::Cow;

use crate::error::{Error, Result};

/// A media type (`type/subtype`), as carried by a note.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MediaType(Cow<'static, str>);

/// One entry of the table of types with a one-byte code.
struct Known {
    code: u8,
    mime: &'static str,
    /// A name for people.
    label: &'static str,
    /// File extensions, the preferred one first.
    extensions: &'static [&'static str],
}

const fn known(
    code: u8,
    mime: &'static str,
    label: &'static str,
    extensions: &'static [&'static str],
) -> Known {
    Known {
        code,
        mime,
        label,
        extensions,
    }
}

/// The types that cost one byte. **The codes are part of the on-image format:
/// append, never renumber or reuse.** Code 0 and [`SPELLED_OUT`] are reserved.
const KNOWN: &[Known] = &[
    known(1, "application/octet-stream", "binary data", &["bin"]),
    known(2, "text/plain", "plain text", &["txt", "text", "log"]),
    known(3, "application/json", "JSON", &["json"]),
    known(4, "text/markdown", "Markdown", &["md", "markdown"]),
    known(5, "text/html", "HTML", &["html", "htm"]),
    known(6, "application/xml", "XML", &["xml"]),
    known(7, "text/csv", "CSV", &["csv"]),
    known(8, "application/yaml", "YAML", &["yaml", "yml"]),
    known(9, "application/toml", "TOML", &["toml"]),
    known(10, "application/x-pem-file", "PEM", &["pem", "crt", "key"]),
    known(11, "application/x-base64", "Base64 text", &["b64"]),
    known(12, "image/png", "PNG image", &["png"]),
    known(13, "image/jpeg", "JPEG image", &["jpg", "jpeg"]),
    known(14, "image/gif", "GIF image", &["gif"]),
    known(15, "image/webp", "WebP image", &["webp"]),
    known(16, "image/avif", "AVIF image", &["avif"]),
    known(17, "image/svg+xml", "SVG image", &["svg"]),
    known(18, "application/pdf", "PDF", &["pdf"]),
    known(19, "application/zip", "ZIP archive", &["zip"]),
    known(20, "application/gzip", "gzip archive", &["gz", "tgz"]),
    known(21, "application/x-tar", "tar archive", &["tar"]),
    known(22, "application/x-7z-compressed", "7z archive", &["7z"]),
    known(23, "application/wasm", "WebAssembly", &["wasm"]),
    known(
        24,
        "application/vnd.sqlite3",
        "SQLite database",
        &["sqlite", "sqlite3", "db"],
    ),
    known(25, "audio/mpeg", "MP3 audio", &["mp3"]),
    known(26, "video/mp4", "MP4 video", &["mp4", "m4v"]),
];

/// Marker byte: the media type follows as a length and that many bytes.
const SPELLED_OUT: u8 = 255;
/// Longest media type accepted, spelled out.
const MAX_LEN: usize = 127;

impl MediaType {
    /// `application/octet-stream`: bytes of no known kind.
    pub const BINARY: MediaType = MediaType(Cow::Borrowed("application/octet-stream"));
    /// `text/plain`.
    pub const TEXT: MediaType = MediaType(Cow::Borrowed("text/plain"));

    /// Parse a media type given by a user: `type/subtype`, without
    /// parameters, in the characters RFC 6838 allows. Case is folded, since
    /// media types are case-insensitive.
    pub fn parse(s: &str) -> Result<MediaType> {
        let s = s.trim().to_ascii_lowercase();
        let token = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b))
        };
        let valid = s.len() <= MAX_LEN
            && matches!(s.split_once('/'), Some((t, sub)) if token(t) && token(sub));
        if !valid {
            return Err(Error::InvalidOption(format!(
                "\"{s}\" is not a media type (expected something like text/plain or application/json)"
            )));
        }
        // Reuse the table's static string when it is a known type.
        Ok(match KNOWN.iter().find(|k| k.mime == s) {
            Some(k) => MediaType(Cow::Borrowed(k.mime)),
            None => MediaType(Cow::Owned(s)),
        })
    }

    /// The media type string, e.g. `application/json`.
    pub fn mime(&self) -> &str {
        &self.0
    }

    /// A name for people (`JSON`, `PNG image`), or the media type itself when
    /// it is not one katydid has a name for.
    pub fn label(&self) -> &str {
        self.known().map_or(self.mime(), |k| k.label)
    }

    /// The usual file extension, if this is a type with one.
    pub fn extension(&self) -> Option<&'static str> {
        self.known().and_then(|k| k.extensions.first().copied())
    }

    fn known(&self) -> Option<&'static Known> {
        KNOWN.iter().find(|k| k.mime == self.0)
    }

    /// Work out the type of `data`, with the file `name` as a hint.
    ///
    /// A signature in the bytes is trusted over the name: a PNG called
    /// `notes.txt` is a PNG. The name decides between kinds that look alike
    /// as bytes (Markdown and YAML are both just text). Failing both, valid
    /// UTF-8 is examined as text, and anything else is binary.
    pub fn detect(data: &[u8], name: Option<&str>) -> MediaType {
        if let Some(mime) = signature(data) {
            return MediaType(Cow::Borrowed(mime));
        }
        let extension = name
            .and_then(|n| n.rsplit_once('.'))
            .map(|(_, ext)| ext.to_ascii_lowercase());
        if let Some(k) = extension
            .as_deref()
            .and_then(|ext| KNOWN.iter().find(|k| k.extensions.contains(&ext)))
        {
            // The name cannot make binary data into text, or the reverse:
            // only take its word when the bytes agree about which they are.
            let named_text = k.mime.starts_with("text/") || TEXTUAL.contains(&k.mime);
            if named_text == std::str::from_utf8(data).is_ok() {
                return MediaType(Cow::Borrowed(k.mime));
            }
        }
        match std::str::from_utf8(data) {
            Ok(text) => MediaType(Cow::Borrowed(text_kind(text))),
            Err(_) => MediaType::BINARY,
        }
    }

    /// Append the stored form to `out`.
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        match self.known() {
            Some(k) => out.push(k.code),
            None => {
                out.push(SPELLED_OUT);
                out.push(self.0.len() as u8);
                out.extend_from_slice(self.0.as_bytes());
            }
        }
    }

    /// Read the stored form from the front of `bytes`, returning the type and
    /// how many bytes it occupied.
    pub(crate) fn decode(bytes: &[u8]) -> Result<(MediaType, usize)> {
        let bad = || Error::Malformed("note type is truncated or unknown".into());
        match *bytes.first().ok_or_else(bad)? {
            SPELLED_OUT => {
                let len = *bytes.get(1).ok_or_else(bad)? as usize;
                let raw = bytes.get(2..2 + len).ok_or_else(bad)?;
                let text = std::str::from_utf8(raw).map_err(|_| bad())?;
                // Hold a stored type to the same rules as a typed one.
                let parsed = MediaType::parse(text).map_err(|_| bad())?;
                Ok((parsed, 2 + len))
            }
            code => {
                let k = KNOWN.iter().find(|k| k.code == code).ok_or_else(bad)?;
                Ok((MediaType(Cow::Borrowed(k.mime)), 1))
            }
        }
    }
}

impl std::fmt::Display for MediaType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.mime())
    }
}

/// Known types that are text although their media type is not `text/...`.
const TEXTUAL: &[&str] = &[
    "application/json",
    "application/xml",
    "application/yaml",
    "application/toml",
    "application/x-pem-file",
    "application/x-base64",
    "image/svg+xml",
];

/// The type a leading byte signature identifies.
fn signature(data: &[u8]) -> Option<&'static str> {
    let at = |offset: usize, magic: &[u8]| data.get(offset..offset + magic.len()) == Some(magic);
    Some(if at(0, b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if at(0, b"\xff\xd8\xff") {
        "image/jpeg"
    } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
        "image/gif"
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        "image/webp"
    } else if at(4, b"ftyp") && (at(8, b"avif") || at(8, b"avis")) {
        "image/avif"
    } else if at(4, b"ftyp") {
        "video/mp4"
    } else if at(0, b"%PDF-") {
        "application/pdf"
    } else if at(0, b"PK\x03\x04") || at(0, b"PK\x05\x06") {
        "application/zip"
    } else if at(0, b"\x1f\x8b") {
        "application/gzip"
    } else if at(0, b"7z\xbc\xaf\x27\x1c") {
        "application/x-7z-compressed"
    } else if at(0, b"\0asm") {
        "application/wasm"
    } else if at(0, b"SQLite format 3\0") {
        "application/vnd.sqlite3"
    } else if at(257, b"ustar") {
        "application/x-tar"
    } else if at(0, b"ID3") {
        "audio/mpeg"
    } else {
        return None;
    })
}

/// The kind of text `text` is, by looking at it.
fn text_kind(text: &str) -> &'static str {
    let trimmed = text.trim();
    let lower_start: String = trimmed
        .chars()
        .take(16)
        .flat_map(char::to_lowercase)
        .collect();
    if trimmed.starts_with("-----BEGIN ") {
        "application/x-pem-file"
    } else if lower_start.starts_with("<?xml") {
        if trimmed.contains("<svg") {
            "image/svg+xml"
        } else {
            "application/xml"
        }
    } else if lower_start.starts_with("<svg") {
        "image/svg+xml"
    } else if lower_start.starts_with("<!doctype html") || lower_start.starts_with("<html") {
        "text/html"
    } else if matches!(trimmed.as_bytes().first(), Some(b'{' | b'[')) && json::is_valid(trimmed) {
        // Only objects and arrays: a bare `42` or `"hi"` is valid JSON too,
        // but calling a one-word note JSON would be absurd.
        "application/json"
    } else if is_base64(trimmed) {
        "application/x-base64"
    } else {
        "text/plain"
    }
}

/// Whether `text` is plausibly base64: long enough that it is not a word that
/// happens to fit the alphabet, correctly padded, and using a digit or symbol
/// somewhere (prose does not).
fn is_base64(text: &str) -> bool {
    let compact: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let (body, padding) = match compact.iter().rposition(|&b| b != b'=') {
        Some(last) => compact.split_at(last + 1),
        None => return false,
    };
    compact.len() >= 24
        && compact.len().is_multiple_of(4)
        && padding.len() <= 2
        && body
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"+/".contains(b))
        && body.iter().any(|b| b.is_ascii_digit() || b"+/".contains(b))
        && body.iter().any(u8::is_ascii_uppercase)
        && body.iter().any(u8::is_ascii_lowercase)
}

/// A small JSON validator (RFC 8259). It only answers "is this JSON", which
/// does not justify a parsing dependency.
mod json {
    /// Deepest nesting examined; deeper input is simply not called JSON.
    const MAX_DEPTH: usize = 128;

    pub fn is_valid(text: &str) -> bool {
        let bytes = text.as_bytes();
        let mut pos = 0;
        skip_space(bytes, &mut pos);
        value(bytes, &mut pos, 0) && {
            skip_space(bytes, &mut pos);
            pos == bytes.len()
        }
    }

    fn skip_space(b: &[u8], pos: &mut usize) {
        while matches!(b.get(*pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            *pos += 1;
        }
    }

    fn literal(b: &[u8], pos: &mut usize, word: &[u8]) -> bool {
        let found = b.get(*pos..*pos + word.len()) == Some(word);
        if found {
            *pos += word.len();
        }
        found
    }

    fn value(b: &[u8], pos: &mut usize, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        match b.get(*pos) {
            Some(b'{') => members(b, pos, depth, b'}', true),
            Some(b'[') => members(b, pos, depth, b']', false),
            Some(b'"') => string(b, pos),
            Some(b't') => literal(b, pos, b"true"),
            Some(b'f') => literal(b, pos, b"false"),
            Some(b'n') => literal(b, pos, b"null"),
            Some(b'-' | b'0'..=b'9') => number(b, pos),
            _ => false,
        }
    }

    /// The inside of an object (`keyed`) or an array, up to `close`.
    fn members(b: &[u8], pos: &mut usize, depth: usize, close: u8, keyed: bool) -> bool {
        *pos += 1;
        skip_space(b, pos);
        if b.get(*pos) == Some(&close) {
            *pos += 1;
            return true;
        }
        loop {
            skip_space(b, pos);
            if keyed {
                if !string(b, pos) {
                    return false;
                }
                skip_space(b, pos);
                if b.get(*pos) != Some(&b':') {
                    return false;
                }
                *pos += 1;
                skip_space(b, pos);
            }
            if !value(b, pos, depth + 1) {
                return false;
            }
            skip_space(b, pos);
            match b.get(*pos) {
                Some(b',') => *pos += 1,
                Some(c) if *c == close => {
                    *pos += 1;
                    return true;
                }
                _ => return false,
            }
        }
    }

    fn string(b: &[u8], pos: &mut usize) -> bool {
        if b.get(*pos) != Some(&b'"') {
            return false;
        }
        *pos += 1;
        loop {
            match b.get(*pos) {
                Some(b'"') => {
                    *pos += 1;
                    return true;
                }
                Some(b'\\') => match b.get(*pos + 1) {
                    Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => *pos += 2,
                    Some(b'u') => {
                        let hex = b.get(*pos + 2..*pos + 6);
                        if !hex.is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) {
                            return false;
                        }
                        *pos += 6;
                    }
                    _ => return false,
                },
                // Control characters must be escaped.
                Some(c) if *c >= 0x20 => *pos += 1,
                _ => return false,
            }
        }
    }

    fn number(b: &[u8], pos: &mut usize) -> bool {
        let digits = |pos: &mut usize| {
            let start = *pos;
            while matches!(b.get(*pos), Some(b'0'..=b'9')) {
                *pos += 1;
            }
            *pos > start
        };
        if b.get(*pos) == Some(&b'-') {
            *pos += 1;
        }
        // No leading zeros: a lone 0, or a nonzero digit and more.
        match b.get(*pos) {
            Some(b'0') => *pos += 1,
            Some(b'1'..=b'9') => {
                digits(pos);
            }
            _ => return false,
        }
        if b.get(*pos) == Some(&b'.') {
            *pos += 1;
            if !digits(pos) {
                return false;
            }
        }
        if matches!(b.get(*pos), Some(b'e' | b'E')) {
            *pos += 1;
            if matches!(b.get(*pos), Some(b'+' | b'-')) {
                *pos += 1;
            }
            if !digits(pos) {
                return false;
            }
        }
        true
    }
}
