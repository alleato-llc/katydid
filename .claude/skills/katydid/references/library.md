# The katydid-core library

`katydid-core` is the library behind the CLI. Everything the command line
does goes through it, so anything in SKILL.md about modes, formats,
passwords and limits applies here too. This file covers depending on it and
calling it.

## Contents

- Depending on it
- The four calls: hide, reveal, remove, inspect (and probe)
- Options
- Errors
- Working with files instead of bytes
- Things that are easy to get wrong

## Depending on it

It is not on crates.io. Depend on it by path, with the katydid repository
and its siblings `dorado` and `foxtrot` checked out side by side (its own
`Cargo.toml` reaches them as `../../../dorado/...`), and the system `dav1d`
library installed:

```toml
[dependencies]
katydid-core = { path = "../katydid/crates/katydid-core" }
zeroize = "1"   # only if you use files::HideForm, whose password is Zeroizing

# Argon2id and the image codecs are very slow unoptimized; without this a
# debug build takes seconds per hide or reveal.
[profile.dev.package."*"]
opt-level = 3
```

A `git` dependency does not work as is: the sibling path dependencies
would resolve inside the git checkout, where they are not.

## The four calls

All of them take and return bytes; nothing touches the filesystem.

```rust
use katydid_core::{
    hide, inspect, probe, remove, reveal, Cipher, Error, Format, HideOptions, Mode, Note, NoteKind,
    Probe,
};

fn demo(cover: &[u8]) -> katydid_core::Result<()> {
    // Hide a text note. The defaults: WebP output, lsb mode, AES-256-GCM,
    // standard Argon2id cost.
    let opts = HideOptions { format: Format::Png, ..HideOptions::default() };
    let hidden = hide(cover, &Note::text("meet at noon"), b"hunter2", &opts)?;
    std::fs::write("out.png", &hidden.bytes)?;
    // hidden.report: mode, cipher, embedded_bytes, capacity_bytes,
    // quality / strength (robust), lsb_bits, width, height, ...

    // Reveal: no options; every mode, setting and cost is tried.
    let found = reveal(&hidden.bytes, b"hunter2")?;
    assert_eq!(found.note.as_text(), Some("meet at noon"));
    // found.mode, found.cipher, found.compression, found.media_type

    // A file note keeps its name (reduced to a bare file name).
    let file = Note::file("plans.txt", std::fs::read("plans.txt")?);
    let lossy = HideOptions { format: Format::WebP, mode: Mode::Robust, ..HideOptions::default() };
    let out = hide(cover, &file, b"pw", &lossy)?;
    if let NoteKind::File { name } = &reveal(&out.bytes, b"pw")?.note.kind {
        println!("restores as {name}");
    }

    // Capacity before hiding: lsb_bytes per bits (1, 2), robust_bytes per
    // strength (1, 2, 3).
    let info = inspect(cover)?;
    println!("{:?} {:?}", info.lsb_bytes, info.robust_bytes);

    // Remove the note this password owns; returns the cleaned image.
    let cleaned = remove(&hidden.bytes, b"hunter2", 90)?;
    assert!(matches!(reveal(&cleaned.bytes, b"hunter2"), Err(Error::NothingFound)));

    // What shows with no password: an open note, an attached blob, or no
    // sign (which does not mean nothing is there).
    let open = HideOptions { cipher: Cipher::None, ..opts.clone() };
    let public = hide(cover, &Note::text("public"), b"", &open)?;
    assert_eq!(probe(&public.bytes)?, Probe::OpenNote(Mode::Lsb));
    Ok(())
}
```

## Options

`HideOptions` fields, with their defaults:

| Field | Default | Notes |
|---|---|---|
| `format` | `Format::WebP` | `Png`, `WebP`, `Avif`, `Jpeg`, `Tiff`, `Jxl`. Pick the cover's own with `files::format_for_cover(path)`. `Format::writable()` lists what this machine can write (JPEG XL needs libjxl). |
| `mode` | `Mode::Lsb` | `Lsb`, `Robust`, `Meta`. `check_supported(format, mode)` says whether a pair works, and why not. |
| `cipher` | `Cipher::Aes256Gcm` | `Cipher::None` requires an empty password; every other cipher requires a non-empty one. |
| `kdf` | `KdfCost::STANDARD` | Must be `LIGHT`, `STANDARD` or `STRONG`; custom costs are refused, because the reader only tries those three. Tests can use `LIGHT` to stay fast. |
| `compression` | `Compression::Default` | Brotli, kept only if smaller. Or `None`, `Deflate`, `Zstd`, `Brotli`. |
| `media_type` | `None` | Detected when `None`; a label only. |
| `lsb_bits` | `1` | `1` or `2`. |
| `quality` | `90` | Lossy quality, 1 to 100. `robust` raises it if needed. |
| `strength` | `1` | `robust`: 1 to 3, raised automatically if the note does not survive. |

`overhead(cipher)` is the framing and encryption cost in bytes, for sizing
a note against `inspect`'s capacities.

## Errors

`katydid_core::Error`, the ones worth matching:

- `NothingFound`: wrong password **or** nothing hidden. They are
  deliberately the same; do not try to tell them apart, and do not report
  "the image is clean".
- `TooLarge { needed, capacity }`: the note does not fit this mode.
- `NotRobust(_)`: `robust` could not make the note survive at any strength
  or quality; use a larger image, a shorter note, or `meta`.
- `Unsupported(_)`: a format and mode that do not go together, or a missing
  encoder (libjxl).
- `InvalidOption(_)`: a bad option, including a password with
  `Cipher::None` or a non-preset `kdf`.
- `Image(_)`: the bytes are not a readable image (or decoding timed out).
- `AuthFailed`, `Malformed(_)`: the note was found but is damaged or was
  tampered with.
- `Io(_)`, `Exists(_)`, `Incomplete(_)`: from the file-level services below.

## Working with files instead of bytes

`katydid_core::files` is the layer the CLI, TUI and GUI use. It applies the
same rules they do: a cipher needs a password, no cipher takes none, the
output name must match the format, nothing is overwritten unless asked,
the cover never is, and writes are atomic (a crash leaves the old file or
none).

```rust
use katydid_core::files::{self, HideForm, NoteSource};
use katydid_core::HideOptions;
use zeroize::Zeroizing;

fn hide_on_disk(cover: &str) -> katydid_core::Result<()> {
    let format = files::format_for_cover(std::path::Path::new(cover));
    let request = HideForm {
        cover: cover.to_string(),
        output: String::new(), // blank: beside the cover, "-copy" added
        note: NoteSource::Text("via the service".into()), // or NoteSource::File(path)
        password: Zeroizing::new(b"pw".to_vec()),
        options: HideOptions { format, ..HideOptions::default() },
        overwrite: false,
    }
    .plan()?; // validation, with the same wording as the CLI
    let report = files::hide_file(&request)?;
    let found = files::reveal_file(&request.output, b"pw")?;
    // A file note: write it into a directory under its own name (0600).
    let _saved = files::save_note(&found, None, std::path::Path::new("."), false);
    let _ = report;
    Ok(())
}
```

`RemoveForm` / `files::remove_file` do the same for removal, with
`RemoveTarget::InPlace` or `RemoveTarget::SaveAs(path)`. The `report`
module turns any result into the sentences the CLI prints, if you want the
same wording.

## Things that are easy to get wrong

- `HideForm`'s format does **not** follow the cover by itself; pass
  `files::format_for_cover(..)` as above, or the output is WebP.
- Each `hide` and `reveal` runs Argon2id; a wrong password tries all three
  costs, about a second. Keep that off a UI thread.
- Decoding runs on a helper thread with a 30-second deadline
  (`codec::set_decode_deadline`), since a damaged AVIF can spin its
  decoder forever.
- A revealed note is untrusted input from whoever made the image. Its
  `media_type` is a label: never open, render or execute a note because of
  it. To print text on a terminal, pass it through
  `katydid_core::report::for_terminal`.
- The other public modules (`carrier`, `keystream`, `note`, `ecc`, `codec`)
  are the engine's internals, public for its tests. Build on the top-level
  calls and `files`.
