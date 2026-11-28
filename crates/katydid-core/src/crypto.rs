//! The cipher menu: how a note's bytes are protected before they are hidden.
//!
//! Three families, all password-based with Argon2id:
//!
//! - **AES-256-GCM** (RustCrypto `aes-gcm`): the standard choice.
//! - **foxtrot**: ChaCha20-Poly1305 and XChaCha20-Poly1305 from the sibling
//!   from-scratch implementation.
//! - **dorado**: the sibling Threefish password container (256/512/1024-bit),
//!   which carries its own Argon2id parameters and encrypt-then-MAC.
//!
//! `Cipher::None` stores the note in the clear (still scattered and whitened
//! by the stego key).
//!
//! foxtrot and dorado are educational, unaudited implementations; AES-256-GCM
//! is the one to pick when that matters.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use dorado_engine::{KdfParams, PasswordOptions, Variant as ThreefishVariant};
use foxtrot::chacha20poly1305::{self as fx, Variant as FxVariant};
use rand::RngCore;
use zeroize::Zeroizing;

use crate::error::{Error, Result};

/// How the note is encrypted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Cipher {
    /// No encryption.
    None,
    /// AES-256-GCM.
    #[default]
    Aes256Gcm,
    /// XChaCha20-Poly1305 (foxtrot).
    XChaCha20Poly1305,
    /// ChaCha20-Poly1305, RFC 8439 (foxtrot).
    ChaCha20Poly1305,
    /// Threefish-256 container (dorado).
    Threefish256,
    /// Threefish-512 container (dorado).
    Threefish512,
    /// Threefish-1024 container (dorado).
    Threefish1024,
}

impl Cipher {
    /// Every cipher, in menu order.
    pub const ALL: [Cipher; 7] = [
        Cipher::None,
        Cipher::Aes256Gcm,
        Cipher::XChaCha20Poly1305,
        Cipher::ChaCha20Poly1305,
        Cipher::Threefish256,
        Cipher::Threefish512,
        Cipher::Threefish1024,
    ];

    /// The byte stored in the frame header.
    pub fn code(self) -> u8 {
        match self {
            Cipher::None => 0,
            Cipher::Aes256Gcm => 1,
            Cipher::XChaCha20Poly1305 => 2,
            Cipher::ChaCha20Poly1305 => 3,
            Cipher::Threefish256 => 4,
            Cipher::Threefish512 => 5,
            Cipher::Threefish1024 => 6,
        }
    }

    /// Inverse of [`Cipher::code`].
    pub fn from_code(code: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.code() == code)
    }

    /// The name used on the command line.
    pub fn id(self) -> &'static str {
        match self {
            Cipher::None => "none",
            Cipher::Aes256Gcm => "aes-256-gcm",
            Cipher::XChaCha20Poly1305 => "xchacha20-poly1305",
            Cipher::ChaCha20Poly1305 => "chacha20-poly1305",
            Cipher::Threefish256 => "threefish-256",
            Cipher::Threefish512 => "threefish-512",
            Cipher::Threefish1024 => "threefish-1024",
        }
    }

    /// A label for menus, naming the implementation behind it.
    pub fn label(self) -> &'static str {
        match self {
            Cipher::None => "None (unencrypted)",
            Cipher::Aes256Gcm => "AES-256-GCM (standard)",
            Cipher::XChaCha20Poly1305 => "XChaCha20-Poly1305 (foxtrot)",
            Cipher::ChaCha20Poly1305 => "ChaCha20-Poly1305 (foxtrot)",
            Cipher::Threefish256 => "Threefish-256 (dorado)",
            Cipher::Threefish512 => "Threefish-512 (dorado)",
            Cipher::Threefish1024 => "Threefish-1024 (dorado)",
        }
    }

    /// Parse a command-line name; accepts the ids plus short aliases.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.to_ascii_lowercase();
        Some(match s.as_str() {
            "none" | "plain" => Cipher::None,
            "aes" | "aes-256-gcm" | "aes256gcm" | "aes-gcm" => Cipher::Aes256Gcm,
            "foxtrot" | "xchacha20" | "xchacha20-poly1305" => Cipher::XChaCha20Poly1305,
            "chacha20" | "chacha20-poly1305" => Cipher::ChaCha20Poly1305,
            "dorado" | "threefish" | "threefish-256" => Cipher::Threefish256,
            "threefish-512" => Cipher::Threefish512,
            "threefish-1024" => Cipher::Threefish1024,
            _ => return None,
        })
    }

    /// Whether this cipher needs a password.
    pub fn needs_password(self) -> bool {
        self != Cipher::None
    }
}

impl std::fmt::Display for Cipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Argon2id cost for the cipher key. Stored with the note, so the reader needs
/// no flag to match it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KdfCost {
    /// Memory in KiB.
    pub memory_kib: u32,
    /// Passes over the memory.
    pub time: u32,
    /// Lanes.
    pub parallelism: u32,
}

impl KdfCost {
    /// 19 MiB, 2 passes: quick, the OWASP minimum.
    pub const LIGHT: KdfCost = KdfCost {
        memory_kib: 19 * 1024,
        time: 2,
        parallelism: 1,
    };
    /// 64 MiB, 3 passes: the default (dorado's default too).
    pub const STANDARD: KdfCost = KdfCost {
        memory_kib: 64 * 1024,
        time: 3,
        parallelism: 1,
    };
    /// 256 MiB, 4 passes: slow on purpose.
    pub const STRONG: KdfCost = KdfCost {
        memory_kib: 256 * 1024,
        time: 4,
        parallelism: 1,
    };

    /// The named presets, in menu order.
    pub const PRESETS: [(&'static str, KdfCost); 3] = [
        ("light", KdfCost::LIGHT),
        ("standard", KdfCost::STANDARD),
        ("strong", KdfCost::STRONG),
    ];

    /// Look up a preset by name.
    pub fn preset(name: &str) -> Option<KdfCost> {
        let name = name.to_ascii_lowercase();
        Self::PRESETS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, c)| *c)
    }

    /// The preset name for this cost, or `custom`.
    pub fn name(self) -> &'static str {
        Self::PRESETS
            .iter()
            .find(|(_, c)| *c == self)
            .map(|(n, _)| *n)
            .unwrap_or("custom")
    }

    /// Whether this is one of the named presets.
    pub fn is_preset(self) -> bool {
        Self::PRESETS.iter().any(|(_, c)| *c == self)
    }

    /// What a reader accepts: only the presets, since they are all katydid
    /// writes. The cost is read from an untrusted image, so it is checked
    /// before it is paid; anything else means the bytes are not a note.
    fn check_readable(self) -> Result<()> {
        if self.is_preset() {
            Ok(())
        } else {
            Err(Error::AuthFailed)
        }
    }

    fn derive(self, password: &[u8], salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
        let params = Params::new(self.memory_kib, self.time, self.parallelism, Some(32))
            .map_err(|e| Error::InvalidOption(format!("argon2 params: {e}")))?;
        let mut key = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password, salt, &mut *key)
            .map_err(|e| Error::InvalidOption(format!("argon2: {e}")))?;
        Ok(key)
    }
}

impl Default for KdfCost {
    fn default() -> Self {
        KdfCost::STANDARD
    }
}

const SALT_LEN: usize = 16;
/// Bytes of Argon2id cost at the head of an AEAD body.
const COST_LEN: usize = 12;

/// Encrypt `plaintext` into this cipher's body. `aad` (the frame header) is
/// bound to the ciphertext by the AEAD ciphers.
pub fn seal(
    cipher: Cipher,
    password: &[u8],
    cost: KdfCost,
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    if cipher.needs_password() && password.is_empty() {
        return Err(Error::InvalidOption(format!(
            "{} needs a password",
            cipher.id()
        )));
    }
    if cipher.needs_password() && !cost.is_preset() {
        return Err(Error::InvalidOption(
            "the Argon2id cost must be a preset: light, standard or strong".into(),
        ));
    }
    match cipher {
        Cipher::None => Ok(plaintext.to_vec()),
        Cipher::Aes256Gcm | Cipher::XChaCha20Poly1305 | Cipher::ChaCha20Poly1305 => {
            let nonce_len = aead_nonce_len(cipher);
            let mut rng = rand::rngs::OsRng;
            let mut salt = [0u8; SALT_LEN];
            rng.fill_bytes(&mut salt);
            let mut nonce = vec![0u8; nonce_len];
            rng.fill_bytes(&mut nonce);
            let key = cost.derive(password, &salt)?;

            let mut out =
                Vec::with_capacity(COST_LEN + SALT_LEN + nonce_len + plaintext.len() + 16);
            out.extend_from_slice(&cost.memory_kib.to_le_bytes());
            out.extend_from_slice(&cost.time.to_le_bytes());
            out.extend_from_slice(&cost.parallelism.to_le_bytes());
            out.extend_from_slice(&salt);
            out.extend_from_slice(&nonce);
            // The cost, salt and nonce are authenticated along with the frame
            // header: flipping any of them fails the tag rather than silently
            // deriving a different key.
            let mut full_aad = aad.to_vec();
            full_aad.extend_from_slice(&out);
            out.extend_from_slice(&aead_seal(cipher, &key, &nonce, &full_aad, plaintext)?);
            Ok(out)
        }
        Cipher::Threefish256 | Cipher::Threefish512 | Cipher::Threefish1024 => {
            let opts = PasswordOptions {
                variant: threefish_variant(cipher),
                kdf: KdfParams::Argon2id {
                    m_cost: cost.memory_kib,
                    t_cost: cost.time,
                    p_cost: cost.parallelism,
                },
                // dorado authenticates the label; binding the frame header
                // here ties the container to this cipher id and version.
                label: aad.to_vec(),
                ..PasswordOptions::default()
            };
            dorado_engine::encrypt_password_bytes(password, &opts, plaintext).map_err(dorado_err)
        }
    }
}

/// Decrypt a body produced by [`seal`].
pub fn open(cipher: Cipher, password: &[u8], aad: &[u8], body: &[u8]) -> Result<Vec<u8>> {
    // katydid never encrypts under an empty password, so a frame that asks
    // for it is not one of ours, and paying for its Argon2id would let a
    // crafted image spend the reader's memory with no password at all.
    if cipher.needs_password() && password.is_empty() {
        return Err(Error::NothingFound);
    }
    match cipher {
        Cipher::None => Ok(body.to_vec()),
        Cipher::Aes256Gcm | Cipher::XChaCha20Poly1305 | Cipher::ChaCha20Poly1305 => {
            let nonce_len = aead_nonce_len(cipher);
            let head = COST_LEN + SALT_LEN + nonce_len;
            if body.len() < head + 16 {
                return Err(Error::Malformed("encrypted note is truncated".into()));
            }
            let word = |i: usize| u32::from_le_bytes(body[i * 4..i * 4 + 4].try_into().unwrap());
            let cost = KdfCost {
                memory_kib: word(0),
                time: word(1),
                parallelism: word(2),
            };
            // An out-of-range cost means the bytes are not a note we wrote.
            cost.check_readable()?;
            let salt = &body[COST_LEN..COST_LEN + SALT_LEN];
            let nonce = &body[COST_LEN + SALT_LEN..head];
            let key = cost.derive(password, salt)?;
            let mut full_aad = aad.to_vec();
            full_aad.extend_from_slice(&body[..head]);
            aead_open(cipher, &key, nonce, &full_aad, &body[head..])
        }
        Cipher::Threefish256 | Cipher::Threefish512 | Cipher::Threefish1024 => {
            // Refuse a container asking for an absurd KDF cost before paying
            // it. One whose header cannot be read is refused too, rather than
            // handed to a decryptor that would read it some other way.
            let info = dorado_engine::inspect_bytes(body).map_err(|_| Error::AuthFailed)?;
            let KdfParams::Argon2id {
                m_cost,
                t_cost,
                p_cost,
            } = info.kdf
            else {
                // katydid only ever writes Argon2id containers.
                return Err(Error::AuthFailed);
            };
            KdfCost {
                memory_kib: m_cost,
                time: t_cost,
                parallelism: p_cost,
            }
            .check_readable()?;
            dorado_engine::decrypt_password_bytes_expecting(password, Some(aad), body)
                .map_err(dorado_err)
        }
    }
}

fn aead_nonce_len(cipher: Cipher) -> usize {
    match cipher {
        Cipher::XChaCha20Poly1305 => 24,
        _ => 12,
    }
}

fn threefish_variant(cipher: Cipher) -> ThreefishVariant {
    match cipher {
        Cipher::Threefish512 => ThreefishVariant::T512,
        Cipher::Threefish1024 => ThreefishVariant::T1024,
        _ => ThreefishVariant::T256,
    }
}

fn fx_variant(cipher: Cipher) -> FxVariant {
    match cipher {
        Cipher::XChaCha20Poly1305 => FxVariant::XChaCha20Poly1305,
        _ => FxVariant::ChaCha20Poly1305,
    }
}

/// Ciphertext followed by its 16-byte tag.
fn aead_seal(
    cipher: Cipher,
    key: &[u8; 32],
    nonce: &[u8],
    aad: &[u8],
    pt: &[u8],
) -> Result<Vec<u8>> {
    match cipher {
        Cipher::Aes256Gcm => Aes256Gcm::new_from_slice(key)
            .expect("32-byte key")
            .encrypt(Nonce::from_slice(nonce), Payload { msg: pt, aad })
            .map_err(|_| Error::InvalidOption("AES-GCM encryption failed".into())),
        _ => {
            let (mut ct, tag) = fx::seal(fx_variant(cipher), key, nonce, aad, pt)
                .map_err(|e| Error::InvalidOption(format!("foxtrot: {e:?}")))?;
            ct.extend_from_slice(&tag);
            Ok(ct)
        }
    }
}

fn aead_open(
    cipher: Cipher,
    key: &[u8; 32],
    nonce: &[u8],
    aad: &[u8],
    ct: &[u8],
) -> Result<Vec<u8>> {
    match cipher {
        Cipher::Aes256Gcm => Aes256Gcm::new_from_slice(key)
            .expect("32-byte key")
            .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad })
            .map_err(|_| Error::AuthFailed),
        _ => {
            let (ct, tag) = ct.split_at(ct.len() - fx::TAG_LEN);
            fx::open(fx_variant(cipher), key, nonce, aad, ct, tag).map_err(|_| Error::AuthFailed)
        }
    }
}

fn dorado_err(e: dorado_engine::Error) -> Error {
    match e {
        dorado_engine::Error::AuthFailed => Error::AuthFailed,
        other => Error::Malformed(format!("dorado container: {other}")),
    }
}
