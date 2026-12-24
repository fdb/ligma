#!/bin/sh
# Builds Ligma.app and puts it in apps/desktop/target. Drag it to Applications.
set -eu
cd "$(dirname "$0")"
cargo build --release
target="${CARGO_TARGET_DIR:-target}"
app="target/Ligma.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/release/ligma" "$app/Contents/MacOS/ligma"
cp mac/Info.plist "$app/Contents/Info.plist"

icons="$(mktemp -d)/Ligma.iconset"
mkdir -p "$icons"
for size in 16 32 128 256 512; do
  sips -z $size $size mac/icon.png --out "$icons/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) mac/icon.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/Ligma.icns"

# Signed for this Mac only. Sharing the app needs a Developer ID.
codesign --force --sign - "$app"
echo "Built apps/desktop/$app"
