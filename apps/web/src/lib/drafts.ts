/**
 * Unsaved work, kept in this browser until the server has it. Autosave
 * normally clears a draft within seconds; it matters when the connection is
 * gone, or when the tab closes or crashes first.
 */

/** A document with changes, and the version those changes started from. */
export interface Draft {
  docId: string;
  tab: string;
  baseVersion: number;
  base: string;
  ours: string;
  changedAt: number;
}

const DB = "ligma-drafts";
const STORE = "drafts";

let opening: Promise<IDBDatabase> | undefined;

function open(): Promise<IDBDatabase> {
  return (opening ??= new Promise<IDBDatabase>((resolve, reject) => {
    const req = indexedDB.open(DB, 1);
    req.onupgradeneeded = () =>
      req.result.createObjectStore(STORE, { keyPath: ["docId", "tab"] });
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  }).catch((e) => {
    opening = undefined;
    throw e;
  }));
}

async function run<T>(
  mode: IDBTransactionMode,
  action: (store: IDBObjectStore) => IDBRequest<T>,
): Promise<T> {
  const db = await open();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(STORE, mode);
    const req = action(tx.objectStore(STORE));
    tx.oncomplete = () => resolve(req.result);
    tx.onabort = tx.onerror = () => reject(tx.error ?? req.error);
  });
}

const lockName = (docId: string, tab: string) => `ligma-draft/${docId}/${tab}`;

/** Marks a tab's drafts as in use for as long as the tab lives. */
export function claimDrafts(docId: string, tab: string): () => void {
  let release = () => {};
  const done = new Promise<void>((r) => (release = r));
  navigator.locks?.request(lockName(docId, tab), () => done).catch(() => {});
  return release;
}

/** Best effort: private windows may refuse to store anything. */
export async function saveDraft(draft: Draft): Promise<void> {
  await run("readwrite", (s) => s.put(draft)).catch(() => {});
}

export async function dropDraft(docId: string, tab: string): Promise<void> {
  await run("readwrite", (s) => s.delete([docId, tab])).catch(() => {});
}

/** Drafts of a document that no open tab is still working on, oldest first. */
export async function abandonedDrafts(docId: string): Promise<Draft[]> {
  try {
    const range = IDBKeyRange.bound([docId], [docId, []]);
    const drafts = (await run("readonly", (s) => s.getAll(range))) as Draft[];
    const held = new Set((await navigator.locks?.query())?.held?.map((l) => l.name));
    return drafts
      .filter((d) => !held.has(lockName(d.docId, d.tab)))
      .sort((a, b) => a.changedAt - b.changedAt);
  } catch {
    return [];
  }
}

export async function hasDrafts(): Promise<boolean> {
  return (await run("readonly", (s) => s.count()).catch(() => 0)) > 0;
}

export async function clearDrafts(): Promise<void> {
  await run("readwrite", (s) => s.clear()).catch(() => {});
}
