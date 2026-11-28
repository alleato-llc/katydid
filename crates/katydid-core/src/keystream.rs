//! The stego key and the keystream it drives.
//!
//! Hiding a note takes two secrets-dependent decisions that are independent of
//! (and layered under) encryption: *where* in the cover the bits go, and what
//! the framed bytes look like before they go there. Both come from a 32-byte
//! **stego key** derived from the password with Argon2id under a fixed salt.
//! It has to be a fixed salt: the reader must find the note before it can read
//! any per-note salt. (The cipher's own key uses a fresh random salt; see
//! `crypto`.)
//!
//! With no password the stego key is derived from the empty string, so an
//! unprotected note is scattered and whitened under a key every copy of
//! katydid knows. That hides it from a casual look, not from this tool.
//!
//! The keystream is ChaCha20 (foxtrot's from-scratch block function), used as
//! a deterministic random source. Each use takes its own `Domain` so the
//! whitening stream and the slot permutation never share output.

use std::collections::HashMap;

use argon2::{Algorithm, Argon2, Params, Version};
use foxtrot::chacha::{self, Rounds};
use zeroize::Zeroizing;

use crate::error::{Error, Result};

/// Fixed, public salt for the stego key (see the module docs for why).
const STEGO_SALT: &[u8] = b"katydid/stego-key/v1";
/// Argon2id cost for the stego key: the OWASP minimum profile. It is paid on
/// every hide and every reveal, including failed ones, so it stays modest; the
/// cipher key carries the user-selected cost.
const STEGO_M_KIB: u32 = 19 * 1024;
const STEGO_T: u32 = 2;

/// The 32-byte key that decides slot order and whitening.
#[derive(Clone)]
pub struct StegoKey(Zeroizing<[u8; 32]>);

impl StegoKey {
    /// Derive the stego key from a password (empty for none).
    pub fn derive(password: &[u8]) -> Result<Self> {
        let params = Params::new(STEGO_M_KIB, STEGO_T, 1, Some(32))
            .map_err(|e| Error::InvalidOption(format!("argon2 params: {e}")))?;
        let mut out = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password, STEGO_SALT, &mut *out)
            .map_err(|e| Error::InvalidOption(format!("argon2: {e}")))?;
        Ok(Self(out))
    }

    /// A keystream for one purpose.
    pub fn stream(&self, domain: Domain) -> Keystream {
        Keystream::new(&self.0, domain)
    }

    /// XOR `data` with the whitening stream for `domain` (its own inverse).
    pub fn whiten(&self, domain: Domain, data: &mut [u8]) {
        let mut ks = self.stream(domain);
        for b in data {
            *b ^= ks.next_u8();
        }
    }
}

/// Separates keystream uses. The byte lands in the ChaCha nonce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Domain {
    /// Whitening of the frame carried by pixel LSBs.
    LsbWhiten = 1,
    /// Slot order for pixel LSBs.
    LsbSlots = 2,
    /// Whitening of the frame carried by the robust (lossy) carrier.
    RobustWhiten = 3,
    /// Block order for the robust carrier.
    RobustSlots = 4,
    /// Whitening of the frame carried in a container chunk/box.
    MetaWhiten = 5,
}

/// A deterministic byte stream: ChaCha20 blocks under the stego key.
pub struct Keystream {
    key: Zeroizing<[u8; 32]>,
    nonce: [u8; 12],
    counter: u32,
    block: [u8; 64],
    pos: usize,
}

impl Keystream {
    fn new(key: &[u8; 32], domain: Domain) -> Self {
        let mut nonce = [0u8; 12];
        nonce[0] = domain as u8;
        Self {
            key: Zeroizing::new(*key),
            nonce,
            counter: 0,
            block: [0u8; 64],
            pos: 64,
        }
    }

    /// Next keystream byte.
    pub fn next_u8(&mut self) -> u8 {
        if self.pos == 64 {
            self.block = chacha::block(&self.key, self.counter, &self.nonce, Rounds::Twenty);
            // 2^32 blocks is 256 GiB of keystream; a cover that large is not a
            // case this tool meets. Roll the nonce rather than repeat output.
            self.counter = self.counter.wrapping_add(1);
            if self.counter == 0 {
                self.nonce[4] = self.nonce[4].wrapping_add(1);
            }
            self.pos = 0;
        }
        let b = self.block[self.pos];
        self.pos += 1;
        b
    }

    fn next_u64(&mut self) -> u64 {
        let mut v = [0u8; 8];
        for b in &mut v {
            *b = self.next_u8();
        }
        u64::from_le_bytes(v)
    }

    /// A uniform value in `0..bound` (rejection sampling, no modulo bias).
    pub fn below(&mut self, bound: u64) -> u64 {
        debug_assert!(bound > 0);
        let zone = u64::MAX - (u64::MAX % bound);
        loop {
            let v = self.next_u64();
            if v < zone {
                return v % bound;
            }
        }
    }
}

/// Hands out the slots `0..total` in a keyed pseudorandom order, one at a time.
///
/// This is a lazy Fisher-Yates shuffle: only the entries that have been
/// displaced are stored, so drawing `n` slots costs O(n) memory however large
/// the cover is. Being incremental matters to the reader, which has to pull
/// the header's slots before it knows how many more the body needs.
pub struct SlotPicker {
    total: u64,
    drawn: u64,
    displaced: HashMap<u64, u64>,
    ks: Keystream,
}

impl SlotPicker {
    /// A picker over `total` slots, ordered by `key` in `domain`.
    pub fn new(key: &StegoKey, domain: Domain, total: u64) -> Self {
        Self {
            total,
            drawn: 0,
            displaced: HashMap::new(),
            ks: key.stream(domain),
        }
    }

    /// Slots not yet handed out.
    pub fn remaining(&self) -> u64 {
        self.total - self.drawn
    }
}

impl Iterator for SlotPicker {
    type Item = u64;

    fn next(&mut self) -> Option<u64> {
        if self.drawn >= self.total {
            return None;
        }
        let i = self.drawn;
        let j = i + self.ks.below(self.total - i);
        let at_j = self.displaced.remove(&j).unwrap_or(j);
        if j != i {
            let at_i = self.displaced.remove(&i).unwrap_or(i);
            self.displaced.insert(j, at_i);
        }
        self.drawn += 1;
        Some(at_j)
    }
}
