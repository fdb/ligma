// Stand-in for Google's OpenID Connect endpoints, for E2E tests only. It
// checks what Google checks (client, redirect URI, PKCE) and lets a test
// pick an account by clicking its name. FAKE_GOOGLE_ACCOUNT picks it right away.
import { createHash, randomUUID } from "node:crypto";
import { createServer } from "node:http";

const ACCOUNTS = ["alice", "bob", "carol"];
const codes = new Map();
const b64 = (v) => Buffer.from(JSON.stringify(v)).toString("base64url");

createServer(async (req, res) => {
  const url = new URL(req.url, "http://localhost:8799");
  const send = (status, body, headers = {}) => res.writeHead(status, headers).end(body);

  if (url.pathname === "/auth") {
    const account = url.searchParams.get("account") ?? process.env.FAKE_GOOGLE_ACCOUNT;
    const back = new URL(url.searchParams.get("redirect_uri"));
    back.searchParams.set("state", url.searchParams.get("state"));
    if (!account) {
      const links = [...ACCOUNTS, "cancel"].map(
        (a) => `<p><a href="${url.href.replaceAll("&", "&amp;")}&amp;account=${a}">${a}</a></p>`,
      );
      return send(200, links.join(""), { "Content-Type": "text/html" });
    }
    if (account === "cancel") {
      back.searchParams.set("error", "access_denied");
    } else {
      const code = randomUUID();
      codes.set(code, { account, ...Object.fromEntries(url.searchParams) });
      back.searchParams.set("code", code);
    }
    return send(302, "", { Location: back.href });
  }

  if (url.pathname === "/token") {
    let body = "";
    for await (const chunk of req) body += chunk;
    const p = new URLSearchParams(body);
    const grant = codes.get(p.get("code"));
    codes.delete(p.get("code"));
    const challenge = createHash("sha256")
      .update(p.get("code_verifier") ?? "")
      .digest("base64url");
    if (
      !grant ||
      p.get("client_id") !== "e2e-client" ||
      p.get("client_secret") !== "e2e-secret" ||
      p.get("redirect_uri") !== grant.redirect_uri ||
      challenge !== grant.code_challenge
    ) {
      return send(400, "invalid_grant");
    }
    const claims = {
      iss: "https://accounts.google.com",
      aud: "e2e-client",
      exp: Math.floor(Date.now() / 1000) + 3600,
      nonce: grant.nonce,
      sub: `sub-${grant.account}`,
      email: `${grant.account}@Example.com`,
      email_verified: true,
      name: grant.account[0].toUpperCase() + grant.account.slice(1),
    };
    return send(200, JSON.stringify({ id_token: `${b64({ alg: "none" })}.${b64(claims)}.` }), {
      "Content-Type": "application/json",
    });
  }
  send(200, "ok");
}).listen(8799);
