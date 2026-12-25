#!/bin/bash
# Signs a built Ligma.app in through the real browser, and checks that the
# session is in the real Keychain and still works after a restart. Uses a
# local server and a stand-in for Google. Needs `npm ci` in apps/worker.
# Usage: check-cloud.sh Ligma.app FOLDER   (the folder receives the pictures)
set -eu
app="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$2"
cd "$2"
server=http://localhost:8787
service="com.enigmeta.ligma ($server)"
kept="$HOME/Library/Application Support/Ligma/Cloud/localhost-8787"
if [ -e "$kept" ]; then
  echo "$kept exists. Remove it first."
  exit 1
fi

keys() { osascript -e "tell application \"System Events\" to $1"; }

fail() {
  echo "FAILED: $1"
  screencapture -x cloud-failed.png || true
  find "$kept" -type f || true
  tail -20 cloud-worker.log || true
  exit 1
}

# Waits up to 30 seconds for a command to work.
until_ok() {
  local what="$1"
  shift
  for _ in $(seq 60); do
    "$@" >/dev/null 2>&1 && echo "ok: $what" && return
    sleep 0.5
  done
  fail "$what"
}

launch() {
  open -a "$app" --env "LIGMA_SERVER=$server" "$@"
  until_ok "the app runs" pgrep -x ligma
  sleep 5
  keys 'set frontmost of process "ligma" to true'
}

# The version of the one cloud file, as far as the server confirmed it.
version() { sed -E 's/.*"version":([0-9]+).*/\1/' "$kept"/*/files/*/state.json; }
newer_than() { [ "$(version)" -gt "$1" ]; }
all_sent() { grep -q '"ours":null' "$kept"/*/files/*/state.json; }

set -m
mkdir -p "$here/../../web/dist"
FAKE_GOOGLE_ACCOUNT=alice node "$here/../../web/e2e/fake-google.mjs" &
google=$!
(cd "$here/../../worker" && exec npm run dev:e2e) >cloud-worker.log 2>&1 &
worker=$!
trap 'pkill -x ligma || true; kill -- "-$google" "-$worker" 2>/dev/null || true' EXIT
until_ok "the server runs" curl -sf "$server/api/health"

cp "$here/../demo.json" Cloud.ligma
launch "$PWD/Cloud.ligma"
keys 'keystroke "o" using {command down, shift down}'
sleep 1
screencapture -x cloud-sign-in.png
keys 'key code 36' # Sign in with Google
until_ok "the browser signed in" test -s "$kept/account.json"
until_ok "the session is in the Keychain" security find-generic-password -s "$service"
sleep 2
screencapture -x cloud-files.png

keys 'set frontmost of process "ligma" to true'
keys 'key code 53'
sleep 1
keys 'click menu item "Save to Cloud…" of menu "File" of menu bar 1 of process "ligma"'
sleep 1
keys 'keystroke "On a Mac"'
keys 'key code 36'
until_ok "the document is in the cloud" newer_than 0
until_ok "nothing is left to send" all_sent
screencapture -x cloud-saved.png
keys 'keystroke "q" using command down'
until_ok "the app quits" bash -c '! pgrep -x ligma'

# The Keychain has to give the session back to the same app, unasked.
before="$(version)"
launch
keys 'keystroke "o" using {command down, shift down}'
sleep 3
screencapture -x cloud-again.png
keys 'key code 53'
sleep 1
keys 'click menu item "Save to Cloud…" of menu "File" of menu bar 1 of process "ligma"'
sleep 1
keys 'keystroke "Second"'
keys 'key code 36'
two_files() { [ "$(ls "$kept"/*/files | wc -l)" -eq 2 ]; }
until_ok "the session survives a restart" two_files
[ "$before" -gt 0 ]
security delete-generic-password -s "$service" >/dev/null
