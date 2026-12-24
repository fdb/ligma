/** Files this browser opened or made, newest first. It is how signed-out
 * people find their files again, and how anyone gets back to a file that
 * was only shared by link. */
interface Recent {
  id: string;
  /** Present on files made here while signed out: proves it was us. */
  claim?: string;
}

const KEY = "ligma-recent-files";
const MAX = 50; // the server's lookup limit

function read(): Recent[] {
  try {
    const list = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(list) ? list : [];
  } catch {
    return [];
  }
}

function write(list: Recent[]) {
  localStorage.setItem(KEY, JSON.stringify(list.slice(0, MAX)));
}

export const recentIds = () => read().map((r) => r.id);

export function rememberFile(id: string, claim?: string) {
  const list = read();
  const known = list.find((r) => r.id === id);
  write([{ id, claim: claim ?? known?.claim }, ...list.filter((r) => r !== known)]);
}

export function forgetFile(id: string) {
  write(read().filter((r) => r.id !== id));
}

export const clearRecents = () => localStorage.removeItem(KEY);

/** Moves files made here while signed out into the signed-in account. */
export async function claimRecents() {
  await Promise.all(
    read()
      .filter((r) => r.claim)
      .map(async ({ id, claim }) => {
        try {
          const res = await fetch(`/api/documents/${id}/claim`, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ token: claim }),
          });
          if (res.status >= 500) return; // try again next time
        } catch {
          return;
        }
        write(read().map((r) => (r.id === id ? { id } : r)));
      }),
  );
}
