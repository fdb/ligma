# Accounts and cloud files API

What a native app needs to sign in and work on cloud files. The web app uses
the same routes with a cookie instead of a bearer token. The API treats file
content as opaque JSON.

## Sign in

1. Listen on `127.0.0.1` on a free port. Make a random `code_verifier`
   (43+ URL-safe characters) and a random `state`.
2. Open the system browser at
   `/api/auth/google/start?native_port=PORT&state=STATE&code_challenge=CHALLENGE`,
   where `CHALLENGE` is `base64url(sha256(code_verifier))` without padding.
3. The browser ends at `http://127.0.0.1:PORT/callback?code=…&state=…`, or
   `?error=cancelled|failed&state=…`. Check `state`.
4. Within two minutes, `POST /api/auth/token` with
   `{"code": …, "code_verifier": …}`. The answer is `{token, expires_at, user}`.
   A code works once.

Send `Authorization: Bearer TOKEN` from then on, and keep the token in the
system keychain. It lasts 90 days from last use. A 401 saying
`invalid or expired token` means signing in again.
`POST /api/auth/logout` ends the session.

The app needs no Google client id of its own.

## Files

| | |
|---|---|
| `GET /api/me` | `{accounts, user}` |
| `GET /api/documents` | Files you own or were invited to |
| `POST /api/documents` | New file: `{name?}` → `{id, name}`. Private to you |
| `GET /api/documents/:id/meta` | Name, dates, `current_version`, your `role` (`view`, `edit` or `owner`), and `expires_at` for a file without an account |
| `PATCH /api/documents/:id` | Rename: `{name}` |
| `GET /api/documents/:id` | Content. The `ETag` header names its version |
| `PUT /api/documents/:id` | Save. Creates the file if the id is free. Returns the new `ETag` |
| `GET /api/documents/:id/versions` | Editors only: the history, newest first: `[{key, saved_at, author, size, copy}]` |
| `GET /api/documents/:id/versions/:key` | Content of one entry. `v12` is version 12 |
| `POST /api/documents/:id/copies` | Adds a document to the history without making it current |
| `POST /api/assets` | Adds a picture (8 MB at most), with its `Content-Type` → `{hash}`. Send pictures before the document that uses them |
| `GET /api/assets/:hash` | A picture |
| `GET` / `PUT /api/documents/:id/sharing` | Owner only: `{link_role, members}` / `{link_role: none\|view\|edit}` |
| `PUT` / `DELETE /api/documents/:id/members/:email` | Owner only: `{role: view\|edit}` / remove |

Send `If-Match: ETAG` with every save, using the ETag you last loaded or
saved. If someone saved in between, the answer is 412 and nothing is
overwritten. Load the new version, call `Engine::update(base, theirs)` with the
content you last loaded or saved as `base`, and save the result with the new
ETag. `update` merges both sets of changes; what it can't combine is in
`Engine::conflicts`. If there are conflicts, or the changes were made offline,
first post what you had to `copies`, so that nobody's work is lost. Without
`If-Match` the last writer wins.

An answer can get lost after the save arrived. Before saving again, load the
file: if the version after your base is exactly what you sent, that version is
your base now. Otherwise your own changes look like someone else's.

There are no push messages for native apps. Ask `meta` for `current_version`
now and then.

401 means signing in could help. 403 means this account has no access.
