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
        icon: crate::icon::window_icon(),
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
    // The material view is added as a subview, which AppKit draws over its
    // parent's own layers, and the app's content is one of those layers. So
    // as it comes, the material covers the whole form.
    if result.is_ok() {
        send_material_behind(window);
    }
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

/// Order the material view's layer beneath the layer the app draws into.
///
/// The window's view holds two things side by side: the Metal layer wgpu
/// renders the interface into, and the layer of the visual-effect view just
/// added. Sibling layers are drawn in order of their `zPosition`, so giving
/// the material a negative one puts it behind the interface, where a
/// background belongs.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn send_material_behind(window: &dyn window::Window) {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use raw_window_handle::RawWindowHandle;

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let view: *mut AnyObject = handle.ns_view.as_ptr().cast();
    // SAFETY: `ns_view` is the live NSView of a window that is borrowed for
    // this call, and this runs on the main thread (iced runs window
    // callbacks there, and `apply_vibrancy` above has just checked it).
    // Every message is a standard AppKit or Core Animation one sent to the
    // class that defines it, with the argument and return types it declares;
    // null is checked before a layer is used.
    unsafe {
        let subviews: *mut AnyObject = msg_send![view, subviews];
        let count: usize = msg_send![subviews, count];
        for index in 0..count {
            let subview: *mut AnyObject = msg_send![subviews, objectAtIndex: index];
            let is_material: bool = msg_send![subview, isKindOfClass: class!(NSVisualEffectView)];
            if !is_material {
                continue;
            }
            let _: () = msg_send![subview, setWantsLayer: true];
            let layer: *mut AnyObject = msg_send![subview, layer];
            if !layer.is_null() {
                let _: () = msg_send![layer, setZPosition: -1.0f64];
            }
        }
    }
}

/// Show the app's icon in the Dock. A bare executable has no bundle for the
/// Dock to take an icon from, so it shows a generic one until told
/// otherwise. Call on the main thread once the app is running; anywhere
/// else it does nothing.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn set_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let Some(png) = crate::icon::png(512) else {
        return;
    };
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&png)) else {
        return;
    };
    let app = NSApplication::sharedApplication(main_thread);
    // SAFETY: the binding is unsafe only because AppKit may not accept nil
    // for the icon, and this passes an image that was just created.
    unsafe { app.setApplicationIconImage(Some(&image)) };
}

/// No Dock off macOS.
#[cfg(not(target_os = "macos"))]
pub fn set_dock_icon() {}

/// No material off macOS.
#[cfg(not(target_os = "macos"))]
pub fn apply_material(_window: &dyn window::Window) -> bool {
    false
}
