#!/bin/sh
# Builds Ligma.app and puts it in apps/desktop/target. Drag it to Applications.
#
# Releases set these; leave them out for a build of your own:
#   LIGMA_BINARY   an already built binary (absolute path), instead of building one
#   LIGMA_VERSION  the version to show, such as 0.2.0
#   LIGMA_BUILD    the build number, which has to go up with every release
#   SIGN_IDENTITY  the Developer ID to sign with
set -eu
cd "$(dirname "$0")"
if [ -n "${LIGMA_BINARY:-}" ]; then
  binary="$LIGMA_BINARY"
else
  cargo build --release
  binary="${CARGO_TARGET_DIR:-target}/release/ligma"
fi
app="target/Ligma.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/ligma"
chmod +x "$app/Contents/MacOS/ligma"
cp mac/Info.plist "$app/Contents/Info.plist"
if [ -n "${LIGMA_VERSION:-}" ]; then
  # macOS only takes numbers here, so 0.2.0-beta.1 shows as 0.2.0.
  plutil -replace CFBundleShortVersionString -string "${LIGMA_VERSION%%-*}" "$app/Contents/Info.plist"
fi
if [ -n "${LIGMA_BUILD:-}" ]; then
  plutil -replace CFBundleVersion -string "$LIGMA_BUILD" "$app/Contents/Info.plist"
fi

icons="$(mktemp -d)/Ligma.iconset"
mkdir -p "$icons"
for size in 16 32 128 256 512; do
  sips -z $size $size mac/icon.png --out "$icons/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) mac/icon.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/Ligma.icns"

if [ -n "${SIGN_IDENTITY:-}" ]; then
  # Apple only notarizes apps with the hardened runtime and a timestamp.
  codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$app"
else
  # Signed for this Mac only. Sharing the app needs a Developer ID.
  codesign --force --sign - "$app"
fi
echo "Built apps/desktop/$app"
