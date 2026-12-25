import type { Engine } from "../engine/pkg/ligma_core";
import { fetchVersion, type Saved } from "./content";
import { abandonedDrafts, dropDraft, type Draft } from "./drafts";

/**
 * Brings back work that an earlier tab couldn't save, merged into the
 * version the server has now. Answers whether there was any. The drafts are
 * only dropped by `done`, once the result is saved. Does nothing once
 * `cancelled` says that the editor was closed.
 */
export async function recoverDrafts(
  engine: Engine,
  docId: string,
  saved: Saved,
  cancelled: () => boolean,
): Promise<{ changed: boolean; recovered: boolean; copies: string[]; done: () => void }> {
  const drafts = await abandonedDrafts(docId);
  const settled: Draft[] = [];
  const copies: string[] = [];
  let recovered = false;
  for (const draft of drafts) {
    const reached = await reachedServer(docId, draft, saved);
    if (cancelled()) break;
    if (reached) {
      dropDraft(docId, draft.tab);
      continue;
    }
    const current = engine.to_json();
    if (!engine.load_json(draft.ours)) continue;
    const result = engine.update(draft.base, current);
    if (result === "unreadable" || result === "busy") {
      engine.load_json(current);
      continue;
    }
    settled.push(draft);
    recovered ||= result === "ahead" || engine.conflict_count() > 0;
    if (draft.baseVersion !== saved.version || engine.conflict_count() > 0) {
      copies.push(draft.ours);
    }
  }
  return {
    changed: settled.length > 0,
    recovered,
    copies,
    done: () => settled.forEach((d) => dropDraft(docId, d.tab)),
  };
}

/** A closing tab sends its last save without hearing whether it worked. */
async function reachedServer(docId: string, draft: Draft, saved: Saved): Promise<boolean> {
  if (draft.ours === saved.json) return true;
  if (saved.version <= draft.baseVersion) return false;
  try {
    return (await fetchVersion(docId, `v${draft.baseVersion + 1}`)) === draft.ours;
  } catch {
    return false;
  }
}
