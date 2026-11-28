//! The router and the handlers: one module per subcommand.
//!
//! A handler's whole job is to turn parsed arguments into a request for the
//! engine's file-level service, run it, and pass what comes back to
//! `output`. Errors are returned as the sentence to print.

use crate::args::Command;

mod hide;
mod inspect;
mod list;
mod remove;
mod reveal;

/// Route a parsed subcommand to its handler.
pub fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Hide(args) => hide::run(args),
        Command::Reveal(args) => reveal::run(args),
        Command::Remove(args) => remove::run(args),
        Command::Inspect(args) => inspect::run(args),
        Command::List => {
            list::run();
            Ok(())
        }
        Command::Tui => katydid_tui::run().map_err(|e| e.to_string()),
    }
}
