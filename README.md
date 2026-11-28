# katydid

Hide notes in WebP and AVIF images, and read them back. One engine, three
frontends: a CLI, a terminal UI, and a desktop GUI.

A katydid is the insect that looks like a leaf.

![The Hide screen: a cover image, the note, format, mode and cipher, with a preview and capacity meter](web/public/screenshots/hide-light.png)

```sh
katydid hide photo.png -t "meet at noon"     # -> photo.webp (prompts for a password)
katydid reveal photo.webp                    # prints the note
katydid inspect photo.png                    # how much fits, per mode
katydid tui                                  # the same, as forms in the terminal
katydid-gui                                  # the same, in a window with a preview
```

A note is text or a whole file (its name is kept and restored). Covers can be
WebP, AVIF, PNG or JPEG; the output is WebP or AVIF.

> Steganography hides *that* a note exists from someone looking at the image.
> It does not replace the encryption underneath, and statistical analysis can
> detect any of these methods. The foxtrot and dorado ciphers are educational
> and unaudited; AES-256-GCM is the default for that reason.

## Modes

| mode | where the note lives | output | capacity (1200 x 900 image) | survives |
|---|---|---|---|---|
| `lsb` | lowest bit(s) of each color value, in password-keyed order | lossless WebP | 405,000 bytes (x2 with `--bits 2`) | lossless copies only |
| `robust` | brightness of small blocks, with Reed-Solomon error correction | lossy WebP or AVIF | 6,831 / 1,666 / 407 bytes at strength 1 / 2 / 3 | its own lossy encoding |
| `meta` | a container chunk (WebP) or `free` box (AVIF) beside the image data | the cover's bytes, untouched | unlimited | byte-exact copies |

- **`lsb`** changes each color value by at most 1 (3 with two bits). It is not
  available for AVIF: the Rust AV1 encoder has no true lossless mode, so the
  pixels would not come back exactly.
- **`robust`** is what "lossy" means here. The writer encodes, decodes its own
  output, and checks the note reads back; if not, it raises strength, then
  quality, and tells you. It is built to survive that one encode, not another
  round of re-compression, resizing or cropping by someone else.
- **`meta`** changes no pixel and works on any existing WebP/AVIF, but anyone
  who lists the file's chunks can see something extra is there, and tools that
  rewrite the file drop it.

`reveal` needs no options: it tries every mode and setting, and reads the
cipher and its Argon2id cost from the note. A wrong password and an image
with nothing in it give the same answer, on purpose.

## Compression

A note is compressed before it is encrypted, and you choose how
(`--compress`, or the Compression control in the TUI and GUI):

| choice | what it does |
|---|---|
| `auto` (default) | tries all three algorithms and keeps the smallest result, or stores the note as it is when nothing helps |
| `deflate`, `zstd`, `brotli` | uses exactly that algorithm, even when it makes the note slightly larger |
| `none` | stores the bytes untouched |

A smaller note changes fewer pixels and leaves more room, so `auto` is the
right choice unless you have a reason. Every frontend reports what happened:

```
note: 530 bytes, 45 after Brotli (91% smaller)
```

The algorithm is recorded inside the encrypted note, so `reveal` needs no
flag. Already-compressed data (a JPEG, a zip) gains nothing and `auto` stores
it as it is. Each algorithm runs at its strongest setting; there is no level
to tune.

After compression, framing and encryption add 72 to 246 bytes depending on
the cipher. `katydid inspect` shows what a particular image holds.

## Encryption

Every cipher is keyed from the password with **Argon2id** (`--kdf light |
standard | strong`, or `--kdf-memory` / `--kdf-time`); the cost travels with
the note.

| `--cipher` | what |
|---|---|
| `aes-256-gcm` (default) | AES-256-GCM, RustCrypto |
| `xchacha20-poly1305`, `chacha20-poly1305` | [foxtrot](https://github.com/alleato-llc/foxtrot), the sibling from-scratch ChaCha-Poly1305 |
| `threefish-256`, `-512`, `-1024` | [dorado](https://github.com/alleato-llc/dorado), the sibling Threefish container (Skein-512 MAC) |
| `none` | not encrypted |

The password also decides *where* the note is placed and whitens its bytes, so
without it the note cannot be located, only suspected. With `--cipher none`
and no password, anyone with katydid can read it.

## The command line

```sh
katydid hide photo.jpg -f plans.pdf -o out.avif     # hide a file, write lossy AVIF
katydid hide photo.png -m meta -c threefish-512     # container mode, dorado cipher
echo "from a pipe" | katydid hide photo.png --cipher none
katydid reveal out.avif                             # a hidden file is saved under its own name
katydid reveal photo.webp -o note.txt               # or wherever you say ("-" for stdout)
katydid list                                        # formats, modes, ciphers, KDF presets
```

The password comes from the prompt, `KATYDID_PASSWORD`, or `--password-file`;
`--password` works but is visible in the process list. Results go to stdout
and everything else to stderr, and `hide`, `reveal` and `inspect` take
`--json`. Nothing is overwritten without `--force`, and the cover is never
overwritten at all.

## The terminal UI

`katydid tui` has three forms (Hide, Reveal, Inspect). Tab or the arrow keys
move between fields, left and right change a choice, Enter runs, F1 to F3
switch forms, Esc quits. Only the options the chosen mode uses are shown.

## The window

![The Reveal screen in the dark appearance, showing a recovered note](web/public/screenshots/reveal-dark.png)

`katydid-gui` follows the system's light or dark appearance by default (the
"System" theme: Apple's system colors, bordered fields, system blue). The
theme menu also offers every palette `rime` ships; the choice is remembered.
The preview pane shows the image and, while hiding, how much of its capacity
the note will use.

On macOS the window has no separate title bar: the header runs to the top
edge with the traffic lights over it, and dragging its empty space moves the
window. Under the System theme the window background is the system's own
frosted material rather than a painted color. Neither appears in the
screenshots here, which are captured from the app's own framebuffer.
`KATYDID_NATIVE_LOG=1` prints whether the material was applied.

## Building

katydid builds against three sibling checkouts, side by side with it:

- [`../rime`](https://github.com/alleato-llc/rime), the GUI component kit.
  It needs the macOS themes and native-shaped controls (rime commit
  `0ed77f4` or later).
- [`../dorado`](https://github.com/alleato-llc/dorado) and
  [`../foxtrot`](https://github.com/alleato-llc/foxtrot), for their ciphers.

It also needs the system `dav1d` library for AVIF decoding
(`brew install dav1d`).

```sh
cargo build --release          # target/release/katydid and katydid-gui
cargo test --workspace         # engine, CLI, TUI and GUI suites
```

No image to hand? This draws one (a generated dusk landscape, the picture in
the screenshots above):

```sh
cargo run -p katydid-core --example sample_cover -- target/sample/dusk.png
```

`scripts/screenshots.sh` rebuilds the app screenshots from it (used here and
on the landing page).

## Layout

- `crates/katydid-core`: the engine. `hide`, `reveal`, `inspect`.
- `crates/katydid-cli`: the `katydid` binary.
- `crates/katydid-tui`: the terminal UI (ratatui), run as `katydid tui`.
- `crates/katydid-gui`: the `katydid-gui` window (iced, on the `rime` kit).
- `web`: the landing page (Astro). `cd web && npm install && npm run dev`.

Adding an image format (PNG, JPEG) means implementing one trait; see
`crates/katydid-core/src/codec/mod.rs`. `CLAUDE.md` lists what must stay true
when changing the code, chiefly that the on-image format is a compatibility
contract.

## License

MIT. See [LICENSE](LICENSE).
