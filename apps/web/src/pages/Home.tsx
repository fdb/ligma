import { useEffect, useRef, useState } from "react";
import { Link, useNavigate } from "@tanstack/react-router";
import { AccountMenu } from "../components/AccountMenu";
import { Icon } from "../components/Icon";
import { PagesDialog } from "../components/PagesDialog";
import { createDocument, listDocuments, timeLeft, type DocMeta } from "../lib/documents";
import { IMPORTABLE } from "../lib/import";
import { openAsDocument } from "../lib/opening";
import { loadSession, useSession } from "../lib/session";

function timeAgo(sqlDate: string): string {
  // D1's datetime('now') is UTC without a timezone suffix.
  const then = new Date(`${sqlDate.replace(" ", "T")}Z`).getTime();
  const mins = Math.round((Date.now() - then) / 60_000);
  if (mins < 1) return "just now";
  if (mins < 60) return `${mins}m ago`;
  if (mins < 24 * 60) return `${Math.round(mins / 60)}h ago`;
  return `${Math.round(mins / (24 * 60))}d ago`;
}

/** Whose file it is, or how long an unclaimed one has left. */
function origin(d: DocMeta): string | null {
  if (d.role === "owner" || !d.owner_name) return timeLeft(d);
  return `${d.owner_name}${d.role === "view" ? " · view only" : ""}`;
}

// Set by the sign-in callback when it sends people back here.
const SIGN_IN_ERRORS: Record<string, string> = {
  cancelled: "Sign-in was cancelled.",
  failed: "Google sign-in didn't work. Please try again.",
};

export function Home() {
  const session = useSession();
  const [error, setError] = useState(
    () => SIGN_IN_ERRORS[new URLSearchParams(location.search).get("signin") ?? ""] ?? "",
  );
  const [docs, setDocs] = useState<DocMeta[] | null>(null);
  const [creating, setCreating] = useState(false);
  const navigate = useNavigate();

  useEffect(() => {
    // The session first: signing in moves this browser's files over.
    loadSession()
      .then(listDocuments)
      .then(setDocs)
      .catch(() => {
        setDocs([]);
        setError("Couldn't load your files. Reload to try again.");
      });
  }, []);

  const create = async () => {
    setCreating(true);
    try {
      navigate({ to: "/d/$docId", params: { docId: await createDocument() } });
    } catch {
      setError("Couldn't create a file. Please try again.");
      setCreating(false);
    }
  };

  const picker = useRef<HTMLInputElement>(null);
  const [opening, setOpening] = useState(false);
  const open = async (file: File | undefined) => {
    if (!file || opening) return;
    setError("");
    setOpening(true);
    try {
      const docId = await openAsDocument(file);
      if (docId) navigate({ to: "/d/$docId", params: { docId } });
    } catch (e) {
      setError((e as Error).message);
    }
    setOpening(false);
  };

  return (
    <div
      className="min-h-full bg-zinc-50 font-sans text-[13px] text-zinc-800"
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => {
        e.preventDefault();
        void open(e.dataTransfer.files[0]);
      }}
    >
      <PagesDialog />
      <input
        ref={picker}
        type="file"
        accept={`${IMPORTABLE},image/*`}
        className="hidden"
        data-testid="open-input"
        onChange={(e) => {
          void open(e.currentTarget.files?.[0]);
          e.currentTarget.value = "";
        }}
      />
      <div className="mx-auto max-w-2xl px-6 py-16">
        <header className="mb-12 flex items-center gap-3">
          <div className="flex size-9 items-center justify-center rounded-lg bg-sky-500 text-white shadow-sm">
            <svg width="18" height="18" viewBox="0 0 14 14" fill="currentColor" aria-hidden>
              <path d="M3 1.5h2.5v8.5H11v2.5H3z" />
            </svg>
          </div>
          <div className="flex-1">
            <h1 className="text-xl font-bold tracking-tight text-zinc-900">Ligma</h1>
            <p className="text-zinc-400">Design files, light as air.</p>
          </div>
          <AccountMenu />
        </header>

        {error && (
          <p
            role="alert"
            className="mb-4 rounded-lg border border-rose-200 bg-rose-50 px-4 py-2.5 text-rose-700"
          >
            {error}
          </p>
        )}

        <button
          onClick={create}
          disabled={creating}
          className="mb-3 flex w-full items-center gap-4 rounded-xl border border-zinc-200 bg-white p-5 text-left shadow-sm transition-all hover:border-sky-300 hover:shadow disabled:opacity-60"
        >
          <span className="flex size-10 items-center justify-center rounded-lg bg-sky-50 text-sky-500">
            <Icon name="plus" />
          </span>
          <span>
            <span className="block text-[14px] font-semibold text-zinc-900">
              {creating ? "Creating…" : "New design file"}
            </span>
            <span className="text-zinc-400">
              {session?.user
                ? "Start from a blank canvas. Private until you share it."
                : "Start from a blank canvas. No account needed."}
            </span>
          </span>
        </button>

        <button
          onClick={() => picker.current?.click()}
          disabled={opening}
          className="mb-12 flex w-full items-center gap-4 rounded-xl border border-zinc-200 bg-white p-5 text-left shadow-sm transition-all hover:border-sky-300 hover:shadow disabled:opacity-60"
        >
          <span className="flex size-10 items-center justify-center rounded-lg bg-sky-50 text-sky-500">
            <Icon name="image" />
          </span>
          <span>
            <span className="block text-[14px] font-semibold text-zinc-900">
              {opening ? "Opening…" : "Open a file"}
            </span>
            <span className="text-zinc-400">
              PDF, Illustrator, SVG or a picture. You can also drop it here.
            </span>
          </span>
        </button>

        <h2 className="mb-3 text-[11px] font-semibold tracking-wide text-zinc-400 uppercase">
          Recent files
        </h2>
        {session?.accounts && !session.user && docs !== null && docs.length > 0 && (
          <p className="-mt-1.5 mb-3 text-zinc-400">
            Files made without an account are deleted 30 days after their last change. Sign in from
            this browser to claim yours and keep them.
          </p>
        )}
        {docs === null ? (
          <p className="py-2 text-zinc-400">Loading…</p>
        ) : docs.length === 0 ? (
          <p className="rounded-lg border border-dashed border-zinc-200 px-4 py-6 text-center text-zinc-400">
            Nothing here yet — your files will show up here once you create one.
          </p>
        ) : (
          <ul className="overflow-hidden rounded-xl border border-zinc-200 bg-white shadow-sm">
            {docs.map((d) => (
              <li key={d.id} className="border-b border-zinc-100 last:border-b-0">
                <Link
                  to="/d/$docId"
                  params={{ docId: d.id }}
                  className="flex items-center gap-3 px-4 py-3 transition-colors hover:bg-sky-50/60"
                >
                  <span className="text-zinc-400">
                    <Icon name="frame" size={14} />
                  </span>
                  <span className="flex-1 truncate font-medium text-zinc-800">{d.name}</span>
                  {origin(d) && (
                    <span className="max-w-40 truncate text-zinc-400">{origin(d)}</span>
                  )}
                  <span className="font-mono text-[11px] text-zinc-400">
                    {d.current_version === 0 ? "empty" : `v${d.current_version}`}
                  </span>
                  <span className="w-20 text-right text-zinc-400">{timeAgo(d.updated_at)}</span>
                </Link>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
