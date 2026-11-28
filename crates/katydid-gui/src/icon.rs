//! The app's icon. It is the landing page's `favicon.svg`, embedded as is so
//! the two cannot drift apart, and rasterized when the window opens.
//!
//! It appears in three places: the window icon (title bar and task switcher
//! on Windows and Linux; macOS takes no icon from a window), the Dock on
//! macOS (`native::set_dock_icon`, which needs it as PNG), and beside the
//! name in the window's header.

use std::sync::LazyLock;

use iced::widget::image;
use iced::window;

/// The icon's source, shared with the landing page.
pub const SVG: &[u8] = include_bytes!("../../../web/public/favicon.svg");

/// Side, in pixels, of the raster handed to the window system: large enough
/// for a high-density task switcher, which scales it down.
pub const SIZE: u32 = 256;

/// The icon as straight (not premultiplied) RGBA pixels, `size` on a side.
/// `None` only if the embedded SVG does not parse, which a test rules out.
pub fn rgba(size: u32) -> Option<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_data(SVG, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size)?;
    let scale = size as f32 / tree.size().width().max(tree.size().height());
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // tiny-skia stores premultiplied alpha; window icons want it straight.
    Some(
        pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect(),
    )
}

/// The window icon, or none if it could not be drawn: an app without its
/// icon still works.
pub fn window_icon() -> Option<window::Icon> {
    window::icon::from_rgba(rgba(SIZE)?, SIZE, SIZE).ok()
}

/// The icon as a PNG file, `size` on a side: what AppKit takes for the Dock.
pub fn png(size: u32) -> Option<Vec<u8>> {
    let pixels = rgba(size)?;
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .ok()?
        .write_image_data(&pixels)
        .ok()?;
    Some(out)
}

/// Side of the header's mark, in logical pixels.
pub const MARK: f32 = 24.0;

/// The header's mark, drawn once. Rasterized at three times its size so it
/// stays sharp on a high-density display.
pub fn mark() -> Option<image::Handle> {
    static MARK_HANDLE: LazyLock<Option<image::Handle>> = LazyLock::new(|| {
        let side = (MARK * 3.0) as u32;
        rgba(side).map(|pixels| image::Handle::from_rgba(side, side, pixels))
    });
    MARK_HANDLE.clone()
}
