# CLAUDE.md

katydid: steganography for WebP, AVIF, PNG, JPEG and TIFF. A Cargo workspace of one engine and
three frontends. `README.md` is the user-facing description; this is how the
code is arranged and what must stay true.

## Map

- `crates/katydid-core`: everything that matters, in two tiers.
  - **The engine.** `lib.rs`: the public API (`hide`, `reveal`, `remove`,
    `inspect`, `HideOptions`) and the robust mode's verify-and-escalate loop.
    `codec/`: the `Codec` trait and one file per format (plus
    `isobmff`, the box walker AVIF and JPEG XL share); **all
    format-specific code lives here.** To add a format: a `Format` variant, a
    `Codec` impl, one arm in `Format::codec`. Unsupported operations keep the
    trait's default (`Unsupported`), and the affected modes disable
    themselves. A codec whose encoder is an optional library says so with
    `Codec::missing`; frontends offer `Format::writable()`, not
    `Format::ALL`, as output formats. `carrier/`: `lsb`, `robust` (pixel-domain, format-agnostic)
    and `meta` (through `Codec::attach`). `media.rs`: what a note holds.
    `compress.rs`: the compression choice (a one-pass default, or a named
    algorithm; deliberately no try-them-all mode) and its cap. `crypto.rs`: the
    cipher menu and Argon2id. `keystream.rs`: the stego key, whitening, the
    keyed slot order. `note.rs`: note encoding and the frame. `ecc.rs`:
    Reed-Solomon for `robust`.
  - **The shared application layer**, which is what the frontends call:
    - `files.rs`: the service. `HideForm::plan` is the only place a request
      is validated (cover required, cipher needs a password, output matches
      the format, default output path); `RemoveForm::plan` does the same for a removal; `hide_with` /
      `reveal_with` / `remove_with` / `save_note_with` do the work and own the overwrite rules.
    - `report.rs`: the sentences every frontend shows after hiding,
      revealing or inspecting.
    - `storage.rs`: the `Source` and `Sink` traits the services read and
      write through, `Disk` (atomic writes) and `Memory` (tests).
- `crates/katydid-cli`: `args` (clap grammar) -> `main` (parse, route) ->
  `commands/<name>` (arguments to a `HideForm`, call the service) ->
  `output` (print the report, or JSON). `password` is the one interactive
  part. Results on stdout, everything else on stderr.
- `crates/katydid-tui`: `App` is plain state (keys in, frame out); `run` is
  the terminal loop.
- `crates/katydid-gui`: `App::step` is a pure transition returning `Effect`s;
  `main.rs` turns effects into iced tasks. `look.rs` is the window's look:
  rime's `Appearance` (System, Light, Dark) and `Accent`, the one macOS look
  the house apps share (no theme catalog), how translucent the background is
  (a percentage, or the palette's own amount; the material stays applied at
  0, painted over), and the file that remembers them
  (it still reads the theme name, and the on/off switch, older builds saved). On macOS the window
  draws its own title bar (rime's `title_bar`, the icon at its right), with
  the system's own buttons kept over its left end. `native.rs` sets up the macOS
  window chrome, background material (in every appearance, told light or
  dark to match a chosen one) and Dock icon (no-ops elsewhere)
  through rime's `native` feature, which holds the AppKit calls and their
  `unsafe`; the GUI crate forbids it. `icon.rs` draws the app icon, through
  rime's `app-icon` feature, from `web/public/favicon.svg`, embedded so the
  site and the app share one file: change the icon there, then run
  `scripts/icon.sh` for the one PNG copy (a test fails until you do). Built on `rime`;
  read `../rime/ICED.md` before writing iced code.
- `crates/katydid-jxl`: the libjxl encoder, loaded with `dlopen` when a
  JPEG XL has to be written. It holds the workspace's only `unsafe`
  (`katydid-core` and `katydid-gui` forbid it), behind
  two safe functions. A library that is missing, the wrong version, or not laid out
  as declared is an error, never a crash: keep it that way, and check the
  declarations against the real headers before widening `SUPPORTED`.
- `crates/katydid-fixtures`: dev-only. Generated test images and data, a
  scratch directory with a cover, and checks that open an output image with
  the `image` crate alone. It must not depend on `katydid-core`.
- `.claude/skills/katydid`: the agent skill for the CLI (`SKILL.md`) and the
  library (`references/library.md`). Its commands, flags, JSON shapes and
  code must match what the build does: after changing the CLI's arguments or
  output, or the library's public calls and options, update it, and compile
  its Rust blocks against `katydid-core`. The README and the landing page
  link to it.
- `web`: the landing page, an Astro site modeled on foxtrot's and dorado's.
  It has its own `web/CLAUDE.md`; its copy and its capacity table must stay
  in step with the README.
  `.github/workflows/deploy-site.yml` deploys it to `katydid.alleato.dev` with
  salpa (`salpa.yaml`) on pushes to `main` that touch it.

Sibling path dependencies: `../dorado/rust/crates/dorado-engine`,
`../foxtrot/rust`, `../rime/rime`. System library: `dav1d`. Optional at run
time, never linked: `libjxl`.

The GUI's look comes from rime, and changes to it belong there: the macOS
palettes with `Appearance` and `Accent`, `Palette::surface_theme`, the
control shapes (segmented, toggle, stepper, slider, the capped `select`), the
title bar, the window chrome and material (`rime::native`), and the headless
test harness (`rime::testing`). katydid needs rime at commit `65f9d8d` or
later. Update the README's rime note when that floor moves.

## Gate

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`.github/workflows/ci.yml` runs exactly this on macOS for pushes to `main`
and pull requests, plus `npm run build` for `web/`. It checks the sibling
repositories out beside katydid, so a change that needs a newer rime, dorado
or foxtrot only passes once that sibling is pushed. The toolchain is pinned
there (clippy runs with `-D warnings`); bump it on purpose.

The native window material and title bar are composited by macOS and appear
in no test or `KATYDID_SHOT` capture: check them by running the app and
looking (`screencapture -x` sees the real window). This is not optional
after touching `native.rs` or the window settings: the app once shipped a
window whose material covered its whole form, with every test green.

For GUI changes also look at it: `KATYDID_SHOT=/tmp/x.png cargo run -p
katydid-gui` (options in `crates/katydid-gui/src/shot.rs`). How rime's
components *look* is pinned by rime's own golden images, not here.

## Releases

The desktop app ships from `.github/workflows/release.yml`, modelled on
soroban's Rust track and driven by salpa with `salpa-release.yaml` (run with
`--config`; `salpa.yaml` is the page's deploy): a signed, notarized universal
`katydid.dmg`, and portable `katydid-gui-<os>-<arch>` binaries for Linux and
Windows (x86-64 and ARM64), on one `rust-vX.Y.Z` GitHub release. Every push
to `main` that touches the Rust code (`crates/`, `Cargo.*`) cuts one (patch
bump; `#minor` or `#major` in the head commit's message bumps more), so put
`[skip ci]` in a commit there that should not, and write the change in
`CHANGELOG.md` in the same commit. The macOS leg needs the five Apple signing
secrets on the repository (the workflow's header names them); the run checks
for them before it tags anything.

A release links dav1d statically: `scripts/dav1d.sh` builds it (fused arm64
and x86_64 on macOS) and prints the `SYSTEM_DEPS_DAV1D_*` variables that make
dav1d-sys link it, so no download needs dav1d installed. Development and CI
still link Homebrew's shared copy. libjxl stays a run-time load, and the
signed macOS app cannot load one it did not sign (the hardened runtime's
library validation), so that download writes no JPEG XL; the README says so.
The release ends by redeploying the page, whose download links
(`web/src/lib/releases.ts`) come from the newest release. The bundle's icon is
`crates/katydid-gui/packaging/AppIcon.icns`; `scripts/icon.sh` redraws it.

## Invariants

- **Frontends do not decide anything.** A frontend maps its input to a
  `HideForm`, calls the service, and shows `report`'s lines. A new rule about
  what is valid, a new sentence, or a new way a file is written goes in
  `katydid-core` (`files`, `report`, `storage`), never in one frontend. The
  only frontend-specific checks are ones that cannot exist elsewhere: the
  CLI reconciling `--format` with `--out`, the GUI refusing an empty editor.
- **Services never touch the filesystem directly.** They go through
  `Source` / `Sink`, so they run against `Memory` in tests. Writes are
  atomic (`Disk` writes a temporary beside the destination and renames it):
  a failed or interrupted run must leave the old file or none.

- **The on-image format is not frozen yet.** The frame layout (`note.rs`),
  cipher codes, the stego-key salt and cost (`keystream.rs`), the keystream
  `Domain` values, ECC parameters (`ecc.rs`) and `robust::LEVELS` all decide
  whether an image reads. An image is read by the release that wrote it, so
  these may change between releases; do not add version handling or readers
  for old layouts (the frame's `VERSION` byte stays at 1). Instead, every
  change to any of them goes in `CHANGELOG.md` under the coming release,
  whose "Image format" line then says **breaking**. Version handling may
  come later, with users; it is a decision to make then, not to anticipate.
- **Additive format changes do not need a new `VERSION`, but must fail
  cleanly in old readers.** The compression code lives in bits 1 to 3 of the
  note's flags; code 1 is deflate, which is bit-identical to the single
  "deflated" flag of the first notes, so those still read, and an older
  katydid rejects a zstd or brotli note as "unknown note flags" rather than
  misreading it. Do not renumber the codes. The note's media type is the
  same kind of change: a flag bit (`FLAG_TYPED`) says a type follows the
  flags, so notes without one still read (their type is detected instead).
  The one-byte codes in `media::KNOWN` are part of the format too: append,
  never renumber or reuse.
- **A note's type is a label, never an instruction.** It is stored inside the
  encryption (it is metadata about a note that is meant to be undetectable),
  it is validated like user input when read, and nothing may open, render or
  run a note because of it. The extension a text note is saved under comes
  from katydid's own table, not from the note.
- **Wrong password and "nothing here" are indistinguishable** (`NothingFound`).
  Do not add an error that tells them apart. `probe` reports only what the
  file's structure already shows to anyone (a note with no password, or a
  blob in the container); it must never learn to see a passworded note in
  the pixels, and its wording must not read as "nothing is hidden".
- **A default output name never says what made it.** `files::default_output`
  adds `-copy`, not the tool's name. The output format follows the cover
  (`files::format_for_cover`) until the user chooses one.
- **Lossy output is verified before it is returned.** `hide` decodes what it
  encoded and extracts the note; never return bytes that skipped this.
- **Values read from an image are untrusted**: Argon2id cost is bounded before
  it is paid, decompressed size is capped (for every algorithm), file names are reduced to a bare name.
  Decoding has a deadline too (`codec::decode_within`): every decode goes
  through `codec::decode`, never straight to a decoder, because a damaged
  AVIF can spin its decoder forever. A thread cannot be killed, so an
  overrun decoder is abandoned, not stopped.
- **No overwrite without consent, and never the cover.** This lives in
  `files.rs`; frontends pass intent, they do not re-implement it. The one
  operation that replaces its own input is `remove` with
  `RemoveTarget::InPlace`, which the user has to choose by name; a copy
  whose path lands on the original is refused, not treated as that choice.
- **Removal is verified, and removes only what the password owns.** `remove`
  returns bytes only if nothing reads back under that password, and the
  services write nothing unless a note was removed. `Codec::detach` must
  leave the image data and every blob it was not asked about untouched; the
  pixel carriers overwrite only the slots the frame used, with random bits,
  never zeros.
- **Passwords**: never in a GUI message, never drawn, never printed.
- **A password means a cipher.** `Cipher::None` takes no password (`hide`
  and `HideForm::plan` refuse one): it would only key a whitening stream
  that repeats for every note under it. A frame claiming a cipher is never
  decrypted under an empty password, so no image can make `probe` pay for
  Argon2id.
- **A revealed note is untrusted text.** A frontend that shows it on a
  terminal passes it through `report::for_terminal`; one saved to disk goes
  through `Sink::write_private`.

## Conventions

- Tests live in each crate's `tests/` directory, not inline. They cover
  behaviour through the public surface: the CLI by running the binary, the
  TUI by key events against a `TestBackend`, the GUI by `App::step` plus
  `iced_test`'s simulator, driven through `rime::testing::Harness`.
- **An end-to-end test checks the image, not just the round trip.** Wherever
  a test produces an image through a frontend, it opens it with
  `katydid_fixtures::decode_as` (the `image` crate, not katydid) and checks
  the format, the size, and how far the pixels are from the cover for that
  mode, and only then reveals the note. `reveal` succeeding is not evidence
  that the file is a valid image.
- Test inputs come from `katydid-fixtures`; do not paste a generator into a
  test file.
- Anything that parses bytes it did not write gets a property test in
  `crates/katydid-core/tests/properties.rs` (the frame, the containers, the
  cipher bodies, compressed data, the stored type): no input may panic, and
  what is written must read back. Add one with any new parser. Limits are
  tested at a size a test can afford through a parameter
  (`compress::unpack_within`), and once for real.
- The GUI has tests that type and click like a person: the test session
  implements `rime::testing::Harness`, whose `type_under`,
  `type_focusable_under` and `pick_under` find a control by the label above
  it, so give a new field a label and they can reach it. A text input must
  be typed into one key per rebuilt view, as the real loop does; the
  trait's docs explain why.
- `[profile.dev.package."*"] opt-level = 3` keeps Argon2 and the codecs fast
  under `cargo test`; do not remove it.
- Comments explain why. No fabricated numbers in docs: capacities in the
  README are measured.
- Be honest about limits (AVIF and JPEG have no LSB mode, PNG and TIFF
  have no `robust`; `robust` survives one encode).
- No sample images are committed. `crates/katydid-core/examples/sample_cover.rs`
  draws one deterministically. `scripts/screenshots.sh [photo]` rebuilds
  the four app screenshots in `web/public/screenshots/` (used by the landing
  page and, two of them, by the README; run it when the window changes) from
  the photo given, copied under `target/sample/`, or from the generated cover
  without one. The published captures show the maintainer's own photo.
  Never commit a capture of a third-party image or one showing a
  home-directory path; the script captures from `target/sample/` with relative
  paths for that reason.
