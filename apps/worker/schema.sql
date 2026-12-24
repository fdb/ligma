-- Document metadata. Content lives in R2 at docs/{id}/v{version}.json;
-- this table is what listing, sorting, and (later) a file browser query.
CREATE TABLE IF NOT EXISTS documents (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  updated_at TEXT NOT NULL DEFAULT (datetime('now')),
  current_version INTEGER NOT NULL DEFAULT 0,
  size INTEGER NOT NULL DEFAULT 0
);

-- Anchored comments: pinned to world coordinates on a document's canvas.
CREATE TABLE IF NOT EXISTS comments (
  id TEXT PRIMARY KEY,
  doc_id TEXT NOT NULL,
  x REAL NOT NULL,
  y REAL NOT NULL,
  body TEXT NOT NULL,
  author TEXT NOT NULL,
  color TEXT NOT NULL DEFAULT '#0ea5e9',
  resolved INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_comments_doc ON comments(doc_id);

-- ----- accounts and sharing -----
-- Everything below only adds tables, so this file stays safe to re-run on
-- a live database.

-- People who signed in with Google. google_sub is Google's stable account
-- id; the email can change and is refreshed at every sign-in.
CREATE TABLE IF NOT EXISTS users (
  id TEXT PRIMARY KEY,
  google_sub TEXT NOT NULL UNIQUE,
  email TEXT NOT NULL,
  name TEXT NOT NULL,
  picture TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Sessions for browsers (cookie) and native apps (bearer token). Only a
-- hash of the token is stored. expires_at is in epoch milliseconds.
CREATE TABLE IF NOT EXISTS sessions (
  token_hash TEXT PRIMARY KEY,
  user_id TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  expires_at INTEGER NOT NULL
);

-- One-time codes a native app trades for a session token.
CREATE TABLE IF NOT EXISTS login_codes (
  code_hash TEXT PRIMARY KEY,
  user_id TEXT NOT NULL,
  code_challenge TEXT NOT NULL,
  expires_at INTEGER NOT NULL
);

-- Who owns a document and what its bare link allows. A document WITHOUT a
-- row here predates accounts: anyone with the link can edit it.
-- owner_id is NULL for files made while signed out; claim_hash lets the
-- browser that made one move it into an account later.
CREATE TABLE IF NOT EXISTS document_access (
  doc_id TEXT PRIMARY KEY,
  owner_id TEXT,
  link_role TEXT NOT NULL DEFAULT 'none' CHECK (link_role IN ('none', 'view', 'edit')),
  claim_hash TEXT
);
CREATE INDEX IF NOT EXISTS idx_document_access_owner ON document_access(owner_id);

-- People a document is shared with, by (lowercase) email, so someone can
-- be invited before they have an account.
CREATE TABLE IF NOT EXISTS document_members (
  doc_id TEXT NOT NULL,
  email TEXT NOT NULL,
  role TEXT NOT NULL CHECK (role IN ('view', 'edit')),
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  PRIMARY KEY (doc_id, email)
);
CREATE INDEX IF NOT EXISTS idx_document_members_email ON document_members(email);
