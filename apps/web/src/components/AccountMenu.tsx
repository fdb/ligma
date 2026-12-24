import { useEffect, useRef, useState } from "react";
import { signIn, signOut, useSession, type User } from "../lib/session";
import { Icon } from "./Icon";

export function Avatar({ user, size = 28 }: { user: User; size?: number }) {
  const [broken, setBroken] = useState(false);
  const style = { width: size, height: size };
  return user.picture && !broken ? (
    <img
      src={user.picture}
      alt=""
      referrerPolicy="no-referrer"
      onError={() => setBroken(true)}
      className="rounded-full"
      style={style}
    />
  ) : (
    <span
      className="flex items-center justify-center rounded-full bg-sky-500 text-[12px] font-bold text-white"
      style={style}
    >
      {user.name.charAt(0).toUpperCase()}
    </span>
  );
}

export function SignInButton({ label = "Sign in with Google" }: { label?: string }) {
  return (
    <button
      onClick={signIn}
      className="flex h-7 shrink-0 items-center gap-2 rounded-md border border-zinc-200 bg-white px-2.5 text-[12px] font-semibold text-zinc-700 transition-colors hover:bg-zinc-100"
    >
      <Icon name="google" size={14} />
      {label}
    </button>
  );
}

/** Sign-in button, or the account's avatar with a sign-out menu. Empty
 * while the server has no sign-in configured. */
export function AccountMenu({ signInLabel }: { signInLabel?: string }) {
  const session = useSession();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => {
      if (!root.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("pointerdown", close);
    return () => window.removeEventListener("pointerdown", close);
  }, [open]);

  if (session?.user) {
    const { user } = session;
    return (
      <div ref={root} className="relative">
        <button
          title={`Signed in as ${user.email}`}
          aria-label="Account"
          aria-expanded={open}
          onClick={() => setOpen((o) => !o)}
          className="block rounded-full hover:opacity-85"
        >
          <Avatar user={user} />
        </button>
        {open && (
          <div className="absolute top-full right-0 z-40 mt-1.5 w-56 rounded-lg border border-zinc-200 bg-white p-1 shadow-xl">
            <div className="border-b border-zinc-100 px-2.5 pt-1.5 pb-2">
              <div className="truncate font-semibold text-zinc-800">{user.name}</div>
              <div className="truncate text-[11px] text-zinc-400">{user.email}</div>
            </div>
            <button
              onClick={signOut}
              className="mt-1 w-full rounded-md px-2.5 py-1.5 text-left text-zinc-700 hover:bg-zinc-100"
            >
              Sign out
            </button>
          </div>
        )}
      </div>
    );
  }
  return session?.accounts ? <SignInButton label={signInLabel} /> : null;
}
