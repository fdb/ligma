import { createDocument } from "./documents";
import { prepare, type Insert } from "./import";

/** What new documents start with, until their editor shows. */
const waiting = new Map<string, Insert>();

/** Makes a document from a file. Resolves to its id, or null when the user
 * changed their mind. Rejects with a message when the file can't be read. */
export async function openAsDocument(file: File) {
  const insert = await prepare(file);
  if (!insert) return null;
  const id = await createDocument().catch(() => {
    throw new Error("Couldn't create a file. Please try again.");
  });
  waiting.set(id, insert);
  // Only the name is lost if this fails.
  await fetch(`/api/documents/${id}`, {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name: file.name.replace(/\.[^.]+$/, "") }),
  }).catch(() => {});
  return id;
}

/** What a document starts with, the first time this is asked. */
export function takeOpening(id: string) {
  const insert = waiting.get(id);
  waiting.delete(id);
  return insert;
}
