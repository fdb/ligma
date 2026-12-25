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
  keys 'get value of text fields of splitter groups of sheets of windows of process "ligma"' || true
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

# Waits up to 20 seconds for a dialog. A busy Mac can take longer than a fixed
# pause, and whatever is typed before then goes to the canvas.
wait_for_dialog() {
  for _ in $(seq 40); do
    [ "$(dialog)" = true ] && sleep 1 && return
    sleep 0.5
  done
  fail "the $1 dialog did not show"
}

# Names the file and confirms. The dialog ignores Return while it is still
# taking in the name, so press it again for as long as the dialog stays open.
name_and_confirm() {
  keys "keystroke \"$1\""
  for _ in $(seq 5); do
    sleep 1
    [ "$(dialog)" = true ] || return 0
    keys 'key code 36'
  done
}

open -a "$app" "$PWD/Demo.ligma"
sleep 10
pgrep -x ligma >/dev/null || fail "the app is not running"
screencapture -x screen.png
keys 'set frontmost of process "ligma" to true'

keys 'keystroke "s" using {command down, shift down}'
wait_for_dialog Save
screencapture -x save.png
name_and_confirm Saved
wait_for Saved.ligma

# One layer: several would be exported to a folder.
keys 'keystroke "a" using command down'
keys 'key code 48'
keys 'keystroke "e" using {command down, shift down}'
wait_for_dialog Export
name_and_confirm Exported
wait_for Exported.png

sleep 1
keys 'keystroke "o" using command down'
wait_for_dialog Open
screencapture -x open.png
echo "ok: the Open dialog shows"
keys 'key code 53'
pkill -x ligma
