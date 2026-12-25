#!/bin/bash
# Checks what makes a built Ligma.app a Mac app: its menus, a window for each
# document, the question about unsaved changes, and the pictures in Finder.
# Usage: check-native.sh Ligma.app FOLDER   (the folder receives the pictures)
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
app="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
mkdir -p "$2"
cd "$2"

ui() { osascript -e "tell application \"System Events\" to tell process \"ligma\" to $1"; }
running() { pgrep -x ligma >/dev/null; }

fail() {
  echo "FAILED: $1"
  screencapture -x failed-native.png || true
  ui 'get {name, role, subrole} of windows' || true
  ui 'get name of buttons of windows' || true
  pkill -x ligma || true
  exit 1
}

# Tries a test for up to 20 seconds: a busy Mac needs more than a fixed pause.
until_true() {
  what="$1"; shift
  for _ in $(seq 40); do
    if "$@" 2>/dev/null; then echo "ok: $what"; return; fi
    sleep 0.5
  done
  fail "$what"
}

windows() { [ "$(ui 'get count of (windows whose subrole is "AXStandardWindow")')" = "$1" ]; }
titled() { ui 'get name of windows' | grep -q "$1"; }
enabled() { [ "$(ui "get enabled of menu item \"$2\" of menu 1 of menu bar item \"$1\" of menu bar 1")" = "$3" ]; }
asked() { ui 'get name of buttons of windows' | grep -q "Don.t Save"; }
answer() { ui "click (first button of (first window whose subrole is not \"AXStandardWindow\") whose name starts with \"$1\")" >/dev/null; }
not() { ! "$@"; }

echo "--- the bundle"
codesign --verify --deep --strict "$app" || fail "the signature"
plutil -lint "$app/Contents/Info.plist" "$app"/Contents/PlugIns/*/Contents/Info.plist
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"

echo "--- opening"
cp "$here/../demo.json" First.ligma
cp "$here/../looks.json" Second.ligma
# Both at once, as when they are selected in Finder.
open -a "$app" First.ligma Second.ligma
until_true "each document has a window" windows 2
until_true "the first one shows its name" titled First
until_true "the second one shows its name" titled Second
screencapture -x windows.png
open -a "$app" First.ligma
sleep 2
windows 2 || fail "a document that is open opened again"

echo "--- menus"
osascript - <<'SCRIPT' | tee menus.txt
tell application "System Events" to tell process "ligma"
  set out to ""
  repeat with top in menu bar items of menu bar 1
    set out to out & "[" & name of top & "]" & linefeed
    repeat with i in menu items of menu 1 of top
      set n to name of i
      if n is missing value then set n to "-"
      set k to value of attribute "AXMenuItemCmdChar" of i
      if k is missing value then set k to ""
      set out to out & "  " & n & " (" & k & ") " & enabled of i & linefeed
    end repeat
  end repeat
  return out
end tell
SCRIPT
# An item may be in two menus, but not twice in one.
twice="$(awk '/^\[/ {top = $0; next} !/^  - / {sub(/ \([^)]*\) (true|false)$/, ""); if (seen[top $0]++) print top $0}' menus.txt)"
[ -z "$twice" ] || fail "in a menu twice: $twice"
for menu in File Edit View Object Arrange Window Help; do
  grep -qx "\[$menu\]" menus.txt || fail "there is no $menu menu"
done
echo "ok: the menus"

echo "--- closing"
ui 'set frontmost to true'
ui 'keystroke "a" using command down'
until_true "a selection can be grouped" enabled Object "Group Selection" true
ui 'keystroke "d" using command down'
sleep 1
ui 'keystroke "w" using command down'
until_true "the system asks about changes" asked
screencapture -x question.png
answer Cancel
until_true "Cancel keeps the window" windows 2
ui 'keystroke "w" using command down'
until_true "it asks again" asked
answer "Don"
until_true "the window closes" windows 1
ui 'keystroke "w" using command down'
until_true "the last window closes" windows 0
sleep 2
running || fail "the app ended with its last window"
until_true "New works without a window" enabled File New true
until_true "Save doesn't" enabled File Save false
ui 'click menu item "New" of menu 1 of menu bar item "File" of menu bar 1' >/dev/null
until_true "New opens a window" windows 1
ui 'keystroke "w" using command down'
until_true "which closes" windows 0
open -a "$app" Second.ligma
until_true "a file opens without a window" titled Second

echo "--- the file on disk"
mkdir -p Folder
mv Second.ligma Folder/Moved.ligma
until_true "a file that moves is followed" titled Moved
sed -i '' 's/Card screen/Elsewhere/' Folder/Moved.ligma
sleep 5
ui 'keystroke "a" using command down'
ui 'keystroke "d" using command down'
sleep 1
ui 'keystroke "s" using command down'
both() { grep -q '"preview"' Folder/Moved.ligma && grep -q Elsewhere Folder/Moved.ligma; }
until_true "a change made on disk survives saving" both
[ ! -e Second.ligma ] || fail "saving made a second file"
mv Folder/Moved.ligma Again.ligma
until_true "it is followed after saving too" titled Again
screencapture -x followed.png

echo "--- quitting"
ui 'keystroke "a" using command down'
ui 'keystroke "d" using command down'
sleep 1
ui 'keystroke "q" using command down'
until_true "quitting asks too" asked
answer "Don"
until_true "the app ends" not running
place="$HOME/Library/Application Support/Ligma/Window.json"
[ -s "$place" ] || fail "the window's place is forgotten"
cat "$place"; echo

echo "--- Quick Look"
pluginkit -m -v -i com.enigmeta.ligma.Thumbnail || true
pluginkit -m -v -i com.enigmeta.ligma.Preview || true
# Saved by the app itself, in check.sh.
[ -s Saved.ligma ] || fail "run check.sh first"
xcrun swift "$here/quicklook/check.swift" "$PWD/Saved.ligma" "$PWD/thumbnail.png" || fail "no thumbnail"
