import { useCallback, useEffect, useRef, useState } from "react";
import { getRouteApi, Link } from "@tanstack/react-router";
import { CanvasView } from "../components/CanvasView";
import { ChatPanel } from "../components/ChatPanel";
import { ConflictList } from "../components/ConflictList";
import { HistoryDialog } from "../components/HistoryDialog";
import { PagesDialog } from "../components/PagesDialog";
import { LayersPanel } from "../components/LayersPanel";
import { PropertiesPanel } from "../components/PropertiesPanel";
import { ShareDialog } from "../components/ShareDialog";
import { SignInButton } from "../components/AccountMenu";
import { TopBar } from "../components/TopBar";
import { useEngine } from "../engine/useEngine";
import type { DocMeta } from "../lib/documents";
import { middleOf } from "../lib/import";
import { takeOpening } from "../lib/opening";
import { forgetFile, rememberFile } from "../lib/recents";
import { loadSession, useSession } from "../lib/session";
import { useComments } from "../lib/useComments";
import { usePresence } from "../lib/usePresence";
import { useSync } from "../lib/useSync";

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
          No document at <span className="text-[12px]">{docId}</span>.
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
    <div className="flex h-full flex-col items-center justify-center gap-3 bg-canvas font-sans text-[12px] text-mid">
      {children}
      <Link to="/" className="font-semibold text-accent hover:text-on-tint">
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
        className="font-semibold text-accent hover:text-on-tint"
      >
        Try again
      </button>
    </>
  );
}

function Loading() {
  return (
    <div className="flex h-full items-center justify-center bg-canvas font-sans text-mid">
      <div className="flex items-center gap-3">
        <div className="size-2 animate-pulse rounded-full bg-accent" />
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
  const { engine, scene, loaded, failed } = useEngine(docId);
  const [docName, setDocName] = useState(doc.name);
  const [sharing, setSharing] = useState(false);
  const closeSharing = useCallback(() => setSharing(false), []);
  const [history, setHistory] = useState(false);
  const closeHistory = useCallback(() => setHistory(false), []);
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

  const [commentMode, setCommentMode] = useState(false);
  const { comments, addComment, resolveComment, refetch } = useComments(docId);
  const onRemoteVersion = useRef(() => {});
  const { peers, chat, sendChat, reportCursor, sessionId } = usePresence(
    docId,
    () => onRemoteVersion.current(),
    refetch,
    onAccessChanged,
  );
  const toggleCommentMode = useCallback(
    () => setCommentMode((m) => canComment && !m),
    [canComment],
  );
  const exitCommentMode = useCallback(() => setCommentMode(false), []);

  const {
    saveState,
    dirty,
    save: onSave,
    refresh,
  } = useSync(engine, docId, loaded, readOnly, sessionId, scene?.docGeneration, setNotice);
  onRemoteVersion.current = refresh;

  // A document made from a file starts with what is in it.
  const shown = engine !== null && scene !== null;
  useEffect(() => {
    if (!shown) return;
    const wrap = canvasWrapRef.current!;
    const view = { w: wrap.clientWidth, h: wrap.clientHeight };
    void takeOpening(docId)?.(engine, middleOf(engine, view)).then(setNotice);
  }, [shown, engine, docId]);

  if (failed) {
    return (
      <Message>
        <LoadError />
      </Message>
    );
  }
  if (!engine || !scene) return <Loading />;

  const viewport = () => ({
    w: canvasWrapRef.current?.clientWidth ?? 0,
    h: canvasWrapRef.current?.clientHeight ?? 0,
  });

  return (
    <div className="relative flex h-full flex-col bg-panel font-sans text-[12px] text-ink">
      <TopBar
        engine={engine}
        scene={scene}
        readOnly={readOnly}
        canComment={canComment}
        onShare={() => setSharing(true)}
        onHistory={() => setHistory(true)}
        unclaimed={doc.expires_at !== null}
        commentMode={commentMode}
        onToggleCommentMode={toggleCommentMode}
        docName={docName}
        onRename={onRename}
        onSave={onSave}
        onNotice={setNotice}
        viewport={viewport}
      />
      <div className="flex min-h-0 flex-1">
        {!readOnly && (
          <LayersPanel
            engine={engine}
            scene={scene}
            docName={docName}
            onRename={onRename}
            saveState={saveState}
            dirty={dirty}
            onSave={onSave}
          />
        )}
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
        {!readOnly && (
          <PropertiesPanel
            engine={engine}
            scene={scene}
            docName={docName}
            viewport={viewport}
            onNotice={setNotice}
          />
        )}
      </div>
      {notice && (
        <div
          role="status"
          className="absolute bottom-4 left-1/2 z-50 flex max-w-lg -translate-x-1/2 items-start gap-3 rounded-lg border border-line bg-panel px-3 py-2 text-[12px] leading-5 text-ink shadow-lg"
        >
          <span>{notice}</span>
          <button
            title="Dismiss"
            onClick={() => setNotice(null)}
            className="shrink-0 font-medium text-accent hover:text-on-tint"
          >
            OK
          </button>
        </div>
      )}
      {!readOnly && <ConflictList engine={engine} scene={scene} />}
      <ChatPanel chat={chat} onSend={sendChat} right={readOnly ? 0 : 260} />
      <PagesDialog />
      {sharing && <ShareDialog doc={{ ...doc, name: docName }} onClose={closeSharing} />}
      {history && (
        <HistoryDialog docId={docId} engine={engine} onSave={onSave} onClose={closeHistory} />
      )}
    </div>
  );
}
