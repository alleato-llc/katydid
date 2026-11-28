//! `katydid reveal`: find the note, then put it where it belongs.

use std::io::{IsTerminal, Write};
use std::path::Path;

use katydid_core::files;
use katydid_core::NoteKind;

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
        stdout
            .write_all(&found.note.data)
            .map_err(|e| e.to_string())?;
        // Finish the line for a person; leave bytes exact for a pipe.
        if stdout.is_terminal() && !found.note.data.ends_with(b"\n") {
            let _ = stdout.write_all(b"\n");
        }
    }
    output::revealed(&found, saved.as_deref(), args.json);
    Ok(())
}
