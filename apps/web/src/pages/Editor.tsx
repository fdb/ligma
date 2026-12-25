import { useCallback, useEffect, useRef, useState } from "react";
import { getRouteApi, Link } from "@tanstack/react-router";
import { CanvasView } from "../components/CanvasView";
import { ChatPanel } from "../components/ChatPanel";
import { LayersPanel } from "../components/LayersPanel";
import { PropertiesPanel } from "../components/PropertiesPanel";
import { ShareDialog } from "../components/ShareDialog";
import { SignInButton } from "../components/AccountMenu";
import { TopBar, type SaveState } from "../components/TopBar";
import { useEngine } from "../engine/useEngine";
import type { DocMeta } from "../lib/documents";
import { forgetFile, rememberFile } from "../lib/recents";
import { loadSession, useSession } from "../lib/session";
import { useComments } from "../lib/useComments";
import { usePresence } from "../lib/usePresence";

const route = getRouteApi("/d/$docId");

type Access =
  | { state: "loading" | "missing" | "signin" | "denied" | "error" }
  | { state: "open"; doc: DocMeta };

/** Finds out what this person may do with the file, then opens it. */
export function Editor() {
  const { docId } = route.useParams();
  const [access, setAccess] = useState<Access>({ state: "loading" });
  const session = useSession();

  // Also runs when the owner changes sharing while the file is open. If
  // that check fails for lack of a connection, the open file stays open.
  const check = useCallback(async (): Promise<Access> => {
    try {
      await loadSession();
      const res = await fetch(`/api/documents/${docId}/meta`);
      if (res.ok) {
        rememberFile(docId);
        return { state: "open", doc: await res.json() };
      }
      if (res.status >= 500) return { state: "error" };
      forgetFile(docId);
      if (res.status === 401) return { state: "signin" };
      return { state: res.status === 403 ? "denied" : "missing" };
    } catch {
      return { state: "error" };
    }
  }, [docId]);

  useEffect(() => {
    let cancelled = false;
    setAccess({ state: "loading" });
    check().then((a) => !cancelled && setAccess(a));
    return () => {
      cancelled = true;
    };
  }, [check]);

  const recheck = useCallback(async () => {
    const next = await check();
    setAccess((prev) => (next.state === "error" && prev.state === "open" ? prev : next));
  }, [check]);

  if (access.state === "loading") return <Loading />;
  if (access.state === "open") {
    return <Workspace key={docId} docId={docId} doc={access.doc} onAccessChanged={recheck} />;
  }
  return (
    <Message>
      {access.state === "missing" && (
        <p>
          No document at <span className="font-mono text-[12px]">{docId}</span>.
        </p>
      )}
      {access.state === "signin" && (
        <>
          <p>This file is private. Sign in to open it.</p>
          <SignInButton />
        </>
      )}
      {access.state === "denied" && (
        <p>
          {session?.user?.email ?? "Your account"} doesn't have access to this file. Ask its owner
          to share it with you.
        </p>
      )}
      {access.state === "error" && <LoadError />}
    </Message>
  );
}

function Message({ children }: { children: React.ReactNode }) {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 bg-zinc-50 font-sans text-[13px] text-zinc-500">
      {children}
      <Link to="/" className="font-semibold text-sky-600 hover:text-sky-700">
        Back to your files
      </Link>
    </div>
  );
}

function LoadError() {
  return (
    <>
      <p>This file couldn't be loaded. Nothing in it was changed.</p>
      <button
        onClick={() => location.reload()}
        className="font-semibold text-sky-600 hover:text-sky-700"
      >
        Try again
      </button>
    </>
  );
}

function Loading() {
  return (
    <div className="flex h-full items-center justify-center bg-zinc-50 font-sans text-zinc-400">
      <div className="flex items-center gap-3">
        <div className="size-2 animate-pulse rounded-full bg-sky-500" />
        Loading Ligma…
      </div>
    </div>
  );
}

interface WorkspaceProps {
  docId: string;
  doc: DocMeta;
  onAccessChanged: () => void;
}

function Workspace({ docId, doc, onAccessChanged }: WorkspaceProps) {
  const session = useSession();
  const readOnly = doc.role === "view";
  const canComment = !readOnly || Boolean(session?.user);
  const { engine, scene, failed } = useEngine(docId);
  const [saveState, setSaveState] = useState<SaveState>("idle");
  const [docName, setDocName] = useState(doc.name);
  const [sharing, setSharing] = useState(false);
  const closeSharing = useCallback(() => setSharing(false), []);
  const canvasWrapRef = useRef<HTMLDivElement>(null);

  useEffect(() => setDocName(doc.name), [doc.name]);

  useEffect(() => {
    document.title = docName ? `${docName} – Ligma` : "Ligma";
    return () => {
      document.title = "Ligma";
    };
  }, [docName]);

  const onRename = useCallback(
    (name: string) => {
      setDocName(name);
      fetch(`/api/documents/${docId}`, {
        method: "PATCH",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ name }),
      }).catch(() => {});
    },
    [docId],
  );

  const [notice, setNotice] = useState<string | null>(null);

  const savedGen = useRef<number | null>(null);

  // Another editor saved a new version: refresh our copy, but never
  // clobber unsaved local changes (last writer wins on the next save).
  const onRemoteVersion = useCallback(async () => {
    if (!engine) return;
    if (savedGen.current === null || engine.doc_generation() !== savedGen.current) return;
    try {
      const res = await fetch(`/api/documents/${docId}`);
      if (!res.ok) return;
      engine.load_json(await res.text());
      savedGen.current = engine.doc_generation();
    } catch {
      /* next version event retries */
    }
  }, [engine, docId]);

  const [commentMode, setCommentMode] = useState(false);
  const { comments, addComment, resolveComment, refetch } = useComments(docId);
  const { peers, chat, sendChat, reportCursor, sessionId } = usePresence(
    docId,
    onRemoteVersion,
    refetch,
    onAccessChanged,
  );
  const toggleCommentMode = useCallback(
    () => setCommentMode((m) => canComment && !m),
    [canComment],
  );
  const exitCommentMode = useCallback(() => setCommentMode(false), []);

  const onSave = useCallback(async () => {
    if (!engine || readOnly) return;
    const gen = engine.doc_generation();
    // Nothing changed since the last save — don't write another version.
    if (savedGen.current !== null && gen === savedGen.current) {
      setSaveState("saved");
      setTimeout(() => setSaveState("idle"), 1500);
      return;
    }
    setSaveState("saving");
    try {
      const res = await fetch(`/api/documents/${docId}?session=${sessionId.current ?? ""}`, {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: engine.to_json(),
      });
      if (res.ok) savedGen.current = gen;
      setSaveState(res.ok ? "saved" : "error");
    } catch {
      setSaveState("error");
    }
    setTimeout(() => setSaveState("idle"), 1500);
  }, [engine, docId, sessionId, readOnly]);

  // Autosave: any document mutation (doc_generation, which ignores
  // hover/selection/camera) schedules a debounced save.
  const docGen = scene?.docGeneration;
  useEffect(() => {
    if (!engine || docGen === undefined) return;
    if (savedGen.current === null) {
      savedGen.current = docGen; // baseline right after load
      return;
    }
    if (docGen === savedGen.current) return;
    const t = setTimeout(onSave, 1500);
    return () => clearTimeout(t);
  }, [engine, docGen, onSave]);

  // Flush unsaved changes when leaving — closing the tab or navigating
  // back to the file browser (SPA unmount).
  useEffect(() => {
    if (!engine || readOnly) return;
    const flush = () => {
      if (savedGen.current !== null && engine.doc_generation() !== savedGen.current) {
        savedGen.current = engine.doc_generation();
        fetch(`/api/documents/${docId}?session=${sessionId.current ?? ""}`, {
          method: "PUT",
          headers: { "Content-Type": "application/json" },
          body: engine.to_json(),
          keepalive: true,
        }).catch(() => {});
      }
    };
    window.addEventListener("pagehide", flush);
    return () => {
      window.removeEventListener("pagehide", flush);
      flush();
    };
  }, [engine, docId, readOnly]);

  const dirty =
    scene !== null && savedGen.current !== null && scene.docGeneration !== savedGen.current;

  if (failed) {
    return (
      <Message>
        <LoadError />
      </Message>
    );
  }
  if (!engine || !scene) return <Loading />;

  return (
    <div className="relative flex h-full flex-col bg-white font-sans text-[13px] text-zinc-800">
      <TopBar
        engine={engine}
        scene={scene}
        readOnly={readOnly}
        canComment={canComment}
        onShare={() => setSharing(true)}
        unclaimed={doc.expires_at !== null}
        commentMode={commentMode}
        onToggleCommentMode={toggleCommentMode}
        docName={docName}
        onRename={onRename}
        saveState={saveState}
        dirty={dirty}
        onSave={onSave}
        onNotice={setNotice}
        viewport={() => ({
          w: canvasWrapRef.current?.clientWidth ?? 0,
          h: canvasWrapRef.current?.clientHeight ?? 0,
        })}
      />
      <div className="flex min-h-0 flex-1">
        {!readOnly && <LayersPanel engine={engine} scene={scene} />}
        <CanvasView
          engine={engine}
          scene={scene}
          readOnly={readOnly}
          onSave={onSave}
          onNotice={setNotice}
          wrapRef={canvasWrapRef}
          peers={peers}
          reportCursor={reportCursor}
          comments={comments}
          commentMode={commentMode}
          onToggleCommentMode={toggleCommentMode}
          onExitCommentMode={exitCommentMode}
          onAddComment={addComment}
          onResolveComment={readOnly ? undefined : resolveComment}
        />
        {!readOnly && <PropertiesPanel engine={engine} scene={scene} />}
      </div>
      {notice && (
        <div
          role="status"
          className="absolute bottom-4 left-1/2 z-50 flex max-w-lg -translate-x-1/2 items-start gap-3 rounded-lg border border-zinc-200 bg-white px-3 py-2 text-[12px] leading-5 text-zinc-700 shadow-lg"
        >
          <span>{notice}</span>
          <button
            title="Dismiss"
            onClick={() => setNotice(null)}
            className="shrink-0 font-medium text-sky-600 hover:text-sky-700"
          >
            OK
          </button>
        </div>
      )}
      <ChatPanel chat={chat} onSend={sendChat} />
      {sharing && <ShareDialog doc={{ ...doc, name: docName }} onClose={closeSharing} />}
    </div>
  );
}
