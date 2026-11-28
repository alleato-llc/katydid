//! Where the password comes from: a flag, a file, the environment, or a
//! prompt, in that order.
//!
//! This is the one interactive part of the command line, and the reason it is
//! its own module: everything else can be reasoned about from arguments
//! alone.

use std::io::IsTerminal;

use zeroize::Zeroizing;

use crate::args::PasswordArgs;

/// What to do when no password was supplied by flag, file or environment.
pub enum Prompt {
    /// Ask twice (hiding: a typo would lock the note away).
    New,
    /// Ask once; empty means "no password".
    Existing,
    /// Do not ask.
    Never,
}

pub fn resolve(args: &PasswordArgs, prompt: Prompt) -> Result<Zeroizing<Vec<u8>>, String> {
    if args.no_password {
        return Ok(Zeroizing::new(Vec::new()));
    }
    if let Some(password) = &args.password {
        return Ok(Zeroizing::new(password.as_bytes().to_vec()));
    }
    if let Some(path) = &args.password_file {
        let content = Zeroizing::new(
            std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?,
        );
        let line = content.lines().next().unwrap_or("");
        return Ok(Zeroizing::new(line.as_bytes().to_vec()));
    }
    // Only a person at a terminal can be asked. In a pipeline, silently
    // proceeding with no password is right for reveal (the note may have
    // none) and is caught by the caller for hide.
    if matches!(prompt, Prompt::Never) || !std::io::stdin().is_terminal() {
        return Ok(Zeroizing::new(Vec::new()));
    }
    let ask = |label: &str| {
        rpassword::prompt_password(label)
            .map(Zeroizing::new)
            .map_err(|e| format!("reading the password: {e}"))
    };
    let first = ask(if matches!(prompt, Prompt::New) {
        "Password: "
    } else {
        "Password (empty for none): "
    })?;
    if matches!(prompt, Prompt::New) && *ask("Again: ")? != *first {
        return Err("the passwords do not match".into());
    }
    Ok(Zeroizing::new(first.as_bytes().to_vec()))
}
