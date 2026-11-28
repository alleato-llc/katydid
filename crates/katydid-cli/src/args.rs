//! The command line's grammar: every subcommand, flag and value, and the
//! functions that parse a value into the engine's own types.
//!
//! Parsing only. Nothing here reads a file, asks for a password, or decides
//! whether a combination of flags makes sense; a parsed command goes to
//! `commands` for that.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use katydid_core::{Cipher, Compression, Format, KdfCost, MediaType, Mode};

#[derive(Parser)]
#[command(
    name = "katydid",
    version,
    about = "Hide notes in WebP, AVIF, PNG, JPEG and TIFF images, and read them back.",
    after_help = "Examples:\n  katydid hide photo.png -t \"meet at noon\"            # -> photo-copy.png, AES-256-GCM, prompts for a password\n  katydid hide photo.jpg -f plans.pdf -o out.avif    # lossy AVIF that still carries the file\n  katydid reveal photo-copy.png\n  katydid remove photo-copy.png --in-place               # destroy the note, keep the picture\n  katydid inspect photo.png                          # how much fits\n  katydid tui                                        # the same, interactively"
)]
pub struct Cli {
    /// Give up on decoding an image after this many seconds (0: never).
    /// A damaged file can otherwise keep a decoder busy without end.
    /// Default: 30, or KATYDID_DECODE_TIMEOUT.
    #[arg(long, global = true, value_name = "SECONDS", value_parser = decode_timeout)]
    pub decode_timeout: Option<Deadline>,
    #[command(subcommand)]
    pub command: Command,
}

/// A decode deadline as given on the command line; `None` inside is "no
/// limit". (A named type, because clap gives `Option<Option<_>>` a meaning
/// of its own.)
#[derive(Clone, Copy)]
pub struct Deadline(pub Option<std::time::Duration>);

fn decode_timeout(s: &str) -> Result<Deadline, String> {
    katydid_core::codec::parse_deadline(s).map(Deadline)
}

#[derive(Subcommand)]
pub enum Command {
    /// Hide a note (text or a file) in an image.
    Hide(HideArgs),
    /// Find and print (or save) the note hidden in an image.
    Reveal(RevealArgs),
    /// Remove the note from an image, to a clean copy or in place.
    Remove(RemoveArgs),
    /// Show an image's size and how much each mode can hold.
    Inspect(InspectArgs),
    /// List the formats, modes and ciphers.
    List,
    /// Open the interactive terminal UI.
    Tui,
}

#[derive(Args)]
pub struct PasswordArgs {
    /// Password. Visible to other users in the process list; prefer the
    /// prompt, KATYDID_PASSWORD, or --password-file.
    #[arg(short, long, env = "KATYDID_PASSWORD", hide_env_values = true)]
    pub password: Option<String>,
    /// Read the password from the first line of this file.
    #[arg(long, value_name = "PATH", conflicts_with = "password")]
    pub password_file: Option<PathBuf>,
    /// Use no password (and do not prompt).
    #[arg(long, conflicts_with_all = ["password", "password_file"])]
    pub no_password: bool,
}

#[derive(Args)]
pub struct HideArgs {
    /// Cover image: WebP, AVIF, PNG or JPEG.
    pub cover: PathBuf,
    /// Output image. Default: beside the cover, with "-copy" added to its
    /// name (or the cover's name with the new extension, if --format differs).
    #[arg(short, long, value_name = "PATH")]
    pub out: Option<PathBuf>,
    /// Note text. Without --text or --file the note is read from stdin.
    #[arg(short, long, conflicts_with = "file")]
    pub text: Option<String>,
    /// Hide this file (its name is kept so reveal can restore it).
    #[arg(short, long, value_name = "PATH")]
    pub file: Option<PathBuf>,
    /// Output format [default: from --out's extension, else the cover's].
    #[arg(long, value_parser = parse_format, value_name = "FORMAT")]
    pub format: Option<Format>,
    /// How to embed: lsb (lossless pixels), robust (survives lossy encoding),
    /// meta (container chunk, pixels untouched) [default: lsb for webp, robust for avif].
    #[arg(short, long, value_parser = parse_mode, value_name = "lsb|robust|meta")]
    pub mode: Option<Mode>,
    /// Encryption: none, aes-256-gcm, xchacha20-poly1305, chacha20-poly1305
    /// (foxtrot), threefish-256, threefish-512, threefish-1024 (dorado).
    #[arg(short, long, value_parser = parse_cipher, default_value = "aes-256-gcm")]
    pub cipher: Cipher,
    /// Argon2id cost for the encryption key: light, standard or strong.
    #[arg(long, value_parser = parse_kdf, default_value = "standard", value_name = "COST")]
    pub kdf: KdfCost,
    /// Argon2id memory in MiB (overrides the --kdf preset's).
    #[arg(long, value_name = "MIB")]
    pub kdf_memory: Option<u32>,
    /// Argon2id passes (overrides the --kdf preset's).
    #[arg(long, value_name = "N")]
    pub kdf_time: Option<u32>,
    /// What the note holds, as a media type (text/plain, application/json,
    /// image/png, ...). Recorded inside the note and reported by reveal.
    /// Default: detected from the content and the file name.
    #[arg(long = "type", value_parser = parse_media_type, value_name = "MEDIA-TYPE")]
    pub media_type: Option<MediaType>,
    /// Compress the note before encrypting it: default (Brotli, kept only
    /// if it makes the note smaller), none, or exactly deflate, zstd or
    /// brotli.
    #[arg(long, value_parser = parse_compression, default_value = "default", value_name = "ALGORITHM")]
    pub compress: Compression,
    /// lsb: low bits used per color sample.
    #[arg(long, default_value_t = 1, value_name = "1|2")]
    pub bits: u8,
    /// Lossy quality, 1-100. robust raises it if the note would not survive.
    #[arg(short, long, default_value_t = katydid_core::DEFAULT_QUALITY)]
    pub quality: u8,
    /// robust: starting strength, 1 (most capacity) to 3 (most robust).
    #[arg(long, default_value_t = 1, value_name = "1-3")]
    pub strength: u8,
    /// Overwrite the output if it exists.
    #[arg(long)]
    pub force: bool,
    /// Print the result as JSON.
    #[arg(long)]
    pub json: bool,
    #[command(flatten)]
    pub password: PasswordArgs,
}

#[derive(Args)]
pub struct RevealArgs {
    /// Image to read.
    pub image: PathBuf,
    /// Write the note here ("-" for stdout). Default: text notes print to
    /// stdout; file notes are saved under their own name in the current
    /// directory.
    #[arg(short, long, value_name = "PATH")]
    pub out: Option<PathBuf>,
    /// Overwrite the destination if it exists.
    #[arg(long)]
    pub force: bool,
    /// Print the result (and a text note's content) as JSON.
    #[arg(long, conflicts_with = "out")]
    pub json: bool,
    #[command(flatten)]
    pub password: PasswordArgs,
}

#[derive(Args)]
pub struct RemoveArgs {
    /// Image holding the note.
    pub image: PathBuf,
    /// Write the cleaned image here. Default: beside the original, with
    /// "-clean" added to its name.
    #[arg(short, long, value_name = "PATH", conflicts_with = "in_place")]
    pub out: Option<PathBuf>,
    /// Replace the image itself instead of writing a copy.
    #[arg(long)]
    pub in_place: bool,
    /// Overwrite --out if it exists.
    #[arg(long)]
    pub force: bool,
    /// Quality for re-encoding, 1-100. Only used when the note is in the
    /// pixels of a lossy image, which cannot be cleaned without encoding it
    /// again.
    #[arg(short, long, default_value_t = katydid_core::DEFAULT_QUALITY)]
    pub quality: u8,
    /// Print the result as JSON.
    #[arg(long)]
    pub json: bool,
    #[command(flatten)]
    pub password: PasswordArgs,
}

#[derive(Args)]
pub struct InspectArgs {
    /// Image to examine.
    pub image: PathBuf,
    /// Print as JSON.
    #[arg(long)]
    pub json: bool,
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

fn parse_media_type(s: &str) -> Result<MediaType, String> {
    MediaType::parse(s).map_err(|e| e.to_string())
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
