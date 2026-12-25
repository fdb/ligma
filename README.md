# Ligma

A lightweight Figma — Rust core compiled to WebAssembly, React chrome, Cloudflare backend.

Like Figma's original architecture, the editor core is not JavaScript: the document
model, tools, camera, hit-testing, undo history, and canvas rendering all live in
Rust crates (compiled to WASM on the web). React owns only the chrome — panels, toolbar — and
forwards raw input events to the engine, reading back immutable scene snapshots
keyed by a generation counter.

## Layout

```
crates/ligma-render    Document model, geometry, text layout, drawing, SVG import and export
crates/ligma-editor    Tools, selection, undo, camera, persistence (on ligma-render)
crates/ligma-formats   PDF export and import, PNG and JPEG export
crates/ligma-web       WASM bindings and the 2D canvas painter (wasm-bindgen)
crates/ligma-formats-web  WASM bindings for ligma-formats, downloaded on first use
apps/worker            Hono on Cloudflare Workers — document API + static assets
apps/web               React + Vite + TypeScript + Tailwind frontend
apps/desktop           Native desktop app on Rune (same core, no web view)
```

`/` is the file browser (your files, plus the ones this browser opened); the editor lives at
`/d/:id` (TanStack Router). Creating a file mints an 80-bit random id and a D1
row. All content reads/writes route through a **Durable Object per document**
— the single-writer authority that serializes version bumps and hosts the
document's presence room: WebSocket sessions carrying live named cursors and
"new version saved" notifications, so other editors see your cursor and pick
up your saves in real time. Content lives in R2 as versioned, immutable JSON blobs
(`docs/{id}/v{n}.json`); D1 holds metadata and the `current_version` pointer. Locally, wrangler emulates D1/R2/DOs via Miniflare
— no Cloudflare account needed for development. (If `database_id` in
wrangler.toml ever changes, re-run `npm run db:local`: local D1 state is keyed
by that id.)

A save names the version it builds on. When someone else saved first, the
engine merges both sets of changes (`Engine::update` in `ligma-editor`), per
layer and per property, and the result is saved instead. What can't be combined
keeps the server's side and is listed, with the other side one click away. Work
that couldn't be saved stays in the browser (IndexedDB) and is merged when the
connection is back or the file is opened again. File > Version history lists
earlier versions, and what people had before a merge.

Documents carry a `version` field; `load_json` migrates older formats forward
(v1 flat `fill` strings → v2 paint lists) so the format can keep evolving.

## Develop

```sh
./scripts/dev.sh   # installs deps, builds WASM if missing, runs worker + vite
```

Or by hand:

```sh
# 1. Build the engine (rerun after changing anything in crates/)
cd apps/web && npm run wasm

# 2. Backend worker (port 8787; first time: npm install && npm run db:local)
cd apps/worker && npm run dev

# 3. Frontend (port 5173, proxies /api to the worker)
cd apps/web && npm install && npm run dev
```

Engine smoke tests (headless, no browser): `cd apps/web && node smoke.mjs`
(requires the worker running for the persistence tests).

## Desktop app

```sh
./apps/desktop/bundle-mac.sh        # builds apps/desktop/target/Ligma.app
cd apps/desktop && cargo run        # runs it without bundling
cd apps/desktop && cargo test       # drives the whole window headlessly
cd apps/desktop && ./e2e.sh         # cloud files against a local server
cargo run -- --snap out.png --scene demo   # draws one frame to a picture
```

The first build fetches and compiles [Rune](https://github.com/anomalyco/rune),
which takes several minutes. Text is shaped by HarfRust and drawn from its
curves on the GPU, so it is sharp at every zoom level.

Documents are `.ligma` files: the web app's JSON with the pictures inside.
Unsaved work is copied to a backup every few seconds and comes back after a
crash. A saved file ends with a picture of the drawing, which Finder shows as
its icon and in Quick Look.

A document follows its file when that is moved or renamed. When something else
changes the file, the change is merged into the open document. Saving never
replaces a version you haven't seen: one that can't be merged is kept as a copy.

Every document has its own window. On a Mac the app keeps running without one,
and `mac/check-native.sh` tries the menus, the windows and Finder's pictures on
a real one.

An account is optional. File > Open from Cloud… signs in with Google in the
browser and lists your files and the ones shared with you. Every cloud file you
open is also kept on your computer, so it opens and can be edited without a
connection; changes are sent, and merged with other people's, once there is
one. The session is kept in the system's keychain. `LIGMA_SERVER` points the
app at another server, such as `http://localhost:8787`.

The app is its own cargo workspace, so building for the web never
fetches Rune.

### Releases

`.github/workflows/release.yml` builds one signed and notarized disk image for
Apple silicon and Intel Macs, macOS 13 and later.

- `git tag v0.2.0 && git push origin v0.2.0` releases a version. The tag decides the
  version number, and `v0.2.0-beta.1` becomes a pre-release. The newest one is
  always at `releases/latest/download/Ligma.dmg`.
- A nightly is built whenever `apps/desktop` or `crates` changes on `main`, and at
  02:17 UTC if that failed. It replaces
  `releases/download/nightly/Ligma-nightly.dmg`.
- Running the workflow by hand on any other branch makes a signed test build. It
  stays with the run and is not released.

The window of the disk image is drawn in `apps/desktop/mac/dmg/background.svg`.
To look at it, run `apps/desktop/mac/dmg/build.sh apps/desktop/target/Ligma.app
Ligma.dmg` on a Mac.

The certificate and the App Store Connect key are secrets of the `release`
environment, and only the signing job can read them. If that environment limits
branches and tags, it has to allow `main` and `v*`.

## Deploy

```sh
wrangler d1 create ligma          # paste database_id into wrangler.toml
wrangler r2 bucket create ligma-docs
cd apps/worker && npm run db:remote && npm run deploy
```

### Google sign-in

Without the two secrets below there is no sign-in, and the app works by link
only. To turn accounts on:

1. In the [Google Cloud console](https://console.cloud.google.com/auth/clients)
   create an OAuth client of type **Web application** with the redirect URI
   `https://ligma.enigmeta.com/api/auth/google/callback` (and
   `http://localhost:5173/api/auth/google/callback` for local use). Publish
   the consent screen, or only listed test users can sign in.
2. `cd apps/worker && npm run db:remote` adds the account tables. It only
   creates what is missing.
3. `npx wrangler secret put GOOGLE_CLIENT_ID`, then the same for
   `GOOGLE_CLIENT_SECRET`. Locally they go in `apps/worker/.dev.vars`.

Files from before accounts belong to nobody and stay editable by link. To
give them all to one person as private files, let that person sign in once
and run this against the database:

```sql
INSERT INTO document_access (doc_id, owner_id, link_role)
SELECT d.id, u.id, 'none' FROM documents d JOIN users u ON u.email = 'you@example.com'
WHERE NOT EXISTS (SELECT 1 FROM document_access a WHERE a.doc_id = d.id);
```

### Who can open a file

A file made while signed in is private. Its owner can invite people by email
(view or edit) and set what the bare link allows. A file made while signed out
is editable by anyone with the link. Signing in from the browser that made it
claims it for that account. Unclaimed files are deleted 30 days after their
last change, by an hourly cron trigger (`apps/worker/src/cleanup.ts`). Files
from before accounts are never deleted this way. Native apps use the same API: see
[docs/cloud-api.md](docs/cloud-api.md).

## Editor

| | |
|---|---|
| `V` `F` `R` `O` `P` `T` `H` | Move, Frame, Rectangle, Ellipse, Pen, Text, Hand |
| Drag / click | Draw a shape (click places a default size) |
| Pen clicks | Corner anchors · click-drag pulls out curve handles · click the first anchor to close · `Enter`/`Esc` ends an open path |
| Double-click a path | Edit anchors: drag points/handles (`⌥` breaks a handle pair), double-click a point to toggle corner ↔ smooth, marquee-select, `⌫` deletes points |
| `Space`-drag | Pan · scroll pans · `⌘`+scroll / pinch zooms |
| `⌘Z` / `⇧⌘Z` | Undo / redo |
| `⌘G` / `⇧⌘G` / `⌥⌘G` | Group / ungroup / frame selection |
| `⌘E` | Flatten selection into one path (overlaps become holes) |
| `⌥⌘K` | Create a component from the selection (Object ▸ Create instance places copies) |
| `⌘C` `⌘X` `⌘V` | Copy, cut, paste (engine clipboard; pastes cascade) |
| `⌘]` / `⌘[` | Bring to front / send to back |
| `⌘D`, `⌫`, arrows | Duplicate, delete, nudge (`⇧` = 10px) |
| `⌥`-drag | Drag a copy (original stays put) |
| `⇧`-drag | Constrain: squares/circles while drawing, original proportions while resizing |
| Edge drag | Grab any side of the selection box to resize one axis (snaps to the parent frame) |
| Right-click | Context menu (clipboard, z-order, group, lock, hide…) |
| Double-click | Enter a group one level (deep select) · edit text in place (`⌘B`/`⌘I` style the selection) · rename a frame via its label |
| `⇧1` / `⌘0` / `⌘±` | Zoom to fit / 100% / in & out |
| `C` | Comment mode — click the canvas to pin a comment |
| `⌘S` | Save now (documents also autosave after edits) |

Drawing inside a frame parents the shape to that frame; selecting multiple
shapes (or a group) shows resize handles on the joint bounding box.

## Collaboration

Documents are multiplayer-aware: everyone in a file sees each other's
named cursors live, saves propagate to other editors automatically,
comments pin to canvas positions (press `C`, click, type), and a
floating session chat relays through the same presence room.

## Roadmap (Figma 1.0 scope)

- Pathfinder on 3+ shapes and curve-exact clipping (pairwise
  union/subtract/intersect, flatten, and outline stroke already work)
- Component overrides (per-instance text/fill changes; live masters work)
- Multiplayer co-editing (per-operation sync; presence/saves already live)
