#!/bin/bash
# Runs the cloud tests against the real server code, with a stand-in for
# Google. Needs `npm ci` in apps/worker. Arguments go to the test runner.
set -eu
cd "$(dirname "$0")"
mkdir -p ../web/dist # the worker serves it, and refuses to start without it
if curl -sf http://localhost:8787/api/health >/dev/null; then
  echo "Something already runs on port 8787. Stop it first."
  exit 1
fi
cargo test --locked --no-run

# Each job gets a process group, because wrangler starts processes of its own.
set -m
node ../web/e2e/fake-google.mjs &
google=$!
(cd ../worker && exec npm run dev:e2e) >target/worker.log 2>&1 &
worker=$!
trap 'kill -- "-$google" "-$worker" 2>/dev/null || true' EXIT

for _ in $(seq 120); do
  curl -sf http://localhost:8787/api/health >/dev/null && break
  sleep 0.5
done
curl -sf http://localhost:8787/api/health >/dev/null || { cat target/worker.log; exit 1; }
LIGMA_SERVER=http://localhost:8787 cargo test --locked cloud -- --ignored --test-threads=1 "$@"
