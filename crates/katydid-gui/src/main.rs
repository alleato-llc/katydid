//! `katydid-gui`: the adapter between [`katydid_gui::App`] and iced.
//!
//! Everything interesting is in the library. This file supplies the three
//! things that need a real machine: native file dialogs, a place to remember
//! the appearance and accent, and an executor to run [`Effect`]s on.

// A release build on Windows is a windowed program: no console behind it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

use iced::futures::channel::oneshot;
use iced::{Subscription, Task, Theme};
use katydid_gui::app::Job;
use katydid_gui::{native, shot, view, App, Dialogs, Effect, Message, WindowAction};

struct NativeDialogs;

impl Dialogs for NativeDialogs {
    fn open(&self, title: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title(title).pick_file()
    }

    fn save(&self, title: &str, suggested: &Path) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if let Some(name) = suggested.file_name().and_then(|n| n.to_str()) {
            dialog = dialog.set_file_name(name);
        }
        if let Some(dir) = suggested.parent().filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        dialog.save_file()
    }
}

/// `$XDG_CONFIG_HOME/katydid/theme`, or `~/.config/katydid/theme`.
fn theme_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("katydid").join("theme"))
}

fn appearance(mode: iced::theme::Mode) -> Message {
    Message::SystemAppearance(mode == iced::theme::Mode::Dark)
}

fn boot() -> (App, Task<Message>) {
    let shooting = std::env::var_os("KATYDID_SHOT").is_some();
    // A screenshot run must not read or rewrite the user's saved look.
    let mut app = App::new(
        Box::new(NativeDialogs),
        if shooting { None } else { theme_file() },
    );
    shot::configure(&mut app);
    // Ask once at launch; the subscription below hears later changes.
    (app, iced::system::theme().map(appearance))
}

fn update(app: &mut App, message: Message) -> Task<Message> {
    let effects = app.step(message);
    Task::batch(effects.into_iter().map(|effect| {
        match effect {
            Effect::Job(job) => Task::perform(run(job), |message| message),
            Effect::Copy(text) => iced::clipboard::write(text),
            Effect::Shot(event) => match &mut app.shot {
                Some(shot) => shot::handle(shot, event),
                None => Task::none(),
            },
            // The window has opened: the app is running and this callback is on
            // the main thread, which is what AppKit needs for both.
            Effect::ApplyMaterial(id, dark) => iced::window::run(id, move |window| {
                native::set_dock_icon();
                let applied = native::apply_material(window);
                if applied {
                    native::set_material_appearance(window, dark);
                }
                applied
            })
            .map(Message::Material),
            Effect::MaterialAppearance(id, dark) => iced::window::run(id, move |window| {
                native::set_material_appearance(window, dark)
            })
            .discard(),
            Effect::Window(id, action) => match action {
                WindowAction::Drag => iced::window::drag(id),
                WindowAction::Close => iced::window::close(id),
                WindowAction::Minimize => iced::window::minimize(id, true),
                WindowAction::Zoom => iced::window::toggle_maximize(id),
            },
        }
    }))
}

/// Run a blocking job on its own thread so Argon2 and the encoders never
/// freeze the window.
async fn run(job: Job) -> Message {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(job.run());
    });
    rx.await
        .unwrap_or_else(|_| Message::Hidden(Err("the worker stopped unexpectedly".into())))
}

fn theme(app: &App) -> Theme {
    // Fields and dropdowns take the card's surface and a hairline border,
    // as native macOS forms do; view() paints the window background itself.
    app.palette().surface_theme(app.theme_name())
}

fn subscription(app: &App) -> Subscription<Message> {
    let mut all = vec![
        // Follow the OS between light and dark while the window is open.
        iced::system::theme_changes().map(appearance),
        iced::window::open_events().map(Message::WindowOpened),
        // Files dragged onto the window, anywhere on it.
        iced::event::listen_with(|event, _status, _window| match event {
            iced::Event::Window(iced::window::Event::FileHovered(_)) => Some(Message::FileHovered),
            iced::Event::Window(iced::window::Event::FilesHoveredLeft) => {
                Some(Message::FileHoverEnded)
            }
            iced::Event::Window(iced::window::Event::FileDropped(path)) => {
                Some(Message::FileDropped(path))
            }
            _ => None,
        }),
    ];
    if app.shot.is_some() {
        all.push(shot::subscription());
    }
    Subscription::batch(all)
}

/// iced's own clear colour: nothing when the native material is showing
/// through, the palette's window colour otherwise.
fn style(app: &App, _theme: &Theme) -> iced::theme::Style {
    let palette = app.palette();
    iced::theme::Style {
        background_color: if app.translucent() {
            iced::Color::TRANSPARENT
        } else {
            palette.bg
        },
        text_color: palette.ink,
    }
}

fn main() -> iced::Result {
    let plain = std::env::var_os("KATYDID_SHOT").is_some();
    iced::application(boot, update, view::view)
        .title("katydid")
        .theme(theme)
        .style(style)
        .subscription(subscription)
        // rime's icon glyphs render as tofu without their font.
        .font(rime::icons::FONT_BYTES)
        .window(native::window_settings(
            iced::Size::new(1080.0, 820.0),
            plain,
        ))
        .run()
}
