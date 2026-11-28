//! The engine at file level: read a cover, hide, write the result; read an
//! image, reveal, save the note.
//!
//! This is the service layer every frontend calls. Each of them turns its own
//! input (flags, form fields) into a [`HideForm`] and gets back a report;
//! nothing above this point decides what is valid, where the output goes, or
//! whether a file may be replaced, and nothing below it knows a filesystem
//! exists:
//!
//! ```text
//! frontend input -> HideForm::plan -> HideRequest -> hide_with -> Source / Sink
//!                    (validation)                    (the work)     (storage)
//! ```
//!
//! The rules that live here, once: a cover is required, a cipher needs a
//! password and no cipher takes none, the output name must match the format, nothing is overwritten
//! without being asked, the cover is never overwritten at all, and a revealed
//! note never picks its own directory.

use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::storage::{Disk, Sink, Source};
use crate::{Format, HideOptions, HideReport, Note, NoteKind, Revealed};

/// Where a note's content comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteSource {
    /// Literal text.
    Text(String),
    /// A file; hidden with its name so it can be restored.
    File(PathBuf),
}

/// What a frontend collected, before it has been checked: paths as typed,
/// an output that may have been left blank.
#[derive(Clone, Debug)]
pub struct HideForm {
    /// The cover image, as typed. A leading `~/` is expanded.
    pub cover: String,
    /// Where to write the result, as typed. Blank means "beside the cover,
    /// with the format's extension".
    pub output: String,
    /// The note.
    pub note: NoteSource,
    /// Password bytes; empty for none.
    pub password: Zeroizing<Vec<u8>>,
    /// Engine options.
    pub options: HideOptions,
    /// Replace the output if it exists.
    pub overwrite: bool,
}

impl HideForm {
    /// Check the form and turn it into a request that can be run.
    ///
    /// Every rule a frontend used to apply for itself is applied here, with
    /// one wording. The errors are [`Error::Incomplete`] (or
    /// [`Error::Unsupported`] for a format and mode that do not go together)
    /// and read as sentences to show the user.
    pub fn plan(self) -> Result<HideRequest> {
        let cover = required(&self.cover, "Choose a cover image.")?;
        crate::check_supported(self.options.format, self.options.mode)
            .map_err(Error::Unsupported)?;
        let note = match self.note {
            NoteSource::File(path) if path.as_os_str().is_empty() => {
                return Err(Error::Incomplete("Choose a file to hide.".into()));
            }
            NoteSource::File(path) => NoteSource::File(expand(&path.to_string_lossy())),
            text => text,
        };
        let cipher = self.options.cipher;
        if cipher.needs_password() && self.password.is_empty() {
            return Err(Error::Incomplete(format!(
                "{} needs a password (or set the cipher to None).",
                cipher.label()
            )));
        }
        // Without a cipher a password would only scatter the note, under a
        // stream that repeats for every note it hides: it would look like
        // protection and be none.
        if !cipher.needs_password() && !self.password.is_empty() {
            return Err(Error::Incomplete(
                "With the cipher set to None the note is not encrypted, so it takes no password: clear the password, or choose a cipher.".into(),
            ));
        }
        let format = self.options.format;
        let output = match self.output.trim() {
            "" => default_output(&cover, format),
            given => {
                let path = expand(given);
                if Format::from_path(&path) != Some(format) {
                    return Err(Error::Incomplete(format!(
                        "The output must end in .{} to match the format.",
                        format.id()
                    )));
                }
                path
            }
        };
        Ok(HideRequest {
            cover,
            output,
            note,
            password: self.password,
            options: self.options,
            overwrite: self.overwrite,
        })
    }
}

/// One hide operation, checked and ready to run.
#[derive(Clone, Debug)]
pub struct HideRequest {
    /// The cover image to read.
    pub cover: PathBuf,
    /// Where to write the stego image.
    pub output: PathBuf,
    /// The note.
    pub note: NoteSource,
    /// Password bytes; empty for none.
    pub password: Zeroizing<Vec<u8>>,
    /// Engine options.
    pub options: HideOptions,
    /// Replace `output` if it exists.
    pub overwrite: bool,
}

/// Run a [`HideRequest`] against the filesystem.
pub fn hide_file(req: &HideRequest) -> Result<HideReport> {
    hide_with(&Disk, &Disk, req)
}

/// Run a [`HideRequest`], reading through `source` and writing through
/// `sink`.
pub fn hide_with(source: &dyn Source, sink: &dyn Sink, req: &HideRequest) -> Result<HideReport> {
    if sink.exists(&req.output) && !req.overwrite {
        return Err(Error::Exists(req.output.clone()));
    }
    // Writing the stego image over its own cover would destroy the original
    // and is never what someone means, overwrite flag or not.
    if sink.same(&req.cover, &req.output) {
        return Err(Error::Incomplete(
            "The output would overwrite the cover image.".into(),
        ));
    }
    let cover = read(source, &req.cover)?;
    let note = match &req.note {
        NoteSource::Text(text) => Note::text(text.clone()),
        NoteSource::File(path) => {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("note.bin");
            Note::file(name, read(source, path)?)
        }
    };
    let hidden = crate::hide(&cover, &note, &req.password, &req.options)?;
    write(sink, &req.output, &hidden.bytes)?;
    Ok(hidden.report)
}

/// Where the image goes once its note has been removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoveTarget {
    /// Replace the image itself.
    InPlace,
    /// Write a new image and leave the original alone. Blank means "beside
    /// the original, with `-clean` added to its name".
    SaveAs(String),
}

/// What a frontend collected for a removal, before it has been checked.
#[derive(Clone, Debug)]
pub struct RemoveForm {
    /// The image holding the note, as typed.
    pub image: String,
    /// Replace it, or write a copy.
    pub target: RemoveTarget,
    /// The password the note was hidden with; empty for none.
    pub password: Zeroizing<Vec<u8>>,
    /// Quality for re-encoding, used only if the note is in a lossy image's
    /// pixels (see [`remove`](crate::remove)).
    pub quality: u8,
    /// With [`RemoveTarget::SaveAs`]: replace that file if it exists.
    pub overwrite: bool,
}

impl RemoveForm {
    /// Check the form and turn it into a request that can be run.
    pub fn plan(self) -> Result<RemoveRequest> {
        let image = required(&self.image, "Choose an image to remove the note from.")?;
        let (output, in_place) = match self.target {
            RemoveTarget::InPlace => (image.clone(), true),
            RemoveTarget::SaveAs(path) => match path.trim() {
                "" => (clean_copy(&image), false),
                given => (expand(given), false),
            },
        };
        Ok(RemoveRequest {
            image,
            output,
            in_place,
            password: self.password,
            quality: self.quality,
            overwrite: self.overwrite,
        })
    }
}

/// One removal, checked and ready to run.
#[derive(Clone, Debug)]
pub struct RemoveRequest {
    /// The image to read.
    pub image: PathBuf,
    /// Where to write the result; the same path as `image` when in place.
    pub output: PathBuf,
    /// The user chose to replace the original.
    pub in_place: bool,
    /// Password bytes; empty for none.
    pub password: Zeroizing<Vec<u8>>,
    /// Re-encoding quality, if a lossy re-encode is needed.
    pub quality: u8,
    /// Replace `output` if it exists (not consulted when in place).
    pub overwrite: bool,
}

/// The default name for a cleaned copy: `photo.webp` becomes
/// `photo-clean.webp`.
fn clean_copy(image: &Path) -> PathBuf {
    let stem = image
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image");
    let name = match image.extension().and_then(|e| e.to_str()) {
        Some(ext) => format!("{stem}-clean.{ext}"),
        None => format!("{stem}-clean"),
    };
    image.with_file_name(name)
}

/// Run a [`RemoveRequest`] against the filesystem.
pub fn remove_file(req: &RemoveRequest) -> Result<crate::RemoveReport> {
    remove_with(&Disk, &Disk, req)
}

/// Run a [`RemoveRequest`], reading through `source` and writing through
/// `sink`.
///
/// Replacing the original is allowed here, where hiding never allows it,
/// because it is what the user asked for by name; and since the sink writes
/// atomically, a failure part-way leaves the original as it was. Nothing is
/// written unless a note was actually found and removed.
pub fn remove_with(
    source: &dyn Source,
    sink: &dyn Sink,
    req: &RemoveRequest,
) -> Result<crate::RemoveReport> {
    if !req.in_place {
        // Landing on the original by another route is not consent.
        if sink.same(&req.image, &req.output) {
            return Err(Error::Incomplete(
                "That is the image itself. Choose to overwrite the original if that is what you want.".into(),
            ));
        }
        if sink.exists(&req.output) && !req.overwrite {
            return Err(Error::Exists(req.output.clone()));
        }
    }
    let stego = read(source, &req.image)?;
    let removed = crate::remove(&stego, &req.password, req.quality)?;
    // The image keeps its format, so a copy must keep a matching name: a
    // WebP saved as `.avif` would be a file that lies about what it is.
    if !req.in_place && Format::from_path(&req.output) != Some(removed.report.format) {
        return Err(Error::Incomplete(format!(
            "The output must end in .{}, like the image.",
            removed.report.format.id()
        )));
    }
    write(sink, &req.output, &removed.bytes)?;
    Ok(removed.report)
}

/// Read `image` from the filesystem and reveal its note.
pub fn reveal_file(image: &Path, password: &[u8]) -> Result<Revealed> {
    reveal_with(&Disk, image, password)
}

/// Read `image` through `source` and reveal its note.
pub fn reveal_with(source: &dyn Source, image: &Path, password: &[u8]) -> Result<Revealed> {
    crate::reveal(&read(source, image)?, password)
}

/// Read `image` from the filesystem and report what it can hold.
pub fn inspect_file(image: &Path) -> Result<crate::CoverInfo> {
    crate::inspect(&read(&Disk, image)?)
}

/// A path as a person types it: surrounding space dropped and a leading `~/`
/// expanded, since no shell has seen it.
pub fn expand(path: &str) -> PathBuf {
    let path = path.trim();
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(path)
}

/// A required path field: its expanded value, or `missing` as the error.
pub fn required(value: &str, missing: &str) -> Result<PathBuf> {
    match value.trim() {
        "" => Err(Error::Incomplete(missing.to_string())),
        path => Ok(expand(path)),
    }
}

/// The output format when the user has not chosen one: the cover's own, as
/// its name gives it, so a PNG goes in and a PNG comes out. Falls back to
/// the default format when the cover's name says nothing katydid can write
/// (no extension, an unknown one, or a format whose encoder is missing).
pub fn format_for_cover(cover: &Path) -> Format {
    Format::from_path(cover)
        .filter(|format| format.codec().missing().is_none())
        .unwrap_or_default()
}

/// Where the output goes when the user has not said: beside the cover, under
/// the cover's name with the output format's extension. When that would be
/// the cover itself (the usual case, now that the format follows the cover)
/// the name gets `-copy`: a plain word, because a file name that announced
/// what made it would undo the point of hiding anything.
pub fn default_output(cover: &Path, format: Format) -> PathBuf {
    let ext = format.codec().extensions()[0];
    let candidate = cover.with_extension(ext);
    // `.jpeg` and `.jpg` are one format; keep the cover's own spelling.
    let same_format = Format::from_path(cover) == Some(format);
    if candidate != cover && !same_format {
        return candidate;
    }
    let stem = cover
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image");
    let ext = cover
        .extension()
        .and_then(|e| e.to_str())
        .filter(|_| same_format)
        .unwrap_or(ext);
    cover.with_file_name(format!("{stem}-copy.{ext}"))
}

/// Save a revealed note and return where it went.
///
/// With `dest` the note is written exactly there. Without it, a file note is
/// written into `dir` under its embedded name, and a text note as `note` with
/// the extension its type suggests (`note.json`, `note.pem`, or `note.txt`).
/// The embedded name was reduced to a bare file name when the note was
/// decoded, so it cannot escape `dir`; the extension comes from katydid's own
/// table, never from the note.
pub fn save_note(
    found: &Revealed,
    dest: Option<&Path>,
    dir: &Path,
    overwrite: bool,
) -> Result<PathBuf> {
    save_note_with(&Disk, found, dest, dir, overwrite)
}

/// [`save_note`], writing through `sink`.
pub fn save_note_with(
    sink: &dyn Sink,
    found: &Revealed,
    dest: Option<&Path>,
    dir: &Path,
    overwrite: bool,
) -> Result<PathBuf> {
    let note = &found.note;
    let path = match dest {
        Some(path) => path.to_path_buf(),
        None => dir.join(match &note.kind {
            NoteKind::File { name } => name.clone(),
            NoteKind::Text => format!("note.{}", found.media_type.extension().unwrap_or("txt")),
        }),
    };
    if sink.exists(&path) && !overwrite {
        return Err(Error::Exists(path));
    }
    // The note is the secret, decrypted: readable by its owner alone.
    sink.write_private(&path, &note.data)
        .map_err(|e| with_path(e, &path))?;
    Ok(path)
}

fn read(source: &dyn Source, path: &Path) -> Result<Vec<u8>> {
    source.read(path).map_err(|e| with_path(e, path))
}

fn write(sink: &dyn Sink, path: &Path, bytes: &[u8]) -> Result<()> {
    sink.write(path, bytes).map_err(|e| with_path(e, path))
}

fn with_path(e: std::io::Error, path: &Path) -> Error {
    Error::Io(std::io::Error::new(
        e.kind(),
        format!("{}: {e}", path.display()),
    ))
}
