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

# The Quick Look extensions show the drawing in Finder: as the icon of a
# document, and when the space bar is pressed.
extension() {
  kind="$1" point="$2" framework="$3"
  appex="$app/Contents/PlugIns/$kind.appex"
  mkdir -p "$appex/Contents/MacOS"
  sed -e "s/KIND/$kind/g" -e "s/POINT/$point/" mac/quicklook/Info.plist > "$appex/Contents/Info.plist"
  built=""
  # The same processors as the app itself.
  for arch in $(lipo -archs "$binary"); do
    xcrun swiftc -O -swift-version 5 -parse-as-library -application-extension -module-name "$kind" \
      -target "$arch-apple-macos13.0" -framework AppKit -framework "$framework" -Xlinker -e -Xlinker _NSExtensionMain \
      mac/quicklook/Drawing.swift "mac/quicklook/$kind.swift" -o "$work/$kind-$arch"
    built="$built $work/$kind-$arch"
  done
  # shellcheck disable=SC2086 # a list of files without spaces in their names
  lipo -create $built -output "$appex/Contents/MacOS/$kind"
}
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
extension Thumbnail com.apple.quicklook.thumbnail QuickLookThumbnailing
extension Preview com.apple.quicklook.preview QuickLookUI

for plist in "$app/Contents/Info.plist" "$app"/Contents/PlugIns/*/Contents/Info.plist; do
  if [ -n "${LIGMA_VERSION:-}" ]; then
    # macOS only takes numbers here, so 0.2.0-beta.1 shows as 0.2.0.
    plutil -replace CFBundleShortVersionString -string "${LIGMA_VERSION%%-*}" "$plist"
  fi
  if [ -n "${LIGMA_BUILD:-}" ]; then
    plutil -replace CFBundleVersion -string "$LIGMA_BUILD" "$plist"
  fi
done

# Small sizes have a drawing of their own, without the details.
icon() {
  icons="$work/$2.iconset"
  mkdir -p "$icons"
  for size in 16 32 128 256 512; do
    for scale in 1 2; do
      pixels=$((size * scale))
      from="mac/$1.png" name="icon_${size}x${size}"
      [ "$size" -gt 32 ] || from="mac/$1-small.png"
      [ "$scale" = 1 ] || name="$name@2x"
      sips -z $pixels $pixels "$from" --out "$icons/$name.png" >/dev/null
    done
  done
  iconutil -c icns "$icons" -o "$app/Contents/Resources/$2.icns"
}
icon icon Ligma
icon document Document

# Extensions have to be signed first, and only run in a sandbox.
sign() {
  if [ -n "${SIGN_IDENTITY:-}" ]; then
    # Apple only notarizes apps with the hardened runtime and a timestamp.
    codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$@"
  else
    # Signed for this Mac only. Sharing the app needs a Developer ID.
    codesign --force --sign - "$@"
  fi
}
for appex in "$app"/Contents/PlugIns/*.appex; do
  sign --entitlements mac/quicklook/Sandbox.entitlements "$appex"
done
sign "$app"
echo "Built apps/desktop/$app"
