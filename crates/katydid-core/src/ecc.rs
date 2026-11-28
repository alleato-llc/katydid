//! Reed-Solomon protection for the lossy carrier.
//!
//! A lossy encode flips some of the embedded bits. The frame is therefore
//! split into two kinds of codeword: one small, heavily protected codeword for
//! the header (the reader needs it first, to learn how long the body is), then
//! the body in standard 255-byte codewords. Because the carrier scatters bits
//! across the image in keyed order, the errors land spread over all codewords
//! rather than bunched in one.

use reed_solomon::{Decoder, Encoder};

use crate::note::HEADER_LEN;

/// Parity bytes on the header codeword (corrects 11 of its 32 bytes).
const HEADER_PARITY: usize = 22;
/// Encoded header length.
pub const HEADER_CODEWORD: usize = HEADER_LEN + HEADER_PARITY;
/// Parity bytes per body codeword (corrects 24 of 255 bytes).
const BODY_PARITY: usize = 48;
/// Data bytes per full body codeword.
const BODY_DATA: usize = 255 - BODY_PARITY;

/// Encode the frame header.
pub fn encode_header(header: &[u8]) -> Vec<u8> {
    debug_assert_eq!(header.len(), HEADER_LEN);
    Encoder::new(HEADER_PARITY).encode(header).to_vec()
}

/// Correct and return the header, or `None` if it is beyond repair.
pub fn decode_header(codeword: &[u8]) -> Option<Vec<u8>> {
    if codeword.len() != HEADER_CODEWORD {
        return None;
    }
    let fixed = Decoder::new(HEADER_PARITY).correct(codeword, None).ok()?;
    Some(fixed.data().to_vec())
}

/// Encoded length of `n` body bytes.
pub fn encoded_len(n: usize) -> usize {
    n + BODY_PARITY * n.div_ceil(BODY_DATA)
}

/// The most body bytes whose encoding fits in `encoded` bytes.
pub fn max_data_len(encoded: usize) -> usize {
    let full = encoded / 255;
    let tail = (encoded % 255).saturating_sub(BODY_PARITY);
    full * BODY_DATA + tail
}

/// Encode body bytes as consecutive codewords (the last may be short).
pub fn encode_body(data: &[u8]) -> Vec<u8> {
    let enc = Encoder::new(BODY_PARITY);
    let mut out = Vec::with_capacity(encoded_len(data.len()));
    for chunk in data.chunks(BODY_DATA) {
        out.extend_from_slice(&enc.encode(chunk));
    }
    out
}

/// Correct and return `n` body bytes, or `None` if any codeword is beyond repair.
pub fn decode_body(encoded: &[u8], n: usize) -> Option<Vec<u8>> {
    if encoded.len() != encoded_len(n) {
        return None;
    }
    let dec = Decoder::new(BODY_PARITY);
    let mut out = Vec::with_capacity(n);
    for codeword in encoded.chunks(255) {
        let fixed = dec.correct(codeword, None).ok()?;
        out.extend_from_slice(fixed.data());
    }
    (out.len() == n).then_some(out)
}
