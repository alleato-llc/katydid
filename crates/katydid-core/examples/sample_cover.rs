//! Draws a sample cover image: a dusk sky, a low sun and three ridgelines.
//!
//! ```sh
//! cargo run -p katydid-core --example sample_cover -- target/sample/dusk.png
//! cargo run -p katydid-core --example sample_cover -- big.png 3000 2000
//! ```
//!
//! For trying katydid out and for the README screenshots, which must not show
//! someone else's photograph. The picture is generated, never committed: the
//! same arguments always give the same pixels, so it can be rebuilt anywhere.
//!
//! It is deliberately photo-like rather than flat. Smooth gradients, a soft
//! edge on the sun and a little grain give the lossy codecs something
//! realistic to work on, and give the eye somewhere to look for artifacts.

use std::path::PathBuf;
use std::process::ExitCode;

use image::{Rgb, RgbImage};

const DEFAULT_SIZE: (u32, u32) = (1200, 900);

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(out) = args.next().map(PathBuf::from) else {
        eprintln!("usage: sample_cover <out.png> [width height]");
        return ExitCode::FAILURE;
    };
    let size = match (args.next(), args.next()) {
        (None, _) => Some(DEFAULT_SIZE),
        (Some(w), Some(h)) => w.parse().ok().zip(h.parse().ok()),
        (Some(_), None) => None,
    };
    let Some((width, height)) = size.filter(|&(w, h)| w >= 16 && h >= 16) else {
        eprintln!("sample_cover: width and height must both be numbers of at least 16");
        return ExitCode::FAILURE;
    };

    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!("sample_cover: {}: {e}", dir.display());
            return ExitCode::FAILURE;
        }
    }
    match draw(width, height).save(&out) {
        Ok(()) => {
            println!("{}  {width} x {height}", out.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("sample_cover: {}: {e}", out.display());
            ExitCode::FAILURE
        }
    }
}

/// The picture, in coordinates relative to its size so any size frames the
/// same scene.
fn draw(width: u32, height: u32) -> RgbImage {
    let (w, h) = (f64::from(width), f64::from(height));
    // Sun: centre and radius.
    let (sun_x, sun_y, sun_r) = (0.75 * w, 0.565 * h, 0.089 * h);
    // Ridgelines, far to near: baseline, wave height, wavelength, color.
    let ridges = [
        (0.71, 0.067, 0.117, [70.0, 80.0, 110.0]),
        (0.80, 0.050, 0.096, [48.0, 58.0, 84.0]),
        (0.89, 0.033, 0.075, [28.0, 36.0, 56.0]),
    ];
    let mut noise = 0x9E37_79B9_u32;

    RgbImage::from_fn(width, height, |x, y| {
        let (fx, fy) = (f64::from(x), f64::from(y));
        let t = fy / h;

        // Sky: deep blue overhead warming to amber at the horizon.
        let mut color = [
            28.0 + 222.0 * t.powf(1.6),
            40.0 + 130.0 * t.powf(1.3),
            90.0 + 30.0 * t,
        ];

        // Sun, with a two-pixel soft edge so it is not a hard aliased disc.
        let distance = ((fx - sun_x).powi(2) + (fy - sun_y).powi(2)).sqrt();
        let sun = ((sun_r - distance) / 2.0 + 0.5).clamp(0.0, 1.0);
        color = blend(color, [255.0, 226.0, 170.0], sun);

        // Each ridge is two sine waves summed, drawn over everything behind.
        for (i, (base, amp, wavelength, ridge)) in ridges.into_iter().enumerate() {
            let phase = i as f64 * 1.7;
            let crest = base * h
                + amp * h * (fx / (wavelength * w) + phase).sin()
                + amp * h * 0.5 * (fx / (0.039 * w) + i as f64).sin();
            color = blend(color, ridge, (fy - crest + 0.5).clamp(0.0, 1.0));
        }

        // A little grain (xorshift, so it is the same on every run).
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        let grain = f64::from(noise >> 29) - 3.5;
        Rgb(color.map(|c| (c + grain).round().clamp(0.0, 255.0) as u8))
    })
}

fn blend(under: [f64; 3], over: [f64; 3], amount: f64) -> [f64; 3] {
    std::array::from_fn(|i| under[i] + (over[i] - under[i]) * amount)
}
