//! `katydid hide`: arguments to a [`HideForm`], then the shared service.

use std::io::{IsTerminal, Read};

use katydid_core::files::{self, HideForm, NoteSource};
use katydid_core::{Format, HideOptions, Mode};

use crate::args::HideArgs;
use crate::output;
use crate::password::{self, Prompt};

pub fn run(args: HideArgs) -> Result<(), String> {
    let format = format(&args)?;
    // With no --mode, each format gets the mode it is best at.
    let mode = args.mode.unwrap_or(if format.codec().has_lossless() {
        Mode::Lsb
    } else {
        Mode::Robust
    });

    let mut kdf = args.kdf;
    if let Some(mib) = args.kdf_memory {
        kdf.memory_kib = mib.checked_mul(1024).ok_or("--kdf-memory is too large")?;
    }
    if let Some(time) = args.kdf_time {
        kdf.time = time;
    }

    let form = HideForm {
        cover: args.cover.to_string_lossy().into_owned(),
        output: args
            .out
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        note: note(&args)?,
        // Ask only when the cipher needs one; without a cipher a password is
        // optional (it still decides where the note is placed), so take one
        // if it was supplied but never prompt.
        password: password::resolve(
            &args.password,
            if args.cipher.needs_password() {
                Prompt::New
            } else {
                Prompt::Never
            },
        )?,
        options: HideOptions {
            format,
            mode,
            cipher: args.cipher,
            kdf,
            compression: args.compress,
            media_type: args.media_type,
            lsb_bits: args.bits,
            quality: args.quality,
            strength: args.strength,
        },
        overwrite: args.force,
    };
    // Validation, the default output path and the overwrite rules are the
    // shared layer's, the same for every frontend.
    let request = form.plan().map_err(|e| e.to_string())?;
    let report = files::hide_file(&request).map_err(|e| e.to_string())?;
    output::hidden(&report, &request.output, &request.options, args.json);
    Ok(())
}

/// The output format: `--format`, or what `--out`'s extension says, or the
/// cover's own.
/// This is the one piece of argument logic that is the command line's own:
/// a flag and a file name can disagree, where a form has a single control.
fn format(args: &HideArgs) -> Result<Format, String> {
    let from_out = args.out.as_deref().and_then(Format::from_path);
    if let (Some(out), None) = (&args.out, from_out) {
        let known: Vec<String> = Format::ALL
            .iter()
            .map(|f| format!(".{}", f.codec().extensions()[0]))
            .collect();
        return Err(format!(
            "{}: the output must end in one of {}",
            out.display(),
            known.join(", ")
        ));
    }
    match (args.format, from_out) {
        (Some(explicit), Some(extension)) if explicit != extension => Err(format!(
            "--format {} disagrees with the output's .{} extension",
            explicit.id(),
            extension.id()
        )),
        (Some(format), _) | (None, Some(format)) => Ok(format),
        // Neither given: what goes in is what comes out.
        (None, None) => Ok(katydid_core::files::format_for_cover(&args.cover)),
    }
}

/// The note: `--text`, `--file`, or whatever arrives on stdin.
fn note(args: &HideArgs) -> Result<NoteSource, String> {
    match (&args.text, &args.file) {
        (Some(text), _) => Ok(NoteSource::Text(text.clone())),
        (None, Some(path)) => Ok(NoteSource::File(path.clone())),
        (None, None) => {
            if std::io::stdin().is_terminal() {
                eprintln!("Type the note, then Ctrl-D:");
            }
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|e| format!("reading the note from stdin: {e}"))?;
            Ok(NoteSource::Text(text))
        }
    }
}
