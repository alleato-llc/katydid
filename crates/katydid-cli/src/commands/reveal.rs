//! `katydid reveal`: find the note, then put it where it belongs.

use std::io::{IsTerminal, Write};
use std::path::Path;

use katydid_core::NoteKind;
use katydid_core::{files, report};

use crate::args::RevealArgs;
use crate::output;
use crate::password::{self, Prompt};

pub fn run(args: RevealArgs) -> Result<(), String> {
    let password = password::resolve(&args.password, Prompt::Existing)?;
    let found = files::reveal_file(&args.image, &password).map_err(|e| e.to_string())?;

    // Where the note goes: an explicit destination wins; otherwise text is
    // printed and a file is saved under its own name. JSON carries text
    // inline, so only a file needs saving there.
    let to_stdout = match (&args.out, &found.note.kind) {
        _ if args.json => false,
        (Some(path), _) => path.as_os_str() == "-",
        (None, NoteKind::Text) => true,
        (None, NoteKind::File { .. }) => false,
    };
    let needs_saving = !to_stdout && (!args.json || found.note.file_name().is_some());
    let saved = if needs_saving {
        let dest = args.out.as_deref();
        Some(
            files::save_note(&found, dest, Path::new("."), args.force)
                .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };

    if to_stdout {
        let mut stdout = std::io::stdout().lock();
        // A pipe gets the bytes exactly. A terminal would obey any escape
        // sequence in them, and the note may come from someone else's image,
        // so a person gets them shown, not run; and the line finished.
        if stdout.is_terminal() {
            let mut shown = report::for_terminal(&found.note.data);
            if !shown.ends_with('\n') {
                shown.push('\n');
            }
            stdout.write_all(shown.as_bytes())
        } else {
            stdout.write_all(&found.note.data)
        }
        .map_err(|e| e.to_string())?;
    }
    output::revealed(&found, saved.as_deref(), args.json);
    Ok(())
}
