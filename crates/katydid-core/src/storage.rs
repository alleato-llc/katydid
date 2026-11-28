//! Where bytes come from and go to.
//!
//! The file-level services (`files`) never touch the filesystem themselves.
//! They read through a [`Source`] and write through a [`Sink`], and the
//! frontends hand them [`Disk`]. That boundary is what makes the services
//! testable without real files ([`Memory`]), and it gives the one real
//! implementation a single place to get writing right.
//!
//! [`Disk`] writes **atomically**: the bytes go to a temporary file beside
//! the destination, are flushed to the device, and are then renamed into
//! place. A crash, a full disk or a kill signal part-way through leaves
//! either the old file or no file, never a truncated image that looks like a
//! finished one.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Somewhere to read whole files from.
pub trait Source {
    /// The contents of `path`.
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
}

/// Somewhere to write whole files to.
pub trait Sink {
    /// Whether something already exists at `path`.
    fn exists(&self, path: &Path) -> bool;

    /// Whether `a` and `b` name the same destination (so that writing one
    /// would overwrite the other).
    fn same(&self, a: &Path, b: &Path) -> bool;

    /// Put `bytes` at `path`, replacing whatever is there. Either all of the
    /// bytes arrive or the destination is left as it was.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
}

/// The real filesystem.
#[derive(Clone, Copy, Debug, Default)]
pub struct Disk;

impl Source for Disk {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }
}

impl Sink for Disk {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn same(&self, a: &Path, b: &Path) -> bool {
        // Compare what the paths resolve to, so `./a.webp` and a symlink to
        // it are caught; fall back to the paths as written when one of them
        // does not exist yet.
        match (fs::canonicalize(a), fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => a == b,
        }
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let dir = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let name = path.file_name().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "the destination has no file name",
            )
        })?;
        // Beside the destination, so the rename stays on one filesystem and
        // is therefore atomic. Hidden, and named for this process, so two
        // katydids writing the same file do not share a temporary.
        let mut temp_name = std::ffi::OsString::from(".");
        temp_name.push(name);
        temp_name.push(format!(".katydid-{}.tmp", std::process::id()));
        let temp = dir.join(temp_name);

        let result = (|| {
            let mut file = fs::File::create(&temp)?;
            file.write_all(bytes)?;
            // On the device before it takes the destination's name: a rename
            // of unflushed data can survive a crash as an empty file.
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}

/// An in-memory store: a [`Source`] and [`Sink`] for tests and for callers
/// that want the result without a file.
#[derive(Debug, Default)]
pub struct Memory {
    files: Mutex<BTreeMap<PathBuf, Vec<u8>>>,
    /// Destinations whose writes fail, to exercise error paths.
    failing: Mutex<Vec<PathBuf>>,
}

impl Memory {
    /// An empty store.
    pub fn new() -> Self {
        Memory::default()
    }

    /// Add or replace a file.
    pub fn insert(&self, path: impl Into<PathBuf>, bytes: impl Into<Vec<u8>>) {
        self.files
            .lock()
            .expect("store lock")
            .insert(path.into(), bytes.into());
    }

    /// The contents of `path`, if present.
    pub fn get(&self, path: impl AsRef<Path>) -> Option<Vec<u8>> {
        self.files
            .lock()
            .expect("store lock")
            .get(path.as_ref())
            .cloned()
    }

    /// Every path in the store, in order.
    pub fn paths(&self) -> Vec<PathBuf> {
        self.files
            .lock()
            .expect("store lock")
            .keys()
            .cloned()
            .collect()
    }

    /// Make every later write to `path` fail, as a full disk would.
    pub fn fail_writes_to(&self, path: impl Into<PathBuf>) {
        self.failing.lock().expect("store lock").push(path.into());
    }
}

impl Source for Memory {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.get(path)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such file"))
    }
}

impl Sink for Memory {
    fn exists(&self, path: &Path) -> bool {
        self.files.lock().expect("store lock").contains_key(path)
    }

    fn same(&self, a: &Path, b: &Path) -> bool {
        a == b
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        if self
            .failing
            .lock()
            .expect("store lock")
            .iter()
            .any(|p| p == path)
        {
            return Err(io::Error::other("the store refused the write"));
        }
        self.insert(path, bytes);
        Ok(())
    }
}
