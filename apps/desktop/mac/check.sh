#!/bin/bash
# Opens a document in a built Ligma.app and saves, exports and opens through
# the real macOS dialogs, which no headless test reaches.
# Usage: check.sh Ligma.app FOLDER   (the folder receives the files and pictures)
set -eu
app="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
mkdir -p "$2"
cd "$2"
rm -f Saved.ligma Exported.png
cp "$(dirname "$app")/../demo.json" Demo.ligma

keys() { osascript -e "tell application \"System Events\" to $1"; }

fail() {
  echo "FAILED: $1"
  screencapture -x failed.png || true
  keys 'get {name, role description} of windows of process "ligma"' || true
  keys 'get {name, role description} of sheets of windows of process "ligma"' || true
  pkill -x ligma || true
  exit 1
}

# Waits up to 20 seconds for a file with something in it.
wait_for() {
  for _ in $(seq 40); do
    [ -s "$1" ] && echo "ok: $1" && return
    sleep 0.5
  done
  fail "$1 was not written"
}

dialog() { keys 'get exists sheet 1 of window 1 of process "ligma"'; }

open -a "$app" "$PWD/Demo.ligma"
sleep 10
pgrep -x ligma >/dev/null || fail "the app is not running"
screencapture -x screen.png
keys 'set frontmost of process "ligma" to true'

keys 'keystroke "s" using {command down, shift down}'
sleep 3
screencapture -x save.png
keys 'keystroke "Saved"'
keys 'key code 36'
wait_for Saved.ligma

# One layer: several would be exported to a folder.
keys 'keystroke "a" using command down'
keys 'key code 48'
keys 'keystroke "e" using {command down, shift down}'
sleep 3
keys 'keystroke "Exported"'
keys 'key code 36'
wait_for Exported.png

sleep 1
keys 'keystroke "o" using command down'
sleep 3
screencapture -x open.png
[ "$(dialog)" = true ] || fail "the Open dialog did not show"
echo "ok: the Open dialog shows"
keys 'key code 53'
pkill -x ligma
