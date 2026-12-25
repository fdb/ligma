#!/bin/sh
# Packs a built app in a disk image: build.sh Ligma.app Ligma.dmg
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
LIGMA_APP="$(cd "$1" && pwd)"
export LIGMA_APP LIGMA_DMG="$here"
tools="$(mktemp -d)"
trap 'rm -rf "$tools"' EXIT
python3 -m venv "$tools"
"$tools/bin/pip" install --quiet --disable-pip-version-check --only-binary :all: --require-hashes -r "$here/requirements.txt"
rm -f "$2"
# The system now and then finds the new volume busy; another try works.
for try in 1 2 3; do
  "$tools/bin/dmgbuild" -s "$here/settings.py" Ligma "$2" && exit 0
  [ "$try" -lt 3 ] || exit 1
  rm -f "$2"
  sleep 5
done
