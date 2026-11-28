#!/bin/sh
# Render the raster copies of the app icon from its one source,
# web/public/favicon.svg.
#
# Nothing else needs generating: the landing page serves the SVG as is, and
# the desktop app embeds it and draws it at launch (crates/katydid-gui/src/
# icon.rs). The exception is iOS, which takes no SVG for a home-screen icon,
# so the page links a 180-pixel PNG drawn here with the app's own renderer.
#
# Run it after changing the SVG, and commit the PNG it writes.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

cargo run --quiet -p katydid-gui --example icon -- web/public/apple-touch-icon.png 180
echo "wrote web/public/apple-touch-icon.png"
