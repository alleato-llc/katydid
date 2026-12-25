#!/bin/sh
# Render the raster copies of the app icon from its one source,
# web/public/favicon.svg.
#
# Nothing else needs generating: the landing page serves the SVG as is, and
# the desktop app embeds it and draws it at launch (crates/katydid-gui/src/
# icon.rs). The exceptions: iOS takes no SVG for a home-screen icon, so the
# page links a 180-pixel PNG; and the macOS release bundles an .icns
# (crates/katydid-gui/packaging/AppIcon.icns, for the Finder and the Dock
# before launch). Both are drawn here with the app's own renderer.
#
# Run it after changing the SVG, and commit what it writes. The .icns needs
# macOS (iconutil).
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

cargo run --quiet -p katydid-gui --example icon -- web/public/apple-touch-icon.png 180
echo "wrote web/public/apple-touch-icon.png"

cargo build --quiet -p katydid-gui --example icon
set_dir=target/AppIcon.iconset
rm -rf "$set_dir"
mkdir -p "$set_dir" crates/katydid-gui/packaging
for size in 16 32 128 256 512; do
  target/debug/examples/icon "$set_dir/icon_${size}x${size}.png" "$size"
  target/debug/examples/icon "$set_dir/icon_${size}x${size}@2x.png" $((size * 2))
done
iconutil -c icns "$set_dir" -o crates/katydid-gui/packaging/AppIcon.icns
echo "wrote crates/katydid-gui/packaging/AppIcon.icns"
