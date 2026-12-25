import { identity } from "./usePresence";

/** A document's content as the server had it at some version. */
export interface Saved {
  json: string;
  version: number;
}

const versionOf = (res: Response) => Number(res.headers.get("ETag")?.match(/v(\d+)/)?.[1] ?? 0);

export async function fetchContent(docId: string): Promise<Saved> {
  const res = await fetch(`/api/documents/${docId}`, { cache: "no-cache" });
  if (!res.ok) throw new Error(`load: ${res.status}`);
  const version = versionOf(res);
  return { json: await res.text(), version };
}

/**
 * Saves on top of `base`. Answers with the new version, "stale" if someone
 * else saved in between, "refused" if trying again won't help, and "offline"
 * if it might.
 */
export async function putContent(
  docId: string,
  json: string,
  base: number,
  session: string | null,
  keepalive = false,
): Promise<number | "stale" | "refused" | "offline"> {
  try {
    const res = await fetch(`/api/documents/${docId}?session=${session ?? ""}`, {
      method: "PUT",
      headers: { "Content-Type": "application/json", "If-Match": `"v${base}"` },
      body: json,
      keepalive,
    });
    if (res.ok) return versionOf(res);
    if (res.status === 412) return "stale";
    return res.status >= 500 || res.status === 429 ? "offline" : "refused";
  } catch {
    return "offline";
  }
}

/** Puts a document in the history without making it the current version. */
export async function keepCopy(docId: string, json: string): Promise<boolean> {
  try {
    const name = encodeURIComponent(identity().name);
    const res = await fetch(`/api/documents/${docId}/copies?name=${name}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: json,
    });
    return res.ok;
  } catch {
    return false;
  }
}

export interface HistoryEntry {
  key: string;
  saved_at: string;
  author: string | null;
  size: number;
  copy: boolean;
}

export async function fetchHistory(docId: string): Promise<HistoryEntry[]> {
  const res = await fetch(`/api/documents/${docId}/versions`);
  if (!res.ok) throw new Error(`history: ${res.status}`);
  return res.json();
}

export async function fetchVersion(docId: string, key: string): Promise<string> {
  const res = await fetch(`/api/documents/${docId}/versions/${key}`);
  if (!res.ok) throw new Error(`version: ${res.status}`);
  return res.text();
}
