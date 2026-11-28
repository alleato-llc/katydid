//! The app icon: the landing page's SVG, drawn for the window.

use katydid_gui::icon;

#[test]
fn the_icon_is_drawn_from_the_landing_pages_svg() {
    let size = 64;
    let pixels = icon::rgba(size).expect("the embedded SVG parses and draws");
    assert_eq!(pixels.len(), (size * size * 4) as usize);
    let at = |x: u32, y: u32| {
        let i = ((y * size + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    // Rounded corners are clear; above the grass is a dark night sky.
    assert_eq!(at(0, 0)[3], 0, "corner");
    let sky = at(32, 2);
    assert!(
        sky[3] == 0xff && sky[..3].iter().all(|&c| c < 0x40),
        "sky {sky:?}"
    );
    // The twig, in the green the leaves and the katydid share.
    assert_eq!(at(36, 52), [0x7c, 0xbf, 0x5a, 0xff], "twig");
    assert!(icon::window_icon().is_some());
}

#[test]
fn the_landing_pages_png_icon_is_in_step_with_the_svg() {
    let committed = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../web/public/apple-touch-icon.png"
    ))
    .expect("web/public/apple-touch-icon.png exists");
    assert!(
        committed == icon::png(180).unwrap(),
        "the SVG changed: run scripts/icon.sh and commit the PNG"
    );
}
