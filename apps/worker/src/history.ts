/**
 * Version history. Every save already keeps its own blob, so the history is
 * a listing of those; who saved it travels along as blob metadata. "Copies"
 * are documents someone had before their offline work was merged.
 */

export const versionKey = (id: string, version: number) => `docs/${id}/v${version}.json`;
const copyKey = (id: string) => `docs/${id}/copy-${crypto.randomUUID()}.json`;

/** Saves by one person closer together than this are one entry. */
const SITTING_MS = 10 * 60 * 1000;
const MAX_ENTRIES = 200;

export interface HistoryEntry {
  /** What to ask for to get the content. */
  key: string;
  saved_at: string;
  /** Null for saves from before the history existed. */
  author: string | null;
  size: number;
  /** Someone's own copy, kept when their changes were merged. */
  copy: boolean;
}

/** Metadata travels in HTTP headers, so only ASCII is safe. */
export const authorMetadata = (author: string) => ({ author: encodeURIComponent(author) });

export async function keepCopy(docs: R2Bucket, id: string, body: string, author: string) {
  await docs.put(copyKey(id), body, { customMetadata: authorMetadata(author) });
}

/** What was saved, newest first, up to and including `current`. */
export async function listHistory(
  docs: R2Bucket,
  id: string,
  current: number,
): Promise<HistoryEntry[]> {
  const prefix = `docs/${id}/`;
  const saves: (HistoryEntry & { at: number; version: number })[] = [];
  let cursor: string | undefined;
  do {
    const page = await docs.list({ prefix, cursor, include: ["customMetadata"] });
    for (const o of page.objects) {
      const key = o.key.slice(prefix.length).replace(/\.json$/, "");
      const version = /^v\d+$/.test(key) ? Number(key.slice(1)) : 0;
      // A blob past the current version is left from a save that failed.
      if (version > current) continue;
      const author = o.customMetadata?.author;
      saves.push({
        key,
        version,
        at: o.uploaded.getTime(),
        saved_at: o.uploaded.toISOString(),
        author: author ? decodeURIComponent(author) : null,
        size: o.size,
        copy: version === 0,
      });
    }
    cursor = page.truncated ? page.cursor : undefined;
  } while (cursor);
  saves.sort((a, b) => b.at - a.at || b.version - a.version);

  // Autosave writes a version every few seconds; show the last of each
  // sitting. The start of a sitting is what counts, or work without a break
  // would be a single entry.
  const entries: HistoryEntry[] = [];
  let sitting: { author: string | null; at: number } | null = null;
  for (const { at, version: _, ...entry } of saves) {
    if (!entry.copy) {
      if (sitting && sitting.author === entry.author && sitting.at - at < SITTING_MS) continue;
      sitting = { author: entry.author, at };
    }
    entries.push(entry);
    if (entries.length === MAX_ENTRIES) break;
  }
  return entries;
}

/** The content of one entry, or null if there is none by that name. */
export async function readHistory(docs: R2Bucket, id: string, key: string) {
  if (!/^(v\d+|copy-[0-9a-f-]{36})$/.test(key)) return null;
  return docs.get(`docs/${id}/${key}.json`);
}
