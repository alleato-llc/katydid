//! Review-screenshot harness: a permanent, env-gated dev affordance (the same
//! pattern as rime's demo and dorado's GUI).
//!
//! iced can read its own window back from the GPU (`window::screenshot`),
//! which needs no display-recording permission and works unattended. This
//! wires that up so the window can be reviewed as a PNG. It is inert unless
//! `KATYDID_SHOT` is set.
//!
//! - `KATYDID_SHOT=<path>`: capture the window to `<path>` (a PNG) and exit.
//! - `KATYDID_SHOT_TAB=hide|reveal|remove`: which screen.
//! - `KATYDID_SHOT_LOOK=System|Light|Dark`: the appearance setting
//!   (`System`, the default, follows `KATYDID_SHOT_APPEARANCE`).
//! - `KATYDID_SHOT_ACCENT=<name>`: the accent colour, as the picker names it
//!   (`Blue`, the default, `Royal purple`, `Teal`, ...).
//! - `KATYDID_SHOT_APPEARANCE=light|dark`: what the System appearance should
//!   see, instead of asking the OS, so a capture does not depend on the
//!   machine.
//! - `KATYDID_SHOT_COVER=<path>`: load a cover on the Hide screen.
//! - `KATYDID_SHOT_TEXT=<text>`: the note text.
//! - `KATYDID_SHOT_FORMAT=webp|avif`, `KATYDID_SHOT_MODE=lsb|robust|meta`,
//!   `KATYDID_SHOT_CIPHER=<cipher id>` (`none` shows the form without its
//!   password field).
//! - `KATYDID_SHOT_IMAGE=<path>`: load an image on the Reveal screen and, with
//!   `KATYDID_SHOT_PASSWORD=<text>`, reveal it.
//!
//! One known blind spot: text typed into the multi-line note editor is missing
//! from these captures, though it draws correctly on screen. iced's renderer
//! holds the editor's buffer by weak reference, and the reference is stale by
//! the time the readback runs. The headless snapshot in `tests/gui.rs` draws
//! directly and does show it.
//!
//! Seeding goes through [`App::step`] and runs each job inline, so a
//! screenshot shows real loaded and computed state, not hand-assigned fields.

use iced::widget::text_editor;
use iced::{window, Task};
use katydid_core::{Format, Mode};

use crate::app::{App, Effect, Message, Tab};
use crate::look;

/// Frames to let pass before capturing, so fonts and the image settle.
const SETTLE_FRAMES: u32 = 12;

/// Capture state; present on [`App`] only in screenshot mode.
pub struct Shot {
    path: String,
    window: Option<window::Id>,
    frames: u32,
    requested: bool,
}

/// Harness lifecycle events, carried in [`Message::Shot`].
#[derive(Debug, Clone)]
pub enum Event {
    WindowOpened(window::Id),
    Frame,
    Captured(window::Screenshot),
}

/// Seed `app` from the environment and arm the capture. Does nothing unless
/// `KATYDID_SHOT` is set.
pub fn configure(app: &mut App) {
    let Ok(path) = std::env::var("KATYDID_SHOT") else {
        return;
    };
    let var = |name: &str| std::env::var(name).ok();

    if let Some(appearance) = var("KATYDID_SHOT_LOOK").and_then(|n| look::appearance_named(&n)) {
        app.appearance = appearance;
    }
    if let Some(accent) = var("KATYDID_SHOT_ACCENT").and_then(|n| look::accent_named(&n)) {
        app.accent = accent;
    }
    if let Some(appearance) = var("KATYDID_SHOT_APPEARANCE") {
        app.system_dark = appearance == "dark";
        app.appearance_pinned = true;
    }
    if let Some(format) = var("KATYDID_SHOT_FORMAT").and_then(|f| Format::parse(&f)) {
        settle(app, Message::Format(format));
    }
    if let Some(mode) = var("KATYDID_SHOT_MODE").and_then(|m| Mode::parse(&m)) {
        settle(app, Message::Mode(mode));
    }
    if let Some(cipher) = var("KATYDID_SHOT_CIPHER").and_then(|c| katydid_core::Cipher::parse(&c)) {
        settle(app, Message::Cipher(cipher));
    }
    if let Some(note) = var("KATYDID_SHOT_TEXT") {
        app.note_text
            .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                std::sync::Arc::new(note),
            )));
    }
    if let Some(cover) = var("KATYDID_SHOT_COVER") {
        settle(app, Message::Cover(cover));
    }
    if let Some(image) = var("KATYDID_SHOT_IMAGE") {
        settle(app, Message::Image(image));
        if let Some(password) = var("KATYDID_SHOT_PASSWORD") {
            app.reveal_password.push_str(&password);
        }
        settle(app, Message::Reveal);
    }
    match var("KATYDID_SHOT_TAB").as_deref() {
        Some("reveal") => app.tab = Tab::Reveal,
        Some("remove") => {
            if let Some(image) = var("KATYDID_SHOT_IMAGE") {
                settle(app, Message::RemoveImage(image));
            }
            app.tab = Tab::Remove;
        }
        _ => {}
    }
    app.shot = Some(Shot {
        path,
        window: None,
        frames: 0,
        requested: false,
    });
}

/// Apply a message and run whatever jobs it starts, to completion, inline.
fn settle(app: &mut App, message: Message) {
    let mut queue = vec![message];
    while let Some(message) = queue.pop() {
        for effect in app.step(message) {
            if let Effect::Job(job) = effect {
                queue.push(job.run());
            }
        }
    }
}

/// Advance the capture.
pub fn handle(shot: &mut Shot, event: Event) -> Task<Message> {
    match event {
        Event::WindowOpened(id) => shot.window = Some(id),
        Event::Frame => {
            shot.frames += 1;
            if shot.frames >= SETTLE_FRAMES && !shot.requested {
                if let Some(id) = shot.window {
                    shot.requested = true;
                    return window::screenshot(id).map(|s| Message::Shot(Event::Captured(s)));
                }
            }
        }
        Event::Captured(screenshot) => {
            if let Err(e) = save_png(&shot.path, &screenshot) {
                eprintln!("katydid-gui: could not write {}: {e}", shot.path);
            }
            return iced::exit();
        }
    }
    Task::none()
}

/// The events the harness needs while armed.
pub fn subscription() -> iced::Subscription<Message> {
    iced::Subscription::batch([
        window::open_events().map(|id| Message::Shot(Event::WindowOpened(id))),
        window::frames().map(|_| Message::Shot(Event::Frame)),
    ])
}

fn save_png(path: &str, screenshot: &window::Screenshot) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, screenshot.size.width, screenshot.size.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&screenshot.rgba)?;
    Ok(())
}
