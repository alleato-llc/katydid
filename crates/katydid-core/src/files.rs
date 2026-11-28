//! The engine at file level: read a cover, hide, write the result; read an
//! image, reveal, save the note.
//!
//! The CLI, TUI and GUI all do exactly this around [`hide`](crate::hide) and
//! [`reveal`](crate::reveal), so the path handling and its safety rules (never
//! overwrite without being asked, never let a revealed note pick its own
//! directory) live here once.

use std::fs;
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::{Format, HideOptions, HideReport, Note, NoteKind, Revealed};

/// Where a note's content comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteSource {
    /// Literal text.
    Text(String),
    /// A file; hidden with its name so it can be restored.
    File(PathBuf),
}

/// One hide operation, paths and all.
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

/// Run a [`HideRequest`].
pub fn hide_file(req: &HideRequest) -> Result<HideReport> {
    if req.output.exists() && !req.overwrite {
        return Err(exists(&req.output));
    }
    // Writing the stego image over its own cover would destroy the original
    // and is never what someone means, overwrite flag or not.
    if same_file(&req.cover, &req.output) {
        return Err(Error::InvalidOption(
            "the output would overwrite the cover image".into(),
        ));
    }
    let cover = read(&req.cover)?;
    let note = match &req.note {
        NoteSource::Text(text) => Note::text(text.clone()),
        NoteSource::File(path) => {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("note.bin");
            Note::file(name, read(path)?)
        }
    };
    let hidden = crate::hide(&cover, &note, &req.password, &req.options)?;
    write(&req.output, &hidden.bytes)?;
    Ok(hidden.report)
}

/// Read `image` and reveal its note.
pub fn reveal_file(image: &Path, password: &[u8]) -> Result<Revealed> {
    crate::reveal(&read(image)?, password)
}

/// The output path suggested for a cover: the same name with the format's
/// extension, or with `-katydid` added when that would be the cover itself.
pub fn default_output(cover: &Path, format: Format) -> PathBuf {
    let ext = format.codec().extensions()[0];
    let candidate = cover.with_extension(ext);
    if candidate != cover {
        return candidate;
    }
    let stem = cover
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image");
    cover.with_file_name(format!("{stem}-katydid.{ext}"))
}

/// Save a revealed note and return where it went.
///
/// With `dest` the note is written exactly there. Without it, a file note is
/// written into `dir` under its embedded name and a text note as `note.txt`.
/// The embedded name was reduced to a bare file name when the note was
/// decoded, so it cannot escape `dir`.
pub fn save_note(note: &Note, dest: Option<&Path>, dir: &Path, overwrite: bool) -> Result<PathBuf> {
    let path = match dest {
        Some(path) => path.to_path_buf(),
        None => dir.join(match &note.kind {
            NoteKind::File { name } => name.as_str(),
            NoteKind::Text => "note.txt",
        }),
    };
    if path.exists() && !overwrite {
        return Err(exists(&path));
    }
    write(&path, &note.data)?;
    Ok(path)
}

fn exists(path: &Path) -> Error {
    Error::Exists(path.to_path_buf())
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|e| with_path(e, path))
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::write(path, bytes).map_err(|e| with_path(e, path))
}

fn with_path(e: std::io::Error, path: &Path) -> Error {
    Error::Io(std::io::Error::new(
        e.kind(),
        format!("{}: {e}", path.display()),
    ))
}
