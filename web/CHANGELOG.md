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

- A Compression section: the five choices as cards, with sizes measured on
  one sample, a real report line, and the rule that a named algorithm is used
  as asked. The page also says compression is the user's choice in the "How
  it works" steps. The terminal UI
  block gained its Compression row, and the screenshots were regenerated at
  the window's new height (1620 x 1230).
