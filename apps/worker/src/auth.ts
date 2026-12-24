import { Hono, type Context, type MiddlewareHandler } from "hono";
import { deleteCookie, getCookie, setCookie } from "hono/cookie";
import { randomToken, sha256 } from "./crypto";
import { isMissingTable, type AppEnv, type Bindings } from "./env";

/**
 * Sign-in with Google, for browsers and native apps.
 *
 * Browser: /google/start → Google → /google/callback sets a session cookie.
 *
 * Native app: it listens on a loopback port and opens the same start URL in
 * the system browser with `native_port`, `code_challenge` and `state`. The
 * callback then redirects a one-time code to that port, and the app trades
 * the code plus its PKCE verifier for a bearer token at /token. The app
 * never needs a Google client of its own.
 */

export type User = { id: string; email: string; name: string; picture: string | null };
export type Session = { user: User; tokenHash: string };

const DAY = 24 * 60 * 60 * 1000;
const SESSION_MS = 90 * DAY;
const CODE_MS = 2 * 60 * 1000;
const FLOW_SECONDS = 10 * 60;

type C = Context<AppEnv>;

export const accountsEnabled = (env: Bindings) =>
  Boolean(env.GOOGLE_CLIENT_ID && env.GOOGLE_CLIENT_SECRET);

// The __Host- prefix stops sibling subdomains from planting cookies, but
// browsers only accept it over HTTPS, so plain-HTTP local dev goes without.
const isHttps = (c: C) => new URL(c.req.url).protocol === "https:";
const cookieName = (c: C, name: string) => `${isHttps(c) ? "__Host-" : ""}ligma_${name}`;
const cookieOptions = (c: C, maxAge: number) =>
  ({ path: "/", httpOnly: true, sameSite: "Lax", secure: isHttps(c), maxAge }) as const;

const setSessionCookie = (c: C, token: string) =>
  setCookie(c, cookieName(c, "session"), token, cookieOptions(c, SESSION_MS / 1000));

async function createSession(env: Bindings, userId: string) {
  const token = randomToken();
  const now = Date.now();
  const expiresAt = now + SESSION_MS;
  await env.DB.batch([
    env.DB.prepare("DELETE FROM sessions WHERE expires_at < ?").bind(now),
    env.DB.prepare("INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?, ?, ?)").bind(
      await sha256(token),
      userId,
      expiresAt,
    ),
  ]);
  return { token, expiresAt };
}

/** Browsers label where a request came from. A cookie must not authorize
 * something another site (or a sibling subdomain) triggered. */
function isSameOrigin(c: C): boolean {
  const site = c.req.header("Sec-Fetch-Site");
  if (site) return site === "same-origin" || site === "none";
  const origin = c.req.header("Origin");
  if (!origin) return true; // not a browser cross-origin request
  try {
    return new URL(origin).host === (c.req.header("Host") ?? new URL(c.req.url).host);
  } catch {
    return false; // "null" origin
  }
}

/** Resolves the caller from a bearer token or the session cookie. */
export const session: MiddlewareHandler<AppEnv> = async (c, next) => {
  c.set("session", null);
  const bearer = c.req.header("Authorization")?.match(/^Bearer (.+)$/i)?.[1];
  const cookie = bearer ? undefined : getCookie(c, cookieName(c, "session"));
  const token = bearer ?? cookie;
  if (!token) return next();

  const tokenHash = await sha256(token);
  const now = Date.now();
  const row = await c.env.DB.prepare(
    `SELECT u.id, u.email, u.name, u.picture, s.expires_at
     FROM sessions s JOIN users u ON u.id = s.user_id
     WHERE s.token_hash = ? AND s.expires_at > ?`,
  )
    .bind(tokenHash, now)
    .first<User & { expires_at: number }>()
    .catch((e) => {
      if (isMissingTable(e)) return null;
      throw e;
    });

  if (!row) {
    // A native app has to learn that its token is dead. A browser with a
    // stale cookie is simply signed out.
    return bearer ? c.text("invalid or expired token", 401) : next();
  }
  const changesState =
    !["GET", "HEAD", "OPTIONS"].includes(c.req.method) || c.req.header("Upgrade") === "websocket";
  if (cookie && changesState && !isSameOrigin(c)) return c.text("cross-site request refused", 403);

  const { expires_at, ...user } = row;
  c.set("session", { user, tokenHash });
  // Sliding expiry, written at most once a day.
  if (expires_at - now < SESSION_MS - DAY && c.req.header("Upgrade") !== "websocket") {
    await c.env.DB.prepare("UPDATE sessions SET expires_at = ? WHERE token_hash = ?")
      .bind(now + SESSION_MS, tokenHash)
      .run();
    if (cookie) setSessionCookie(c, cookie);
  }
  return next();
};

type Native = { port: number; challenge: string; state: string };
type Flow = { state: string; nonce: string; verifier: string; returnTo: string; native?: Native };

type IdClaims = {
  iss?: string;
  aud?: string;
  exp?: number;
  nonce?: string;
  sub?: string;
  email?: string;
  email_verified?: boolean;
  name?: string;
  picture?: string;
};

/** Only paths on this site; anything else becomes the home page. */
function safePath(path: string | undefined, origin: string): string {
  try {
    const url = new URL(path ?? "/", origin);
    return url.origin === origin ? url.pathname + url.search : "/";
  } catch {
    return "/";
  }
}

function decodeClaims(idToken: string): IdClaims {
  const b64 = (idToken.split(".")[1] ?? "").replace(/-/g, "+").replace(/_/g, "/");
  const bytes = Uint8Array.from(atob(b64), (ch) => ch.charCodeAt(0));
  return JSON.parse(new TextDecoder().decode(bytes));
}

/** Trades Google's code for a verified identity, or null if anything is off. */
async function fetchIdentity(env: Bindings, code: string, flow: Flow, redirectUri: string) {
  const res = await fetch(env.GOOGLE_TOKEN_URL ?? "https://oauth2.googleapis.com/token", {
    method: "POST",
    body: new URLSearchParams({
      grant_type: "authorization_code",
      code,
      code_verifier: flow.verifier,
      client_id: env.GOOGLE_CLIENT_ID!,
      client_secret: env.GOOGLE_CLIENT_SECRET!,
      redirect_uri: redirectUri,
    }),
  });
  if (!res.ok) {
    console.error("google token exchange failed", res.status, await res.text());
    return null;
  }
  const { id_token } = (await res.json()) as { id_token?: string };
  // The token arrives straight from Google over TLS, which OpenID Connect
  // accepts in place of a signature check (Core 3.1.3.7). The claims still
  // have to match this sign-in.
  const claims = decodeClaims(id_token ?? "");
  const valid =
    (claims.iss === "https://accounts.google.com" || claims.iss === "accounts.google.com") &&
    claims.aud === env.GOOGLE_CLIENT_ID &&
    (claims.exp ?? 0) * 1000 > Date.now() &&
    claims.nonce === flow.nonce &&
    claims.sub &&
    claims.email &&
    claims.email_verified === true;
  if (!valid) {
    console.error("google id token rejected");
    return null;
  }
  return {
    sub: claims.sub!,
    email: claims.email!.toLowerCase(),
    name: (claims.name || claims.email!).slice(0, 40),
    picture: claims.picture ?? null,
  };
}

export const auth = new Hono<AppEnv>();

auth.get("/google/start", async (c) => {
  if (!accountsEnabled(c.env)) return c.text("sign-in is not configured", 503);
  const origin = new URL(c.req.url).origin;

  let native: Native | undefined;
  const port = c.req.query("native_port");
  if (port !== undefined) {
    const challenge = c.req.query("code_challenge") ?? "";
    const state = c.req.query("state") ?? "";
    const valid =
      /^\d{4,5}$/.test(port) &&
      Number(port) >= 1024 &&
      Number(port) <= 65535 &&
      /^[\w-]{43}$/.test(challenge) &&
      /^[\w-]{1,128}$/.test(state);
    if (!valid) return c.text("native_port, code_challenge (S256) and state required", 400);
    native = { port: Number(port), challenge, state };
  }

  const flow: Flow = {
    state: randomToken(),
    nonce: randomToken(),
    verifier: randomToken(),
    returnTo: safePath(c.req.query("return_to"), origin),
    native,
  };
  setCookie(c, cookieName(c, "signin"), JSON.stringify(flow), cookieOptions(c, FLOW_SECONDS));

  const url = new URL(c.env.GOOGLE_AUTH_URL ?? "https://accounts.google.com/o/oauth2/v2/auth");
  url.search = new URLSearchParams({
    client_id: c.env.GOOGLE_CLIENT_ID!,
    redirect_uri: `${origin}/api/auth/google/callback`,
    response_type: "code",
    scope: "openid email profile",
    state: flow.state,
    nonce: flow.nonce,
    code_challenge: await sha256(flow.verifier),
    code_challenge_method: "S256",
    prompt: "select_account",
  }).toString();
  return c.redirect(url.toString());
});

auth.get("/google/callback", async (c) => {
  if (!accountsEnabled(c.env)) return c.text("sign-in is not configured", 503);
  const origin = new URL(c.req.url).origin;
  const raw = getCookie(c, cookieName(c, "signin"));
  deleteCookie(c, cookieName(c, "signin"), cookieOptions(c, 0));

  let flow: Flow | null = null;
  try {
    flow = raw ? JSON.parse(raw) : null;
  } catch {
    /* handled below */
  }
  // No matching flow in this browser: expired, or somebody else's link.
  if (!flow || flow.state !== c.req.query("state")) return c.redirect("/?signin=failed");

  const finish = (params: Record<string, string>) => {
    const url = new URL(`http://127.0.0.1:${flow.native!.port}/callback`);
    url.search = new URLSearchParams({ ...params, state: flow.native!.state }).toString();
    return c.redirect(url.toString());
  };
  const fail = (reason: "cancelled" | "failed") =>
    flow.native ? finish({ error: reason }) : c.redirect(`/?signin=${reason}`);

  if (c.req.query("error")) {
    return fail(c.req.query("error") === "access_denied" ? "cancelled" : "failed");
  }
  const who = await fetchIdentity(
    c.env,
    c.req.query("code") ?? "",
    flow,
    `${origin}/api/auth/google/callback`,
  ).catch((e) => {
    console.error("google sign-in failed", e);
    return null;
  });
  if (!who) return fail("failed");

  const user = await c.env.DB.prepare(
    `INSERT INTO users (id, google_sub, email, name, picture) VALUES (?, ?, ?, ?, ?)
     ON CONFLICT(google_sub) DO UPDATE SET
       email = excluded.email, name = excluded.name, picture = excluded.picture
     RETURNING id`,
  )
    .bind(crypto.randomUUID(), who.sub, who.email, who.name, who.picture)
    .first<{ id: string }>();

  if (flow.native) {
    const code = randomToken();
    const now = Date.now();
    await c.env.DB.batch([
      c.env.DB.prepare("DELETE FROM login_codes WHERE expires_at < ?").bind(now),
      c.env.DB.prepare(
        "INSERT INTO login_codes (code_hash, user_id, code_challenge, expires_at) VALUES (?, ?, ?, ?)",
      ).bind(await sha256(code), user!.id, flow.native.challenge, now + CODE_MS),
    ]);
    return finish({ code });
  }
  setSessionCookie(c, (await createSession(c.env, user!.id)).token);
  return c.redirect(flow.returnTo);
});

auth.post("/token", async (c) => {
  const b = await c.req.json().catch(() => null);
  if (typeof b?.code !== "string" || typeof b?.code_verifier !== "string") {
    return c.text("code and code_verifier required", 400);
  }
  // Deleting is what makes the code single-use, even for a wrong verifier.
  const row = await c.env.DB.prepare(
    "DELETE FROM login_codes WHERE code_hash = ? RETURNING user_id, code_challenge, expires_at",
  )
    .bind(await sha256(b.code))
    .first<{ user_id: string; code_challenge: string; expires_at: number }>();
  if (
    !row ||
    row.expires_at < Date.now() ||
    row.code_challenge !== (await sha256(b.code_verifier))
  ) {
    return c.text("invalid or expired code", 400);
  }
  const { token, expiresAt } = await createSession(c.env, row.user_id);
  const user = await c.env.DB.prepare("SELECT id, email, name, picture FROM users WHERE id = ?")
    .bind(row.user_id)
    .first<User>();
  c.header("Cache-Control", "no-store");
  return c.json({ token, expires_at: expiresAt, user });
});

auth.post("/logout", async (c) => {
  const current = c.get("session");
  if (current) {
    await c.env.DB.prepare("DELETE FROM sessions WHERE token_hash = ?")
      .bind(current.tokenHash)
      .run();
  }
  deleteCookie(c, cookieName(c, "session"), cookieOptions(c, 0));
  return c.body(null, 204);
});
