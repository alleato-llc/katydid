//! Embedding in the container, beside the image data.
//!
//! The whitened frame is stored where the format lets unknown data ride along
//! (a private RIFF chunk for WebP, a `free` box for AVIF). No pixel changes,
//! capacity is effectively unlimited, and it works on any existing file
//! whatever its compression.
//!
//! It is also the weakest hiding place: the bytes look like noise, but anyone
//! who lists the file's chunks or boxes can see that *something* extra is
//! there, and any tool that rewrites the file will drop it.

use crate::codec::Codec;
use crate::error::Result;
use crate::keystream::{Domain, StegoKey};
use crate::note::{Header, HEADER_LEN};

/// Return `file` with `frame` attached.
pub fn embed(codec: &dyn Codec, file: &[u8], key: &StegoKey, frame: &[u8]) -> Result<Vec<u8>> {
    let mut whitened = frame.to_vec();
    key.whiten(Domain::MetaWhiten, &mut whitened);
    codec.attach(file, &whitened)
}

/// Read a frame attached to `file`, or `None` if there is none under this key.
pub fn extract(codec: &dyn Codec, file: &[u8], key: &StegoKey) -> Option<Vec<u8>> {
    codec.attached(file).into_iter().find_map(|mut blob| {
        key.whiten(Domain::MetaWhiten, &mut blob);
        let header = Header::parse(&blob)?;
        (blob.len() == HEADER_LEN + header.rest_len()).then_some(blob)
    })
}
