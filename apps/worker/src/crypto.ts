export function base64url(bytes: Uint8Array): string {
  return btoa(String.fromCharCode(...bytes))
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

/** 256 random bits, URL-safe. */
export const randomToken = () => base64url(crypto.getRandomValues(new Uint8Array(32)));

/** base64url(SHA-256(s)): how tokens are stored, and also PKCE's S256. */
export async function sha256(s: string): Promise<string> {
  return base64url(
    new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s))),
  );
}
