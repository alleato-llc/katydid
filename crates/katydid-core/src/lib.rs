//! katydid: hide notes in WebP, AVIF, PNG, JPEG and TIFF images, and read them back.
//!
//! The whole engine is two calls, [`hide`] and [`reveal`], plus [`inspect`]
//! to see what a cover can hold. A note is text or a file ([`Note`]); it is
//! optionally encrypted ([`Cipher`], keyed by Argon2id from a password), then
//! embedded by one of three carriers ([`Mode`]) into one of the output
//! formats ([`Format`]).
//!
//! ```no_run
//! use katydid_core::{hide, reveal, HideOptions, Note};
//!
//! let cover = std::fs::read("photo.png").unwrap();
//! let hidden = hide(&cover, &Note::text("meet at noon"), b"hunter2", &HideOptions::default()).unwrap();
//! std::fs::write("photo.webp", &hidden.bytes).unwrap();
//!
//! let found = reveal(&hidden.bytes, b"hunter2").unwrap();
//! assert_eq!(found.note.as_text(), Some("meet at noon"));
//! ```
//!
//! Steganography hides that a message exists; it is not a substitute for the
//! encryption layered under it, and statistical analysis can detect any of
//! these carriers. The foxtrot and dorado ciphers are educational and
//! unaudited.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod carrier;
pub mod codec;
pub mod compress;
pub mod crypto;
pub mod ecc;
pub mod error;
pub mod files;
pub mod keystream;
pub mod media;
pub mod note;
pub mod report;
pub mod storage;

use std::cell::RefCell;
use std::collections::HashMap;

use image::RgbaImage;

pub use carrier::Mode;
pub use codec::Format;
pub use compress::Compression;
pub use crypto::{Cipher, KdfCost};
pub use error::{Error, Result};
pub use media::MediaType;
pub use note::{Note, NoteKind};

use carrier::{lsb, meta, robust};
use keystream::{Salt, StegoKey};

/// Default lossy quality.
pub const DEFAULT_QUALITY: u8 = 90;
/// Number of robust strength levels (`1..=STRENGTHS`).
pub const STRENGTHS: u8 = robust::LEVELS.len() as u8;
/// Most LSB bits per sample.
pub const MAX_LSB_BITS: u8 = lsb::MAX_BITS;

/// How to hide a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HideOptions {
    /// Output format.
    pub format: Format,
    /// Carrier.
    pub mode: Mode,
    /// Encryption.
    pub cipher: Cipher,
    /// Argon2id cost of the password: of the cipher key and of the stego
    /// key that places the note. One of the presets.
    pub kdf: KdfCost,
    /// How the note's content is compressed before it is encrypted.
    pub compression: Compression,
    /// What the note holds, as a media type. `None` detects it from the
    /// content and the file name, which is nearly always right.
    pub media_type: Option<MediaType>,
    /// `lsb`: low bits used per color sample (1 or 2).
    pub lsb_bits: u8,
    /// Lossy quality, 1 to 100. `robust` starts here and raises it only if
    /// the note survives at no strength; `meta` uses it when it has to convert
    /// a cover to a format with no lossless encoder.
    pub quality: u8,
    /// `robust`: strength to start at, 1 (gentlest, most capacity) to
    /// [`STRENGTHS`]. Raised automatically if the note does not survive.
    pub strength: u8,
}

impl Default for HideOptions {
    fn default() -> Self {
        HideOptions {
            format: Format::WebP,
            mode: Mode::Lsb,
            cipher: Cipher::Aes256Gcm,
            kdf: KdfCost::STANDARD,
            compression: Compression::Default,
            media_type: None,
            lsb_bits: 1,
            quality: DEFAULT_QUALITY,
            strength: 1,
        }
    }
}

/// What [`hide`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HideReport {
    /// Output format.
    pub format: Format,
    /// Carrier used.
    pub mode: Mode,
    /// Cipher used.
    pub cipher: Cipher,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// What the note holds, as stated in the options or detected.
    pub media_type: MediaType,
    /// The compression the note is stored in: the algorithm actually used,
    /// or `None`. Never `Default`, which is a way of choosing.
    pub compression: Compression,
    /// Size of the note's content as given.
    pub note_bytes: usize,
    /// Size of the content after compression, before encryption and framing.
    pub packed_bytes: usize,
    /// Bytes embedded (the note after compression, encryption and framing).
    pub embedded_bytes: usize,
    /// Bytes the cover could carry in this mode; `None` for `meta`, which has
    /// no practical limit.
    pub capacity_bytes: Option<usize>,
    /// Lossy quality the output was written at, if it was encoded lossily.
    pub quality: Option<u8>,
    /// `robust`: the strength that survived.
    pub strength: Option<u8>,
    /// `lsb`: bits per sample.
    pub lsb_bits: Option<u8>,
    /// Whether the pixels were re-encoded (`false` only when `meta` attached
    /// to a cover already in the output format).
    pub reencoded: bool,
}

impl HideReport {
    /// What compression did, as a sentence fragment for a status line:
    /// `300 bytes, 112 after Brotli (63% smaller)`. Every frontend prints
    /// this, so the wording lives here.
    pub fn compression_summary(&self) -> String {
        let (before, after) = (self.note_bytes, self.packed_bytes);
        if self.compression == Compression::None {
            return format!("{before} bytes, stored uncompressed");
        }
        let name = self.compression.label();
        if after < before {
            // Rounded down, so "100% smaller" can never be claimed.
            let saved = (before - after) * 100 / before;
            format!("{before} bytes, {after} after {name} ({saved}% smaller)")
        } else if after == before {
            format!("{before} bytes, {after} after {name} (no saving)")
        } else {
            format!(
                "{before} bytes, {after} after {name} ({} bytes larger)",
                after - before
            )
        }
    }
}

/// The result of [`hide`].
#[derive(Clone, Debug)]
pub struct Hidden {
    /// The stego image, ready to write to disk.
    pub bytes: Vec<u8>,
    /// What was done.
    pub report: HideReport,
}

/// The result of [`reveal`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revealed {
    /// The recovered note.
    pub note: Note,
    /// The cipher it was protected with.
    pub cipher: Cipher,
    /// The compression it was stored in.
    pub compression: Compression,
    /// What it holds, as recorded when it was hidden. A label, not a
    /// guarantee: nothing should be opened or run on its say-so.
    pub media_type: MediaType,
    /// The carrier it was found in.
    pub mode: Mode,
    /// Carrier detail: LSB bits per sample or robust strength.
    pub detail: Option<u8>,
}

/// Hide `note` in `cover`, returning the stego image.
///
/// `cover` may be WebP, AVIF, PNG or JPEG; the output is always
/// `opts.format`. `password` must be empty with [`Cipher::None`] and given
/// with every other cipher; it also keys where the note is placed, at the
/// cost `opts.kdf` names, so the same password is needed to find it.
pub fn hide(cover: &[u8], note: &Note, password: &[u8], opts: &HideOptions) -> Result<Hidden> {
    validate(opts, password)?;
    let codec = opts.format.codec();
    // Fail on the cheap checks before paying for two Argon2 runs.
    if let (Some(why), true) = (codec.missing(), opts.mode != Mode::Meta) {
        return Err(Error::Unsupported(why));
    }
    match opts.mode {
        Mode::Lsb if !codec.has_lossless() => {
            return Err(Error::Unsupported(format!(
                "{} has no lossless encoder here, so pixel-exact LSB embedding is unavailable; use the robust or meta mode",
                codec.label()
            )))
        }
        Mode::Robust if !codec.has_lossy() => {
            return Err(Error::Unsupported(format!("{} has no lossy encoder here", codec.label())))
        }
        _ => {}
    }
    let (frame, packing) = note::seal_frame(
        note,
        opts.cipher,
        password,
        opts.kdf,
        opts.compression,
        opts.media_type.as_ref(),
    )?;
    // The stego key is what a guessed password is tested against, so it is
    // paid at the cost the user chose; with no password it is public anyway.
    let cost = StegoKey::cost_for(password, opts.kdf);
    let mut report = HideReport {
        format: opts.format,
        mode: opts.mode,
        cipher: opts.cipher,
        media_type: packing.media_type,
        compression: packing.compression,
        note_bytes: packing.original_bytes,
        packed_bytes: packing.packed_bytes,
        width: 0,
        height: 0,
        embedded_bytes: frame.len(),
        capacity_bytes: None,
        quality: None,
        strength: None,
        lsb_bits: None,
        reencoded: true,
    };

    let bytes = match opts.mode {
        Mode::Meta => {
            let img = codec::decode(cover)?;
            (report.width, report.height) = img.dimensions();
            let base = if Format::sniff(cover) == Some(opts.format) {
                report.reencoded = false;
                cover.to_vec()
            } else if codec.has_lossless() {
                codec.encode_lossless(&img)?
            } else {
                report.quality = Some(opts.quality);
                codec.encode_lossy(&img, opts.quality)?
            };
            let salt = meta::salt_for(&base, &frame);
            let key = StegoKey::derive(password, &Salt::meta(&salt), cost)?;
            meta::embed(codec, &base, &key, &salt, &frame)?
        }
        Mode::Lsb => {
            let mut img = codec::decode(cover)?;
            (report.width, report.height) = img.dimensions();
            report.capacity_bytes = Some(lsb::capacity_bytes(&img, opts.lsb_bits));
            report.lsb_bits = Some(opts.lsb_bits);
            let salt = Salt::lsb(&img);
            let key = StegoKey::derive(password, &salt, cost)?;
            lsb::embed(&mut img, &key, opts.lsb_bits, &frame)?;
            let bytes = codec.encode_lossless(&img)?;
            // The whole mode rests on the encoder being exact; prove it for
            // this file rather than assume it: the reader must see the same
            // salt and the same frame.
            let back = codec::decode(&bytes)?;
            if Salt::lsb(&back) != salt
                || lsb::extract(&back, &key, opts.lsb_bits).as_deref() != Some(&frame[..])
            {
                return Err(Error::Image(
                    "lossless encoding did not preserve the note".into(),
                ));
            }
            bytes
        }
        Mode::Robust => {
            let img = codec::decode(cover)?;
            (report.width, report.height) = img.dimensions();
            let key = StegoKey::derive(password, &Salt::robust(img.width(), img.height()), cost)?;
            hide_robust(codec, &img, &key, &frame, opts, &mut report)?
        }
    };
    Ok(Hidden { bytes, report })
}

/// Embed, encode, and check the note reads back; escalate strength, then
/// quality, until it does.
fn hide_robust(
    codec: &dyn codec::Codec,
    img: &RgbaImage,
    key: &StegoKey,
    frame: &[u8],
    opts: &HideOptions,
    report: &mut HideReport,
) -> Result<Vec<u8>> {
    let first = usize::from(opts.strength - 1);
    let capacity = robust::capacity_bytes(img.width(), img.height(), robust::LEVELS[first]);
    report.capacity_bytes = Some(capacity);
    if frame.len() > capacity {
        return Err(Error::TooLarge {
            needed: frame.len(),
            capacity,
        });
    }
    let mut qualities = vec![opts.quality];
    for q in [95, 100] {
        if q > opts.quality {
            qualities.push(q);
        }
    }
    // One marked image per strength, made on first use.
    let mut marked: Vec<Option<RgbaImage>> = vec![None; robust::LEVELS.len()];
    // Hold the requested quality as long as any strength survives it: a
    // stronger embed costs a little visibility, a higher quality costs file
    // size, and someone who asked for quality 60 asked for a small file.
    for &quality in &qualities {
        for (i, &level) in robust::LEVELS.iter().enumerate().skip(first) {
            let capacity = robust::capacity_bytes(img.width(), img.height(), level);
            if frame.len() > capacity {
                break;
            }
            if marked[i].is_none() {
                let mut copy = img.clone();
                robust::embed(&mut copy, key, level, frame)?;
                marked[i] = Some(copy);
            }
            let bytes = codec.encode_lossy(marked[i].as_ref().expect("just set"), quality)?;
            let back = codec::decode(&bytes)?;
            if robust::extract(&back, key, level).as_deref() == Some(frame) {
                report.capacity_bytes = Some(capacity);
                report.quality = Some(quality);
                report.strength = Some(i as u8 + 1);
                return Ok(bytes);
            }
        }
    }
    Err(Error::NotRobust(format!(
        "tried strength {} to {} at quality up to 100; use a larger cover, a shorter note, or the meta mode",
        opts.strength, STRENGTHS
    )))
}

/// Find and decrypt the note hidden in `stego`.
///
/// No options are needed: every carrier and setting is tried, and the cipher
/// and its Argon2id cost are read from the note itself.
pub fn reveal(stego: &[u8], password: &[u8]) -> Result<Revealed> {
    let (frame, mode, detail) = locate(stego, &Keys::new(password))?;
    let opened = note::open_frame(&frame, password)?;
    Ok(Revealed {
        note: opened.note,
        cipher: opened.cipher,
        compression: opened.compression,
        media_type: opened.media_type,
        mode,
        detail,
    })
}

/// What [`remove`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveReport {
    /// The image's format, which is kept.
    pub format: Format,
    /// Where notes were found and removed. Usually one entry; an image that
    /// was used more than once can hold several.
    pub removed: Vec<Mode>,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// The quality the image was re-encoded at, if removing a note from a
    /// lossy image forced that. `None` means no lossy re-encode happened.
    pub quality: Option<u8>,
}

/// The result of [`remove`].
#[derive(Clone, Debug)]
pub struct Removed {
    /// The image with the note gone, in the format it came in.
    pub bytes: Vec<u8>,
    /// What was done.
    pub report: RemoveReport,
}

/// The most notes one call removes. An image holds one per mode and setting
/// at most, so this is a bound on a loop, not a limit anyone meets.
const MAX_REMOVALS: usize = 16;

/// Remove the note that `password` reveals from `stego`.
///
/// The same password is needed as for [`reveal`], because it is what says
/// where the note is; but the note is never decrypted, only located and
/// destroyed. How depends on where it was:
///
/// - `meta`: the chunk or box is taken out. No pixel changes.
/// - `lsb`: the bits that carried it are overwritten with random ones, and
///   the image is written losslessly again. Nothing else changes.
/// - `robust`: the blocks that carried it are scrambled and the image is
///   encoded again at `quality`. This is a second lossy generation, so it
///   costs a little detail; there is no way to take a note out of a lossy
///   image without touching it.
///
/// The cover as it was before hiding cannot be recovered: hiding overwrote
/// those bits. Afterwards the image is checked, and it is only returned if
/// nothing can be found in it under this password any more.
pub fn remove(stego: &[u8], password: &[u8], quality: u8) -> Result<Removed> {
    if !(1..=100).contains(&quality) {
        return Err(Error::InvalidOption("quality must be 1 to 100".into()));
    }
    let keys = Keys::new(password);
    // Is there anything to remove? This also turns "not an image" into the
    // right error before anything else is decided.
    locate(stego, &keys)?;
    let format = Format::sniff(stego).ok_or_else(|| {
        Error::Unsupported(format!(
            "this is a {} image; a note can only be removed from a format katydid writes",
            codec::describe(stego)
        ))
    })?;
    let codec = format.codec();

    let mut bytes = stego.to_vec();
    let mut removed = Vec::new();
    let mut lossy_quality = None;
    while removed.len() < MAX_REMOVALS {
        if let Some(without) = meta::remove(codec, &bytes, &|blob| keys.owns_blob(blob)) {
            bytes = without;
            removed.push(Mode::Meta);
            continue;
        }
        let mut img = codec::decode(&bytes)?;
        let lsb_keys = keys.candidates(&Salt::lsb(&img))?;
        if lsb_keys
            .iter()
            .any(|key| (1..=lsb::MAX_BITS).any(|bits| lsb::scrub(&mut img, key, bits)))
        {
            bytes = codec.encode_lossless(&img)?;
            removed.push(Mode::Lsb);
            continue;
        }
        let robust_keys = keys.candidates(&Salt::robust(img.width(), img.height()))?;
        if robust_keys.iter().any(|key| {
            robust::LEVELS
                .iter()
                .any(|&level| robust::scrub(&mut img, key, level))
        }) {
            // A robust note can outlive conversion to a lossless format;
            // there the scrambled image is simply written exactly.
            if codec.has_lossy() {
                bytes = codec.encode_lossy(&img, quality)?;
                lossy_quality = Some(quality);
            } else {
                bytes = codec.encode_lossless(&img)?;
            }
            removed.push(Mode::Robust);
            continue;
        }
        break;
    }
    // Never hand back an image that still gives the note up.
    match locate(&bytes, &keys) {
        Err(Error::NothingFound) => {}
        Ok(_) => {
            return Err(Error::Image(
                "the note could not be removed completely".into(),
            ))
        }
        Err(other) => return Err(other),
    }
    let (width, height) = codec::decode(&bytes)?.dimensions();
    Ok(Removed {
        bytes,
        report: RemoveReport {
            format,
            removed,
            width,
            height,
            quality: lossy_quality,
        },
    })
}

/// The stego keys one password can have hidden a note under, derived when
/// first asked for and kept: a search that comes back to a salt (as
/// [`remove`] does, after each removal) pays for it once.
struct Keys<'a> {
    password: &'a [u8],
    derived: RefCell<HashMap<(Salt, KdfCost), StegoKey>>,
}

impl<'a> Keys<'a> {
    fn new(password: &'a [u8]) -> Self {
        Keys {
            password,
            derived: RefCell::new(HashMap::new()),
        }
    }

    /// The key under `salt` at `cost`.
    fn get(&self, salt: &Salt, cost: KdfCost) -> Result<StegoKey> {
        let id = (salt.clone(), cost);
        if let Some(key) = self.derived.borrow().get(&id) {
            return Ok(key.clone());
        }
        let key = StegoKey::derive(self.password, salt, cost)?;
        self.derived.borrow_mut().insert(id, key.clone());
        Ok(key)
    }

    /// Every key a note under `salt` could be under: one per cost a writer
    /// could have chosen, cheapest first.
    fn candidates(&self, salt: &Salt) -> Result<Vec<StegoKey>> {
        keystream::ladder(self.password)
            .iter()
            .map(|&cost| self.get(salt, cost))
            .collect()
    }

    /// Whether `blob` holds a frame under this password.
    fn owns_blob(&self, blob: &[u8]) -> bool {
        meta::salt_of(blob).is_some_and(|salt| {
            keystream::ladder(self.password).iter().any(|&cost| {
                self.get(&Salt::meta(salt), cost)
                    .is_ok_and(|key| meta::open(blob, &key).is_some())
            })
        })
    }
}

/// Find the frame `keys` can reach in `stego`, and where it was.
///
/// The preset ladder: the writer's cost is not recorded anywhere, so each
/// is tried in rising order, and within a cost every carrier's salt, so a
/// note under a light key is found before any standard key is paid for. The
/// container comes first because it needs no decoding.
fn locate(stego: &[u8], keys: &Keys) -> Result<(Vec<u8>, Mode, Option<u8>)> {
    let blobs = Format::sniff(stego)
        .map(|format| format.codec().attached(stego))
        .unwrap_or_default();
    for &cost in keystream::ladder(keys.password) {
        for blob in &blobs {
            let Some(salt) = meta::salt_of(blob) else {
                continue;
            };
            if let Some(frame) = meta::open(blob, &keys.get(&Salt::meta(salt), cost)?) {
                return Ok((frame, Mode::Meta, None));
            }
        }
    }

    let img = codec::decode(stego)?;
    let in_pixels = |key: &StegoKey| {
        for bits in 1..=lsb::MAX_BITS {
            if let Some(frame) = lsb::extract(&img, key, bits) {
                return Some((frame, Mode::Lsb, Some(bits)));
            }
        }
        None
    };
    let in_blocks = |key: &StegoKey| {
        for (i, &level) in robust::LEVELS.iter().enumerate() {
            if let Some(frame) = robust::extract(&img, key, level) {
                return Some((frame, Mode::Robust, Some(i as u8 + 1)));
            }
        }
        None
    };
    let (lsb_salt, robust_salt) = (Salt::lsb(&img), Salt::robust(img.width(), img.height()));
    for &cost in keystream::ladder(keys.password) {
        if let Some(found) = in_pixels(&keys.get(&lsb_salt, cost)?) {
            return Ok(found);
        }
        if let Some(found) = in_blocks(&keys.get(&robust_salt, cost)?) {
            return Ok(found);
        }
    }
    Err(Error::NothingFound)
}

/// What can be told about an image without its password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    /// It holds a note that needs no password, found in this mode.
    OpenNote(Mode),
    /// Something is stored in its container where the `meta` mode puts a
    /// note. It may be one, under a password, or it may be another tool's.
    Attached,
    /// Nothing shows. That is not the same as nothing being there.
    NoSign,
}

/// Look for signs of a note in `stego` without a password.
///
/// Two things can be seen that way, and no more. A note hidden with no
/// password at all is simply found. And the `meta` mode stores its note in a
/// chunk or box that anyone listing the file's parts can see, so its
/// presence shows even when its contents do not.
///
/// A note in the pixels under a password cannot be detected here, by design:
/// the password decides where it lies, and without it there is nothing to
/// find. So [`Probe::NoSign`] means only that, and this tells a caller
/// nothing that the file's own structure does not already give away.
pub fn probe(stego: &[u8]) -> Result<Probe> {
    match locate(stego, &Keys::new(b"")) {
        Ok((frame, mode, _)) => {
            // Found where an empty password points. It is an open note only
            // if it has no cipher and opens as one. A frame that claims a
            // cipher is never decrypted here: katydid writes none under an
            // empty password, and paying for one would let any image make
            // its viewer run a costly Argon2id just by being looked at.
            let open = note::Header::parse(&frame).is_some_and(|h| h.cipher == Cipher::None)
                && note::open_frame(&frame, b"").is_ok();
            if open {
                return Ok(Probe::OpenNote(mode));
            }
        }
        Err(Error::NothingFound) => {}
        Err(other) => return Err(other),
    }
    let attached = Format::sniff(stego).is_some_and(|format| {
        format
            .codec()
            .attached(stego)
            .iter()
            .any(|blob| !blob.is_empty())
    });
    Ok(if attached {
        Probe::Attached
    } else {
        Probe::NoSign
    })
}

/// What a cover image is and how much it can hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverInfo {
    /// The cover's own format, for display (`WebP`, `PNG`, ...).
    pub source_format: &'static str,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Whether any pixel is not fully opaque.
    pub has_alpha: bool,
    /// `lsb` capacity in bytes at 1, 2, ... bits per sample.
    pub lsb_bytes: Vec<usize>,
    /// `robust` capacity in bytes at strength 1, 2, ...
    pub robust_bytes: Vec<usize>,
}

impl CoverInfo {
    /// Bytes available for the embedded frame under `opts`, or `None` when
    /// the mode has no practical limit (`meta`).
    pub fn capacity(&self, opts: &HideOptions) -> Option<usize> {
        match opts.mode {
            Mode::Lsb => self
                .lsb_bytes
                .get(usize::from(opts.lsb_bits).wrapping_sub(1))
                .copied(),
            Mode::Robust => self
                .robust_bytes
                .get(usize::from(opts.strength).wrapping_sub(1))
                .copied(),
            Mode::Meta => None,
        }
    }
}

/// Decode `cover` and report its size and capacities.
pub fn inspect(cover: &[u8]) -> Result<CoverInfo> {
    Ok(inspect_pixels(
        &codec::decode(cover)?,
        codec::describe(cover),
    ))
}

/// [`inspect`] for a caller that has already decoded the image (a GUI that
/// also wants the pixels for a preview, say) and should not decode it twice.
pub fn inspect_pixels(img: &RgbaImage, source_format: &'static str) -> CoverInfo {
    CoverInfo {
        source_format,
        width: img.width(),
        height: img.height(),
        has_alpha: img.pixels().any(|p| p[3] != 255),
        lsb_bytes: (1..=lsb::MAX_BITS)
            .map(|b| lsb::capacity_bytes(img, b))
            .collect(),
        robust_bytes: robust::LEVELS
            .iter()
            .map(|&l| robust::capacity_bytes(img.width(), img.height(), l))
            .collect(),
    }
}

/// Bytes that framing and `cipher` add on top of a note's own (compressed)
/// content. Exact for all but the Threefish ciphers, whose container adds a
/// further 32-byte tag per 64 KiB of note; for those this is the figure for a
/// note under 64 KiB.
pub fn overhead(cipher: Cipher) -> usize {
    // Frame header + CRC, and the note's own flags, type code and name
    // length. (A type outside the built-in table costs its spelling too.)
    let framing = note::HEADER_LEN + note::TRAILER_LEN + 3;
    framing
        + match cipher {
            Cipher::None => 0,
            // Argon2id cost + salt + nonce + tag.
            Cipher::Aes256Gcm | Cipher::ChaCha20Poly1305 => 12 + 16 + 12 + 16,
            Cipher::XChaCha20Poly1305 => 12 + 16 + 24 + 16,
            Cipher::Threefish256 => DORADO_OVERHEAD,
            Cipher::Threefish512 => DORADO_OVERHEAD + 32,
            Cipher::Threefish1024 => DORADO_OVERHEAD + 96,
        }
}

/// dorado container bytes around a short note under Threefish-256 (header,
/// label, salt, IV and one chunk tag). Pinned by a test.
const DORADO_OVERHEAD: usize = 134;

/// Whether `opts.mode` is available for `opts.format`, and if not, why.
pub fn check_supported(format: Format, mode: Mode) -> std::result::Result<(), String> {
    let codec = format.codec();
    // A missing encoder library is the real reason, whichever mode it is;
    // the container mode can still add a note to an existing file.
    if let (Some(why), true) = (codec.missing(), mode != Mode::Meta) {
        return Err(why);
    }
    match mode {
        Mode::Lsb if !codec.has_lossless() => Err(format!(
            "{} cannot be written losslessly here; use Lossy (robust) or Container",
            codec.label()
        )),
        Mode::Robust if !codec.has_lossy() => {
            Err(format!("{} cannot be written lossily here", codec.label()))
        }
        _ => Ok(()),
    }
}

fn validate(opts: &HideOptions, password: &[u8]) -> Result<()> {
    if !opts.kdf.is_preset() {
        return Err(Error::InvalidOption(
            "the Argon2id cost must be a preset: light, standard or strong".into(),
        ));
    }
    // Without a cipher a password would only key the whitening, which is
    // the same stream for every note under it: two such notes XOR to the
    // XOR of their texts. So a password always means encryption.
    if opts.cipher == Cipher::None && !password.is_empty() {
        return Err(Error::InvalidOption(
            "a password needs a cipher: with none, the note is not encrypted".into(),
        ));
    }
    if !(1..=lsb::MAX_BITS).contains(&opts.lsb_bits) {
        return Err(Error::InvalidOption(format!(
            "LSB bits must be 1 to {}",
            lsb::MAX_BITS
        )));
    }
    if !(1..=100).contains(&opts.quality) {
        return Err(Error::InvalidOption("quality must be 1 to 100".into()));
    }
    if !(1..=STRENGTHS).contains(&opts.strength) {
        return Err(Error::InvalidOption(format!(
            "strength must be 1 to {STRENGTHS}"
        )));
    }
    Ok(())
}
