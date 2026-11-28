//! Exact embedding in the least-significant bits of pixel values.
//!
//! Each color sample (R, G, B; never alpha) offers its lowest `bits` bits.
//! The frame's bits are written to those slots in an order fixed by the stego
//! key, so without the key the changed samples are a sparse, unordered subset
//! of the image. Changing the lowest bit moves a sample by at most 1 of 255;
//! two bits by at most 3.
//!
//! Fully transparent pixels are skipped. Their color is invisible, and
//! encoders are entitled to discard it, so they cannot be trusted to carry
//! anything. Alpha itself is never modified, which is what makes the "is this
//! pixel transparent" test agree between writer and reader.
//!
//! This only works if the pixels come back exactly, so the output must be
//! written losslessly.

use image::RgbaImage;

use crate::error::{Error, Result};
use crate::keystream::{Domain, SlotPicker, StegoKey};
use crate::note::{Header, HEADER_LEN};

/// The most low bits per sample that may be used.
pub const MAX_BITS: u8 = 2;

/// Maps sample numbers to byte offsets in the RGBA buffer, skipping
/// transparent pixels.
struct Layout {
    /// Indices of usable pixels, or `None` when every pixel is usable.
    usable: Option<Vec<u32>>,
    pixels: u64,
}

impl Layout {
    fn of(img: &RgbaImage) -> Self {
        let raw = img.as_raw();
        let total = raw.len() / 4;
        if raw.as_chunks::<4>().0.iter().all(|p| p[3] != 0) {
            return Layout {
                usable: None,
                pixels: total as u64,
            };
        }
        let usable: Vec<u32> = (0..total as u32)
            .filter(|&i| raw[i as usize * 4 + 3] != 0)
            .collect();
        Layout {
            pixels: usable.len() as u64,
            usable: Some(usable),
        }
    }

    fn slots(&self, bits: u8) -> u64 {
        self.pixels * 3 * u64::from(bits)
    }

    /// (byte offset, bit plane) of a slot.
    fn locate(&self, slot: u64, bits: u8) -> (usize, u8) {
        let sample = slot / u64::from(bits);
        let plane = (slot % u64::from(bits)) as u8;
        let pixel = (sample / 3) as usize;
        let channel = (sample % 3) as usize;
        let pixel = match &self.usable {
            Some(map) => map[pixel] as usize,
            None => pixel,
        };
        (pixel * 4 + channel, plane)
    }
}

/// Frame bytes this image can carry at `bits` per sample.
pub fn capacity_bytes(img: &RgbaImage, bits: u8) -> usize {
    (Layout::of(img).slots(bits) / 8) as usize
}

/// Write `frame` into `img`.
pub fn embed(img: &mut RgbaImage, key: &StegoKey, bits: u8, frame: &[u8]) -> Result<()> {
    check_bits(bits)?;
    let layout = Layout::of(img);
    let capacity = (layout.slots(bits) / 8) as usize;
    if frame.len() > capacity {
        return Err(Error::TooLarge {
            needed: frame.len(),
            capacity,
        });
    }
    let mut whitened = frame.to_vec();
    key.whiten(Domain::LsbWhiten, &mut whitened);

    let mut picker = SlotPicker::new(key, Domain::LsbSlots, layout.slots(bits));
    let raw: &mut [u8] = img;
    for byte in whitened {
        for i in (0..8).rev() {
            let (offset, plane) = layout.locate(picker.next().expect("capacity checked"), bits);
            let bit = (byte >> i) & 1;
            raw[offset] = (raw[offset] & !(1 << plane)) | (bit << plane);
        }
    }
    Ok(())
}

/// Read a frame from `img`, or `None` if there is none under this key.
pub fn extract(img: &RgbaImage, key: &StegoKey, bits: u8) -> Option<Vec<u8>> {
    check_bits(bits).ok()?;
    let layout = Layout::of(img);
    let mut picker = SlotPicker::new(key, Domain::LsbSlots, layout.slots(bits));
    let mut whitening = key.stream(Domain::LsbWhiten);
    let raw = img.as_raw();
    let mut read = |n: usize, picker: &mut SlotPicker| -> Option<Vec<u8>> {
        if (n as u64).checked_mul(8)? > picker.remaining() {
            return None;
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let mut byte = 0u8;
            for _ in 0..8 {
                let (offset, plane) = layout.locate(picker.next()?, bits);
                byte = (byte << 1) | ((raw[offset] >> plane) & 1);
            }
            out.push(byte ^ whitening.next_u8());
        }
        Some(out)
    };

    let mut frame = read(HEADER_LEN, &mut picker)?;
    let header = Header::parse(&frame)?;
    frame.extend(read(header.rest_len(), &mut picker)?);
    Some(frame)
}

/// Destroy the frame in `img`, if there is one under this key. Returns
/// whether there was.
///
/// The original low bits are gone for good, so "removing" means overwriting:
/// every slot the frame occupied gets a fresh random bit. Random, not zero,
/// because the low bits of a real image look like noise and a run of zeros
/// scattered through them would itself be a mark. Samples the frame never
/// touched are not touched now.
pub fn scrub(img: &mut RgbaImage, key: &StegoKey, bits: u8) -> bool {
    use rand::RngCore;
    let Some(frame) = extract(img, key, bits) else {
        return false;
    };
    let layout = Layout::of(img);
    let mut picker = SlotPicker::new(key, Domain::LsbSlots, layout.slots(bits));
    let mut noise = vec![0u8; frame.len()];
    rand::rngs::OsRng.fill_bytes(&mut noise);
    let raw: &mut [u8] = img;
    for byte in noise {
        for i in 0..8 {
            let Some(slot) = picker.next() else {
                return true;
            };
            let (offset, plane) = layout.locate(slot, bits);
            raw[offset] = (raw[offset] & !(1 << plane)) | (((byte >> i) & 1) << plane);
        }
    }
    true
}

fn check_bits(bits: u8) -> Result<()> {
    if (1..=MAX_BITS).contains(&bits) {
        Ok(())
    } else {
        Err(Error::InvalidOption(format!(
            "bits per sample must be 1 to {MAX_BITS}"
        )))
    }
}
