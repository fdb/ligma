import { useEffect, useRef, useState } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import { fetchHistory, fetchVersion, type HistoryEntry } from "../lib/content";
import { Preview } from "./Preview";

interface Props {
  docId: string;
  engine: Engine;
  onSave: () => Promise<void>;
  onClose: () => void;
}

const when = (iso: string) =>
  new Date(iso).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });

/** Earlier versions of the file, with a preview and a way back. */
export function HistoryDialog({ docId, engine, onSave, onClose }: Props) {
  const [entries, setEntries] = useState<HistoryEntry[] | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const [json, setJson] = useState<string | null>(null);
  const [error, setError] = useState("");
  const dialog = useRef<HTMLDivElement>(null);

  useEffect(() => dialog.current?.focus(), []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      await onSave(); // so that what is on screen is in the list too
      const list = await fetchHistory(docId);
      if (cancelled) return;
      setEntries(list);
      setPicked(list[0]?.key ?? null);
    })().catch(() => !cancelled && setError("Couldn't load the history."));
    return () => {
      cancelled = true;
    };
  }, [docId, onSave]);

  useEffect(() => {
    if (!picked) return;
    let cancelled = false;
    setJson(null);
    setError("");
    fetchVersion(docId, picked).then(
      (content) => !cancelled && setJson(content),
      () => !cancelled && setError("Couldn't load this version."),
    );
    return () => {
      cancelled = true;
    };
  }, [docId, picked]);

  const restore = () => {
    if (!json) return;
    if (engine.replace_document(json)) onClose();
    else setError("This version can't be read.");
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/30 pt-16"
      onPointerDown={(e) => e.target === e.currentTarget && onClose()}
      // Canvas shortcuts listen on window; keep them out of the dialog.
      onKeyDown={(e) => e.key !== "Escape" && e.stopPropagation()}
    >
      <div
        ref={dialog}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label="Version history"
        className="flex h-[32rem] w-[52rem] max-w-[95vw] flex-col rounded-xl border border-line bg-panel p-4 shadow-xl outline-none"
      >
        <div className="mb-3 flex items-center justify-between gap-3">
          <h2 className="text-[14px] font-semibold text-ink">Version history</h2>
          <button
            disabled={!json || picked === entries?.[0]?.key}
            onClick={restore}
            title="Puts this version back. You can undo it."
            className="h-7 rounded-md bg-accent px-3 text-[12px] font-semibold text-on-accent hover:brightness-110 disabled:opacity-60"
          >
            Restore this version
          </button>
        </div>
        <div className="flex min-h-0 flex-1 gap-3">
          <ul className="w-60 shrink-0 overflow-y-auto border-r border-line pr-2">
            {entries?.map((e, i) => (
              <li key={e.key}>
                <button
                  data-testid="history-entry"
                  aria-current={e.key === picked}
                  onClick={() => setPicked(e.key)}
                  className={`w-full rounded-md px-2 py-1.5 text-left ${
                    e.key === picked ? "bg-tint" : "hover:bg-well"
                  }`}
                >
                  <span className="block text-[12px] text-ink">{when(e.saved_at)}</span>
                  <span className="block truncate text-[11px] text-mid">
                    {e.copy
                      ? `${e.author}'s copy before merging`
                      : `${i === 0 ? "Latest, " : ""}${e.author ?? "Unknown person"}`}
                  </span>
                </button>
              </li>
            ))}
          </ul>
          <div className="min-w-0 flex-1 rounded-md bg-canvas">
            {json && <Preview json={json} margin={24} testId="history-preview" />}
          </div>
        </div>
        {error && (
          <p role="alert" className="mt-2 text-[12px] text-danger">
            {error}
          </p>
        )}
      </div>
    </div>
  );
}
