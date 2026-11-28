//! Embedding in the container, beside the image data.
//!
//! The whitened frame is stored where the format lets unknown data ride along
//! (a private chunk for WebP and PNG, a `free` box for AVIF, application
//! segments for JPEG, a private tag for TIFF). No pixel changes,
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

/// Return `file` without the frames attached to it under this key, or `None`
/// if there are none. Anything attached under another key is left in place.
pub fn remove(codec: &dyn Codec, file: &[u8], key: &StegoKey) -> Option<Vec<u8>> {
    codec.detach(file, &|blob| {
        let mut copy = blob.to_vec();
        key.whiten(Domain::MetaWhiten, &mut copy);
        Header::parse(&copy).is_some_and(|header| copy.len() == HEADER_LEN + header.rest_len())
    })
}
