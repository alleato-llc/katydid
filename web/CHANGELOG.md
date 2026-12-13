# Changelog - web

Changes to the **landing page only** (`web/`, the Astro site). Site conventions
are in [web/CLAUDE.md](CLAUDE.md). Format:
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- The landing page, on the same stack and stylesheet structure as the sibling
  foxtrot and dorado sites, and in dorado's theme (sand and teal, deep sea and
  aqua, gold accent): a hero with a theme-matched screenshot of the
  desktop window, the three frontends (with the terminal UI shown as text),
  the three embedding modes as a table with measured capacities, the ciphers,
  how a note is processed, how it is tested, and how to build it.
- Four generated screenshots in `public/screenshots/`, rebuilt by
  `../scripts/screenshots.sh`.

### Changed

- The screenshots show the macOS look (the drawn title bar, Appearance,
  Accent color and Translucency) and a photo in place of the generated
  cover; the Hide screen shows a JPEG cover in the lossy mode. The desktop
  card mentions the accent color and the translucency slider.

- Examples follow the new default: a PNG cover writes `photo-copy.png`. The
  desktop card mentions drag and drop and the Reveal tab's hint.

- JPEG XL joins the page as the sixth format: the title, hero, modes table
  and fine print, with the condition that writing it needs libjxl at run
  time.

- "How we know it works" gained the decode deadline, the property tests,
  the independent check of output images, and removal. The frontend cards
  name the remove job.
- PNG, JPEG and TIFF are output formats now: the title, hero, modes table and
  its fine print name all five, with each format's limits (no `lsb` for JPEG or
  AVIF, no `robust` for PNG or TIFF, JPEG flattens transparency over white). The
  screenshots were regenerated for the Format control, now a
  dropdown, and the window's shorter subtitle.

- "How it works" gained a flow diagram of the hide and reveal paths side by
  side (stacked on a narrow screen), and a "Taking a note back out" part for
  the new `remove` command and Remove tab, with what removal costs in each
  mode. The terminal UI block shows the fourth tab, and the screenshots were
  regenerated for the window's third tab.

- A Compression section: the five choices as cards, with sizes measured on
  one sample, a real report line, and the rule that a named algorithm is used
  as asked. The page also says compression is the user's choice in the "How
  it works" steps. The terminal UI
  block gained its Compression row, and the screenshots were regenerated at
  the window's new height (1620 x 1230).
- A "Any data, and it knows what it is" section for the note's recorded type
  (text or file, detection, `--type`, the label-not-guarantee rule), with real
  output. Overhead figures moved from 72-246 to 73-247 bytes, the type's one
  byte, and the terminal block gained its Type row.
- The quoted command output matches the CLI's new report wording, which is now
  the same sentences the TUI and GUI show.
- Compression is described as it now works: a one-pass default (Brotli) or a
  named algorithm, with no mode that tries several. It is its own step in
  "How it works", between packing and encryption. The hero caption no longer
  explains that the sample picture is generated.
