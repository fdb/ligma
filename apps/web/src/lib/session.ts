import { useEffect, useState } from "react";
import { clearDrafts, hasDrafts } from "./drafts";
import { claimRecents, clearRecents } from "./recents";

export interface User {
  id: string;
  email: string;
  name: string;
  picture: string | null;
}

export interface Session {
  /** False while the server has no Google client configured. */
  accounts: boolean;
  user: User | null;
}

let current: Session | null = null;
let pending: Promise<Session> | undefined;

/** Who is signed in. Asked once per page load; signing in or out reloads. */
export function loadSession(): Promise<Session> {
  return (pending ??= (async () => {
    const res = await fetch("/api/me");
    if (!res.ok) throw new Error(`session: ${res.status}`);
    const session = (await res.json()) as Session;
    // Files made in this browser before signing in move to the account.
    if (session.user) await claimRecents();
    return (current = session);
  })().catch((e) => {
    pending = undefined; // let the next caller retry
    throw e;
  }));
}

/** The signed-in user, if the session has loaded. */
export const signedInUser = (): User | null => current?.user ?? null;

export function useSession(): Session | null {
  const [session, setSession] = useState(current);
  useEffect(() => {
    loadSession().then(setSession, () => {});
  }, []);
  return session;
}

/** Goes to Google and comes back to the current page. */
export function signIn() {
  const here = location.pathname === "/" ? "/" : location.pathname + location.search;
  location.assign(`/api/auth/google/start?return_to=${encodeURIComponent(here)}`);
}

export async function signOut() {
  const question = "Some changes aren't saved to your account yet. Sign out and lose them?";
  if ((await hasDrafts()) && !confirm(question)) return;
  const res = await fetch("/api/auth/logout", { method: "POST" });
  if (!res.ok) return;
  // Don't leave files or their names behind on a shared computer.
  clearRecents();
  await clearDrafts();
  location.assign("/");
}
