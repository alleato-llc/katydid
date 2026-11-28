//! Embedding that survives lossy encoding.
//!
//! A lossy codec throws away exactly the fine detail that LSB embedding lives
//! in. What it keeps well is the average brightness of a region. So this
//! carrier divides the image into square blocks and nudges each block's mean
//! luma onto one of two interleaved grids (quantization index modulation):
//! multiples of `step` mean 0, the points halfway between mean 1. The reader
//! measures each block's mean and sees which grid it is nearer.
//!
//! Each block's grid is shifted by its own secret offset, drawn from the
//! stego key in the same order as the blocks. Without it the grid would be
//! public, and anyone could see marked blocks crowding onto it (a histogram
//! of 4x4 block means against multiples of 5 does it, with no key). With it,
//! every block's mean is equally likely to sit anywhere.
//!
//! The codec still moves those means a little, so some bits come back wrong.
//! The frame is Reed-Solomon coded (see `ecc`), and the blocks are visited in
//! keyed order so the damage spreads evenly across codewords.
//!
//! A [`Level`] trades capacity and invisibility for robustness: bigger blocks
//! and bigger steps survive harder compression but hold fewer bits and are
//! easier to see in flat areas. The writer verifies its own output and
//! escalates (see `hide`); the reader simply tries every level.
//!
//! What this is not: robust against *another* round of lossy re-encoding,
//! resizing or cropping. It is built to survive the one encode katydid does.

use image::RgbaImage;

use crate::ecc;
use crate::error::{Error, Result};
use crate::keystream::{Domain, Keystream, SlotPicker, StegoKey};
use crate::note::{Header, HEADER_LEN};

/// One robustness setting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// Block side in pixels. One block carries one bit.
    pub block: u32,
    /// Distance between grid points for the same bit value, in luma levels.
    /// The mean moves by at most half of this.
    pub step: f64,
}

/// The levels, gentlest first. Strength `n` on the command line is
/// `LEVELS[n - 1]`. Changing an entry breaks reading of notes written with it.
pub const LEVELS: [Level; 3] = [
    Level {
        block: 4,
        step: 10.0,
    },
    Level {
        block: 8,
        step: 12.0,
    },
    Level {
        block: 16,
        step: 24.0,
    },
];

const LUMA: [f64; 3] = [0.299, 0.587, 0.114];

/// Frame bytes a `width` x `height` image can carry at `level`.
pub fn capacity_bytes(width: u32, height: u32, level: Level) -> usize {
    let coded = (blocks(width, height, level) / 8) as usize;
    match coded.checked_sub(ecc::HEADER_CODEWORD) {
        Some(body) => HEADER_LEN + ecc::max_data_len(body),
        None => 0,
    }
}

fn blocks(width: u32, height: u32, level: Level) -> u64 {
    u64::from(width / level.block) * u64::from(height / level.block)
}

/// Write `frame` into `img`.
pub fn embed(img: &mut RgbaImage, key: &StegoKey, level: Level, frame: &[u8]) -> Result<()> {
    let capacity = capacity_bytes(img.width(), img.height(), level);
    if frame.len() > capacity || frame.len() < HEADER_LEN {
        return Err(Error::TooLarge {
            needed: frame.len(),
            capacity,
        });
    }
    let mut whitened = frame.to_vec();
    key.whiten(Domain::RobustWhiten, &mut whitened);
    let mut coded = ecc::encode_header(&whitened[..HEADER_LEN]);
    coded.extend(ecc::encode_body(&whitened[HEADER_LEN..]));

    let across = u64::from(img.width() / level.block);
    let mut picker = SlotPicker::new(
        key,
        Domain::RobustSlots,
        blocks(img.width(), img.height(), level),
    );
    let mut dither = Dither::new(key, level);
    for byte in coded {
        for i in (0..8).rev() {
            let slot = picker.next().expect("capacity checked");
            let (bx, by) = ((slot % across) as u32, (slot / across) as u32);
            set_bit(
                img,
                bx * level.block,
                by * level.block,
                level,
                dither.next(),
                (byte >> i) & 1,
            );
        }
    }
    Ok(())
}

/// Read a frame from `img` at `level`, or `None` if there is none under this key.
pub fn extract(img: &RgbaImage, key: &StegoKey, level: Level) -> Option<Vec<u8>> {
    let across = u64::from(img.width() / level.block);
    let mut picker = SlotPicker::new(
        key,
        Domain::RobustSlots,
        blocks(img.width(), img.height(), level),
    );
    let mut dither = Dither::new(key, level);
    let mut read = |n: usize, picker: &mut SlotPicker| -> Option<Vec<u8>> {
        if (n as u64).checked_mul(8)? > picker.remaining() {
            return None;
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let mut byte = 0u8;
            for _ in 0..8 {
                let slot = picker.next()?;
                let (bx, by) = ((slot % across) as u32, (slot / across) as u32);
                byte = (byte << 1)
                    | get_bit(
                        img,
                        bx * level.block,
                        by * level.block,
                        level,
                        dither.next(),
                    );
            }
            out.push(byte);
        }
        Some(out)
    };

    let mut whitening = key.stream(Domain::RobustWhiten);
    let mut dewhiten = |bytes: &mut [u8]| bytes.iter_mut().for_each(|b| *b ^= whitening.next_u8());

    let mut frame = ecc::decode_header(&read(ecc::HEADER_CODEWORD, &mut picker)?)?;
    dewhiten(&mut frame);
    let header = Header::parse(&frame)?;
    let rest = header.rest_len();
    let mut body = ecc::decode_body(&read(ecc::encoded_len(rest), &mut picker)?, rest)?;
    dewhiten(&mut body);
    frame.extend(body);
    Some(frame)
}

/// Destroy the frame in `img` at `level`, if there is one under this key.
/// Returns whether there was.
///
/// Every block that carried a bit of the coded frame is pushed to a random
/// bit instead, which leaves the header and body codewords with about half
/// their bits wrong: far past what the error correction can repair. Blocks
/// the frame did not use are left alone. The caller still has to encode the
/// image again, and should check afterwards that nothing reads back.
pub fn scrub(img: &mut RgbaImage, key: &StegoKey, level: Level) -> bool {
    use rand::RngCore;
    let Some(frame) = extract(img, key, level) else {
        return false;
    };
    let coded = ecc::HEADER_CODEWORD + ecc::encoded_len(frame.len() - HEADER_LEN);
    let across = u64::from(img.width() / level.block);
    let mut picker = SlotPicker::new(
        key,
        Domain::RobustSlots,
        blocks(img.width(), img.height(), level),
    );
    let mut noise = vec![0u8; coded];
    rand::rngs::OsRng.fill_bytes(&mut noise);
    // On the frame's own grid, so the scrubbed blocks look like the rest.
    let mut dither = Dither::new(key, level);
    for byte in noise {
        for i in 0..8 {
            let Some(slot) = picker.next() else {
                return true;
            };
            let (bx, by) = ((slot % across) as u32, (slot / across) as u32);
            set_bit(
                img,
                bx * level.block,
                by * level.block,
                level,
                dither.next(),
                (byte >> i) & 1,
            );
        }
    }
    true
}

fn mean_luma(img: &RgbaImage, x0: u32, y0: u32, block: u32) -> f64 {
    let mut sum = 0.0;
    for y in y0..y0 + block {
        for x in x0..x0 + block {
            let p = img.get_pixel(x, y).0;
            sum +=
                LUMA[0] * f64::from(p[0]) + LUMA[1] * f64::from(p[1]) + LUMA[2] * f64::from(p[2]);
        }
    }
    sum / f64::from(block * block)
}

/// The grid offset of each block in turn, drawn from the key. The reader
/// draws them in the order the writer did, one per block visited.
struct Dither {
    stream: Keystream,
    step: f64,
}

impl Dither {
    fn new(key: &StegoKey, level: Level) -> Self {
        Dither {
            stream: key.stream(Domain::RobustDither),
            step: level.step,
        }
    }

    /// The next block's offset, in `[0, step)`: a whole period of the grid,
    /// so every position modulo the grid is equally likely.
    fn next(&mut self) -> f64 {
        self.stream.unit() * self.step
    }
}

fn get_bit(img: &RgbaImage, x0: u32, y0: u32, level: Level, offset: f64) -> u8 {
    let mean = mean_luma(img, x0, y0, level.block) - offset;
    let index = (mean / (level.step / 2.0)).round() as i64;
    (index & 1) as u8
}

/// Move the block's mean luma to the nearest point of its grid (shifted by
/// `offset`) that encodes `bit`.
fn set_bit(img: &mut RgbaImage, x0: u32, y0: u32, level: Level, offset: f64, bit: u8) {
    let half = level.step / 2.0;
    let mean = mean_luma(img, x0, y0, level.block) - offset;
    let mut index = (mean / half).round() as i64;
    if (index & 1) as u8 != bit {
        // Step to whichever neighbouring grid point is closer.
        index += if mean / half >= index as f64 { 1 } else { -1 };
    }
    // Keep the target inside the representable range, with a little headroom
    // at the top so the codec's own error does not push it out again. Moving
    // by two keeps the bit; the range spans far more than two grid points.
    let bottom = (-offset / half).ceil() as i64;
    let top = ((255.0 - half / 2.0 - offset) / half).floor() as i64;
    if index < bottom {
        index += 2;
    } else if index > top {
        index -= 2;
    }
    let target = index as f64 * half + offset;

    // Shifting R, G and B by the same amount shifts luma by that amount. The
    // shift is rarely a whole number, so the fractional part is realised by
    // giving one extra level to a spread-out subset of the block's pixels.
    // Clamping at 0 or 255 can leave the mean short; a few rounds close it.
    let n = level.block * level.block;
    let stride = (n / 2 + 1) | 1; // odd, so it visits every pixel of a 2^k block
    for _ in 0..4 {
        let delta = target - mean_luma(img, x0, y0, level.block);
        if delta.abs() < 0.02 {
            break;
        }
        let whole = delta.floor();
        let extra = ((delta - whole) * f64::from(n)).round() as u32;
        for i in 0..n {
            let rank = (i * stride) % n;
            let add = whole as i32 + i32::from(rank < extra);
            let p = img.get_pixel_mut(x0 + i % level.block, y0 + i / level.block);
            for c in 0..3 {
                p.0[c] = (i32::from(p.0[c]) + add).clamp(0, 255) as u8;
            }
        }
    }
}
