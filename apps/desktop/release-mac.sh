#!/bin/sh
# Builds a signed, notarized disk image: ./release-mac.sh Ligma.dmg
#
# Needs SIGN_IDENTITY (a "Developer ID Application" identity in the keychain)
# and an App Store Connect API key in ASC_KEY_FILE, ASC_KEY_ID and
# ASC_ISSUER_ID. Also takes the optional variables of bundle-mac.sh.
set -eu
: "${SIGN_IDENTITY:?}" "${ASC_KEY_FILE:?}" "${ASC_KEY_ID:?}" "${ASC_ISSUER_ID:?}"
case "$1" in /*) dmg="$1" ;; *) dmg="$PWD/$1" ;; esac
cd "$(dirname "$0")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Asks Apple to check a file. notarytool can exit with 0 for a file that Apple
# refused, so read the answer, and print Apple's reasons if it is a no.
notarize() {
  xcrun notarytool submit "$1" --key "$ASC_KEY_FILE" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" \
    --wait --timeout 25m --output-format json > "$work/answer.json" || { cat "$work/answer.json"; exit 1; }
  if [ "$(plutil -extract status raw "$work/answer.json")" != Accepted ]; then
    cat "$work/answer.json"
    xcrun notarytool log "$(plutil -extract id raw "$work/answer.json")" \
      --key "$ASC_KEY_FILE" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID"
    exit 1
  fi
}

./bundle-mac.sh
app="target/Ligma.app"

# The app gets its own ticket, so that it also opens offline once it has been
# copied out of the disk image.
ditto -c -k --keepParent "$app" "$work/Ligma.zip"
notarize "$work/Ligma.zip"
xcrun stapler staple "$app"

mkdir "$work/image"
ditto "$app" "$work/image/Ligma.app"
ln -s /Applications "$work/image/Applications"
rm -f "$dmg"
# hdiutil now and then finds its own volume busy; a second try works.
for try in 1 2 3; do
  hdiutil create -volname Ligma -srcfolder "$work/image" -fs HFS+ -format UDZO -ov "$dmg" && break
  [ "$try" -lt 3 ] || exit 1
  sleep 5
done
codesign --force --timestamp --sign "$SIGN_IDENTITY" "$dmg"
notarize "$dmg"
xcrun stapler staple "$dmg"

# What a Mac checks when somebody opens the download.
codesign --verify --strict --verbose=2 "$app"
spctl --assess --type execute --verbose=2 "$app"
spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
echo "Built $dmg"
