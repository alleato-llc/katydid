//! The app's icon. It is the landing page's `favicon.svg`, embedded as is so
//! the two cannot drift apart, and rasterized when the window opens.
//!
//! rime's `app-icon` feature draws it. It appears in three places: the window icon (title bar and task switcher
//! on Windows and Linux; macOS takes no icon from a window), the Dock on
//! macOS (`native::set_dock_icon`, which needs it as PNG), and at the far
//! right of the window's own title bar.

use std::sync::LazyLock;

use iced::widget::image;
use iced::window;

/// The icon's source, shared with the landing page.
pub const SVG: &[u8] = include_bytes!("../../../web/public/favicon.svg");

/// The icon as straight (not premultiplied) RGBA pixels, `size` on a side.
/// `None` only if the embedded SVG does not parse, which a test rules out.
pub fn rgba(size: u32) -> Option<Vec<u8>> {
    rime::app_icon::rgba(SVG, size)
}

/// The window icon, or none if it could not be drawn: an app without its
/// icon still works.
pub fn window_icon() -> Option<window::Icon> {
    rime::app_icon::window_icon(SVG)
}

/// The icon as a PNG file, `size` on a side: what AppKit takes for the Dock.
pub fn png(size: u32) -> Option<Vec<u8>> {
    rime::app_icon::png(SVG, size)
}

/// The title bar's icon, drawn once and kept (every new handle is a new
/// upload).
pub fn mark() -> Option<image::Handle> {
    static MARK_HANDLE: LazyLock<Option<image::Handle>> =
        LazyLock::new(|| rime::app_icon::handle(SVG, rime::widgets::title_bar::ICON));
    MARK_HANDLE.clone()
}
