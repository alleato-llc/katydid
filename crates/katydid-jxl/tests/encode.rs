//! The binding's safe surface. With no libjxl on the machine every call is
//! an error and these tests say so on stderr and check only that.

use katydid_jxl::{encode, status, Fidelity};

fn found() -> bool {
    match status() {
        Ok(version) => {
            assert!(version.starts_with("libjxl 0."), "{version}");
            true
        }
        Err(why) => {
            eprintln!("libjxl was not found, so only the refusals are checked: {why}");
            false
        }
    }
}

/// A gradient with some texture, `channels` bytes per pixel.
fn samples(width: u32, height: u32, channels: u32) -> Vec<u8> {
    (0..width * height * channels)
        .map(|i| (i.wrapping_mul(2654435761) >> 24) as u8 / 4 + (i / channels % width) as u8)
        .collect()
}

#[test]
fn an_image_that_does_not_match_its_stated_size_is_refused_before_the_library_sees_it() {
    let found = found();
    let good = samples(8, 6, 3);
    for (data, w, h, c) in [
        (&good[..], 8, 6, 4), // too few bytes for four channels
        (&good[..], 8, 7, 3), // too few rows
        (&good[..good.len() - 1], 8, 6, 3),
        (&good[..], 0, 6, 3),
        (&good[..], 8, 0, 3),
        (&good[..], 8, 6, 2), // only RGB and RGBA are taken
        (&[][..], 0, 0, 3),
        (&good[..], u32::MAX, u32::MAX, 3), // a size that overflows
    ] {
        let refused = encode(data, w, h, c, Fidelity::Lossless);
        assert!(
            refused.is_err(),
            "{w} x {h} x {c} with {} bytes",
            data.len()
        );
        if found {
            assert_eq!(
                refused.unwrap_err(),
                "the image does not match its stated size"
            );
        }
    }
}

#[test]
fn it_writes_jpeg_xl_codestreams_lossless_and_lossy() {
    if !found() {
        assert!(encode(&samples(8, 6, 3), 8, 6, 3, Fidelity::Lossless).is_err());
        return;
    }
    for channels in [3, 4] {
        let data = samples(64, 48, channels);
        let lossless = encode(&data, 64, 48, channels, Fidelity::Lossless).unwrap();
        let fine = encode(&data, 64, 48, channels, Fidelity::Distance(0.5)).unwrap();
        let coarse = encode(&data, 64, 48, channels, Fidelity::Distance(8.0)).unwrap();
        for file in [&lossless, &fine, &coarse] {
            assert!(file.starts_with(&[0xFF, 0x0A]), "a bare JPEG XL codestream");
        }
        assert!(
            coarse.len() < fine.len(),
            "a larger distance is a smaller file"
        );
        // Deterministic: the same input gives the same bytes.
        assert_eq!(
            encode(&data, 64, 48, channels, Fidelity::Lossless).unwrap(),
            lossless
        );
    }
    // An output larger than the first buffer, so the grow-and-continue
    // path runs: noise does not compress.
    let noise: Vec<u8> = (0..512u32 * 512 * 3)
        .map(|i| (i.wrapping_mul(2654435761) ^ (i >> 7).wrapping_mul(40503)) as u8)
        .collect();
    let big = encode(&noise, 512, 512, 3, Fidelity::Lossless).unwrap();
    assert!(big.len() > 64 * 1024, "{} bytes", big.len());
    // It can be called from several threads at once.
    let handles: Vec<_> = (0..4)
        .map(|_| {
            std::thread::spawn(|| {
                encode(&samples(32, 32, 3), 32, 32, 3, Fidelity::Lossless).unwrap()
            })
        })
        .collect();
    let outputs: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert!(outputs.windows(2).all(|w| w[0] == w[1]));
}
