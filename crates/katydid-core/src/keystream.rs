//! The stego key and the keystream it drives.
//!
//! Hiding a note takes two secret-dependent decisions that are independent of
//! (and layered under) encryption: *where* in the cover the bits go, and what
//! the framed bytes look like before they go there. Both come from a 32-byte
//! **stego key** derived from the password with Argon2id.
//!
//! The stego key is also what an attacker tests a guessed password against:
//! a guess that finds a frame is right, and finding one needs nothing but
//! this key. So this derivation, not the cipher's, sets the price of a guess,
//! and it is paid at the cost the user chose (see [`ladder`]). The reader
//! cannot know that cost before it has found the note, so it tries the
//! presets in turn, cheapest first.
//!
//! The salt cannot be a per-note secret, because the reader needs it before
//! it has found anything. It is per-image where the carrier allows (see
//! [`Salt`]), so a dictionary has to be recomputed for every image and two
//! images under one password do not share a key:
//!
//! - `meta`: 16 bytes stored in the clear at the front of the blob, where
//!   they look like the rest of it (see `carrier::meta::salt_for`).
//! - `lsb`: a hash of the image with the two low bits of every sample
//!   cleared. LSB embedding changes nothing else, so writer and reader agree.
//! - `robust`: only the image's size. Nothing finer survives a lossy encode
//!   exactly, and a salt stored in the pixels would itself be a visible
//!   pattern at positions everyone knows. Two same-size images under one
//!   password therefore share a robust key.
//!
//! With no password the stego key is public, so an unprotected note is
//! scattered and whitened under a key every copy of katydid knows. That hides
//! it from a casual look, not from this tool.
//!
//! The keystream is ChaCha20 (foxtrot's from-scratch block function), used as
//! a deterministic random source. Each use takes its own `Domain` so the
//! whitening stream and the slot permutation never share output.

use std::collections::HashMap;

use argon2::{Algorithm, Argon2, Params, Version};
use blake2::{Blake2b, Digest};
use foxtrot::chacha::{self, Rounds};
use image::RgbaImage;
use zeroize::Zeroizing;

use crate::crypto::KdfCost;
use crate::error::{Error, Result};

/// Prefix of every salt.
const SALT_PREFIX: &[u8] = b"katydid/stego-key/v2/";

/// Bytes of salt at the front of a `meta` blob.
pub const META_SALT_LEN: usize = 16;

/// The per-image part of a stego key's salt. Each carrier has its
/// own, tagged so that no two can coincide.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Salt(Vec<u8>);

impl Salt {
    /// The salt of a `meta` blob, from the random bytes stored at its front.
    pub fn meta(random: &[u8; META_SALT_LEN]) -> Self {
        Self::tagged(b"meta", random)
    }

    /// The salt of an `lsb` note: the image with the low bits that LSB
    /// embedding may change (two per color sample) cleared, and its size.
    /// Alpha is never changed, so it is hashed whole.
    pub fn lsb(img: &RgbaImage) -> Self {
        let mut hash = Blake2b::<blake2::digest::consts::U32>::new();
        hash.update(img.width().to_le_bytes());
        hash.update(img.height().to_le_bytes());
        let mask = !((1u8 << crate::carrier::lsb::MAX_BITS) - 1);
        let mut row = Vec::with_capacity(img.width() as usize * 4);
        for line in img.as_raw().chunks(img.width().max(1) as usize * 4) {
            row.clear();
            row.extend(
                line.as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[0] & mask, p[1] & mask, p[2] & mask, p[3]]),
            );
            hash.update(&row);
        }
        Self::tagged(b"lsb", &hash.finalize())
    }

    /// The salt of a `robust` note: the image's size (see the module docs
    /// for why nothing more).
    pub fn robust(width: u32, height: u32) -> Self {
        let mut size = [0u8; 8];
        size[..4].copy_from_slice(&width.to_le_bytes());
        size[4..].copy_from_slice(&height.to_le_bytes());
        Self::tagged(b"robust", &size)
    }

    fn tagged(tag: &[u8], bytes: &[u8]) -> Self {
        let mut salt = SALT_PREFIX.to_vec();
        salt.extend_from_slice(tag);
        salt.push(b'/');
        salt.extend_from_slice(bytes);
        Salt(salt)
    }
}

/// The stego-key costs a reader tries for `password`, cheapest first.
///
/// With a password, every preset: the writer used the one the user chose.
/// With none, the key is public whatever it costs, so only the cheapest is
/// ever used (and [`StegoKey::cost_for`] agrees).
pub fn ladder(password: &[u8]) -> &'static [KdfCost] {
    const LIGHT_ONLY: [KdfCost; 1] = [KdfCost::LIGHT];
    const ALL: [KdfCost; 3] = [KdfCost::LIGHT, KdfCost::STANDARD, KdfCost::STRONG];
    if password.is_empty() {
        &LIGHT_ONLY
    } else {
        &ALL
    }
}

/// The 32-byte key that decides slot order, the robust grid offsets and
/// whitening.
#[derive(Clone)]
pub struct StegoKey(Zeroizing<[u8; 32]>);

impl StegoKey {
    /// The stego key for `password` (empty for none) under `salt`,
    /// at `cost`. `cost` must be one of the presets, since those are all a
    /// reader tries.
    pub fn derive(password: &[u8], salt: &Salt, cost: KdfCost) -> Result<Self> {
        if !ladder(password).contains(&cost) {
            return Err(Error::InvalidOption(format!(
                "the stego key's cost must be {}",
                if password.is_empty() {
                    "light when there is no password"
                } else {
                    "a preset: light, standard or strong"
                }
            )));
        }
        let params = Params::new(cost.memory_kib, cost.time, cost.parallelism, Some(32))
            .map_err(|e| Error::InvalidOption(format!("argon2 params: {e}")))?;
        let mut key = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password, &salt.0, &mut *key)
            .map_err(|e| Error::InvalidOption(format!("argon2: {e}")))?;
        Ok(Self(key))
    }

    /// The stego key a writer uses: the chosen cost with a password, the
    /// light one without (see [`ladder`]).
    pub fn cost_for(password: &[u8], chosen: KdfCost) -> KdfCost {
        if password.is_empty() {
            KdfCost::LIGHT
        } else {
            chosen
        }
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
    /// The secret offset of each block's grid in the robust carrier.
    RobustDither = 6,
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

    /// A uniform value in `[0, 1)`, from the top 53 bits of a `u64`.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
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
