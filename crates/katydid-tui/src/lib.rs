//! The katydid terminal UI: the same hide / reveal / inspect as the CLI, as
//! forms you tab through.
//!
//! [`App`] is the whole interface as plain state: keys go in through
//! [`App::handle_key`], a frame comes out through [`ui::render`]. Nothing in
//! it touches the terminal, which is what lets the tests drive it end to end
//! against an in-memory backend. [`run`] is the thin loop that connects it to
//! a real terminal.

#![forbid(unsafe_code)]

pub mod app;
pub mod ui;

use std::io;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event, KeyEventKind};

pub use app::{App, Tab};

/// Take over the terminal and run the UI until the user quits.
pub fn run() -> io::Result<()> {
    let mut terminal = ratatui::init();
    let mut app = App::new();
    let result = loop {
        if let Err(e) = terminal.draw(|frame| ui::render(&app, frame)) {
            break Err(e);
        }
        // A short poll keeps the spinner moving and picks up finished work.
        match event::poll(Duration::from_millis(100)) {
            Ok(true) => match event::read() {
                Ok(Event::Key(key)) if key.kind != KeyEventKind::Release => app.handle_key(key),
                Ok(_) => {}
                Err(e) => break Err(e),
            },
            Ok(false) => {}
            Err(e) => break Err(e),
        }
        app.tick();
        if app.should_quit() {
            break Ok(());
        }
    };
    ratatui::restore();
    result
}
