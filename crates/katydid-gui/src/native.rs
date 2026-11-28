//! The parts of looking native that iced does not reach: the window's own
//! chrome and the material behind its content. macOS only; everywhere else
//! these are no-ops and the window is an ordinary opaque one.
//!
//! On macOS the window is created transparent with a full-size content view
//! and an invisible title bar ([`window_settings`]), so the app draws right
//! up to the top edge with the traffic lights floating over it, as SwiftUI
//! windows do. [`apply_material`] then puts a system visual-effect view
//! behind the content: the frosted "vibrancy" that picks up what is behind
//! the window. The app paints no window background of its own while that is
//! in place (see `view`).

use iced::window;

/// Whether this platform gets the unified title bar, which makes the header
/// responsible for leaving room for the traffic lights and for dragging.
pub const UNIFIED_TITLE_BAR: bool = cfg!(target_os = "macos");

/// Width to keep clear at the header's left for the traffic lights.
pub const TRAFFIC_LIGHTS: f32 = 70.0;

/// The window settings: size everywhere, plus the transparent, full-size
/// content window on macOS. `plain` asks for an ordinary opaque window even
/// there (the screenshot harness reads the framebuffer, where a transparent
/// background is just missing pixels).
pub fn window_settings(size: iced::Size, plain: bool) -> window::Settings {
    #[allow(unused_mut)]
    let mut settings = window::Settings {
        size,
        ..window::Settings::default()
    };
    #[cfg(target_os = "macos")]
    {
        settings.transparent = !plain;
        settings.platform_specific = window::settings::PlatformSpecific {
            title_hidden: true,
            titlebar_transparent: true,
            fullsize_content_view: true,
        };
    }
    let _ = plain;
    settings
}

/// Put the system's window-background material behind the content. Returns
/// whether it is now in place; `false` means "paint an opaque background".
#[cfg(target_os = "macos")]
pub fn apply_material(window: &dyn window::Window) -> bool {
    use window_vibrancy::{apply_vibrancy, NSVisualEffectMaterial, NSVisualEffectState};
    let result = apply_vibrancy(
        window,
        // The material AppKit itself uses for a window's background: it takes
        // the light or dark appearance and a tint of what lies behind.
        NSVisualEffectMaterial::UnderWindowBackground,
        Some(NSVisualEffectState::FollowsWindowActiveState),
        None,
    );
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

/// No material off macOS.
#[cfg(not(target_os = "macos"))]
pub fn apply_material(_window: &dyn window::Window) -> bool {
    false
}
