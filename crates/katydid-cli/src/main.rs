//! `katydid`: hide notes in WebP and AVIF images, and read them back.
//!
//! A thin shell over `katydid-core`: parse arguments, resolve the password,
//! call the engine, print. Results go to stdout, everything else (status,
//! prompts, errors) to stderr, so `katydid reveal img.webp > note.txt` and
//! `--json | jq` both behave.

use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use katydid_core::files::{self, HideRequest, NoteSource};
use katydid_core::{Cipher, Compression, Format, HideOptions, KdfCost, Mode, NoteKind};
use zeroize::Zeroizing;

mod json;

#[derive(Parser)]
#[command(
    name = "katydid",
    version,
    about = "Hide notes in WebP and AVIF images, and read them back.",
    after_help = "Examples:\n  katydid hide photo.png -t \"meet at noon\"            # -> photo.webp, AES-256-GCM, prompts for a password\n  katydid hide photo.jpg -f plans.pdf -o out.avif    # lossy AVIF that still carries the file\n  katydid reveal photo.webp\n  katydid inspect photo.png                          # how much fits\n  katydid tui                                        # the same, interactively"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Hide a note (text or a file) in an image.
    Hide(HideArgs),
    /// Find and print (or save) the note hidden in an image.
    Reveal(RevealArgs),
    /// Show an image's size and how much each mode can hold.
    Inspect(InspectArgs),
    /// List the formats, modes and ciphers.
    List,
    /// Open the interactive terminal UI.
    Tui,
}

#[derive(Args)]
struct PasswordArgs {
    /// Password. Visible to other users in the process list; prefer the
    /// prompt, KATYDID_PASSWORD, or --password-file.
    #[arg(short, long, env = "KATYDID_PASSWORD", hide_env_values = true)]
    password: Option<String>,
    /// Read the password from the first line of this file.
    #[arg(long, value_name = "PATH", conflicts_with = "password")]
    password_file: Option<PathBuf>,
    /// Use no password (and do not prompt).
    #[arg(long, conflicts_with_all = ["password", "password_file"])]
    no_password: bool,
}

#[derive(Args)]
struct HideArgs {
    /// Cover image: WebP, AVIF, PNG or JPEG.
    cover: PathBuf,
    /// Output image. Default: the cover's name with the format's extension.
    #[arg(short, long, value_name = "PATH")]
    out: Option<PathBuf>,
    /// Note text. Without --text or --file the note is read from stdin.
    #[arg(short, long, conflicts_with = "file")]
    text: Option<String>,
    /// Hide this file (its name is kept so reveal can restore it).
    #[arg(short, long, value_name = "PATH")]
    file: Option<PathBuf>,
    /// Output format [default: from --out's extension, else webp].
    #[arg(long, value_parser = parse_format, value_name = "webp|avif")]
    format: Option<Format>,
    /// How to embed: lsb (lossless pixels), robust (survives lossy encoding),
    /// meta (container chunk, pixels untouched) [default: lsb for webp, robust for avif].
    #[arg(short, long, value_parser = parse_mode, value_name = "lsb|robust|meta")]
    mode: Option<Mode>,
    /// Encryption: none, aes-256-gcm, xchacha20-poly1305, chacha20-poly1305
    /// (foxtrot), threefish-256, threefish-512, threefish-1024 (dorado).
    #[arg(short, long, value_parser = parse_cipher, default_value = "aes-256-gcm")]
    cipher: Cipher,
    /// Argon2id cost for the encryption key: light, standard or strong.
    #[arg(long, value_parser = parse_kdf, default_value = "standard", value_name = "COST")]
    kdf: KdfCost,
    /// Argon2id memory in MiB (overrides the --kdf preset's).
    #[arg(long, value_name = "MIB")]
    kdf_memory: Option<u32>,
    /// Argon2id passes (overrides the --kdf preset's).
    #[arg(long, value_name = "N")]
    kdf_time: Option<u32>,
    /// Compress the note before encrypting it: auto (try all, keep the
    /// smallest), none, deflate, zstd or brotli.
    #[arg(long, value_parser = parse_compression, default_value = "auto", value_name = "ALGORITHM")]
    compress: Compression,
    /// lsb: low bits used per color sample.
    #[arg(long, default_value_t = 1, value_name = "1|2")]
    bits: u8,
    /// Lossy quality, 1-100. robust raises it if the note would not survive.
    #[arg(short, long, default_value_t = katydid_core::DEFAULT_QUALITY)]
    quality: u8,
    /// robust: starting strength, 1 (most capacity) to 3 (most robust).
    #[arg(long, default_value_t = 1, value_name = "1-3")]
    strength: u8,
    /// Overwrite the output if it exists.
    #[arg(long)]
    force: bool,
    /// Print the result as JSON.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    password: PasswordArgs,
}

#[derive(Args)]
struct RevealArgs {
    /// Image to read.
    image: PathBuf,
    /// Write the note here ("-" for stdout). Default: text notes print to
    /// stdout; file notes are saved under their own name in the current
    /// directory.
    #[arg(short, long, value_name = "PATH")]
    out: Option<PathBuf>,
    /// Overwrite the destination if it exists.
    #[arg(long)]
    force: bool,
    /// Print the result (and a text note's content) as JSON.
    #[arg(long, conflicts_with = "out")]
    json: bool,
    #[command(flatten)]
    password: PasswordArgs,
}

#[derive(Args)]
struct InspectArgs {
    /// Image to examine.
    image: PathBuf,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
}

fn parse_format(s: &str) -> Result<Format, String> {
    Format::parse(s).ok_or_else(|| "expected webp or avif".to_string())
}

fn parse_mode(s: &str) -> Result<Mode, String> {
    Mode::parse(s).ok_or_else(|| "expected lsb, robust or meta".to_string())
}

fn parse_cipher(s: &str) -> Result<Cipher, String> {
    Cipher::parse(s).ok_or_else(|| {
        let ids: Vec<&str> = Cipher::ALL.iter().map(|c| c.id()).collect();
        format!("expected one of: {}", ids.join(", "))
    })
}

fn parse_compression(s: &str) -> Result<Compression, String> {
    Compression::parse(s).ok_or_else(|| {
        let ids: Vec<&str> = Compression::ALL.iter().map(|c| c.id()).collect();
        format!("expected one of: {}", ids.join(", "))
    })
}

fn parse_kdf(s: &str) -> Result<KdfCost, String> {
    KdfCost::preset(s).ok_or_else(|| "expected light, standard or strong".to_string())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Hide(args) => hide(args),
        Command::Reveal(args) => reveal(args),
        Command::Inspect(args) => inspect(args),
        Command::List => {
            list();
            Ok(())
        }
        Command::Tui => katydid_tui::run().map_err(|e| e.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("katydid: {message}");
            ExitCode::FAILURE
        }
    }
}

fn hide(args: HideArgs) -> Result<(), String> {
    let from_out = args.out.as_deref().and_then(Format::from_path);
    let format = match (args.format, from_out) {
        (Some(explicit), Some(ext)) if explicit != ext => {
            return Err(format!(
                "--format {} disagrees with the output's .{} extension",
                explicit.id(),
                ext.id()
            ))
        }
        (Some(f), _) | (None, Some(f)) => f,
        (None, None) => Format::default(),
    };
    if let Some(out) = &args.out {
        if from_out.is_none() {
            return Err(format!(
                "{}: the output must end in .webp or .avif",
                out.display()
            ));
        }
    }
    let mode = args.mode.unwrap_or(if format.codec().has_lossless() {
        Mode::Lsb
    } else {
        Mode::Robust
    });
    katydid_core::check_supported(format, mode)?;

    let mut kdf = args.kdf;
    if let Some(mib) = args.kdf_memory {
        kdf.memory_kib = mib.checked_mul(1024).ok_or("--kdf-memory is too large")?;
    }
    if let Some(time) = args.kdf_time {
        kdf.time = time;
    }

    let note = match (args.text, args.file) {
        (Some(text), _) => NoteSource::Text(text),
        (None, Some(path)) => NoteSource::File(path),
        (None, None) => {
            if std::io::stdin().is_terminal() {
                eprintln!("Type the note, then Ctrl-D:");
            }
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|e| format!("reading the note from stdin: {e}"))?;
            NoteSource::Text(text)
        }
    };

    let password = if args.cipher.needs_password() {
        let password = resolve_password(&args.password, Prompt::New)?;
        if password.is_empty() {
            return Err(format!(
                "{} needs a password (or use --cipher none)",
                args.cipher.id()
            ));
        }
        password
    } else {
        // Optional here: it still decides where the note is placed.
        resolve_password(&args.password, Prompt::Never)?
    };

    let request = HideRequest {
        output: args
            .out
            .unwrap_or_else(|| files::default_output(&args.cover, format)),
        cover: args.cover,
        note,
        password,
        options: HideOptions {
            format,
            mode,
            cipher: args.cipher,
            kdf,
            compression: args.compress,
            lsb_bits: args.bits,
            quality: args.quality,
            strength: args.strength,
        },
        overwrite: args.force,
    };
    let report = files::hide_file(&request).map_err(|e| e.to_string())?;

    if args.json {
        let mut o = json::Object::new();
        o.str("output", &request.output.display().to_string());
        o.str("format", report.format.id());
        o.str("mode", report.mode.id());
        o.str("cipher", report.cipher.id());
        o.str("compression", report.compression.id());
        o.num("note_bytes", report.note_bytes as u64);
        o.num("packed_bytes", report.packed_bytes as u64);
        o.num("width", report.width as u64);
        o.num("height", report.height as u64);
        o.num("embedded_bytes", report.embedded_bytes as u64);
        o.opt_num("capacity_bytes", report.capacity_bytes.map(|n| n as u64));
        o.opt_num("quality", report.quality.map(u64::from));
        o.opt_num("strength", report.strength.map(u64::from));
        o.opt_num("lsb_bits", report.lsb_bits.map(u64::from));
        o.bool("reencoded", report.reencoded);
        println!("{}", o.finish());
    } else {
        let mut detail = format!("{}, {}", report.mode.id(), report.cipher.id());
        if let Some(q) = report.quality {
            detail.push_str(&format!(", quality {q}"));
        }
        if let Some(s) = report.strength {
            detail.push_str(&format!(", strength {s}"));
        }
        if let Some(b) = report.lsb_bits.filter(|&b| b > 1) {
            detail.push_str(&format!(", {b} bits/sample"));
        }
        let used = match report.capacity_bytes {
            Some(capacity) => format!("{} of {} bytes", report.embedded_bytes, capacity),
            None => format!("{} bytes", report.embedded_bytes),
        };
        eprintln!("hid {used} in {} ({detail})", request.output.display());
        eprintln!("note: {}", report.compression_summary());
        if (report.quality, report.strength) != expected(&request.options) {
            eprintln!("quality or strength was raised so the note survives encoding");
        }
    }
    Ok(())
}

/// The quality/strength the report shows when nothing had to be escalated.
fn expected(opts: &HideOptions) -> (Option<u8>, Option<u8>) {
    match opts.mode {
        Mode::Robust => (Some(opts.quality), Some(opts.strength)),
        Mode::Meta if !opts.format.codec().has_lossless() => (Some(opts.quality), None),
        _ => (None, None),
    }
}

fn reveal(args: RevealArgs) -> Result<(), String> {
    let password = resolve_password(&args.password, Prompt::Existing)?;
    let found = files::reveal_file(&args.image, &password).map_err(|e| e.to_string())?;
    let note = &found.note;

    if args.json {
        let mut o = json::Object::new();
        o.str("mode", found.mode.id());
        o.str("cipher", found.cipher.id());
        o.str("compression", found.compression.id());
        o.num("bytes", note.data.len() as u64);
        match &note.kind {
            NoteKind::Text => {
                o.str("kind", "text");
                o.str("text", &String::from_utf8_lossy(&note.data));
            }
            NoteKind::File { name } => {
                o.str("kind", "file");
                o.str("name", name);
                let saved = files::save_note(note, None, Path::new("."), args.force)
                    .map_err(|e| e.to_string())?;
                o.str("saved", &saved.display().to_string());
            }
        }
        println!("{}", o.finish());
        return Ok(());
    }

    let to_stdout = match (&args.out, &note.kind) {
        (Some(path), _) => path.as_os_str() == "-",
        (None, NoteKind::Text) => true,
        (None, NoteKind::File { .. }) => false,
    };
    if to_stdout {
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(&note.data).map_err(|e| e.to_string())?;
        // Finish the line for a person; leave bytes exact for a pipe.
        if stdout.is_terminal() && !note.data.ends_with(b"\n") {
            let _ = stdout.write_all(b"\n");
        }
    } else {
        let saved = files::save_note(note, args.out.as_deref(), Path::new("."), args.force)
            .map_err(|e| e.to_string())?;
        eprintln!("saved {} bytes to {}", note.data.len(), saved.display());
    }
    eprintln!(
        "found in {} mode, {}, compression {}",
        found.mode.id(),
        found.cipher.id(),
        found.compression.id()
    );
    Ok(())
}

fn inspect(args: InspectArgs) -> Result<(), String> {
    let bytes = std::fs::read(&args.image).map_err(|e| format!("{}: {e}", args.image.display()))?;
    let info = katydid_core::inspect(&bytes).map_err(|e| e.to_string())?;
    if args.json {
        let mut o = json::Object::new();
        o.str("format", info.source_format);
        o.num("width", info.width as u64);
        o.num("height", info.height as u64);
        o.bool("has_alpha", info.has_alpha);
        o.nums("lsb_bytes", &info.lsb_bytes);
        o.nums("robust_bytes", &info.robust_bytes);
        println!("{}", o.finish());
        return Ok(());
    }
    println!(
        "{}  {} x {}{}",
        info.source_format,
        info.width,
        info.height,
        if info.has_alpha {
            "  (has transparency)"
        } else {
            ""
        }
    );
    println!("capacity, in bytes of embedded data:");
    for (i, n) in info.lsb_bytes.iter().enumerate() {
        println!("  lsb     --bits {}      {:>10}   (WebP only)", i + 1, n);
    }
    for (i, n) in info.robust_bytes.iter().enumerate() {
        println!("  robust  --strength {}  {:>10}", i + 1, n);
    }
    println!("  meta                  unlimited");
    println!(
        "encryption adds {} to {} bytes; notes are compressed first when that helps.",
        katydid_core::overhead(Cipher::Aes256Gcm),
        katydid_core::overhead(Cipher::Threefish1024)
    );
    Ok(())
}

fn list() {
    println!("formats:");
    for format in Format::ALL {
        let modes: Vec<&str> = Mode::ALL
            .into_iter()
            .filter(|&m| katydid_core::check_supported(format, m).is_ok())
            .map(Mode::id)
            .collect();
        println!("  {:<22}modes: {}", format.id(), modes.join(", "));
    }
    println!("modes:");
    for mode in Mode::ALL {
        println!("  {:<22}{}", mode.id(), mode.label());
    }
    println!("ciphers (all keyed by Argon2id):");
    for cipher in Cipher::ALL {
        println!("  {:<22}{}", cipher.id(), cipher.label());
    }
    println!("compression (--compress):");
    for compression in Compression::ALL {
        println!("  {:<22}{}", compression.id(), compression.label());
    }
    println!("argon2id cost presets (--kdf):");
    for (name, cost) in KdfCost::PRESETS {
        println!(
            "  {:<22}{} MiB, {} passes",
            name,
            cost.memory_kib / 1024,
            cost.time
        );
    }
}

/// What to do when no password was supplied by flag, file or environment.
enum Prompt {
    /// Ask twice (hiding: a typo would lock the note away).
    New,
    /// Ask once; empty means "no password".
    Existing,
    /// Do not ask.
    Never,
}

fn resolve_password(args: &PasswordArgs, prompt: Prompt) -> Result<Zeroizing<Vec<u8>>, String> {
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
