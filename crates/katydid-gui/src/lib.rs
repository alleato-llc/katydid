//! The katydid window: hide and reveal notes with a live preview of the image
//! and of how much of it the note will use.
//!
//! Built on iced through `rime`, the house component kit. The split that
//! matters is in [`app`]: [`App::step`](app::App::step) is the entire
//! behaviour as a pure state transition that *returns* the work to do
//! ([`Effect`](app::Effect)) instead of doing it, so the tests can run a
//! whole hide-and-reveal session synchronously with no window, no executor
//! and no file dialog. `main.rs` is the adapter that turns effects into iced
//! tasks.

// Denied, not forbidden: `native::send_material_behind` and
// `native::set_dock_icon` are the two places it is allowed, and say why.
#![deny(unsafe_code)]

pub mod app;
pub mod icon;
pub mod native;
pub mod shot;
pub mod view;

pub use app::{App, Dialogs, Effect, Message, Tab};
