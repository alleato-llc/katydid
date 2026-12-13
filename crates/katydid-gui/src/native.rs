//! The parts of looking native that iced does not reach, from rime's
//! `native` feature: the window's own chrome and the material behind its
//! content on macOS (no-ops elsewhere). rime holds the AppKit calls; this
//! adds katydid's icon and its log line.
//!
//! On macOS the window is created transparent with a full-size content view
//! and an invisible title bar: the app draws its own title bar, rime's
//! `title_bar`, right at the top edge, with the system's own buttons left
//! floating over its left end. [`apply_material`] then puts a system
//! visual-effect view behind the content, which [`set_material_appearance`]
//! makes light or dark to match a chosen appearance. While that is in place
//! the app paints its window colour partly see-through over it (rime's
//! `Palette::window_tint`, see `view`).

use iced::window;

pub use rime::native::set_material_appearance;

/// Whether the window draws its own title bar: where the system's is hidden,
/// which is macOS. Elsewhere the system's decorations stay.
pub const TITLE_BAR: bool = cfg!(target_os = "macos");

/// The window settings: size and icon everywhere, plus the transparent,
/// full-size content window on macOS. `plain` asks for an ordinary opaque
/// window even there (the screenshot harness reads the framebuffer, where a
/// transparent background is just missing pixels).
pub fn window_settings(size: iced::Size, plain: bool) -> window::Settings {
    rime::native::window_settings(size, crate::icon::window_icon(), plain)
}

/// Put the system's window-background material behind the content. Returns
/// whether it is now in place; `false` means "paint an opaque background".
pub fn apply_material(window: &dyn window::Window) -> bool {
    let result = rime::native::apply_material(window);
    // `KATYDID_NATIVE_LOG=1` reports the outcome: the material is composited
    // by the OS, outside anything the app itself can capture or test.
    if std::env::var_os("KATYDID_NATIVE_LOG").is_some() {
        match &result {
            Ok(()) => eprintln!("katydid-gui: window material applied"),
            Err(e) => eprintln!("katydid-gui: window material unavailable: {e}"),
        }
    }
    result.is_ok()
}

/// Show the app's icon in the Dock (macOS; nothing elsewhere). Call on the
/// main thread once the app is running.
pub fn set_dock_icon() {
    if let Some(png) = crate::icon::png(512) {
        rime::native::set_dock_icon(&png);
    }
}
