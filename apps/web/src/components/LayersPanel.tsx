import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import type { SaveState } from "../lib/useSync";
import type { Scene, SceneNode } from "../types";
import { DocName } from "./DocName";
import { Icon } from "./Icon";
import { WELL } from "./panel";
import { SaveStatus } from "./SaveStatus";

type Zone = "above" | "below" | "into";

/** The ids in `keep`, in storage order (bottom of z to top), skipping
 *  nodes whose ancestor is also kept — those travel with it. */
function dragSet(nodes: SceneNode[], keep: Set<number>): number[] {
  const out: number[] = [];
  const walk = (list: SceneNode[], inKept: boolean) => {
    for (const n of list) {
      const kept = !inKept && keep.has(n.id);
      if (kept) out.push(n.id);
      walk(n.children, inKept || kept);
    }
  };
  walk(nodes, false);
  return out;
}

/** The parent id (0 = root) and sibling list containing a node. */
function locate(
  nodes: SceneNode[],
  id: number,
  parent = 0,
): { parent: number; list: SceneNode[] } | null {
  for (const n of nodes) {
    if (n.id === id) return { parent, list: nodes };
    const found = locate(n.children, id, n.id);
    if (found) return found;
  }
  return null;
}

function LayerRow({
  engine,
  scene,
  node,
  depth,
  expanded,
  onToggleExpand,
  editing,
  setEditing,
  dropHint,
  onDragStartRow,
  onDragOverRow,
  onDropRow,
  onDragEndRow,
  onSelectTo,
}: {
  engine: Engine;
  scene: Scene;
  node: SceneNode;
  depth: number;
  expanded: Set<number>;
  onToggleExpand: (id: number) => void;
  editing: number | null;
  setEditing: (id: number | null) => void;
  dropHint: { id: number; zone: Zone } | null;
  onDragStartRow: (id: number) => void;
  onDragOverRow: (id: number, zone: Zone) => void;
  onDropRow: (id: number) => void;
  onDragEndRow: () => void;
  /** Selects every row from the first selected one to this one. */
  onSelectTo: (id: number) => void;
}) {
  const selected = scene.selection.includes(node.id);
  const hovered = scene.hovered === node.id;
  const isGroup = node.children.length > 0;
  const isContainer =
    node.kind === "frame" ||
    node.kind === "group" ||
    node.kind === "component" ||
    node.kind === "bool";
  const open = expanded.has(node.id);
  const hint = dropHint?.id === node.id ? dropHint.zone : null;

  // The panel lists topmost-first, so "above" a row means later in the
  // z-order list; the drop handler does that mapping.
  const hintClass =
    hint === "above"
      ? "shadow-[inset_0_2px_0_0_var(--color-select)]"
      : hint === "below"
        ? "shadow-[inset_0_-2px_0_0_var(--color-select)]"
        : hint === "into"
          ? "ring-1 ring-accent ring-inset bg-tint"
          : "";

  return (
    <div
      data-layer={node.id}
      draggable
      onDragStart={(e) => {
        e.dataTransfer.setData("text/plain", String(node.id));
        e.dataTransfer.effectAllowed = "move";
        onDragStartRow(node.id);
      }}
      onDragOver={(e) => {
        e.preventDefault();
        e.stopPropagation();
        const r = e.currentTarget.getBoundingClientRect();
        const f = (e.clientY - r.top) / r.height;
        const zone: Zone = isContainer
          ? f < 0.3
            ? "above"
            : f > 0.7
              ? "below"
              : "into"
          : f < 0.5
            ? "above"
            : "below";
        onDragOverRow(node.id, zone);
      }}
      onDrop={(e) => {
        e.preventDefault();
        e.stopPropagation();
        onDropRow(node.id);
      }}
      onDragEnd={onDragEndRow}
      onPointerDown={(e) => {
        // Pressing an already-selected row keeps the stack so a drag
        // moves all of it; a click without a drag narrows below.
        const add = e.metaKey || e.ctrlKey;
        if (!e.shiftKey && !add && scene.selection.includes(node.id)) return;
        if (e.shiftKey) onSelectTo(node.id);
        else engine.select(node.id, add);
      }}
      onClick={(e) => {
        // A completed drag suppresses the click, so this only fires
        // for plain clicks.
        if (!e.shiftKey && !e.metaKey && !e.ctrlKey) engine.select(node.id, false);
      }}
      onDoubleClick={() => setEditing(node.id)}
      className={`group/row flex h-6.5 cursor-default items-center gap-1.5 pr-2 ${
        selected
          ? "bg-tint text-on-tint"
          : hovered
            ? "bg-well text-ink"
            : "text-ink hover:bg-well"
      } ${!node.visible ? "opacity-45" : ""} ${hintClass}`}
      style={{ paddingLeft: 8 + depth * 16 }}
    >
      {isGroup ? (
        <button
          title={open ? "Collapse" : "Expand"}
          onPointerDown={(e) => e.stopPropagation()}
          onClick={(e) => {
            e.stopPropagation();
            onToggleExpand(node.id);
          }}
          className={`flex size-4 shrink-0 items-center justify-center text-mid transition-transform ${open ? "rotate-90" : ""}`}
        >
          <Icon name="chevron" size={12} />
        </button>
      ) : (
        <span className="size-4 shrink-0" />
      )}
      <span className={selected ? "" : "text-mid"}>
        <Icon name={node.kind} size={13} />
      </span>
      {editing === node.id ? (
        <input
          autoFocus
          defaultValue={node.name}
          onFocus={(e) => e.currentTarget.select()}
          onBlur={(e) => {
            engine.set_name(node.id, e.currentTarget.value || node.name);
            setEditing(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            if (e.key === "Escape") setEditing(null);
            e.stopPropagation();
          }}
          className="w-full min-w-0 rounded-[4px] bg-panel px-1 text-ink ring-1 ring-accent outline-none"
        />
      ) : (
        <span className={`flex-1 truncate ${depth === 0 ? "font-semibold" : ""}`}>{node.name}</span>
      )}
      <button
        title={node.locked ? "Unlock" : "Lock"}
        onPointerDown={(e) => e.stopPropagation()}
        onClick={(e) => {
          e.stopPropagation();
          engine.set_locked(node.id, !node.locked);
        }}
        className={`flex h-5 w-4 shrink-0 items-center justify-center text-mid hover:text-ink ${
          node.locked ? "" : "opacity-0 group-hover/row:opacity-100"
        }`}
      >
        <Icon name={node.locked ? "lock" : "unlock"} size={13} />
      </button>
      <button
        title={node.visible ? "Hide" : "Show"}
        onPointerDown={(e) => e.stopPropagation()}
        onClick={(e) => {
          e.stopPropagation();
          engine.set_visible(node.id, !node.visible);
        }}
        className={`flex h-5 w-4 shrink-0 items-center justify-center text-mid hover:text-ink ${
          node.visible ? "opacity-0 group-hover/row:opacity-100" : ""
        }`}
      >
        <Icon name={node.visible ? "eye" : "eye-off"} size={13} />
      </button>
    </div>
  );
}

/** The height of a row in pixels (h-6.5). */
const ROW = 26;

/** Every layer with `words` in its name, topmost first. */
function findRows(nodes: SceneNode[], words: string) {
  const rows: { node: SceneNode; depth: number }[] = [];
  const walk = (list: SceneNode[]) => {
    for (const node of [...list].reverse()) {
      if (node.name.toLowerCase().includes(words)) rows.push({ node, depth: 0 });
      walk(node.children);
    }
  };
  walk(nodes);
  return rows;
}

/** The rows as they are listed: topmost layer first, matching Figma's
 * convention, and what is in closed containers left out. */
function listRows(nodes: SceneNode[], expanded: Set<number>) {
  const rows: { node: SceneNode; depth: number }[] = [];
  const walk = (list: SceneNode[], depth: number) => {
    for (let i = list.length - 1; i >= 0; i--) {
      rows.push({ node: list[i], depth });
      if (list[i].children.length > 0 && expanded.has(list[i].id))
        walk(list[i].children, depth + 1);
    }
  };
  walk(nodes, 0);
  return rows;
}

interface Props {
  engine: Engine;
  scene: Scene;
  docName: string;
  onRename: (name: string) => void;
  saveState: SaveState;
  dirty: boolean;
  onSave: () => void;
}

export function LayersPanel({
  engine,
  scene,
  docName,
  onRename,
  saveState,
  dirty,
  onSave,
}: Props) {
  /** What is searched for, or null while there is no search. */
  const [search, setSearch] = useState<string | null>(null);
  const words = search?.trim().toLowerCase() ?? "";
  const [editing, setEditing] = useState<number | null>(null);
  const [expanded, setExpanded] = useState<Set<number>>(new Set());
  const [dropHint, setDropHint] = useState<{ id: number; zone: Zone } | null>(null);
  // The latest hint, readable synchronously: a drop can arrive before
  // React re-renders the state set by the preceding dragover.
  const hintRef = useRef<{ id: number; zone: Zone } | null>(null);
  const dragIds = useRef<number[]>([]);

  // Selecting a nested layer (canvas click, paste, …) reveals it in the
  // outliner by expanding its ancestor rows, Figma-style. Keyed on the
  // selection's content: scene snapshots arrive every generation, and
  // re-running on hover would fight a deliberate collapse.
  const prevSelection = useRef("");
  useEffect(() => {
    const ancestors: number[] = [];
    const walk = (nodes: SceneNode[], trail: number[]) => {
      for (const n of nodes) {
        if (scene.selection.includes(n.id)) ancestors.push(...trail);
        walk(n.children, [...trail, n.id]);
      }
    };
    walk(scene.nodes, []);
    // The ancestor chain is part of the key: a drawn shape is selected
    // mid-drag but only parented into its frame on pointer-up.
    const key = `${scene.selection.join(",")}|${ancestors.join(",")}`;
    if (key === prevSelection.current) return;
    prevSelection.current = key;
    if (ancestors.length === 0) return;
    setExpanded((prev) => {
      if (ancestors.every((id) => prev.has(id))) return prev;
      const next = new Set(prev);
      ancestors.forEach((id) => next.add(id));
      return next;
    });
  }, [scene.selection, scene.nodes]);

  const rows = useMemo(
    () => (words ? findRows(scene.nodes, words) : listRows(scene.nodes, expanded)),
    [scene.nodes, expanded, words],
  );

  // Only the rows in sight are drawn: a document can have thousands.
  const list = useRef<HTMLDivElement>(null);
  const [sight, setSight] = useState({ top: 0, height: 0 });
  const look = () => {
    const { scrollTop, clientHeight } = list.current!;
    setSight((s) =>
      s.top === scrollTop && s.height === clientHeight
        ? s
        : { top: scrollTop, height: clientHeight },
    );
  };
  useLayoutEffect(() => {
    const observer = new ResizeObserver(look);
    observer.observe(list.current!);
    look();
    return () => observer.disconnect();
  }, []);
  const first = Math.max(0, Math.floor(sight.top / ROW) - 8);
  const last = Math.min(rows.length, Math.ceil((sight.top + sight.height) / ROW) + 8);

  // Scrolls to what gets selected elsewhere.
  const chosen = scene.selection[0];
  useEffect(() => {
    const i = rows.findIndex((r) => r.node.id === chosen);
    const el = list.current;
    if (i < 0 || !el) return;
    if (i * ROW < el.scrollTop) el.scrollTop = i * ROW;
    else if ((i + 1) * ROW > el.scrollTop + el.clientHeight)
      el.scrollTop = (i + 1) * ROW - el.clientHeight;
    // Not when the list changes for another reason: that would fight someone
    // who scrolls away from the selection.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chosen, expanded]);

  const toggleExpand = (id: number) =>
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  // Where a range starts: the row selected before Shift was held.
  const rangeFrom = useRef<number | null>(null);
  if (scene.selection.length === 1) rangeFrom.current = scene.selection[0];
  const selectTo = (id: number) => {
    const ids = rows.map((r) => r.node.id);
    const from = ids.indexOf(rangeFrom.current ?? -1);
    const to = ids.indexOf(id);
    if (from < 0 || scene.selection.length === 0) {
      engine.select(id, false);
      return;
    }
    engine.set_selection(Uint32Array.from(ids.slice(Math.min(from, to), Math.max(from, to) + 1)));
  };

  const clearDrag = () => {
    dragIds.current = [];
    hintRef.current = null;
    setDropHint(null);
  };

  const handleDrop = (targetId: number) => {
    const srcs = dragIds.current;
    const hint = hintRef.current;
    clearDrag();
    if (!srcs.length || !hint || hint.id !== targetId || srcs.includes(targetId)) return;
    if (hint.zone === "into") {
      engine.reparent_many(Uint32Array.from(srcs), targetId, 0); // append = topmost inside
      setExpanded((prev) => new Set(prev).add(targetId));
      return;
    }
    const info = locate(scene.nodes, targetId);
    if (!info) return;
    const idx = info.list.findIndex((n) => n.id === targetId);
    if (hint.zone === "above") {
      // Visually above the row = next position up in z-order = inserted
      // after it in the list, i.e. before its next sibling (skipping
      // dragged rows, which are about to move anyway).
      const before = info.list.slice(idx + 1).find((n) => !srcs.includes(n.id));
      engine.reparent_many(Uint32Array.from(srcs), info.parent, before?.id ?? 0);
    } else {
      engine.reparent_many(Uint32Array.from(srcs), info.parent, targetId);
    }
  };

  return (
    <aside
      data-testid="layers"
      className="flex w-58 shrink-0 flex-col border-r border-line bg-panel"
    >
      <div className="flex h-11 shrink-0 items-center gap-1 px-3.5">
        <DocName name={docName} readOnly={false} onRename={onRename} />
        <SaveStatus state={saveState} dirty={dirty} onSave={onSave} />
        <span className="flex-1" />
        <button
          title="Find a layer"
          aria-pressed={search !== null}
          onClick={() => setSearch(search === null ? "" : null)}
          className={`-mr-1.5 flex size-6.5 shrink-0 items-center justify-center rounded-[5px] ${
            search === null ? "text-mid hover:bg-well hover:text-ink" : "bg-tint text-on-tint"
          }`}
        >
          <Icon name="search" size={14} />
        </button>
      </div>
      {search !== null && (
        <div className="px-3.5 pb-2">
          <input
            autoFocus
            aria-label="Layer name"
            placeholder="Layer name"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") setSearch(null);
              if (e.key === "Enter" && rows.length > 0)
                engine.set_selection(Uint32Array.from(rows.map((r) => r.node.id)));
              e.stopPropagation();
            }}
            className={`${WELL} w-full px-2 placeholder:text-mid`}
          />
        </div>
      )}
      <div
        ref={list}
        className="min-h-0 flex-1 overflow-y-auto pb-2"
        onScroll={look}
        onDragLeave={() => setDropHint(null)}
      >
        {rows.length === 0 && (
          <p className="px-3.5 py-1 leading-5 text-mid">
            {words
              ? "No layer has that in its name."
              : "Nothing here yet. Draw a frame (F) or rectangle (R) to get started."}
          </p>
        )}
        <div style={{ height: first * ROW }} />
        {rows.slice(first, last).map(({ node: n, depth }) => (
          <LayerRow
            key={n.id}
            engine={engine}
            scene={scene}
            node={n}
            depth={depth}
            expanded={expanded}
            onToggleExpand={toggleExpand}
            editing={editing}
            setEditing={setEditing}
            dropHint={dropHint}
            onDragStartRow={(id) => {
              // Dragging a row that is part of the selection drags the
              // whole selection; an unselected row drags alone.
              const ids = scene.selection.includes(id) ? scene.selection : [id];
              dragIds.current = dragSet(scene.nodes, new Set(ids));
            }}
            onDragOverRow={(id, zone) => {
              hintRef.current = { id, zone };
              setDropHint((h) => (h?.id === id && h.zone === zone ? h : { id, zone }));
            }}
            onDropRow={handleDrop}
            onDragEndRow={clearDrag}
            onSelectTo={selectTo}
          />
        ))}
        <div style={{ height: (rows.length - last) * ROW }} />
      </div>
    </aside>
  );
}
