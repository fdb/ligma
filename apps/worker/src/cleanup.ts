import { EXPIRED } from "./access";
import { isMissingTable, type Bindings } from "./env";

// Each file costs a few calls and a run may only make so many, so a backlog
// is spread over several (hourly) runs.
const FILES_PER_RUN = 10;

/** Deletes files nobody claimed in time. Runs on the cron trigger. */
export async function deleteExpired(env: Bindings): Promise<void> {
  let expired: { id: string }[];
  try {
    const query = `SELECT d.id FROM documents d WHERE ${EXPIRED} ORDER BY d.updated_at LIMIT ?`;
    expired = (await env.DB.prepare(query).bind(FILES_PER_RUN).all<{ id: string }>()).results;
  } catch (e) {
    if (isMissingTable(e)) return; // no accounts yet, so nothing to claim
    throw e;
  }
  for (const { id } of expired) {
    // Through the document's own object, so it can't cross a save.
    const deleted = await env.DOCUMENT.get(env.DOCUMENT.idFromName(id)).deleteExpired(id);
    if (deleted) console.log("deleted unclaimed file", id);
  }
}
