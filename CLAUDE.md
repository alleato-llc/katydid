# CLAUDE.md

katydid: steganography for WebP and AVIF. A Cargo workspace of one engine and
three frontends. `README.md` is the user-facing description; this is how the
code is arranged and what must stay true.

## Map

- `crates/katydid-core`: everything that matters.
  - `lib.rs`: the public API (`hide`, `reveal`, `inspect`, `HideOptions`) and
    the robust mode's verify-and-escalate loop.
  - `codec/`: the `Codec` trait and one file per format. **All format-specific
    code lives here.** To add a format: a `Format` variant, a `Codec` impl,
    one arm in `Format::codec`. Unsupported operations keep the trait's
    default (`Unsupported`), and the affected modes disable themselves.
  - `carrier/`: `lsb`, `robust` (pixel-domain, format-agnostic) and `meta`
    (through `Codec::attach`).
  - `compress.rs`: the compression choice (auto, none, deflate, zstd,
    brotli) and its decompression cap.
  - `crypto.rs`: the cipher menu and Argon2id. `keystream.rs`: the stego key,
    whitening, and the keyed slot order. `note.rs`: note encoding and the
    frame. `ecc.rs`: Reed-Solomon for `robust`. `files.rs`: the path-level
    layer all three frontends call.
- `crates/katydid-cli`: clap; results on stdout, everything else on stderr.
- `crates/katydid-tui`: `App` is plain state (keys in, frame out); `run` is
  the terminal loop.
- `crates/katydid-gui`: `App::step` is a pure transition returning `Effect`s;
  `main.rs` turns effects into iced tasks. `native.rs` holds the macOS
  window chrome and background material (no-ops elsewhere). Built on `rime`; read
  `../rime/ICED.md` before writing iced code.

- `web`: the landing page, an Astro site modeled on foxtrot's and dorado's.
  It has its own `web/CLAUDE.md`; its copy and its capacity table must stay
  in step with the README.

Sibling path dependencies: `../dorado/rust/crates/dorado-engine`,
`../foxtrot/rust`, `../rime/rime`. System library: `dav1d`.

The GUI's look comes from rime, and changes to it belong there: the macOS
palettes, `Palette::surface_theme`, and the control shapes (segmented, toggle,
stepper, slider, the capped `select`). katydid needs rime at commit `0ed77f4`
or later. Update the README's rime note when that floor moves.

## Gate

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The native window material and title bar are composited by macOS and appear
in no test or `KATYDID_SHOT` capture: check them by running the app.

For GUI changes also look at it: `KATYDID_SHOT=/tmp/x.png cargo run -p
katydid-gui` (options in `crates/katydid-gui/src/shot.rs`).

## Invariants

- **The on-image format is a compatibility contract.** The frame layout
  (`note.rs`), cipher codes, the stego-key salt and cost (`keystream.rs`),
  the keystream `Domain` values, ECC parameters (`ecc.rs`) and
  `robust::LEVELS` all decide whether old images still read. Changing one
  needs a new frame `VERSION` and a reader for the old one.
- **Additive format changes do not need a new `VERSION`, but must fail
  cleanly in old readers.** The compression code lives in bits 1 to 3 of the
  note's flags; code 1 is deflate, which is bit-identical to the single
  "deflated" flag of the first notes, so those still read, and an older
  katydid rejects a zstd or brotli note as "unknown note flags" rather than
  misreading it. Do not renumber the codes.
- **Wrong password and "nothing here" are indistinguishable** (`NothingFound`).
  Do not add an error that tells them apart.
- **Lossy output is verified before it is returned.** `hide` decodes what it
  encoded and extracts the note; never return bytes that skipped this.
- **Values read from an image are untrusted**: Argon2id cost is bounded before
  it is paid, decompressed size is capped (for every algorithm), file names are reduced to a bare name.
- **No overwrite without consent, and never the cover.** This lives in
  `files.rs`; frontends pass intent, they do not re-implement it.
- **Passwords**: never in a GUI message, never drawn, never printed.

## Conventions

- Tests live in each crate's `tests/` directory, not inline. They cover
  behaviour through the public surface: the CLI by running the binary, the
  TUI by key events against a `TestBackend`, the GUI by `App::step` plus
  `iced_test`'s simulator.
- `[profile.dev.package."*"] opt-level = 3` keeps Argon2 and the codecs fast
  under `cargo test`; do not remove it.
- Comments explain why. No fabricated numbers in docs: capacities in the
  README are measured.
- Be honest about limits (AVIF has no LSB mode; `robust` survives one encode).
- No sample images are committed. `crates/katydid-core/examples/sample_cover.rs`
  draws one deterministically, and `scripts/screenshots.sh` uses it to rebuild
  the four app screenshots in `web/public/screenshots/` (used by the landing
  page and, two of them, by the README; run it when the window changes).
  Never commit a capture of a third-party image or one showing a
  home-directory path; the script captures from `target/sample/` with relative
  paths for that reason.
