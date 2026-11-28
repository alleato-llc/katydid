//! `katydid`: hide notes in WebP, AVIF, PNG, JPEG and TIFF images, and read them back.
//!
//! A thin shell, in layers that each do one thing:
//!
//! ```text
//! args      the grammar: subcommands, flags, value parsers        (clap)
//! main      parse, then route the subcommand to its handler
//! commands  one module per subcommand: turn its arguments into a
//!           request, call the engine's file-level service, hand
//!           the result to output
//! output    render a result, for a person (stderr) or as JSON (stdout)
//! password  where the password comes from
//! ```
//!
//! Below that is `katydid-core`: `files` (the service: validation, the
//! overwrite rules), the engine, and `storage` (the sink that writes the
//! image, atomically). Nothing in this crate touches an image or decides
//! what a valid request is.
//!
//! Results go to stdout and everything else (status, prompts, errors) to
//! stderr, so `katydid reveal img.webp > note.txt` and `--json | jq` both
//! behave.

use std::process::ExitCode;

use clap::Parser;

mod args;
mod commands;
mod json;
mod output;
mod password;

fn main() -> ExitCode {
    let cli = args::Cli::parse();
    // The flag outranks the environment variable, which the engine reads
    // for itself.
    if let Some(args::Deadline(deadline)) = cli.decode_timeout {
        katydid_core::codec::set_decode_deadline(deadline);
    }
    match commands::run(cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("katydid: {message}");
            ExitCode::FAILURE
        }
    }
}
