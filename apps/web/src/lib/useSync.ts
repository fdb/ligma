import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import { fetchContent, keepCopy, putContent, type Saved } from "./content";
import { claimDrafts, dropDraft, saveDraft } from "./drafts";
import { recoverDrafts } from "./recover";

export type SaveState = "idle" | "saving" | "saved" | "error" | "offline";

const AUTOSAVE_MS = 1500;
const DRAFT_MS = 300;
const MAX_RETRY_MS = 30_000;
/** Browsers refuse larger requests from a page that is closing. */
const MAX_KEEPALIVE = 60_000;

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

/**
 * Keeps one open document and the server in step. Saves name the version
 * they build on; when someone else saved first, their version is merged in
 * and the result saved instead. Unsaved work is also kept in the browser.
 */
class Sync {
  state: SaveState = "idle";
  onState: (s: SaveState) => void = () => {};
  onNotice: (text: string) => void = () => {};
  private readonly tab = crypto.randomUUID();
  /** The version our changes start from. */
  private base: Saved;
  /** The engine's document generation that equals `base`. */
  private savedGen: number;
  private queue: Promise<unknown> = Promise.resolve();
  private release: () => void;
  private draftTimer = 0;
  private retryTimer = 0;
  private retryMs = 2000;
  /** A save failed since the last one that worked, so this is offline work. */
  private wasOffline = false;
  /** Set when a newer app saved the file: this one can't merge or save. */
  private outdated = false;
  private onSaved: () => void = () => {};
  /** Copies for the version history that the server doesn't have yet. */
  private copies: string[] = [];
  private closed = false;

  constructor(
    private readonly engine: Engine,
    private readonly docId: string,
    loaded: Saved,
    /** Changes when the owner changes the sharing. */
    public readOnly: boolean,
    private readonly session: RefObject<string | null>,
  ) {
    this.base = loaded;
    this.savedGen = engine.doc_generation();
    this.release = claimDrafts(docId, this.tab);
  }

  get dirty(): boolean {
    return this.engine.doc_generation() !== this.savedGen;
  }

  private setState(s: SaveState) {
    this.state = s;
    if (!this.closed) this.onState(s);
  }

  /** One at a time: a save and a merge must not see each other halfway. */
  private enqueue<T>(task: () => Promise<T>): Promise<T> {
    const run = this.queue.then(task);
    this.queue = run.catch(() => {});
    return run;
  }

  /** Looks for work that an earlier tab left unsaved. */
  recover(): Promise<void> {
    if (this.readOnly) return Promise.resolve();
    return this.enqueue(async () => {
      if (this.closed) return;
      const found = await recoverDrafts(this.engine, this.docId, this.base, () => this.closed);
      if (!found.changed) return;
      this.savedGen = -1;
      this.onSaved = found.done;
      this.copies.push(...found.copies);
      await this.sendCopies();
      if (found.recovered) this.onNotice("Changes that weren't saved last time are back.");
    });
  }

  save(): Promise<void> {
    clearTimeout(this.retryTimer);
    return this.enqueue(async () => {
      if (this.readOnly || this.outdated) return;
      if (!this.dirty) return this.flash("saved");
      this.setState("saving");
      while (this.dirty) {
        const gen = this.engine.doc_generation();
        const json = this.engine.to_json();
        const result = await putContent(
          this.docId,
          json,
          this.base.version,
          this.session.current,
        );
        if (typeof result === "number") {
          this.base = { json, version: result };
          this.savedGen = gen;
          this.saved();
          break; // changes made meanwhile have their own autosave
        }
        if (result === "refused") return this.setState("error");
        if (result === "offline") return this.retryLater();
        try {
          const newer = await this.merge();
          if (this.outdated) return this.setState("error");
          if (!newer) return this.retryLater();
        } catch {
          return this.retryLater();
        }
      }
      if (this.dirty) this.keepDraft();
      this.flash("saved");
      await this.sendCopies();
    });
  }

  private async sendCopies() {
    while (this.copies.length && (await keepCopy(this.docId, this.copies[0]))) {
      this.copies.shift();
    }
  }

  private saved() {
    this.wasOffline = false;
    this.retryMs = 2000;
    clearTimeout(this.draftTimer);
    dropDraft(this.docId, this.tab);
    this.onSaved();
    this.onSaved = () => {};
  }

  private flash(s: SaveState) {
    this.setState(s);
    setTimeout(() => this.state === s && this.setState("idle"), 1500);
  }

  private retryLater() {
    this.wasOffline = true;
    this.setState("offline");
    if (this.closed) return;
    this.retryTimer = window.setTimeout(() => this.save(), this.retryMs);
    this.retryMs = Math.min(this.retryMs * 2, MAX_RETRY_MS);
  }

  /** Someone else saved, or the connection is back. */
  refresh(): Promise<void> {
    return this.enqueue(async () => {
      if (this.outdated) return;
      await this.merge().catch(() => {}); // the next event or save retries
    });
  }

  /** Brings in the server's version. Answers whether there was a newer one. */
  private async merge(): Promise<boolean> {
    const theirs = await fetchContent(this.docId);
    if (theirs.version <= this.base.version) return false;
    const conflicts = this.engine.conflict_count();
    let ours: string | null;
    let result: string;
    for (;;) {
      ours = this.dirty ? this.engine.to_json() : null;
      result = this.engine.update(this.base.json, theirs.json);
      if (result !== "busy") break;
      await wait(300); // a drag or text edit is going on
      if (this.closed) throw new Error("closed halfway"); // the draft is merged next time
    }
    if (result === "unreadable") {
      this.outdated = true;
      this.onNotice(
        "This file was saved by a newer version of Ligma. Reload the page to continue; your changes are kept.",
      );
      return true;
    }
    this.base = theirs;
    if (result === "same") {
      this.savedGen = this.engine.doc_generation();
      if (ours) this.saved();
    } else {
      this.keepDraft();
    }
    if (ours && (this.wasOffline || this.engine.conflict_count() > conflicts)) {
      this.copies.push(ours);
      await this.sendCopies();
    }
    return true;
  }

  /** Called after every change. */
  changed() {
    clearTimeout(this.draftTimer);
    if (this.dirty) this.draftTimer = window.setTimeout(() => this.keepDraft(), DRAFT_MS);
  }

  private keepDraft() {
    clearTimeout(this.draftTimer);
    if (this.readOnly || !this.dirty) return;
    saveDraft({
      docId: this.docId,
      tab: this.tab,
      baseVersion: this.base.version,
      base: this.base.json,
      ours: this.engine.to_json(),
      changedAt: Date.now(),
    });
  }

  /** The page is going away: there is no time to hear back, let alone to
   * merge. The draft stays, and is merged when the file is opened again. */
  leave() {
    if (this.readOnly || this.outdated || !this.dirty) return;
    this.keepDraft();
    const json = this.engine.to_json();
    const keepalive = json.length < MAX_KEEPALIVE;
    putContent(this.docId, json, this.base.version, this.session.current, keepalive);
  }

  /** The editor closes but the page stays, so the save can finish. */
  async close() {
    this.closed = true;
    clearTimeout(this.retryTimer);
    this.keepDraft();
    if (this.dirty) await this.save().catch(() => {});
    clearTimeout(this.draftTimer);
    this.release();
  }
}

/** Saves the document as it changes, and merges what others save. */
export function useSync(
  engine: Engine | null,
  docId: string,
  loaded: Saved | null,
  readOnly: boolean,
  session: RefObject<string | null>,
  docGeneration: number | undefined,
  onNotice: (text: string) => void,
) {
  const [saveState, setSaveState] = useState<SaveState>("idle");
  const [sync, setSync] = useState<Sync | null>(null);
  const notice = useRef(onNotice);
  notice.current = onNotice;
  const startReadOnly = useRef(readOnly);
  startReadOnly.current = readOnly;

  useEffect(() => {
    if (!engine || !loaded) return;
    const s = new Sync(engine, docId, loaded, startReadOnly.current, session);
    s.onState = setSaveState;
    s.onNotice = (text) => notice.current(text);
    setSync(s);
    s.recover();
    const leave = () => s.leave();
    const online = () => (s.dirty ? s.save() : s.refresh());
    window.addEventListener("pagehide", leave);
    window.addEventListener("online", online);
    return () => {
      window.removeEventListener("pagehide", leave);
      window.removeEventListener("online", online);
      s.close();
    };
  }, [engine, docId, loaded, session]);

  useEffect(() => {
    if (sync) sync.readOnly = readOnly;
  }, [sync, readOnly]);

  // doc_generation ignores hover, selection and camera, so this only runs
  // when there is something to save.
  useEffect(() => {
    if (!sync || !sync.dirty) return;
    sync.changed();
    const t = setTimeout(() => sync.save(), AUTOSAVE_MS);
    return () => clearTimeout(t);
  }, [sync, docGeneration]);

  const save = useCallback(async () => {
    await sync?.save();
  }, [sync]);
  const refresh = useCallback(() => {
    sync?.refresh();
  }, [sync]);
  return { saveState, dirty: sync?.dirty ?? false, save, refresh };
}
