# Changelog

What changed in each release of katydid. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

An image is read by the release that wrote it. Every release says whether
images written by the release before it still read:

- **Image format: compatible.** Images from the previous release reveal and
  remove as before.
- **Image format: breaking.** Images from the previous release no longer
  read. Keep that release's binary to read them.

The image format is everything that decides whether an image reads: the
frame layout, the cipher codes, how the stego key is derived, where each
carrier puts its bits, and the error correction.

## [Unreleased]

**Image format: breaking.** Notes hidden by earlier builds no longer read.

### Added

- Releases: the desktop app ships as a signed, notarized universal macOS
  `katydid.dmg` and portable Linux and Windows binaries (x86-64 and ARM64),
  built and published by salpa (`salpa-release.yaml`,
  `.github/workflows/release.yml`), with dav1d linked in statically. The
  signed macOS app cannot load libjxl, so it writes no JPEG XL. A release
  build on Windows opens no console window behind the app.
- The landing page's hero offers the download for the visitor's platform.

### Security

- A password guess now costs the Argon2id preset the note was hidden with.
  The key that places the note is what a guess is tested against, and it
  was always paid at the light cost, so choosing standard or strong added
  nothing. It is now derived at the chosen preset, and revealing tries
  light, standard and strong in turn.
- The key that places a note is salted per image instead of by one salt
  shared by every katydid image, so a dictionary cannot be computed once
  for all of them. `meta` notes carry a salt in their blob, `lsb` notes are
  salted by the image's own pixels, and `robust` notes only by the image's
  size, since nothing finer survives a lossy encode exactly.
- Two notes under one password no longer share a whitening stream, so they
  cannot be linked by their first bytes.
- The `robust` mode shifts each block's grid by a secret offset. Before, the
  grid was public, and marked blocks could be found without the password by
  how many block averages sat on it.
- Cipher `none` no longer takes a password. With one, two notes under that
  password could be XORed to recover their text.
- Opening an image can no longer make katydid run an expensive Argon2id:
  a frame that claims a cipher is never decrypted without a password, and
  only the three preset costs are accepted.
- A revealed note printed to a terminal has its control characters and
  bidirectional overrides shown as escapes rather than obeyed, in the CLI and
  the TUI. Piped output is unchanged. File names stored in a note lose
  bidirectional overrides too.
- Revealed notes are saved readable by their owner alone, and the temporary
  file behind every atomic write gets a random name and is never opened if
  something is already there.

### Removed

- `--kdf-memory` and `--kdf-time`. Revealing has to try each possible cost,
  so only the light, standard and strong presets remain.

### Changed

- The window has one look, macOS's, shared with the other apps built on
  rime. Its "Theme" menu is gone: "Appearance" chooses System, Light or
  Dark, and "Accent color" the accent (blue by default, as before). A theme
  saved by an earlier build opens as the appearance nearest to it.
- The system's frosted window material is used in every appearance, not
  only under System, and turns light or dark to match a chosen one. A
  "Translucency" slider sets how much of it shows through, from 0% (an
  opaque window) to 100%; until it is moved, the appearance's own amount
  (28% dark, 60% light) applies.
- On macOS the window draws its own title bar, with the system's own
  buttons at its left and the app's icon at its right. The material is
  tinted with the window's color, so a dark window stays dark over a light
  desktop.
- A wrong password takes about a second to report, since every preset is
  tried. A note hidden at strong takes as long to open.
