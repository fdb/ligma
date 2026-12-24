import type { User } from "./auth";
import { randomToken, sha256 } from "./crypto";
import { isMissingTable, type Bindings } from "./env";

/** What a caller may do with a document. */
export type Role = "view" | "edit" | "owner";
export type LinkRole = "none" | "view" | "edit";

const RANK = { none: 0, view: 1, edit: 2, owner: 3 } as const;
export const atLeast = (role: Role | "none", min: Role) => RANK[role] >= RANK[min];

export type DocRow = {
  id: string;
  name: string;
  created_at: string;
  updated_at: string;
  current_version: number;
  size: number;
};

/** A document as one particular caller sees it. */
export type DocAccess = DocRow & {
  role: Role | "none";
  link_role: LinkRole;
  /** Null for files that belong to no account. */
  owner_name: string | null;
  /** When an unclaimed file is deleted (ISO 8601), if nobody changes it. */
  expires_at: string | null;
};

/** Files made while signed out are deleted this long after their last
 * change, unless someone claims them. */
export const UNCLAIMED_DAYS = 30;

/** SQL for "unclaimed and past its time". Files from before accounts have
 * no access row, so they never match. */
export const EXPIRED = `d.updated_at < datetime('now', '-${UNCLAIMED_DAYS} days')
  AND EXISTS (SELECT 1 FROM document_access a WHERE a.doc_id = d.id AND a.owner_id IS NULL)`;

function expiry(updatedAt: string): string {
  // D1's datetime('now') is UTC without a timezone suffix.
  const date = new Date(`${updatedAt.replace(" ", "T")}Z`);
  date.setUTCDate(date.getUTCDate() + UNCLAIMED_DAYS);
  return date.toISOString();
}

const DOC_COLUMNS = "d.id, d.name, d.created_at, d.updated_at, d.current_version, d.size";

type JoinedRow = DocRow & {
  has_access: string | null;
  owner_id: string | null;
  owner_name: string | null;
  link_role: LinkRole | null;
  member_role: "view" | "edit" | null;
};

function toAccess(row: JoinedRow, user: User | null): DocAccess {
  const { has_access, owner_id, owner_name, member_role, ...doc } = row;
  // No access row: the file predates accounts and stays open by link.
  const link_role = has_access ? (row.link_role ?? "none") : "edit";
  const isOwner = user !== null && owner_id === user.id;
  const granted = member_role ?? "none";
  const role = isOwner ? "owner" : RANK[granted] > RANK[link_role] ? granted : link_role;
  const expires_at = has_access && !owner_id ? expiry(doc.updated_at) : null;
  return { ...doc, link_role, owner_name, role, expires_at };
}

const legacy = (doc: DocRow): DocAccess => ({
  ...doc,
  role: "edit",
  link_role: "edit",
  owner_name: null,
  expires_at: null,
});

/** Runs `sql`, or `fallback` on a database from before accounts. */
async function rows<T extends DocRow>(
  sql: D1PreparedStatement,
  fallback: D1PreparedStatement | null,
  map: (row: T) => DocAccess,
): Promise<DocAccess[]> {
  try {
    return (await sql.all<T>()).results.map(map);
  } catch (e) {
    if (!isMissingTable(e)) throw e;
    return fallback ? (await fallback.all<DocRow>()).results.map(legacy) : [];
  }
}

/** Looks documents up by id. Unknown ids are left out; the caller has to
 * check `role`, which is "none" for files they may not open. */
export async function getDocuments(
  env: Bindings,
  ids: string[],
  user: User | null,
): Promise<DocAccess[]> {
  if (ids.length === 0) return [];
  const list = ids.map(() => "?").join(",");
  return rows<JoinedRow>(
    env.DB.prepare(
      `SELECT ${DOC_COLUMNS}, a.doc_id AS has_access, a.owner_id, a.link_role,
              u.name AS owner_name, m.role AS member_role
       FROM documents d
       LEFT JOIN document_access a ON a.doc_id = d.id
       LEFT JOIN users u ON u.id = a.owner_id
       LEFT JOIN document_members m ON m.doc_id = d.id AND m.email = ?
       WHERE d.id IN (${list})`,
    ).bind(user?.email ?? "", ...ids),
    env.DB.prepare(`SELECT ${DOC_COLUMNS} FROM documents d WHERE d.id IN (${list})`).bind(...ids),
    (row) => toAccess(row, user),
  );
}

/** Files the user owns or was invited to, newest first. */
export async function listForUser(env: Bindings, user: User): Promise<DocAccess[]> {
  const { results } = await env.DB.prepare(
    `SELECT ${DOC_COLUMNS}, a.doc_id AS has_access, a.owner_id, a.link_role,
            u.name AS owner_name, m.role AS member_role
     FROM documents d
     LEFT JOIN document_access a ON a.doc_id = d.id
     LEFT JOIN users u ON u.id = a.owner_id
     LEFT JOIN document_members m ON m.doc_id = d.id AND m.email = ?1
     WHERE d.id IN (
       SELECT doc_id FROM document_access WHERE owner_id = ?2
       UNION SELECT doc_id FROM document_members WHERE email = ?1)
     ORDER BY d.updated_at DESC`,
  )
    .bind(user.email, user.id)
    .all<JoinedRow>();
  return results.map((row) => toAccess(row, user));
}

/** Files from before accounts. Only listed while sign-in isn't set up. */
export async function listLegacy(env: Bindings): Promise<DocAccess[]> {
  return rows<DocRow>(
    env.DB.prepare(
      `SELECT ${DOC_COLUMNS} FROM documents d
       WHERE NOT EXISTS (SELECT 1 FROM document_access a WHERE a.doc_id = d.id)
       ORDER BY d.updated_at DESC`,
    ),
    env.DB.prepare(`SELECT ${DOC_COLUMNS} FROM documents d ORDER BY d.updated_at DESC`),
    legacy,
  );
}

/**
 * Registers a new document. Signed in, it is private to its owner. Signed
 * out, anyone with the link can edit it, and the returned claim token lets
 * this browser move it into an account later.
 * `created` is false when the id was already taken.
 */
export async function createDocument(
  env: Bindings,
  id: string,
  name: string,
  user: User | null,
  accounts: boolean,
): Promise<{ created: boolean; claimToken?: string }> {
  const insertDoc = env.DB.prepare(
    "INSERT INTO documents (id, name) VALUES (?, ?) ON CONFLICT(id) DO NOTHING",
  ).bind(id, name);
  if (!accounts && !user) {
    return { created: (await insertDoc.run()).meta.changes === 1 };
  }
  const claimToken = user ? undefined : randomToken();
  // One transaction, access first and only for a free id: a document is
  // never visible without its access row, and never taken over.
  const [, doc] = await env.DB.batch([
    env.DB.prepare(
      `INSERT INTO document_access (doc_id, owner_id, link_role, claim_hash)
       SELECT ?1, ?2, ?3, ?4 WHERE NOT EXISTS (SELECT 1 FROM documents WHERE id = ?1)`,
    ).bind(
      id,
      user?.id ?? null,
      user ? "none" : "edit",
      claimToken ? await sha256(claimToken) : null,
    ),
    insertDoc,
  ]);
  return { created: doc.meta.changes === 1, claimToken };
}
