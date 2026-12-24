import type { DocumentObject } from "./document";
import type { Session } from "./auth";

export type Bindings = {
  DB: D1Database;
  DOCS: R2Bucket;
  DOCUMENT: DurableObjectNamespace<DocumentObject>;
  /** Secrets. Accounts are off until both are set. */
  GOOGLE_CLIENT_ID?: string;
  GOOGLE_CLIENT_SECRET?: string;
  /** Overridden by the E2E tests, which run a stand-in for Google. */
  GOOGLE_AUTH_URL?: string;
  GOOGLE_TOKEN_URL?: string;
};

export type AppEnv = { Bindings: Bindings; Variables: { session: Session | null } };

/** True when a query failed because schema.sql hasn't been applied since
 * accounts were added. No document can be private in such a database. */
export const isMissingTable = (e: unknown) => /no such table/i.test(String(e));
