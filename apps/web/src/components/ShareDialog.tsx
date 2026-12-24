import { useCallback, useEffect, useRef, useState } from "react";
import { timeLeft, type DocMeta, type LinkRole } from "../lib/documents";
import { useSession } from "../lib/session";
import { SignInButton } from "./AccountMenu";

type MemberRole = "view" | "edit";
interface Sharing {
  link_role: LinkRole;
  members: { email: string; role: MemberRole }[];
}

const LINK_LABELS: Record<LinkRole, string> = {
  none: "Only invited people can open this file",
  view: "Anyone with the link can view",
  edit: "Anyone with the link can edit",
};

const select =
  "h-7 rounded-md border border-zinc-200 bg-white px-1.5 text-[12px] text-zinc-700 outline-none focus:ring-1 focus:ring-sky-400";

export function ShareDialog({ doc, onClose }: { doc: DocMeta; onClose: () => void }) {
  const session = useSession();
  const [sharing, setSharing] = useState<Sharing | null>(null);
  const [email, setEmail] = useState("");
  const [role, setRole] = useState<MemberRole>("edit");
  const [error, setError] = useState("");
  const [copied, setCopied] = useState(false);
  const isOwner = doc.role === "owner";
  const dialog = useRef<HTMLDivElement>(null);

  // Take focus from the canvas, unless the email field already did.
  useEffect(() => {
    if (!dialog.current?.contains(document.activeElement)) dialog.current?.focus();
  }, []);

  const refresh = useCallback(async () => {
    const res = await fetch(`/api/documents/${doc.id}/sharing`);
    if (!res.ok) throw new Error();
    setSharing(await res.json());
  }, [doc.id]);

  useEffect(() => {
    if (isOwner) refresh().catch(() => setError("Couldn't load who has access."));
  }, [isOwner, refresh]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  /** Sends one change and shows what the server now has. */
  const change = async (path: string, method: string, body?: unknown): Promise<boolean> => {
    setError("");
    try {
      const res = await fetch(`/api/documents/${doc.id}/${path}`, {
        method,
        headers: { "Content-Type": "application/json" },
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      if (!res.ok) {
        setError(`That didn't work: ${await res.text()}.`);
        return false;
      }
      await refresh();
      return true;
    } catch {
      setError("Couldn't reach the server. Try again.");
      return false;
    }
  };
  const memberPath = (address: string) => `members/${encodeURIComponent(address)}`;

  const copyLink = async () => {
    try {
      await navigator.clipboard.writeText(`${location.origin}/d/${doc.id}`);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      setError("Couldn't copy. The link is in your address bar.");
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-zinc-900/20 pt-24"
      onPointerDown={(e) => e.target === e.currentTarget && onClose()}
      // Canvas shortcuts listen on window; keep them out of the dialog.
      onKeyDown={(e) => e.key !== "Escape" && e.stopPropagation()}
    >
      <div
        ref={dialog}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label="Share this file"
        className="w-[26rem] rounded-xl border border-zinc-200 bg-white p-4 shadow-xl outline-none"
      >
        <div className="mb-3 flex items-center justify-between gap-3">
          <h2 className="truncate text-[14px] font-semibold text-zinc-900">Share “{doc.name}”</h2>
          <button
            onClick={copyLink}
            className="h-7 shrink-0 rounded-md px-2 text-[12px] font-semibold text-sky-600 hover:bg-sky-50"
          >
            {copied ? "Link copied" : "Copy link"}
          </button>
        </div>

        {isOwner && (
          <>
            <form
              className="flex gap-1.5"
              onSubmit={async (e) => {
                e.preventDefault();
                if (await change(memberPath(email.trim()), "PUT", { role })) setEmail("");
              }}
            >
              <input
                autoFocus
                type="email"
                required
                value={email}
                onChange={(e) => setEmail(e.currentTarget.value)}
                placeholder="Email address"
                aria-label="Email address"
                className="h-7 min-w-0 flex-1 rounded-md bg-zinc-100 px-2 text-[12px] text-zinc-800 outline-none focus:ring-1 focus:ring-sky-400"
              />
              <select
                value={role}
                onChange={(e) => setRole(e.currentTarget.value as MemberRole)}
                aria-label="Access for the new person"
                className={select}
              >
                <option value="edit">Can edit</option>
                <option value="view">Can view</option>
              </select>
              <button className="h-7 rounded-md bg-sky-500 px-3 text-[12px] font-semibold text-white hover:bg-sky-600">
                Invite
              </button>
            </form>
            <p className="mt-1.5 text-[11px] text-zinc-400">
              Ligma doesn't send an email. Send them the link yourself; they sign in with this
              address.
            </p>

            <ul className="my-3 max-h-60 overflow-y-auto border-y border-zinc-100 py-1.5">
              <li className="flex h-8 items-center justify-between">
                <span className="truncate text-zinc-800">{session?.user?.email} (you)</span>
                <span className="px-1.5 text-[12px] text-zinc-400">Owner</span>
              </li>
              {sharing?.members.map((m) => (
                <li
                  key={m.email}
                  data-testid="share-member"
                  className="flex h-8 items-center justify-between gap-2"
                >
                  <span className="truncate text-zinc-800">{m.email}</span>
                  <select
                    value={m.role}
                    aria-label={`Access for ${m.email}`}
                    className={select}
                    onChange={(e) => {
                      const next = e.currentTarget.value;
                      if (next === "remove") change(memberPath(m.email), "DELETE");
                      else change(memberPath(m.email), "PUT", { role: next });
                    }}
                  >
                    <option value="edit">Can edit</option>
                    <option value="view">Can view</option>
                    <option value="remove">Remove</option>
                  </select>
                </li>
              ))}
            </ul>

            {sharing && (
              <select
                value={sharing.link_role}
                aria-label="Link access"
                onChange={(e) => change("sharing", "PUT", { link_role: e.currentTarget.value })}
                className={`${select} w-full`}
              >
                {Object.entries(LINK_LABELS).map(([value, label]) => (
                  <option key={value} value={value}>
                    {label}
                  </option>
                ))}
              </select>
            )}
          </>
        )}

        {!isOwner && (
          <div className="space-y-3 text-zinc-500">
            <p>
              {LINK_LABELS[doc.link_role]}.
              {doc.expires_at &&
                ` This file isn't in an account, so it is deleted 30 days after its last change (${timeLeft(doc)}).`}
              {doc.owner_name && ` ${doc.owner_name} owns this file and decides who has access.`}
            </p>
            {!doc.owner_name && session?.accounts && !session.user && (
              <div className="flex items-center justify-between gap-3">
                <span>If you made it in this browser, sign in to claim it and invite people.</span>
                <SignInButton />
              </div>
            )}
          </div>
        )}
        {error && (
          <p role="alert" className="mt-2 text-[12px] text-rose-600">
            {error}
          </p>
        )}
      </div>
    </div>
  );
}
