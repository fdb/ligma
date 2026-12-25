import { Hono, type Context } from "hono";
import {
  atLeast,
  createDocument,
  getDocuments,
  listForUser,
  listLegacy,
  type DocAccess,
  type Role,
} from "./access";
import { accountsEnabled, auth, session } from "./auth";
import { deleteExpired } from "./cleanup";
import { sha256 } from "./crypto";
import type { AppEnv, Bindings } from "./env";
import { getFont } from "./fonts";
import { keepCopy, listHistory, readHistory } from "./history";

export { DocumentObject } from "./document";

const ID_RE = /^[a-zA-Z0-9_-]{1,64}$/;
const EMAIL_RE = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;
const MAX_DOC_BYTES = 10 * 1024 * 1024;
const MAX_LOOKUP = 50;
const MAX_MEMBERS = 100;

// 16 chars × 5 bits = 80 bits of entropy; unbiased because 32 divides 256.
const ALPHABET = "abcdefghijklmnopqrstuvwxyz234567";
function generateId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return [...bytes].map((b) => ALPHABET[b & 31]).join("");
}

type C = Context<AppEnv>;

const docStub = (c: C, id: string) => c.env.DOCUMENT.get(c.env.DOCUMENT.idFromName(id));
const currentUser = (c: C) => c.get("session")?.user ?? null;

/** The document in the URL if the caller has at least `min` access, and
 * otherwise the response to send: 401 can be fixed by signing in, 403
 * can't. */
async function requireDocument(c: C, min: Role): Promise<DocAccess | Response> {
  const id = c.req.param("id") ?? "";
  if (!ID_RE.test(id)) return c.text("invalid document id", 400);
  const [doc] = await getDocuments(c.env, [id], currentUser(c));
  if (!doc) return c.text("not found", 404);
  if (atLeast(doc.role, min)) return doc;
  return currentUser(c) ? c.text("no access", 403) : c.text("sign in required", 401);
}

const app = new Hono<AppEnv>();

app.get("/api/health", (c) => c.text("ok"));

app.use("/api/*", session);
app.route("/api/auth", auth);

app.get("/api/me", (c) => {
  c.header("Cache-Control", "no-store");
  return c.json({ accounts: accountsEnabled(c.env), user: currentUser(c) });
});

// ----- documents -----

app.get("/api/documents", async (c) => {
  const user = currentUser(c);
  if (user) return c.json(await listForUser(c.env, user));
  // Signed out there is nothing to list: the browser remembers the files
  // it opened and asks for those (see /lookup).
  return c.json(accountsEnabled(c.env) ? [] : await listLegacy(c.env));
});

/** Metadata for ids the caller already knows, minus those they can't open. */
app.post("/api/documents/lookup", async (c) => {
  const b = await c.req.json().catch(() => null);
  if (!Array.isArray(b?.ids)) return c.text("ids required", 400);
  const ids = (b.ids as unknown[])
    .filter((id): id is string => typeof id === "string" && ID_RE.test(id))
    .slice(0, MAX_LOOKUP);
  const docs = await getDocuments(c.env, ids, currentUser(c));
  return c.json(docs.filter((d) => d.role !== "none"));
});

app.post("/api/documents", async (c) => {
  const body = await c.req.json().catch(() => ({}));
  const name =
    typeof body?.name === "string" && body.name.trim()
      ? body.name.trim().slice(0, 120)
      : "Untitled";
  const id = generateId();
  const { claimToken } = await createDocument(
    c.env,
    id,
    name,
    currentUser(c),
    accountsEnabled(c.env),
  );
  return c.json({ id, name, claim_token: claimToken }, 201);
});

app.get("/api/documents/:id/meta", async (c) => {
  const doc = await requireDocument(c, "view");
  return doc instanceof Response ? doc : c.json(doc);
});

app.patch("/api/documents/:id", async (c) => {
  const doc = await requireDocument(c, "edit");
  if (doc instanceof Response) return doc;
  const body = await c.req.json().catch(() => ({}));
  const name = typeof body?.name === "string" ? body.name.trim().slice(0, 120) : "";
  if (!name) return c.text("name required", 400);
  await c.env.DB.prepare("UPDATE documents SET name = ? WHERE id = ?").bind(name, doc.id).run();
  return c.body(null, 204);
});

/** Moves a file made while signed out into the caller's account. */
app.post("/api/documents/:id/claim", async (c) => {
  const user = currentUser(c);
  if (!user) return c.text("sign in required", 401);
  const b = await c.req.json().catch(() => null);
  if (typeof b?.token !== "string") return c.text("token required", 400);
  const result = await c.env.DB.prepare(
    `UPDATE document_access SET owner_id = ?, claim_hash = NULL
     WHERE doc_id = ? AND owner_id IS NULL AND claim_hash = ?`,
  )
    .bind(user.id, c.req.param("id"), await sha256(b.token))
    .run();
  if (!result.meta.changes) return c.text("cannot claim this file", 403);
  await docStub(c, c.req.param("id")).accessChanged();
  return c.body(null, 204);
});

// ----- sharing (owner only) -----

app.get("/api/documents/:id/sharing", async (c) => {
  const doc = await requireDocument(c, "owner");
  if (doc instanceof Response) return doc;
  const { results: members } = await c.env.DB.prepare(
    "SELECT email, role FROM document_members WHERE doc_id = ? ORDER BY created_at, email",
  )
    .bind(doc.id)
    .all();
  return c.json({ link_role: doc.link_role, members });
});

app.put("/api/documents/:id/sharing", async (c) => {
  const doc = await requireDocument(c, "owner");
  if (doc instanceof Response) return doc;
  const b = await c.req.json().catch(() => null);
  if (!["none", "view", "edit"].includes(b?.link_role)) {
    return c.text("link_role must be none, view or edit", 400);
  }
  await c.env.DB.prepare("UPDATE document_access SET link_role = ? WHERE doc_id = ?")
    .bind(b.link_role, doc.id)
    .run();
  await docStub(c, doc.id).accessChanged();
  return c.body(null, 204);
});

app.put("/api/documents/:id/members/:email", async (c) => {
  const doc = await requireDocument(c, "owner");
  if (doc instanceof Response) return doc;
  const email = c.req.param("email").trim().toLowerCase();
  const b = await c.req.json().catch(() => null);
  if (!EMAIL_RE.test(email) || email.length > 254) return c.text("invalid email", 400);
  if (b?.role !== "view" && b?.role !== "edit") return c.text("role must be view or edit", 400);
  if (email === currentUser(c)!.email) return c.text("you already own this file", 400);
  const result = await c.env.DB.prepare(
    `INSERT INTO document_members (doc_id, email, role)
     SELECT ?1, ?2, ?3
     WHERE (SELECT count(*) FROM document_members WHERE doc_id = ?1 AND email <> ?2) < ?4
     ON CONFLICT(doc_id, email) DO UPDATE SET role = excluded.role`,
  )
    .bind(doc.id, email, b.role, MAX_MEMBERS)
    .run();
  if (!result.meta.changes) return c.text("too many people on this file", 409);
  await docStub(c, doc.id).accessChanged();
  return c.body(null, 204);
});

app.delete("/api/documents/:id/members/:email", async (c) => {
  const doc = await requireDocument(c, "owner");
  if (doc instanceof Response) return doc;
  await c.env.DB.prepare("DELETE FROM document_members WHERE doc_id = ? AND email = ?")
    .bind(doc.id, c.req.param("email").trim().toLowerCase())
    .run();
  await docStub(c, doc.id).accessChanged();
  return c.body(null, 204);
});

// ----- images -----

const ASSET_TYPES = ["image/png", "image/jpeg", "image/gif", "image/webp"];
const MAX_ASSET_BYTES = 8 * 1024 * 1024;

// Image assets are content-addressed: the id is a hash of the bytes, so
// re-uploading the same image (in any document) dedupes in R2.
app.post("/api/assets", async (c) => {
  const type = c.req.header("Content-Type") ?? "";
  if (!ASSET_TYPES.includes(type)) return c.text("unsupported image type", 415);
  const bytes = await c.req.arrayBuffer();
  if (bytes.byteLength === 0) return c.text("empty body", 400);
  if (bytes.byteLength > MAX_ASSET_BYTES) return c.text("image too large", 413);

  const digest = await crypto.subtle.digest("SHA-256", bytes);
  const hash = [...new Uint8Array(digest)]
    .slice(0, 16)
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
  await c.env.DOCS.put(`assets/${hash}`, bytes, {
    httpMetadata: { contentType: type },
  });
  return c.json({ hash }, 201);
});

app.get("/api/assets/:hash", async (c) => {
  const hash = c.req.param("hash");
  if (!/^[0-9a-f]{32}$/.test(hash)) return c.text("invalid asset id", 400);
  const obj = await c.env.DOCS.get(`assets/${hash}`);
  if (!obj) return c.text("not found", 404);
  return c.body(obj.body, 200, {
    "Content-Type": obj.httpMetadata?.contentType ?? "application/octet-stream",
    // Content-addressed: safe to cache forever.
    "Cache-Control": "public, max-age=31536000, immutable",
  });
});

app.get("/api/fonts/:family", getFont);

// ----- comments (pinned to canvas world coordinates) -----

app.get("/api/documents/:id/comments", async (c) => {
  const doc = await requireDocument(c, "view");
  if (doc instanceof Response) return doc;
  const { results } = await c.env.DB.prepare(
    "SELECT id, x, y, body, author, color, resolved, created_at FROM comments WHERE doc_id = ? ORDER BY created_at",
  )
    .bind(doc.id)
    .all();
  return c.json(results);
});

app.post("/api/documents/:id/comments", async (c) => {
  // Viewers can comment under their own name, but not anonymously.
  const user = currentUser(c);
  const doc = await requireDocument(c, user ? "view" : "edit");
  if (doc instanceof Response) return doc;
  const b = await c.req.json().catch(() => null);
  const body = typeof b?.body === "string" ? b.body.trim().slice(0, 2000) : "";
  if (!body || typeof b.x !== "number" || typeof b.y !== "number") {
    return c.text("x, y and body required", 400);
  }
  const author = user?.name ?? (typeof b.author === "string" ? b.author.slice(0, 40) : "Guest");
  const color = typeof b.color === "string" ? b.color.slice(0, 16) : "#0ea5e9";
  const cid = crypto.randomUUID();
  await c.env.DB.prepare(
    "INSERT INTO comments (id, doc_id, x, y, body, author, color) VALUES (?, ?, ?, ?, ?, ?, ?)",
  )
    .bind(cid, doc.id, b.x, b.y, body, author, color)
    .run();
  await docStub(c, doc.id).notify({ t: "comments" });
  return c.json({ id: cid }, 201);
});

app.patch("/api/documents/:id/comments/:cid", async (c) => {
  const doc = await requireDocument(c, "edit");
  if (doc instanceof Response) return doc;
  const b = await c.req.json().catch(() => ({}));
  if (typeof b?.resolved !== "boolean") return c.text("resolved required", 400);
  const result = await c.env.DB.prepare(
    "UPDATE comments SET resolved = ? WHERE id = ? AND doc_id = ?",
  )
    .bind(b.resolved ? 1 : 0, c.req.param("cid"), doc.id)
    .run();
  if (!result.meta.changes) return c.text("not found", 404);
  await docStub(c, doc.id).notify({ t: "comments" });
  return c.body(null, 204);
});

// Presence WebSocket: forwarded to the document's Durable Object. Signed-in
// people appear under their account name, whatever the client sent.
app.get("/api/documents/:id/ws", async (c) => {
  const doc = await requireDocument(c, "view");
  if (doc instanceof Response) return doc;
  const url = new URL(c.req.url);
  const user = currentUser(c);
  if (user) url.searchParams.set("name", user.name);
  return docStub(c, doc.id).fetch(new Request(url, c.req.raw));
});

// ----- content -----

const etag = (version: number) => `"v${version}"`;

app.get("/api/documents/:id", async (c) => {
  const doc = await requireDocument(c, "view");
  if (doc instanceof Response) return doc;
  const content = await docStub(c, doc.id).load(doc.id);
  if (!content) return c.text("not found", 404);
  return c.body(content.body, 200, {
    "Content-Type": "application/json",
    "Cache-Control": "private, no-cache",
    ETag: etag(content.version),
  });
});

/**
 * Saves a new version, creating the document if the id is free. A client
 * that works offline sends `If-Match` with the ETag it last saw, and gets
 * 412 instead of overwriting someone else's newer version.
 */
app.put("/api/documents/:id", async (c) => {
  const id = c.req.param("id");
  if (!ID_RE.test(id)) return c.text("invalid document id", 400);

  const ifMatch = c.req.header("If-Match");
  // Proxies may turn an ETag into a weak one when they compress.
  const expected = ifMatch?.match(/^(?:W\/)?"v(\d+)"$/)?.[1];
  if (ifMatch && !expected) return c.text("invalid If-Match", 400);

  const body = await c.req.text();
  if (body.length > MAX_DOC_BYTES) return c.text("document too large", 413);
  try {
    JSON.parse(body);
  } catch {
    return c.text("document must be valid JSON", 400);
  }

  let doc = await requireDocument(c, "edit");
  if (doc instanceof Response && doc.status === 404) {
    await createDocument(c.env, id, id, currentUser(c), accountsEnabled(c.env));
    // Someone else may have taken the id just now, so check again.
    doc = await requireDocument(c, "edit");
  }
  if (doc instanceof Response) return doc;

  const saved = await docStub(c, id).save(
    id,
    body,
    currentUser(c)?.name ?? null,
    c.req.query("session"),
    expected === undefined ? undefined : Number(expected),
  );
  if (!saved) return c.text("not found", 404);
  c.header("ETag", etag(saved.version));
  return saved.ok ? c.body(null, 204) : c.text("a newer version exists", 412);
});

// ----- history -----

app.get("/api/documents/:id/versions", async (c) => {
  // Not for viewers: it also holds what was taken out before sharing.
  const doc = await requireDocument(c, "edit");
  if (doc instanceof Response) return doc;
  c.header("Cache-Control", "no-store");
  return c.json(await listHistory(c.env.DOCS, doc.id, doc.current_version));
});

app.get("/api/documents/:id/versions/:key", async (c) => {
  const doc = await requireDocument(c, "edit");
  if (doc instanceof Response) return doc;
  const content = await readHistory(c.env.DOCS, doc.id, c.req.param("key"));
  if (!content) return c.text("not found", 404);
  return c.body(content.body, 200, {
    "Content-Type": "application/json",
    "Cache-Control": "private, no-cache",
  });
});

/** Keeps what someone had before a merge, without making it current. */
app.post("/api/documents/:id/copies", async (c) => {
  const body = await c.req.text();
  if (body.length > MAX_DOC_BYTES) return c.text("document too large", 413);
  try {
    JSON.parse(body);
  } catch {
    return c.text("document must be valid JSON", 400);
  }
  const doc = await requireDocument(c, "edit");
  if (doc instanceof Response) return doc;
  const guest = c.req.query("name")?.slice(0, 40) || "Guest";
  await keepCopy(c.env.DOCS, doc.id, body, currentUser(c)?.name ?? guest);
  return c.body(null, 201);
});

export default {
  fetch: app.fetch,
  scheduled: (_event, env) => deleteExpired(env),
} satisfies ExportedHandler<Bindings>;
