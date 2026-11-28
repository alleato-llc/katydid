//! The engine's one error type. Frontends match on the kind; the `Display`
//! text is written to be shown to a person as-is.

use thiserror::Error;

/// Everything that can go wrong hiding or revealing a note.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// No note could be recovered. A wrong password, an image that never held
    /// one, and an image whose note was destroyed (re-saved, resized) are
    /// deliberately indistinguishable: telling them apart would confirm to a
    /// stranger that something is hidden.
    #[error("no hidden note found (wrong password, or nothing is hidden here)")]
    NothingFound,
    /// The note was located but its cipher rejected the password or the data
    /// was altered after embedding.
    #[error("authentication failed: wrong password or the note was tampered with")]
    AuthFailed,
    /// The note does not fit in this cover under the chosen mode.
    #[error(
        "note too large for this cover: needs {needed} bytes, cover holds {capacity} in this mode"
    )]
    TooLarge {
        /// Bytes the framed note needs.
        needed: usize,
        /// Bytes the cover can carry in the chosen mode.
        capacity: usize,
    },
    /// The requested combination is not available (for example exact-LSB
    /// embedding in AVIF, which has no lossless encoder here).
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// A destination file exists and overwriting was not requested.
    #[error("{} already exists (not overwriting)", .0.display())]
    Exists(std::path::PathBuf),
    /// The request is incomplete or self-contradictory: no cover chosen, a
    /// cipher with no password, an output name that does not match the
    /// format. The message is a whole sentence addressed to the user, shown
    /// as it is.
    #[error("{0}")]
    Incomplete(String),
    /// A parameter was out of range or missing.
    #[error("invalid option: {0}")]
    InvalidOption(String),
    /// The cover or stego image could not be decoded or encoded.
    #[error("image error: {0}")]
    Image(String),
    /// A lossy embed could not be made to survive its own encoding, even at
    /// the strongest setting tried.
    #[error("could not embed robustly: the note did not survive encoding ({0})")]
    NotRobust(String),
    /// The embedded note is structurally invalid.
    #[error("malformed note: {0}")]
    Malformed(String),
    /// An I/O error from a frontend-supplied reader or writer.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Shorthand used across the crate.
pub type Result<T> = std::result::Result<T, Error>;

impl From<image::ImageError> for Error {
    fn from(e: image::ImageError) -> Self {
        Error::Image(e.to_string())
    }
}
