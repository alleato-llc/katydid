//! Shared fixtures: synthetic covers and fast options.
#![allow(dead_code)]

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use katydid_core::{HideOptions, KdfCost};

/// A photo-like test image: smooth gradients plus a little noise.
pub fn pixels(w: u32, h: u32) -> RgbaImage {
    let mut img = RgbaImage::new(w, h);
    let mut s = 12345u32;
    for y in 0..h {
        for x in 0..w {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = (s >> 28) as i32 - 8;
            let r = ((x as f32 / w as f32) * 200.0) as i32 + 20 + n;
            let g = ((y as f32 / h as f32) * 200.0) as i32 + 20 + n;
            let b = (((x + y) as f32 * 0.05).sin() * 80.0 + 120.0) as i32 + n;
            let c = |v: i32| v.clamp(0, 255) as u8;
            img.put_pixel(x, y, Rgba([c(r), c(g), c(b), 255]));
        }
    }
    img
}

pub fn encode(img: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Vec::new();
    let img = DynamicImage::ImageRgba8(img.clone());
    let img = if format == ImageFormat::Jpeg {
        DynamicImage::ImageRgb8(img.to_rgb8())
    } else {
        img
    };
    img.write_to(&mut std::io::Cursor::new(&mut out), format)
        .unwrap();
    out
}

/// A PNG cover.
pub fn png(w: u32, h: u32) -> Vec<u8> {
    encode(&pixels(w, h), ImageFormat::Png)
}

/// Options with the cheapest KDF, so the suite stays fast.
pub fn fast() -> HideOptions {
    HideOptions {
        kdf: KdfCost::LIGHT,
        ..HideOptions::default()
    }
}
