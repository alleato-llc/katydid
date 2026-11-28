//! The carriers: three ways to put a frame into an image.
//!
//! | mode     | where the bits live                  | survives           | output    |
//! |----------|--------------------------------------|--------------------|-----------|
//! | `lsb`    | low bits of pixel values             | lossless copies    | lossless  |
//! | `robust` | block brightness, error-corrected    | its lossy encoding | lossy     |
//! | `meta`   | a container chunk/box beside the image | byte-exact copies | untouched |
//!
//! `lsb` and `robust` work on decoded pixels and are format-agnostic; `meta`
//! goes through the format's [`Codec`](crate::codec::Codec). Each carrier
//! takes a finished frame, whitens it with the stego key, and embeds it; and
//! in reverse returns the frame it finds, or `None`.

pub mod lsb;
pub mod meta;
pub mod robust;

/// Which carrier to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Mode {
    /// Pixel least-significant bits, written losslessly.
    #[default]
    Lsb,
    /// Block-brightness modulation that survives lossy encoding.
    Robust,
    /// A container chunk/box; the image data is not touched.
    Meta,
}

impl Mode {
    /// Every mode, in menu order.
    pub const ALL: [Mode; 3] = [Mode::Lsb, Mode::Robust, Mode::Meta];

    /// The name used on the command line.
    pub fn id(self) -> &'static str {
        match self {
            Mode::Lsb => "lsb",
            Mode::Robust => "robust",
            Mode::Meta => "meta",
        }
    }

    /// A label for menus.
    pub fn label(self) -> &'static str {
        match self {
            Mode::Lsb => "Lossless (pixel LSB)",
            Mode::Robust => "Lossy (robust)",
            Mode::Meta => "Container (metadata)",
        }
    }

    /// Parse a command-line name; accepts the ids plus the plain words.
    pub fn parse(s: &str) -> Option<Mode> {
        Some(match s.to_ascii_lowercase().as_str() {
            "lsb" | "lossless" => Mode::Lsb,
            "robust" | "lossy" => Mode::Robust,
            "meta" | "metadata" | "container" => Mode::Meta,
            _ => return None,
        })
    }
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}
