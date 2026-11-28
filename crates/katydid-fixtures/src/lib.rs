//! Test fixtures shared by the katydid crates.
//!
//! Three kinds of thing, each of which used to be pasted into every crate's
//! tests:
//!
//! - **Generated inputs**: a photo-like image ([`pixels`], [`png`]), bytes
//!   that do not compress ([`noise`]), text that does ([`prose`]), and a
//!   scratch directory with a cover in it ([`workdir`]).
//! - **Checks on an output image** ([`decode_as`], [`max_difference`],
//!   [`mean_difference`]), done with the `image` crate alone. An end-to-end
//!   test that only runs `reveal` on what `hide` produced is asking katydid
//!   to mark its own homework; these open the file the way any other program
//!   would.
//!
//! Nothing here is committed as a file: every image is drawn on demand.

#![forbid(unsafe_code)]

use std::path::Path;

use image::DynamicImage;
pub use image::{ImageFormat, Rgba, RgbaImage};
pub use tempfile::{tempdir, TempDir};

/// Width and height of the cover that [`workdir`] provides.
pub const COVER_SIZE: (u32, u32) = (320, 240);

/// A photo-like test image: smooth gradients with a little noise, fully
/// opaque. The same size always gives the same pixels.
pub fn pixels(width: u32, height: u32) -> RgbaImage {
    let mut img = RgbaImage::new(width, height);
    let mut state = 12345u32;
    for y in 0..height {
        for x in 0..width {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = (state >> 28) as i32 - 8;
            let r = ((x as f32 / width as f32) * 200.0) as i32 + 20 + n;
            let g = ((y as f32 / height as f32) * 200.0) as i32 + 20 + n;
            let b = (((x + y) as f32 * 0.05).sin() * 80.0 + 120.0) as i32 + n;
            let c = |v: i32| v.clamp(0, 255) as u8;
            img.put_pixel(x, y, Rgba([c(r), c(g), c(b), 255]));
        }
    }
    img
}

/// Encode an image in `format` (JPEG drops the alpha channel).
pub fn encode(img: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Vec::new();
    let img = DynamicImage::ImageRgba8(img.clone());
    let img = if format == ImageFormat::Jpeg {
        DynamicImage::ImageRgb8(img.to_rgb8())
    } else {
        img
    };
    img.write_to(&mut std::io::Cursor::new(&mut out), format)
        .expect("encode a fixture image");
    out
}

/// [`pixels`] as PNG bytes: the usual cover.
pub fn png(width: u32, height: u32) -> Vec<u8> {
    encode(&pixels(width, height), ImageFormat::Png)
}

/// `n` bytes that no compressor can shrink (xorshift), so a capacity test
/// measures what it claims to.
pub fn noise(n: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_u32;
    (0..n)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 24) as u8
        })
        .collect()
}

/// 2,120 bytes of repetitive prose: text every compressor shrinks a lot.
pub fn prose() -> String {
    "It was the best of times, it was the worst of times. ".repeat(40)
}

/// A scratch directory holding `cover.png` ([`COVER_SIZE`]). Removed when
/// the returned guard is dropped.
pub fn workdir() -> TempDir {
    let dir = tempdir().expect("a temporary directory");
    std::fs::write(
        dir.path().join("cover.png"),
        png(COVER_SIZE.0, COVER_SIZE.1),
    )
    .expect("write the cover");
    dir
}

/// Open the image at `path` as any other program would, and check it really
/// is a `format` file of `size`. Returns its pixels.
///
/// This looks at the file's own bytes to decide the format, not its name, so
/// a PNG saved as `.webp` fails here.
pub fn decode_as(path: &Path, format: ImageFormat, size: (u32, u32)) -> RgbaImage {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let actual = image::guess_format(&bytes)
        .unwrap_or_else(|e| panic!("{}: not an image ({e})", path.display()));
    assert_eq!(
        actual,
        format,
        "{} is not a {format:?} file",
        path.display()
    );
    let img = image::load_from_memory_with_format(&bytes, format)
        .unwrap_or_else(|e| panic!("{}: does not decode ({e})", path.display()))
        .to_rgba8();
    assert_eq!(
        img.dimensions(),
        size,
        "{} has the wrong dimensions",
        path.display()
    );
    img
}

/// The largest difference between any two corresponding color samples.
/// Alpha is compared too.
pub fn max_difference(a: &RgbaImage, b: &RgbaImage) -> u8 {
    assert_eq!(a.dimensions(), b.dimensions(), "images of different sizes");
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

/// The average difference between corresponding color samples, in levels of
/// 255. A lossy re-encoding of a photo is typically a few levels; a
/// different picture is tens.
pub fn mean_difference(a: &RgbaImage, b: &RgbaImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions(), "images of different sizes");
    let total: u64 = a
        .iter()
        .zip(b.iter())
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    total as f64 / a.len().max(1) as f64
}

/// A JPEG XL file holding exactly `img`, written by a pure-Rust encoder that
/// has nothing to do with katydid or libjxl. The `image` crate does not
/// write JPEG XL, which is why this is not a case of [`encode`].
pub fn jxl(img: &RgbaImage) -> Vec<u8> {
    use zune_core::bit_depth::BitDepth;
    use zune_core::colorspace::ColorSpace;
    use zune_core::options::EncoderOptions;
    let options = EncoderOptions::new(
        img.width() as usize,
        img.height() as usize,
        ColorSpace::RGBA,
        BitDepth::Eight,
    );
    let mut out = Vec::new();
    zune_jpegxl::JxlSimpleEncoder::new(img, options)
        .encode(&mut out)
        .expect("encode a JPEG XL fixture");
    out
}

/// [`decode_as`] for JPEG XL, which the `image` crate does not read: the
/// file must be a JPEG XL (bare or in its container) of `size`, and is
/// decoded by a pure-Rust decoder, not by katydid.
pub fn decode_jxl(path: &Path, size: (u32, u32)) -> RgbaImage {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert!(
        bytes.starts_with(&[0xFF, 0x0A]) || bytes.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n"),
        "{} is not a JPEG XL file",
        path.display()
    );
    let decoder = jxl_oxide::integration::JxlDecoder::new(std::io::Cursor::new(&bytes))
        .unwrap_or_else(|e| panic!("{}: does not decode ({e})", path.display()));
    let img = image::DynamicImage::from_decoder(decoder)
        .unwrap_or_else(|e| panic!("{}: does not decode ({e})", path.display()))
        .to_rgba8();
    assert_eq!(
        img.dimensions(),
        size,
        "{} has the wrong dimensions",
        path.display()
    );
    img
}
