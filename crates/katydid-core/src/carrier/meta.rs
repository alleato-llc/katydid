//! Embedding in the container, beside the image data.
//!
//! The whitened frame is stored where the format lets unknown data ride along
//! (a private chunk for WebP and PNG, a `free` box for AVIF, application
//! segments for JPEG, a private tag for TIFF). No pixel changes,
//! capacity is effectively unlimited, and it works on any existing file
//! whatever its compression.
//!
//! A blob is `salt | whitened frame`: 16 bytes that salt the stego key for
//! this blob alone (see `keystream`), then the frame. Both look like noise.
//!
//! It is also the weakest hiding place: the bytes look like noise, but anyone
//! who lists the file's chunks or boxes can see that *something* extra is
//! there, and any tool that rewrites the file will drop it.

use blake2::digest::consts::U16;
use blake2::{Blake2b, Digest};

use crate::codec::Codec;
use crate::error::Result;
use crate::keystream::{Domain, StegoKey, META_SALT_LEN};
use crate::note::{Header, HEADER_LEN};

/// The salt for a new blob holding `frame` in `file`: a hash of both.
///
/// It only has to differ between blobs, and to give nothing away. An
/// encrypted frame starts with its own random salt and nonce, so the hash is
/// as unpredictable as a fresh random value; and it tells nothing about the
/// note that the ciphertext does not. A frame with no cipher is public under
/// the empty password anyway, and there the hash keeps the output a function
/// of the input: the same file and note give the same bytes.
pub fn salt_for(file: &[u8], frame: &[u8]) -> [u8; META_SALT_LEN] {
    let mut hash = Blake2b::<U16>::new();
    hash.update(b"katydid/meta-salt/v2");
    hash.update((frame.len() as u64).to_le_bytes());
    hash.update(frame);
    hash.update(file);
    hash.finalize().into()
}

/// The salt at the front of `blob`, if it is long enough to hold one.
pub fn salt_of(blob: &[u8]) -> Option<&[u8; META_SALT_LEN]> {
    blob.first_chunk::<META_SALT_LEN>()
}

/// Return `file` with `frame` attached under `key`, which must have been
/// derived from `salt`.
pub fn embed(
    codec: &dyn Codec,
    file: &[u8],
    key: &StegoKey,
    salt: &[u8; META_SALT_LEN],
    frame: &[u8],
) -> Result<Vec<u8>> {
    let mut whitened = frame.to_vec();
    key.whiten(Domain::MetaWhiten, &mut whitened);
    let mut blob = salt.to_vec();
    blob.extend_from_slice(&whitened);
    codec.attach(file, &blob)
}

/// The frame in one stored `blob`, if it holds one under `key` (which must
/// come from the blob's own salt).
pub fn open(blob: &[u8], key: &StegoKey) -> Option<Vec<u8>> {
    let mut frame = blob.get(META_SALT_LEN..)?.to_vec();
    key.whiten(Domain::MetaWhiten, &mut frame);
    let header = Header::parse(&frame)?;
    (frame.len() == HEADER_LEN + header.rest_len()).then_some(frame)
}

/// Return `file` without the blobs that `owns` accepts, or `None` if there
/// are none. Anything else attached is left in place.
pub fn remove(codec: &dyn Codec, file: &[u8], owns: &dyn Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    codec.detach(file, owns)
}
