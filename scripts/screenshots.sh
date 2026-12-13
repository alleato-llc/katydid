#!/bin/sh
# Regenerate the app screenshots in web/public/screenshots/.
#
# The landing page shows each screen in the capture matching its theme, and
# the README uses two of the same files, so there are four: the Hide and
# Reveal screens, each in the light and the dark appearance.
#
# Usage: scripts/screenshots.sh [photo]
#
# With a photo (any format katydid reads), the window shows it; without one,
# it draws the generated sample cover. The photo is copied under
# target/sample/, never into the repo: no picture is committed, only the four
# captures, and those must show nothing of a third party's.
#
# Hides a note in a PNG copy of the cover (so the Reveal screen shows the
# lossless mode, which JPEG and AVIF lack) and captures the window with the
# KATYDID_SHOT harness. Everything intermediate goes under target/sample/,
# which git ignores; only the four PNGs change.
#
# The captures are taken from inside target/sample/ with relative paths, so
# the path fields in the pictures read "Pictures/..." rather than someone's
# home directory.
#
# macOS only: the downscale uses `sips`, and the window needs a GPU.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
work="$root/target/sample"
shots="$root/web/public/screenshots"
password=pw

cd "$root"
cargo build --quiet -p katydid-cli -p katydid-gui
mkdir -p "$work/Pictures"
if [ $# -gt 0 ]; then
    # A plain name in the picture, whatever the file was called.
    ext=$(printf '%s' "${1##*.}" | tr '[:upper:]' '[:lower:]')
    cover="Pictures/photo.$ext"
    cp "$1" "$work/$cover"
else
    cover=Pictures/dusk.png
    cargo run --quiet -p katydid-core --example sample_cover -- "$work/$cover"
fi
stem=${cover%.*}

KATYDID_PASSWORD=$password "$root/target/debug/katydid" hide "$work/$cover" \
    --out "$work/$stem-copy.png" \
    --text "Meet at the old oak at noon. Bring the ledger." --kdf light --force

cd "$work"
gui="$root/target/debug/katydid-gui"
for appearance in light dark; do
    KATYDID_SHOT="$shots/hide-$appearance.png" KATYDID_SHOT_APPEARANCE=$appearance \
        KATYDID_SHOT_COVER=$cover "$gui"
    KATYDID_SHOT="$shots/reveal-$appearance.png" KATYDID_SHOT_APPEARANCE=$appearance \
        KATYDID_SHOT_TAB=reveal KATYDID_SHOT_IMAGE=$stem-copy.png \
        KATYDID_SHOT_PASSWORD=$password "$gui"
done

# The captures are at the display's pixel density; 1620 wide is plenty for a
# web page and a quarter of the bytes.
for shot in hide-light hide-dark reveal-light reveal-dark; do
    sips --resampleWidth 1620 "$shots/$shot.png" >/dev/null
done
ls -l "$shots"
