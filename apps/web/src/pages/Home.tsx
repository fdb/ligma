import { useEffect, useRef, useState } from "react";
import { Link, useNavigate } from "@tanstack/react-router";
import { AccountMenu } from "../components/AccountMenu";
import { PagesDialog } from "../components/PagesDialog";
import { Thumbnail } from "../components/Thumbnail";
import { createDocument, listDocuments, timeLeft, type DocMeta } from "../lib/documents";
import { IMPORTABLE } from "../lib/import";
import { openAsDocument } from "../lib/opening";
import { loadSession, useSession } from "../lib/session";

function timeAgo(sqlDate: string): string {
  // D1's datetime('now') is UTC without a timezone suffix.
  const then = new Date(`${sqlDate.replace(" ", "T")}Z`).getTime();
  const mins = Math.round((Date.now() - then) / 60_000);
  if (mins < 1) return "just now";
  const ago = (n: number, unit: string) => `${n} ${unit}${n === 1 ? "" : "s"} ago`;
  if (mins < 60) return ago(mins, "minute");
  if (mins < 24 * 60) return ago(Math.round(mins / 60), "hour");
  return ago(Math.round(mins / (24 * 60)), "day");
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
  const [onlyShared, setOnlyShared] = useState(false);
  const theirs = docs?.filter((d) => d.role !== "owner" && d.owner_name) ?? [];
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
      className="min-h-full bg-panel font-sans text-[12px] text-ink"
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
      <header className="sticky top-0 z-10 flex h-14 items-center gap-2 border-b border-line bg-panel px-6">
        <span className="flex size-6 items-center justify-center rounded-md bg-accent text-on-accent">
          <svg width="13" height="13" viewBox="0 0 14 14" fill="currentColor" aria-hidden>
            <path d="M3 1.5h2.5v8.5H11v2.5H3z" />
          </svg>
        </span>
        <h1 className="flex-1 text-[14px] font-semibold">Ligma</h1>
        <button
          onClick={() => picker.current?.click()}
          disabled={opening}
          title="PDF, Illustrator, SVG or a picture"
          className="h-8 rounded-md border border-line px-3 font-medium hover:bg-well disabled:opacity-60"
        >
          {opening ? "Opening…" : "Open a file"}
        </button>
        <button
          onClick={create}
          disabled={creating}
          className="mr-2 h-8 rounded-md bg-accent px-3.5 font-semibold text-on-accent hover:brightness-110 disabled:opacity-60"
        >
          {creating ? "Creating…" : "New design file"}
        </button>
        <AccountMenu />
      </header>

      <main className="mx-auto max-w-[1160px] px-6 pt-8 pb-16">
        {error && (
          <p role="alert" className="mb-6 rounded-lg border border-danger px-3 py-2 text-danger">
            {error}
          </p>
        )}

        <div className="mb-5 flex h-8 items-center gap-4">
          <h2 className="flex-1 text-[20px] font-semibold tracking-tight">Files</h2>
          {theirs.length > 0 && (
            <div className="flex rounded-md bg-well p-0.5">
              {[
                ["Recent", false] as const,
                ["Shared with me", true] as const,
              ].map(([label, value]) => (
                <button
                  key={label}
                  aria-pressed={onlyShared === value}
                  onClick={() => setOnlyShared(value)}
                  className={`h-7 rounded-[5px] px-3 ${
                    onlyShared === value
                      ? "bg-raised font-medium shadow-[0_0_0_1px_rgb(0_0_0/0.08)]"
                      : "text-mid hover:text-ink"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
          )}
        </div>

        {session?.accounts && !session.user && docs !== null && docs.length > 0 && (
          <p className="-mt-2 mb-5 max-w-[70ch] leading-5 text-mid">
            Files made without an account are deleted 30 days after their last change. Sign in from
            this browser to claim yours and keep them.
          </p>
        )}
        {docs === null ? (
          <p className="text-mid">Loading…</p>
        ) : docs.length === 0 ? (
          <div className="rounded-lg border border-dashed border-line px-6 py-16 text-center">
            <p className="text-[14px] font-semibold">Nothing here yet</p>
            <p className="mt-1 leading-5 text-mid">
              Make a new design file, or drop a PDF, Illustrator, SVG or picture file here.
              {!session?.user && " You don't need an account."}
            </p>
          </div>
        ) : (
          <>
            <ul className="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-x-6 gap-y-7">
              {(onlyShared ? theirs : docs).map((d) => (
                <li key={d.id}>
                  <Link
                    to="/d/$docId"
                    params={{ docId: d.id }}
                    className="group block rounded-lg outline-none"
                  >
                    <Thumbnail doc={d} />
                    <span className="mt-2.5 block truncate text-[13px] font-semibold">{d.name}</span>
                    <span className="mt-0.5 block truncate text-mid">
                      Edited {timeAgo(d.updated_at)}
                      {origin(d) && ` · ${origin(d)}`}
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
            <p className="mt-10 text-mid">
              Drop a PDF, Illustrator, SVG or picture file anywhere on this page to open it.
            </p>
          </>
        )}
      </main>
    </div>
  );
}
