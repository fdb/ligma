import { DurableObject } from "cloudflare:workers";
import { EXPIRED } from "./access";
import type { Bindings } from "./env";
import { authorMetadata, versionKey } from "./history";

const EMPTY_DOC = '{"nodes":[],"next_id":1}';

/** WebSocket close code telling clients to look up their access again. */
const ACCESS_CHANGED = 4001;

type PeerMeta = { id: string; name: string; color: string };

/**
 * One Durable Object per document: the single-writer authority for its
 * content. It serializes version bumps (concurrent saves cannot race)
 * and hosts the document's WebSocket presence sessions: live cursors
 * plus "a new version was saved" notifications that let other editors
 * refresh. Content stays in R2, metadata in D1.
 */
export class DocumentObject extends DurableObject<Bindings> {
  /** Tail of the save queue; see `save`. */
  private saving: Promise<unknown> = Promise.resolve();

  /** WebSocket join: /api/documents/:id/ws?name=…&color=… */
  async fetch(request: Request): Promise<Response> {
    if (request.headers.get("Upgrade") !== "websocket") {
      return new Response("expected websocket", { status: 426 });
    }
    const url = new URL(request.url);
    const meta: PeerMeta = {
      id: crypto.randomUUID().slice(0, 8),
      name: (url.searchParams.get("name") ?? "Guest").slice(0, 40),
      color: (url.searchParams.get("color") ?? "#0ea5e9").slice(0, 16),
    };
    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    // Hibernation API: the runtime may evict this object between
    // messages; the attachment survives and identifies the peer.
    this.ctx.acceptWebSocket(server);
    server.serializeAttachment(meta);
    server.send(JSON.stringify({ t: "hello", id: meta.id }));
    this.broadcast({ t: "join", ...meta }, server);
    return new Response(null, { status: 101, webSocket: client });
  }

  webSocketMessage(ws: WebSocket, message: string | ArrayBuffer) {
    if (typeof message !== "string" || message.length > 1024) return;
    let msg: { t?: string; x?: number; y?: number };
    try {
      msg = JSON.parse(message);
    } catch {
      return;
    }
    const meta = ws.deserializeAttachment() as PeerMeta | null;
    if (!meta) return;
    if (msg.t === "cursor" && typeof msg.x === "number" && typeof msg.y === "number") {
      this.broadcast({ t: "cursor", ...meta, x: msg.x, y: msg.y }, ws);
    } else if (msg.t === "chat" && typeof (msg as { body?: string }).body === "string") {
      const body = (msg as { body: string }).body.trim().slice(0, 500);
      if (body) this.broadcast({ t: "chat", ...meta, body, ts: Date.now() }, ws);
    }
  }

  webSocketClose(ws: WebSocket) {
    const meta = ws.deserializeAttachment() as PeerMeta | null;
    if (meta) this.broadcast({ t: "leave", id: meta.id }, ws);
  }

  webSocketError(ws: WebSocket) {
    this.webSocketClose(ws);
  }

  /** Broadcast an app-level event (e.g. comments changed) to all
   * presence sessions. Called by HTTP routes through the stub. */
  async notify(msg: unknown): Promise<void> {
    this.broadcast(msg);
  }

  /** Sharing changed: drop every live session. Each client reconnects
   * through the worker, which checks its access again. */
  async accessChanged(): Promise<void> {
    for (const sock of this.ctx.getWebSockets()) {
      try {
        sock.close(ACCESS_CHANGED, "access changed");
      } catch {
        // Already gone.
      }
    }
  }

  private broadcast(msg: unknown, except?: WebSocket) {
    const s = JSON.stringify(msg);
    for (const sock of this.ctx.getWebSockets()) {
      if (sock === except) continue;
      try {
        sock.send(s);
      } catch {
        // Peer already gone; close events clean it up.
      }
    }
  }

  private async currentVersion(id: string): Promise<number | null> {
    const row = await this.env.DB.prepare("SELECT current_version FROM documents WHERE id = ?")
      .bind(id)
      .first<{ current_version: number }>();
    return row ? row.current_version : null;
  }

  /** The current content and its version, or null if there is none. */
  async load(id: string): Promise<{ version: number; body: string } | null> {
    const version = await this.currentVersion(id);
    if (version === null) return null;
    if (version === 0) return { version, body: EMPTY_DOC };
    const obj = await this.env.DOCS.get(versionKey(id, version));
    return obj && { version, body: await obj.text() };
  }

  /**
   * Stores a new version. With `expected`, only if that is still the
   * current version. Saves queue up behind each other: D1 and R2 calls let
   * other requests in between, so two saves could otherwise read the same
   * version and overwrite each other's blob. Null if the document is gone.
   */
  save(
    id: string,
    body: string,
    author: string | null,
    session?: string,
    expected?: number,
  ): Promise<{ ok: boolean; version: number } | null> {
    return this.enqueue(() => this.saveNow(id, body, author, session, expected));
  }

  private enqueue<T>(task: () => Promise<T>): Promise<T> {
    const run = this.saving.then(task);
    this.saving = run.catch(() => {});
    return run;
  }

  /** Deletes the document if it is still unclaimed and expired. */
  deleteExpired(id: string): Promise<boolean> {
    return this.enqueue(async () => {
      const db = this.env.DB;
      // One transaction, and the first statement checks again: the file may
      // have been claimed or changed since the cleanup listed it.
      const gone = "NOT EXISTS (SELECT 1 FROM documents WHERE id = ?1)";
      const [doc] = await db.batch([
        db.prepare(`DELETE FROM documents AS d WHERE d.id = ? AND ${EXPIRED}`).bind(id),
        db.prepare(`DELETE FROM document_access WHERE doc_id = ?1 AND ${gone}`).bind(id),
        db.prepare(`DELETE FROM comments WHERE doc_id = ?1 AND ${gone}`).bind(id),
      ]);
      if (doc.meta.changes !== 1) return false;

      // Content last: if this stops halfway, what stays behind is unreachable.
      const prefix = `docs/${id}/`;
      for (;;) {
        const { objects, truncated } = await this.env.DOCS.list({ prefix });
        if (objects.length) await this.env.DOCS.delete(objects.map((o) => o.key));
        if (!truncated) break;
      }
      await this.accessChanged();
      return true;
    });
  }

  private async saveNow(
    id: string,
    body: string,
    user: string | null,
    session?: string,
    expected?: number,
  ) {
    const current = await this.currentVersion(id);
    if (current === null) return null;
    if (expected !== undefined && expected !== current) return { ok: false, version: current };
    const version = current + 1;

    // The presence session of the saver, who doesn't need to hear about it.
    const saver = session
      ? this.ctx
          .getWebSockets()
          .find((s) => (s.deserializeAttachment() as PeerMeta | null)?.id === session)
      : undefined;
    const guest = (saver?.deserializeAttachment() as PeerMeta | null | undefined)?.name;
    const author = user ?? guest ?? "Guest";

    // Blob first, then metadata: if the metadata write fails, the previous
    // version stays current and the orphaned blob is harmless.
    await this.env.DOCS.put(versionKey(id, version), body, {
      customMetadata: authorMetadata(author),
    });
    await this.env.DB.prepare(
      `UPDATE documents SET updated_at = datetime('now'), current_version = ?2, size = ?3
       WHERE id = ?1`,
    )
      .bind(id, version, body.length)
      .run();

    // Tell the other live editors a new version exists.
    this.broadcast({ t: "version", v: version }, saver);
    return { ok: true, version };
  }
}
