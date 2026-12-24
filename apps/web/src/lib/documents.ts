import { recentIds, rememberFile } from "./recents";

export type Role = "view" | "edit" | "owner";
export type LinkRole = "none" | "view" | "edit";

/** A document as the server describes it to the current person. */
export interface DocMeta {
  id: string;
  name: string;
  created_at: string;
  updated_at: string;
  current_version: number;
  size: number;
  role: Role;
  link_role: LinkRole;
  /** Null for files that belong to no account. */
  owner_name: string | null;
}

/** Creates a document and returns its id. */
export async function createDocument(): Promise<string> {
  const res = await fetch("/api/documents", { method: "POST" });
  if (!res.ok) throw new Error(`create: ${res.status}`);
  const { id, claim_token } = (await res.json()) as { id: string; claim_token?: string };
  rememberFile(id, claim_token);
  return id;
}

/** The account's files plus the ones this browser opened by link. */
export async function listDocuments(): Promise<DocMeta[]> {
  const res = await fetch("/api/documents");
  if (!res.ok) throw new Error(`list: ${res.status}`);
  const docs = (await res.json()) as DocMeta[];
  const listed = new Set(docs.map((d) => d.id));
  const ids = recentIds().filter((id) => !listed.has(id));
  if (ids.length === 0) return docs;
  const more = await fetch("/api/documents/lookup", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ ids }),
  });
  if (more.ok) docs.push(...((await more.json()) as DocMeta[]));
  return docs.sort((a, b) => b.updated_at.localeCompare(a.updated_at));
}
