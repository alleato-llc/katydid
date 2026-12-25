# katydid

Hide notes in WebP, AVIF, PNG, JPEG and TIFF images, and read them back. One engine, three
frontends: a CLI, a terminal UI, and a desktop GUI.

A katydid is the insect that looks like a leaf.

![The Hide screen: a cover image, the note, format, mode and cipher, with a preview and capacity meter](web/public/screenshots/hide-light.png)

```sh
katydid hide photo.png -t "meet at noon"     # -> photo-copy.png (prompts for a password)
katydid reveal photo-copy.png                # prints the note
katydid remove photo-copy.png                # -> photo-copy-clean.png, with the note gone
katydid inspect photo.png                    # how much fits, per mode
katydid tui                                  # the same, as forms in the terminal
katydid-gui                                  # the same, in a window with a preview
```

A note is text or a whole file (its name is kept and restored), and it records
what it holds: JSON, a PNG, a PEM key, plain prose. The cover and the output
can each be WebP, AVIF, PNG, JPEG or TIFF; the output format comes from `--format`
or the output's extension, and otherwise is the cover's own: a PNG goes in
and a PNG comes out, beside it, as `photo-copy.png`. (The name is plain on
purpose; it does not say what made the file.) A cover in a format katydid
does not write comes out as WebP.

> Steganography hides *that* a note exists from someone looking at the image.
> It does not replace the encryption underneath, and statistical analysis can
> detect any of these methods. The foxtrot and dorado ciphers are educational
> and unaudited; AES-256-GCM is the default for that reason.

## Modes

| mode | where the note lives | output | capacity (1200 x 900 image) | survives |
|---|---|---|---|---|
| `lsb` | lowest bit(s) of each color value, in password-keyed order | lossless WebP, PNG, TIFF or JPEG XL | 405,000 bytes (x2 with `--bits 2`) | lossless copies only |
| `robust` | brightness of small blocks, with Reed-Solomon error correction | lossy WebP, AVIF, JPEG or JPEG XL | 6,831 / 1,666 / 407 bytes at strength 1 / 2 / 3 | its own lossy encoding |
| `meta` | a container chunk (WebP, PNG), `free` box (AVIF), APP15 segments (JPEG), a private tag (TIFF) or a private box (JPEG XL) beside the image data | the cover's bytes, untouched | unlimited | byte-exact copies |

- **`lsb`** changes each color value by at most 1 (3 with two bits). It needs
  a lossless format, so it is WebP, PNG and TIFF only: JPEG is always lossy, and
  the Rust AV1 encoder has no true lossless mode, so an AVIF's pixels would
  not come back exactly.
- **`robust`** is what "lossy" means here. The writer encodes, decodes its own
  output, and checks the note reads back; if not, it raises strength, then
  quality, and tells you. It is built to survive that one encode, not another
  round of re-compression, resizing or cropping by someone else. PNG and
  TIFF have no lossy encoding, so they have no `robust` mode. JPEG has no transparency: a
  transparent cover is laid over white.
- **`meta`** changes no pixel and works on any existing image in the five
  formats (TIFF is written uncompressed, so its files are large), but anyone
  who lists the file's chunks can see something extra is there, and tools that
  rewrite the file drop it.

`reveal` needs no options: it tries every mode and setting, and reads the
cipher and its Argon2id cost from the note. A wrong password and an image
with nothing in it give the same answer, on purpose.

## JPEG XL

JPEG XL is read everywhere and written where libjxl is installed.

- **Reading needs nothing.** Decoding is pure Rust, so a `.jxl` works as a
  cover, and `reveal`, `remove` and the `meta` mode on an existing `.jxl`
  work on any machine.
- **Writing pixels needs libjxl** (`brew install jpeg-xl`, or your
  distribution's `libjxl`). katydid does not link it: it looks for the
  library when it runs. If it is there, JPEG XL joins the format menus with
  all three modes. If it is not, it is left out, `katydid list` says why,
  and every other format is unaffected.
- `KATYDID_LIBJXL` names a specific library file to use.
- **The signed macOS download writes no JPEG XL.** macOS lets a notarized
  app load only libraries signed by Apple or by its own developer, so it
  refuses a libjxl installed by Homebrew, and the app leaves JPEG XL out as
  it would with none installed. Build from source, or use the command line,
  to write JPEG XL on a Mac. The Linux and Windows downloads load libjxl
  where it is installed.

libjxl 0.7 to 0.13 is accepted, and the tests run against 0.13; any other
version is treated as absent. Where it is present, JPEG XL supports all
three modes, lossless and lossy.

## Removing a note

`katydid remove` (and the Remove tab in the TUI and GUI) destroys the note
the password reveals. By default it writes a clean copy beside the image
(`photo-clean.png`); `--out` names the copy, and `--in-place` replaces the
image itself. It needs the same password as `reveal`, because the password is
what says where the note is.

| the note was in | what removal does | cost to the picture |
|---|---|---|
| `meta` | takes the chunk or box out | none |
| `lsb` | overwrites the bits that carried it with random ones | those bits only |
| `robust` | scrambles the blocks that carried it and encodes again (`--quality`) | a second lossy generation |

The image is cleaned, not restored: the bits a note replaced are gone, so the
original cover does not come back. The result is checked before it is
written, and if anything still reads under that password nothing is written.
Something hidden in the same image under another password is left alone.

## What a note holds

Any bytes fit in a note: there is no need to base64 a file to hide it. A note
is either **text** (shown on reveal) or a **file** (saved under its own
name), and either way katydid records its *type* inside the encrypted note,
as a media type such as `application/json`.

The type is detected when you hide: from the content's own signature (a PNG
is a PNG whatever it is called), then the file name (`.md`, `.yaml`), then a
look at the text (JSON, PEM, XML, HTML, base64). Or state it yourself:

```sh
katydid hide photo.png -t '{"to":"oak","at":12}'            # detected: application/json
katydid hide photo.png -f plans.md                          # detected: text/markdown
katydid hide photo.png -t "a: 1" --type application/yaml    # stated
```

`reveal` reports it, and a text note saved without a name takes its
extension (`note.json` rather than `note.txt`). The 26 common types cost one
byte; any other costs its spelling.

The type is a label, not a guarantee. It is whatever the person who hid the
note said or detection concluded, and katydid never opens or runs a note
because of it.

## Compression

A note is compressed before it is encrypted, and you choose how
(`--compress`, or the Compression control in the TUI and GUI):

| choice | what it does |
|---|---|
| `default` | one pass of Brotli, kept only if it makes the note smaller |
| `deflate`, `zstd`, `brotli` | exactly that algorithm, even when it makes the note slightly larger |
| `none` | stores the bytes untouched |

A smaller note changes fewer pixels and leaves more room, so the default is
the right choice unless you have a reason. Brotli is the default because
notes are mostly short text, which it handles best. Every frontend reports
what happened:

```
Note: plain text (text/plain), 530 bytes, 45 after Brotli (91% smaller)
```

The algorithm is recorded inside the encrypted note, so `reveal` needs no
flag. Already-compressed data (a JPEG, a zip) gains nothing, and the default
stores it as it is. Each algorithm runs at its strongest setting; there is no
level to tune, and no mode that tries several and keeps the best: that is
several times the work for a few bytes.

After compression, framing and encryption add 73 to 247 bytes depending on
the cipher. `katydid inspect` shows what a particular image holds.

## Encryption

Every cipher is keyed from the password with **Argon2id** at a cost you
choose: `--kdf light | standard | strong` (19, 64 or 256 MiB). The same cost
keys where the note is placed, which is what a guessed password is really
tested against, so it is the price of every guess. Revealing tries the
three in that order, so a strong note takes longer to open, and a wrong
password costs all three (about a second here).

| `--cipher` | what |
|---|---|
| `aes-256-gcm` (default) | AES-256-GCM, RustCrypto |
| `xchacha20-poly1305`, `chacha20-poly1305` | [foxtrot](https://github.com/alleato-llc/foxtrot), the sibling from-scratch ChaCha-Poly1305 |
| `threefish-256`, `-512`, `-1024` | [dorado](https://github.com/alleato-llc/dorado), the sibling Threefish container (Skein-512 MAC) |
| `none` | not encrypted |

The password also decides *where* the note is placed and whitens its bytes, so
without it the note cannot be located, only suspected. That key is salted per
image: by a random-looking value stored with a `meta` note, by the image's
own pixels for `lsb`, and only by the image's size for `robust`, since
nothing finer survives a lossy encode exactly. Two `robust` images of the
same size under one password therefore share their placement key.

`--cipher none` takes no password: one would only scatter an unencrypted
note under a stream that repeats for every note it hides. Anyone with
katydid can read such a note.

An image is read by the release of katydid that wrote it. Each release's
entry in [CHANGELOG.md](CHANGELOG.md) says whether images from the release
before still read.

## The command line

```sh
katydid hide photo.jpg -f plans.pdf -o out.avif     # hide a file, write lossy AVIF
katydid hide photo.png -m meta -c threefish-512     # container mode, dorado cipher
echo "from a pipe" | katydid hide photo.png --cipher none
katydid reveal out.avif                             # a hidden file is saved under its own name
katydid reveal photo-copy.png -o note.txt               # or wherever you say ("-" for stdout)
katydid list                                        # formats, modes, ciphers, KDF presets
```

The password comes from the prompt, `KATYDID_PASSWORD`, or `--password-file`;
`--password` works but is visible in the process list. Results go to stdout
and everything else to stderr; a revealed note printed to a terminal has its
control characters shown as escapes rather than obeyed (piped, it is exact),
and one saved to a file is readable by you alone. `hide`, `reveal`, `remove`
and `inspect` take `--json`. Nothing is overwritten without `--force`, and the cover is
never overwritten at all; the one way to replace an image is to ask for it
by name with `remove --in-place`. Output is written atomically: an interrupted run leaves
the old file or none, never half an image.

A damaged image can keep a decoder busy without end, so decoding is given
up on after 30 seconds. `--decode-timeout SECONDS` changes that for one
command and `KATYDID_DECODE_TIMEOUT` for all three frontends; `0` means no
limit. In the TUI and the window, which keep running, an abandoned decoder
goes on using a processor core until you quit.

## With an AI agent

The repository ships a skill for agents that read them, such as Claude Code:
[`.claude/skills/katydid`](.claude/skills/katydid/SKILL.md). It teaches the
agent to hide, reveal, remove and inspect notes with the `katydid` command
line, including the parts that are easy to get wrong unattended: there is no
password prompt without a terminal, so the password has to come from
`KATYDID_PASSWORD` or `--password-file`, and a wrong password looks exactly
like an empty image. For Rust code it points to
[`references/library.md`](.claude/skills/katydid/references/library.md), a
guide to the `katydid-core` library: depending on it, the calls and options,
and the errors to match.

Claude Code picks the skill up by itself inside this repository. To use it
elsewhere, copy the `katydid` folder into `~/.claude/skills/`.

## The terminal UI

`katydid tui` has four forms (Hide, Reveal, Remove, Inspect). Tab or the arrow keys
move between fields, left and right change a choice, Enter runs, F1 to F4
switch forms, Esc quits. Only the options the chosen mode uses are shown.

## The window

![The Reveal screen in the dark appearance, showing a recovered note](web/public/screenshots/reveal-dark.png)

Download it from the
[latest release](https://github.com/alleato-llc/katydid/releases): a signed
`katydid.dmg` for every Mac, or a single portable program for Windows or
Linux (`katydid-gui-<os>-<arch>`, unsigned; on Linux, mark it executable).
Each has everything it needs built in, AVIF decoding included. Or build it
yourself (see [Building](#building)).

`katydid-gui` looks like a macOS app: Apple's system colors and bordered
fields. "Appearance" follows the system's light or dark by default, or
keeps to Light or Dark; "Accent color" is the system's blue unless you pick
another; "Translucency" sets how much of the system's frosted material shows
through the window, from 0% (solid) to 100%. Until you move it, it uses the
appearance's own amount: 28% in dark, 60% in light. All three are remembered.
The preview pane shows the image and, while hiding, how much of its capacity
the note will use.

Drop an image anywhere on the window and it is loaded on all three tabs at
once: as the cover to hide in, and as the image to reveal from or remove
from. "Output format" is the format of the image that gets written. It follows
the cover until you change it, and it need not be the cover's: a JPEG cover
can be written as a PNG to use the lossless mode.

The Reveal tab says what an image gives away before any password is typed:
that it holds a note needing no password, that something is stored in its
container (which may be a note), or that nothing shows. The last is not
"nothing is there": a note in the pixels under a password cannot be
detected without it.

On macOS the window draws its own title bar, in the app's colors, with the
system's close, minimize and zoom buttons and the app's icon; drag it to move
the window, double-click it to zoom. The window background, title bar
included, is the system's own frosted material, tinted with the window's
color and made light or dark to match the appearance. Set "Translucency" to 0%
for a painted, opaque window; it changes at once. The material does not appear in the
screenshots here, which are captured from the app's own framebuffer.
`KATYDID_NATIVE_LOG=1` prints whether the material was applied.

## Building

katydid builds against three sibling checkouts, side by side with it:

- [`../rime`](https://github.com/alleato-llc/rime), the GUI component kit.
  It needs the macOS appearance and accent colors, native-shaped controls,
  the drawn title bar, window chrome and test harness (rime commit `65f9d8d`
  or later).
- [`../dorado`](https://github.com/alleato-llc/dorado) and
  [`../foxtrot`](https://github.com/alleato-llc/foxtrot), for their ciphers.

It also needs the system `dav1d` library for AVIF decoding
(`brew install dav1d`). libjxl is optional and is not needed to build; see
[JPEG XL](#jpeg-xl).

```sh
cargo build --release          # target/release/katydid and katydid-gui
cargo test --workspace         # engine, CLI, TUI and GUI suites
```

CI (`.github/workflows/ci.yml`) runs format, clippy and the tests on macOS,
and builds the landing page.

No image to hand? This draws one (a generated dusk landscape):

```sh
cargo run -p katydid-core --example sample_cover -- target/sample/dusk.png
```

`scripts/screenshots.sh` rebuilds the app screenshots (used here and on the
landing page): `scripts/screenshots.sh photo.jpg` shows your photo in them,
and without one it uses this generated image. The photo is copied under
`target/sample/`, never into the repository.

The icon (a katydid hiding among leaves) has one source,
`web/public/favicon.svg`: the landing page serves it, and the desktop app
embeds it for its header, window and Dock. After changing it, run
`scripts/icon.sh` to render the PNG copy that iPhones and iPads use.

## Layout

- `crates/katydid-core`: the engine (`hide`, `reveal`, `remove`, `inspect`), and above
  it the layer all three frontends share: `files` (validation and the
  overwrite rules), `report` (the wording of results) and `storage` (the
  sink that writes files).
- `crates/katydid-cli`: the `katydid` binary: arguments, a router, one
  handler per subcommand, and an output renderer.
- `crates/katydid-tui`: the terminal UI (ratatui), run as `katydid tui`.
- `crates/katydid-gui`: the `katydid-gui` window (iced, on the `rime` kit),
  with the icon drawn from `web/public/favicon.svg`.
- `crates/katydid-jxl`: the run-time binding to libjxl's encoder.
- `crates/katydid-fixtures`: test-only helpers shared by the crates above.
- `web`: the landing page (Astro). `cd web && npm install && npm run dev`.
- `.claude/skills/katydid`: the agent skill for the command line and the
  library (see [With an AI agent](#with-an-ai-agent)).

Adding an image format means implementing one trait; see
`crates/katydid-core/src/codec/mod.rs`. `CLAUDE.md` lists what must stay true
when changing the code, and `CHANGELOG.md` records each release, including
whether images from the release before still read.

## License

MIT. See [LICENSE](LICENSE).
