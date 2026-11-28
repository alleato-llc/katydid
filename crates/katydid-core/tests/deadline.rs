//! The decode deadline: a decoder that does not finish is abandoned, and
//! the caller gets an error instead of a hang.

mod common;

use std::time::{Duration, Instant};

use katydid_core::codec::{self, decode_within, parse_deadline};
use katydid_core::{Error, Format};

/// An AVIF whose image data begins with a byte the decoder never gets past:
/// the first byte after `mdat` zeroed. With the `image` crate's AVIF decoder
/// as of 0.25 this spins without end.
fn hanging_avif() -> Vec<u8> {
    let mut file = Format::Avif
        .codec()
        .encode_lossy(&common::pixels(48, 40), 80)
        .unwrap();
    let mdat = file
        .windows(4)
        .position(|w| w == b"mdat")
        .expect("an AVIF has an mdat box");
    file[mdat + 4] = 0;
    file
}

#[test]
fn a_decoder_that_does_not_finish_is_abandoned_at_the_deadline() {
    let file = hanging_avif();
    let limit = Duration::from_millis(300);
    let started = Instant::now();
    let result = decode_within(&file, Some(limit));
    let took = started.elapsed();
    // Whatever a future decoder makes of this file, the call comes back.
    assert!(took < Duration::from_secs(5), "took {took:?}");
    assert!(result.is_err(), "a damaged image did not decode");
    // And if it came back because of the deadline, it says so, and how to
    // change it.
    if took >= limit {
        let message = result.unwrap_err().to_string();
        assert!(message.contains("longer than 0.3 seconds"), "{message}");
        assert!(message.contains("KATYDID_DECODE_TIMEOUT"), "{message}");
    }
}

#[test]
fn the_whole_engine_comes_back_from_a_hanging_image() {
    codec::set_decode_deadline(Some(Duration::from_millis(300)));
    let file = hanging_avif();
    let started = Instant::now();
    assert!(matches!(katydid_core::inspect(&file), Err(Error::Image(_))));
    assert!(katydid_core::reveal(&file, b"pw").is_err());
    assert!(katydid_core::remove(&file, b"pw", 90).is_err());
    let opts = katydid_core::HideOptions { ..common::fast() };
    assert!(katydid_core::hide(&file, &katydid_core::Note::text("x"), b"pw", &opts).is_err());
    assert!(started.elapsed() < Duration::from_secs(20));

    // A good image is unaffected by a deadline it meets.
    let good = common::png(64, 48);
    assert!(katydid_core::inspect(&good).is_ok());
}

#[test]
fn a_deadline_too_short_for_a_good_image_fails_it_and_none_never_does() {
    let big = common::png(1600, 1200);
    // No decoder finishes this in a millionth of a second.
    match decode_within(&big, Some(Duration::from_nanos(1000))) {
        Err(Error::Image(message)) => assert!(message.contains("abandoned"), "{message}"),
        other => panic!("{:?}", other.map(|i| i.dimensions())),
    }
    assert_eq!(
        decode_within(&big, None).unwrap().dimensions(),
        (1600, 1200)
    );
    assert_eq!(
        decode_within(&big, Some(Duration::from_secs(60)))
            .unwrap()
            .dimensions(),
        (1600, 1200)
    );
    // Bytes that are not an image are still an ordinary error, at once.
    assert!(matches!(
        decode_within(b"junk", Some(Duration::from_secs(60))),
        Err(Error::Image(_))
    ));
}

#[test]
fn deadlines_are_written_in_seconds_with_zero_for_none() {
    assert_eq!(parse_deadline("30"), Ok(Some(Duration::from_secs(30))));
    assert_eq!(
        parse_deadline(" 0.5 "),
        Ok(Some(Duration::from_millis(500)))
    );
    assert_eq!(parse_deadline("0"), Ok(None));
    for bad in ["", "soon", "-1", "nan", "inf"] {
        assert!(parse_deadline(bad).is_err(), "{bad:?}");
    }
    assert_eq!(codec::DEFAULT_DECODE_DEADLINE, Duration::from_secs(30));
    assert_eq!(codec::DECODE_DEADLINE_ENV, "KATYDID_DECODE_TIMEOUT");
}
