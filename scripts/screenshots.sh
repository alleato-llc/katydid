#!/bin/sh
# Regenerate the README screenshots in docs/screenshots/.
#
# Draws the sample cover, hides a note in it, and captures the window's Hide
# and Reveal screens with the KATYDID_SHOT harness. Everything intermediate
# goes under target/sample/, which git ignores; only the two PNGs change.
#
# The captures are taken from inside target/sample/ with relative paths, so
# the path fields in the pictures read "Pictures/dusk.png" rather than
# someone's home directory.
#
# macOS only: the downscale uses `sips`, and the window needs a GPU.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
work="$root/target/sample"
shots="$root/docs/screenshots"
password=pw

cd "$root"
cargo build --quiet -p katydid-cli -p katydid-gui
cargo run --quiet -p katydid-core --example sample_cover -- "$work/Pictures/dusk.png"

KATYDID_PASSWORD=$password "$root/target/debug/katydid" hide "$work/Pictures/dusk.png" \
    --text "Meet at the old oak at noon. Bring the ledger." --kdf light --force

cd "$work"
gui="$root/target/debug/katydid-gui"
KATYDID_SHOT="$shots/hide-light.png" KATYDID_SHOT_APPEARANCE=light \
    KATYDID_SHOT_COVER=Pictures/dusk.png "$gui"
KATYDID_SHOT="$shots/reveal-dark.png" KATYDID_SHOT_APPEARANCE=dark KATYDID_SHOT_TAB=reveal \
    KATYDID_SHOT_IMAGE=Pictures/dusk.webp KATYDID_SHOT_PASSWORD=$password "$gui"

# The captures are at the display's pixel density; 1620 wide is plenty for a
# README and a quarter of the bytes.
for shot in hide-light reveal-dark; do
    sips --resampleWidth 1620 "$shots/$shot.png" >/dev/null
done
ls -l "$shots"
