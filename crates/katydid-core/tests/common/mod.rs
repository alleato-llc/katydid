//! Shared by the engine's test files: the workspace fixtures, plus options
//! with the cheapest KDF so the suite stays fast.
#![allow(dead_code, unused_imports)]

use katydid_core::{HideOptions, KdfCost};
pub use katydid_fixtures::{encode, noise, pixels, png, prose};

/// Options with the cheapest KDF, so the suite stays fast.
pub fn fast() -> HideOptions {
    HideOptions {
        kdf: KdfCost::LIGHT,
        ..HideOptions::default()
    }
}
