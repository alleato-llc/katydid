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
//!
//! The temporary is opened as a new file under a random name
//! (`O_CREAT | O_EXCL`), so a file or symbolic link planted beside the
//! destination in advance makes the open fail rather than receive the bytes.
//! A revealed note is written with [`Sink::write_private`], which on Unix
//! creates it readable by its owner alone: it is the secret, decrypted.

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
    /// [`Sink::write`] for something only its owner should read, such as a
    /// revealed note.
    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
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
        write_atomically(path, bytes, false)
    }

    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        write_atomically(path, bytes, true)
    }
}

/// Write through a fresh temporary beside `path`, then rename it into place.
fn write_atomically(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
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
    // Beside the destination, so the rename stays on one filesystem and is
    // therefore atomic.
    let (temp, mut file) = create_temporary(dir, name, private)?;
    let result = (|| {
        file.write_all(bytes)?;
        // On the device before it takes the destination's name: a rename of
        // unflushed data can survive a crash as an empty file.
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Create a new, hidden file in `dir` under a random name, failing rather
/// than opening anything already there (a symbolic link included). A
/// predictable name is one someone else can plant first; and the name does
/// not say what made it, for the same reason an output's does not.
fn create_temporary(
    dir: &Path,
    name: &std::ffi::OsStr,
    private: bool,
) -> io::Result<(PathBuf, fs::File)> {
    use rand::RngCore;
    let mut last = None;
    // A collision with a random 128-bit name is someone's doing, not chance;
    // a few tries get past one, and if they do not, the error says why.
    for _ in 0..4 {
        let mut nonce = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let mut temp_name = std::ffi::OsString::from(".");
        temp_name.push(name);
        temp_name.push(".");
        temp_name.push(nonce.iter().map(|b| format!("{b:02x}")).collect::<String>());
        temp_name.push(".tmp");
        let temp = dir.join(temp_name);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        #[cfg(not(unix))]
        let _ = private;
        match options.open(&temp) {
            Ok(file) => return Ok((temp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.expect("the loop ran"))
}

/// An in-memory store: a [`Source`] and [`Sink`] for tests and for callers
/// that want the result without a file.
#[derive(Debug, Default)]
pub struct Memory {
    files: Mutex<BTreeMap<PathBuf, Vec<u8>>>,
    /// Destinations whose writes fail, to exercise error paths.
    failing: Mutex<Vec<PathBuf>>,
    /// Paths last written with [`Sink::write_private`].
    private: Mutex<std::collections::BTreeSet<PathBuf>>,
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

    /// Whether `path` was last written as private.
    pub fn is_private(&self, path: impl AsRef<Path>) -> bool {
        self.private
            .lock()
            .expect("store lock")
            .contains(path.as_ref())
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
        self.private.lock().expect("store lock").remove(path);
        Ok(())
    }

    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.write(path, bytes)?;
        self.private
            .lock()
            .expect("store lock")
            .insert(path.to_path_buf());
        Ok(())
    }
}
