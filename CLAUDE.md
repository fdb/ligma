# Ligma

A lightweight Figma. Rust core compiled to WASM (`crates/`), React
chrome (`apps/web`), Hono on Cloudflare Workers (`apps/worker`, D1 + R2).
Figma 1.0 feature scope only.

## Architecture rules

- Three crates, each depending only on the one before: `ligma-render` (model,
  geometry, text layout, drawing, SVG; no editing state), `ligma-editor`
  (tools, selection, undo, persistence) and `ligma-web` (wasm-bindgen
  wrapper). The first two contain no platform code: drawing goes through the
  `Painter` trait, which each platform implements.
- `apps/desktop` is the native app on Rune, in its own cargo workspace so the
  web build never fetches Rune. Every menu item, shortcut and button goes
  through `run` in `src/app.rs`. Rune is pre-release: it is pinned to a rev.
- In the desktop app every document window has its own `State`; `windows.rs`
  knows them all, opens and closes them, and moves something from one to the
  others. `menus.rs` tells the system about a window: menus, title bar, dialogs.
- `disk.rs` keeps an open local file in step with the disk: it follows a move,
  merges a change through `Engine::update`, and `save_to` never replaces a
  version nobody saw. Set `State.path` through `disk::settle_on`.
- The Quick Look extensions in `apps/desktop/mac/quicklook` read the picture at
  the end of a `.ligma` file, so `preview` has to stay the last key.
- `apps/desktop/src/cloud` syncs cloud files. The disk comes first, the server
  next: a change is kept in `store.rs` before it is sent. Network and disk
  work runs in `job`s, never on the UI thread. Nothing here may get in the way
  of local files or of working without an account.
- The look is "Precise": neutral grays with one blue, Inter, words for labels, a
  strict grid (a 72 px label column, two 72 px fields, 26 px rows), light and
  dark following the system. `design/look.css` is the only place for the app's
  own colours: the web imports it, `ligma_editor::theme` parses it for the
  canvas and the desktop app. The properties panel is always on the right and
  shows what fits the selection. Paper and artwork never change with the theme.
- The engine owns all document state, tools, camera, hit-testing, undo, and
  rendering. React forwards input events and reads scene snapshots (generation
  counter); it never mutates document data itself. React's copy is updated from
  `Engine::changes`, which sends only layers that changed. The web canvas is
  drawn when the generation changes, so `touch()` after anything visible;
  pictures and fonts that arrive call `drawAgain` (`apps/web/src/lib/redraw.ts`).
- The server treats documents as opaque, versioned JSON blobs: immutable R2
  objects (`docs/{id}/v{n}.json`) + a `current_version` pointer in D1. All
  content reads/writes go through one Durable Object per document (the
  future multiplayer authority); routes are `/` (file browser) and
  `/d/:id` (editor, TanStack Router).
- Every `/api/documents/:id…` route goes through `requireDocument` (role check
  in `apps/worker/src/access.ts`). A document without a `document_access` row
  predates accounts and is editable by link. `docs/cloud-api.md` is the
  contract for native apps: keep it current.
- `schema.sql` is re-run on the live database, so only add to it with
  `CREATE … IF NOT EXISTS`.
- A layer's `uid` identifies it across copies of a document, and merging relies
  on it: copies of a layer get a new one, moving or editing keeps it. `id` is
  only a short handle inside one engine. Saves send `If-Match`, and a refused
  one goes through `Engine::update` (`crates/ligma-editor/src/merge.rs`). A new
  `Node` property merges by itself; give it a label in `merge.rs`.
- After changing anything in `crates/`, rebuild WASM: `cd apps/web && npm run wasm`.
- Documents are versioned (`version` field); changing the format means
  bumping DOC_VERSION and adding a migration in `load_json` (see `mod v1`).
- `./scripts/dev.sh` runs the full local stack (worker + vite).

## Testing — REQUIRED before handing off code

Only hand off code that has been tested. "It compiles" is not tested.

- E2E (real browser + real worker): `cd apps/web && npx playwright test`
  Run this for ANY change touching engine rendering, pointer interaction, or
  the API. Headless engine tests cannot catch render-path or JS-interop bugs.
  CI runs it on every pull request, without retries: a test that fails now and
  then may be a real bug, so find out why instead of running it again.
- Core unit tests: `cargo test --workspace --all-features` (text shaping sits
  behind a feature).
- Engine smoke tests (fast, headless): `cd apps/web && node smoke.mjs`
  (requires `wrangler dev` running in `apps/worker`).
- Desktop app: `cd apps/desktop && cargo test`. For anything visible, also look
  at a picture: `cargo run -- --snap out.png --scene demo`.
  `mac/check.sh` drives the built Mac app and its real dialogs; CI runs it.
- Desktop cloud files: `cd apps/desktop && ./e2e.sh` runs the app against the
  real worker code. Run it for changes to `src/cloud`, the API or merging.
- Worker typecheck: `cd apps/worker && npm run typecheck`.
