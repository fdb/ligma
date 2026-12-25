import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import { fontMetrics } from "../lib/fontMetrics";
import { TextEditorOverlay } from "./TextEditorOverlay";
import { placementSize, uploadImage } from "../lib/images";
import { importArtwork, isArtwork } from "../lib/import";
import { drawings } from "../lib/redraw";
import type { Peer } from "../lib/usePresence";
import type { CommentRow } from "../lib/useComments";
import { CommentsLayer } from "./Comments";
import { findNode, type Scene, type SceneNode, type Tool } from "../types";
import { ContextMenu } from "./ContextMenu";
import type { MenuItem } from "./MenuBar";
import { each } from "./panel";

interface Props {
  engine: Engine;
  scene: Scene;
  /** View-only access: pan, zoom and comments, but no editing. */
  readOnly: boolean;
  onSave: () => void;
  onNotice: (message: string | null) => void;
  wrapRef: React.RefObject<HTMLDivElement | null>;
  peers: Record<string, Peer>;
  reportCursor: (x: number, y: number) => void;
  comments: CommentRow[];
  commentMode: boolean;
  onToggleCommentMode: () => void;
  onExitCommentMode: () => void;
  onAddComment: (x: number, y: number, body: string) => void;
  onResolveComment?: (id: string) => void;
}

const toolKeys: Record<string, Tool> = {
  v: "select",
  f: "frame",
  r: "rect",
  o: "ellipse",
  t: "text",
  p: "pen",
  h: "hand",
};

/** Shortcuts that leave the document alone: zoom, comments, Escape. */
const isViewKey = (e: KeyboardEvent, mod: boolean) =>
  mod
    ? ["=", "+", "-"].includes(e.key) || digitOf(e) === "0"
    : e.key === "Escape" || (e.shiftKey && digitOf(e) === "1") || e.key.toLowerCase() === "c";

/** The scene without its layers, straight from the engine: the React snapshot
 * can be a frame behind. */
const viewOf = (engine: Engine) => JSON.parse(engine.view()) as Omit<Scene, "nodes">;

/** The selected layer, if it is the only one. */
const onlySelected = (engine: Engine) => {
  const { selection } = viewOf(engine);
  return selection.length === 1 ? { id: selection[0], kind: engine.kind(selection[0]) } : null;
};

/** The digit on a key. Some keyboards, such as French ones, need Shift for
 * digits, so this looks at the key's place. */
const digitOf = (e: KeyboardEvent) => /^(?:Digit|Numpad)([0-9])$/.exec(e.code)?.[1];

type Overlay = { id: number; kind: "text" | "name" } | null;

// CSS has no rotate cursor; the engine returns the "rotate" sentinel and
// we substitute a small circular-arrow image.
const ROTATE_CURSOR = `url("data:image/svg+xml,${encodeURIComponent(
  `<svg xmlns='http://www.w3.org/2000/svg' width='18' height='18' viewBox='0 0 18 18'><path d='M14.5 9a5.5 5.5 0 1 1-2.4-4.55' fill='none' stroke='white' stroke-width='4.5' stroke-linecap='round'/><path d='M14.5 9a5.5 5.5 0 1 1-2.4-4.55' fill='none' stroke='black' stroke-width='2' stroke-linecap='round'/><path d='M12.5 0.5l1.2 5-4.7-1.2z' fill='black' stroke='white' stroke-width='1'/></svg>`,
)}") 9 9, auto`;

export function CanvasView({
  engine,
  scene,
  readOnly,
  onSave,
  onNotice,
  wrapRef,
  peers,
  reportCursor,
  comments,
  commentMode,
  onToggleCommentMode,
  onExitCommentMode,
  onAddComment,
  onResolveComment,
}: Props) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  // Lives on the component, not inside the keyboard effect: the effect
  // re-runs when callback props change identity, and space-pan must
  // survive re-renders between keydown and keyup.
  const prevTool = useRef<Tool | null>(null);
  const pointer = useRef({ x: 0, y: 0 });
  // The digit typed last to set the opacity, and when.
  const lastDigit = useRef<{ digit: number; at: number } | null>(null);
  // Last pointer position while panning with the middle mouse button.
  const mmbPan = useRef<{ x: number; y: number } | null>(null);
  const [overlay, setOverlay] = useState<Overlay>(null);
  const [ctxMenu, setCtxMenu] = useState<{ x: number; y: number } | null>(null);
  const sceneRef = useRef(scene);
  sceneRef.current = scene;

  /** Starts writing in the selected text. */
  const editText = () => {
    const n = onlySelected(engine);
    if (n?.kind !== "text") return false;
    engine.set_editing_node(n.id);
    setOverlay({ id: n.id, kind: "text" });
    return true;
  };

  const closeOverlay = () => {
    engine.set_editing_node(0);
    setOverlay(null);
  };

  // Render loop + DPR-aware sizing.
  useEffect(() => {
    const canvas = canvasRef.current!;
    const wrap = wrapRef.current!;
    const ctx = canvas.getContext("2d")!;

    let drawn = "";
    const resize = () => {
      const dpr = window.devicePixelRatio || 1;
      canvas.width = Math.round(wrap.clientWidth * dpr);
      canvas.height = Math.round(wrap.clientHeight * dpr);
      drawn = ""; // sizing a canvas empties it
    };
    const observer = new ResizeObserver(resize);
    observer.observe(wrap);
    resize();
    engine.zoom_to_fit(wrap.clientWidth, wrap.clientHeight);

    let raf = 0;
    const tick = () => {
      const { clientWidth: w, clientHeight: h } = wrap;
      const dpr = window.devicePixelRatio || 1;
      // Drawing is most of the work, so it waits for something to change.
      const state = [engine.generation(), drawings(), w, h, canvas.width, canvas.height, dpr].join();
      if (state !== drawn) {
        drawn = state;
        engine.render(ctx, w, h, dpr);
      }
      raf = requestAnimationFrame(tick);
    };
    tick();
    const onFonts = () => engine.fonts_changed();
    document.fonts.addEventListener("loadingdone", onFonts);
    return () => {
      document.fonts.removeEventListener("loadingdone", onFonts);
      observer.disconnect();
      cancelAnimationFrame(raf);
    };
  }, [engine, wrapRef]);

  // Wheel must be registered natively: React's wheel listeners are passive,
  // and we need preventDefault to stop browser page-zoom on pinch.
  useEffect(() => {
    const canvas = canvasRef.current!;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const r = canvas.getBoundingClientRect();
      engine.wheel(
        e.deltaX,
        e.deltaY,
        e.ctrlKey || e.metaKey,
        e.clientX - r.left,
        e.clientY - r.top,
      );
    };
    canvas.addEventListener("wheel", onWheel, { passive: false });
    return () => canvas.removeEventListener("wheel", onWheel);
  }, [engine]);

  // Viewers hold the hand tool, which only pans. Loading a document resets
  // the tool, so keep watching it.
  const wasReadOnly = useRef(false);
  useEffect(() => {
    if (readOnly && scene.tool !== "hand") {
      engine.exit_path_edit();
      engine.clear_selection();
      engine.set_tool("hand");
    } else if (!readOnly && wasReadOnly.current) {
      engine.set_tool("select");
    }
    wasReadOnly.current = readOnly;
  }, [engine, readOnly, scene.tool]);

  // Keyboard: tools, delete, undo/redo, duplicate, nudge, space-pan, save.
  // A layout effect, so that a key pressed as soon as the canvas shows counts.
  useLayoutEffect(() => {
    const isTyping = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      return t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.isContentEditable;
    };

    /** Shows what holding a key changes at once, not when the pointer
     * moves next. */
    const refreshPointer = (e: KeyboardEvent) => {
      const { x, y } = pointer.current;
      engine.pointer_move(x, y, e.shiftKey, e.metaKey || e.ctrlKey, e.altKey);
    };

    /** 5 makes the selection half see-through and 0 solid. Two digits in
     * quick succession are a percentage. */
    const typeOpacity = (digit: number) => {
      const now = Date.now();
      const last = lastDigit.current;
      const second = last !== null && now - last.at < 700;
      lastDigit.current = second ? null : { digit, at: now };
      const percent = second ? last.digit * 10 + digit : digit === 0 ? 100 : digit * 10;
      const { selection } = viewOf(engine);
      each(engine, selection, (id) => engine.set_field(id, "opacity", percent / 100));
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (isTyping(e)) return;
      const mod = e.metaKey || e.ctrlKey;
      if (readOnly && !isViewKey(e, mod)) return;

      const { clientWidth: vw, clientHeight: vh } = wrapRef.current!;
      // With Option, a Mac key types another character.
      const letter =
        e.altKey && e.code.startsWith("Key") ? e.code[3].toLowerCase() : e.key.toLowerCase();

      if (e.key === "Alt" || e.key === "Shift") {
        if (e.key === "Alt") e.preventDefault();
        refreshPointer(e);
      } else if (mod && e.altKey && letter === "c") {
        e.preventDefault();
        engine.copy_style();
      } else if (mod && e.altKey && letter === "v") {
        e.preventDefault();
        engine.paste_style();
      } else if (mod && e.shiftKey && letter === "v") {
        e.preventDefault();
        engine.paste_in_place();
      } else if (mod && letter === "a") {
        e.preventDefault();
        engine.select_all();
      } else if (mod && letter === "z") {
        e.preventDefault();
        e.shiftKey ? engine.redo() : engine.undo();
      } else if (mod && letter === "d") {
        e.preventDefault();
        engine.duplicate_selection();
      } else if (mod && letter === "g") {
        e.preventDefault();
        if (e.altKey) engine.frame_selection();
        else if (e.shiftKey) engine.ungroup_selection();
        else engine.group_selection();
      } else if (mod && letter === "e") {
        e.preventDefault();
        engine.flatten_selection();
      } else if (mod && e.altKey && letter === "k") {
        e.preventDefault();
        engine.create_component();
      } else if (mod && letter === "s") {
        e.preventDefault();
        onSave();
      } else if (mod && letter === "c") {
        e.preventDefault();
        engine.copy_selection();
      } else if (mod && letter === "x") {
        e.preventDefault();
        engine.cut_selection();
      } else if (mod && letter === "v") {
        e.preventDefault();
        const wrap = wrapRef.current!;
        engine.paste_in_view(wrap.clientWidth, wrap.clientHeight);
      } else if (mod && e.key === "]") {
        e.preventDefault();
        engine.bring_forward();
      } else if (mod && e.key === "[") {
        e.preventDefault();
        engine.send_backward();
      } else if (!mod && e.shiftKey && (letter === "h" || letter === "v")) {
        engine.flip_selection(letter === "h");
      } else if (!mod && e.key === "]") {
        engine.bring_to_front();
      } else if (!mod && e.key === "[") {
        engine.send_to_back();
      } else if (mod && (e.key === "=" || e.key === "+")) {
        e.preventDefault();
        const wrap = wrapRef.current!;
        engine.set_zoom(engine.zoom() * 1.25, wrap.clientWidth / 2, wrap.clientHeight / 2);
      } else if (mod && e.key === "-") {
        e.preventDefault();
        const wrap = wrapRef.current!;
        engine.set_zoom(engine.zoom() / 1.25, wrap.clientWidth / 2, wrap.clientHeight / 2);
      } else if (mod && digitOf(e) === "0") {
        e.preventDefault();
        const wrap = wrapRef.current!;
        engine.set_zoom(1, wrap.clientWidth / 2, wrap.clientHeight / 2);
      } else if (e.shiftKey && digitOf(e) === "1") {
        engine.zoom_to_fit(vw, vh);
      } else if (e.shiftKey && digitOf(e) === "2") {
        engine.zoom_to_selection(vw, vh);
      } else if (e.key === "Tab") {
        // Without a layer to go on from, Tab goes through the page.
        if (engine.select_sibling(!e.shiftKey)) e.preventDefault();
      } else if (!mod && !e.altKey && !e.shiftKey && digitOf(e)) {
        typeOpacity(Number(digitOf(e)));
      } else if (e.key === "Backspace" || e.key === "Delete") {
        engine.delete_selection();
      } else if (e.key === "Escape") {
        if (engine.cancel_drag()) return;
        // First Escape leaves vector-edit mode, keeping the selection.
        if (engine.path_edit_active()) {
          engine.exit_path_edit();
          return;
        }
        onExitCommentMode();
        if (readOnly) return;
        engine.clear_selection();
        // Leaving the pen tool commits the in-progress path (engine-side).
        engine.set_tool("select");
      } else if (e.key === "Enter" && engine.pen_active()) {
        engine.pen_commit();
      } else if (e.key === "Enter" && e.shiftKey) {
        engine.select_parent();
      } else if (e.key === "Enter") {
        // Goes in: to type, to edit points, or to what a layer holds.
        e.preventDefault();
        if (editText()) return;
        const node = onlySelected(engine);
        if (node?.kind === "path") engine.enter_path_edit(node.id);
        else engine.select_children();
      } else if (!mod && letter === "c") {
        onToggleCommentMode();
      } else if (e.key.startsWith("Arrow")) {
        e.preventDefault();
        const step = e.shiftKey ? 10 : 1;
        const d: Record<string, [number, number]> = {
          ArrowLeft: [-step, 0],
          ArrowRight: [step, 0],
          ArrowUp: [0, -step],
          ArrowDown: [0, step],
        };
        const [dx, dy] = d[e.key];
        engine.nudge(dx, dy);
      } else if (e.key === " " && !e.repeat) {
        e.preventDefault();
        // Read the engine, not the React snapshot: a tool change in the
        // same frame (e.g. "r" then space) hasn't reached sceneRef yet.
        prevTool.current = viewOf(engine).tool;
        engine.set_tool("hand");
      } else if (!mod && toolKeys[e.key.toLowerCase()]) {
        engine.set_tool(toolKeys[e.key.toLowerCase()]);
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if ((e.key === "Alt" || e.key === "Shift") && !isTyping(e) && !readOnly) refreshPointer(e);
      if (e.key === " " && prevTool.current) {
        engine.set_tool(prevTool.current);
        prevTool.current = null;
      }
    };

    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
    };
  }, [engine, readOnly, onSave, wrapRef, onToggleCommentMode, onExitCommentMode]);

  const pos = (e: React.PointerEvent | React.MouseEvent) => {
    const r = canvasRef.current!.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  };

  const onDoubleClick = (e: React.MouseEvent) => {
    if (readOnly) return;
    // Read fresh engine state, not the React snapshot: the dblclick's own
    // pointer events bump the engine generation and this handler runs
    // before the next rAF sync catches React up.
    const live = viewOf(engine);
    if (live.tool !== "select") return;
    const { x, y } = pos(e);
    // Vector-edit mode: double-click toggles an anchor corner <-> smooth;
    // off the anchors it leaves edit mode.
    if (live.pathEdit != null) {
      if (!engine.path_toggle_anchor(x, y)) engine.exit_path_edit();
      return;
    }
    const labelId = engine.frame_label_at(x, y);
    if (labelId !== undefined) {
      engine.set_editing_node(labelId);
      setOverlay({ id: labelId, kind: "name" });
      return;
    }
    // Deep select: enter one container level (group/frame nesting) per
    // double-click. Only at a leaf do we fall through to editing.
    if (engine.deep_select(x, y)) return;
    // node_at stops at group boundaries; after deep-selecting down to a
    // leaf, the selection IS the node under the cursor, so prefer it.
    const hitId = engine.node_at(x, y);
    if (hitId === undefined) return;
    const hit = onlySelected(engine) ?? { id: hitId, kind: engine.kind(hitId) };
    if (hit.kind === "text") {
      engine.set_editing_node(hit.id);
      setOverlay({ id: hit.id, kind: "text" });
    } else if (hit.kind === "path" || hit.kind === "rect" || hit.kind === "ellipse") {
      // Rects and ellipses convert to paths on edit (engine-side), like
      // Figma's shape-to-vector conversion.
      engine.enter_path_edit(hit.id);
    }
  };

  const onContextMenu = (e: React.MouseEvent) => {
    e.preventDefault();
    if (readOnly) return;
    const { x, y } = pos(e);
    const hit = engine.node_at(x, y);
    const live = viewOf(engine);
    if (hit !== undefined && !live.selection.includes(hit)) {
      engine.select(hit, false);
    } else if (hit === undefined) {
      engine.clear_selection();
    }
    setCtxMenu({ x: e.clientX, y: e.clientY });
  };

  const ctxItems = (): (MenuItem | "---")[] => {
    const sel = scene.selection;
    const some = sel.length > 0;
    const first = some ? findNode(scene.nodes, sel[0]) : null;
    return [
      { label: "Copy", shortcut: "⌘C", disabled: !some, action: () => engine.copy_selection() },
      { label: "Cut", shortcut: "⌘X", disabled: !some, action: () => engine.cut_selection() },
      {
        label: "Paste",
        shortcut: "⌘V",
        disabled: engine.clipboard_len() === 0,
        action: () => {
          const wrap = wrapRef.current!;
          engine.paste_in_view(wrap.clientWidth, wrap.clientHeight);
        },
      },
      {
        label: "Paste in place",
        shortcut: "⇧⌘V",
        disabled: engine.clipboard_len() === 0,
        action: () => engine.paste_in_place(),
      },
      { label: "Copy style", shortcut: "⌥⌘C", disabled: !some, action: () => engine.copy_style() },
      {
        label: "Paste style",
        shortcut: "⌥⌘V",
        disabled: !some || !engine.can_paste_style(),
        action: () => engine.paste_style(),
      },
      {
        label: "Duplicate",
        shortcut: "⌘D",
        disabled: !some,
        action: () => engine.duplicate_selection(),
      },
      "---",
      {
        label: "Bring forward",
        shortcut: "⌘]",
        disabled: !some,
        action: () => engine.bring_forward(),
      },
      {
        label: "Send backward",
        shortcut: "⌘[",
        disabled: !some,
        action: () => engine.send_backward(),
      },
      {
        label: "Bring to front",
        shortcut: "]",
        disabled: !some,
        action: () => engine.bring_to_front(),
      },
      {
        label: "Send to back",
        shortcut: "[",
        disabled: !some,
        action: () => engine.send_to_back(),
      },
      "---",
      {
        label: "Flip horizontal",
        shortcut: "⇧H",
        disabled: !some,
        action: () => engine.flip_selection(true),
      },
      {
        label: "Flip vertical",
        shortcut: "⇧V",
        disabled: !some,
        action: () => engine.flip_selection(false),
      },
      "---",
      {
        label: "Group selection",
        shortcut: "⌘G",
        disabled: sel.length < 2,
        action: () => engine.group_selection(),
      },
      {
        label: "Ungroup",
        shortcut: "⇧⌘G",
        disabled: !some,
        action: () => engine.ungroup_selection(),
      },
      {
        label: "Frame selection",
        shortcut: "⌥⌘G",
        disabled: !some,
        action: () => engine.frame_selection(),
      },
      {
        label: "Flatten",
        shortcut: "⌘E",
        disabled: !some,
        action: () => engine.flatten_selection(),
      },
      "---",
      {
        label: "Union",
        disabled: sel.length < 2,
        action: () => engine.boolean_selection("union"),
      },
      {
        label: "Subtract",
        disabled: sel.length < 2,
        action: () => engine.boolean_selection("subtract"),
      },
      {
        label: "Intersect",
        disabled: sel.length < 2,
        action: () => engine.boolean_selection("intersect"),
      },
      {
        label: "Outline stroke",
        disabled: !some,
        action: () => engine.outline_stroke(),
      },
      "---",
      {
        label: "Create component",
        shortcut: "⌥⌘K",
        disabled: !some,
        action: () => engine.create_component(),
      },
      {
        label: "Create instance",
        disabled: sel.length !== 1 || first?.kind !== "component",
        action: () => engine.create_instance(),
      },
      "---",
      {
        label: first?.visible === false ? "Show" : "Hide",
        disabled: !some,
        action: () => sel.forEach((id) => engine.set_visible(id, first?.visible === false)),
      },
      {
        label: first?.locked ? "Unlock" : "Lock",
        disabled: !some,
        action: () => sel.forEach((id) => engine.set_locked(id, !first?.locked)),
      },
      "---",
      { label: "Delete", shortcut: "⌫", disabled: !some, action: () => engine.delete_selection() },
    ];
  };

  const overlayNode: SceneNode | null = overlay ? findNode(scene.nodes, overlay.id) : null;

  const onDrop = async (e: React.DragEvent) => {
    e.preventDefault();
    if (readOnly) return;
    const file = e.dataTransfer.files?.[0];
    if (!file || !(isArtwork(file) || file.type.startsWith("image/"))) return;
    const r = canvasRef.current!.getBoundingClientRect();
    const sx = e.clientX - r.left;
    const sy = e.clientY - r.top;
    if (isArtwork(file)) {
      const { panX, panY, zoom } = sceneRef.current;
      const [x, y] = [(sx - panX) / zoom, (sy - panY) / zoom];
      onNotice(await importArtwork(engine, file, { x, y, viewport: { w: r.width, h: r.height } }));
      return;
    }
    const up = await uploadImage(file);
    if (!up) return;
    const s = sceneRef.current;
    const { w, h } = placementSize(up.width, up.height);
    const wx = (sx - s.panX) / s.zoom - w / 2;
    const wy = (sy - s.panY) / s.zoom - h / 2;
    engine.add_image(up.hash, wx, wy, w, h);
  };

  return (
    <div
      ref={wrapRef}
      className="relative min-w-0 flex-1 overflow-hidden"
      onDragOver={(e) => e.preventDefault()}
      onDrop={onDrop}
    >
      <canvas
        ref={canvasRef}
        className="absolute inset-0 size-full touch-none"
        onPointerDown={(e) => {
          if (e.button === 1) {
            // Middle mouse button pans, regardless of the active tool.
            e.preventDefault();
            e.currentTarget.setPointerCapture(e.pointerId);
            mmbPan.current = { x: e.clientX, y: e.clientY };
            return;
          }
          if (e.button !== 0) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          const { x, y } = pos(e);
          engine.pointer_down(x, y, e.shiftKey, e.altKey, e.metaKey || e.ctrlKey);
        }}
        onPointerMove={(e) => {
          if (mmbPan.current) {
            engine.wheel(mmbPan.current.x - e.clientX, mmbPan.current.y - e.clientY, false, 0, 0);
            mmbPan.current = { x: e.clientX, y: e.clientY };
            e.currentTarget.style.cursor = "grabbing";
            return;
          }
          const { x, y } = pos(e);
          pointer.current = { x, y };
          engine.pointer_move(x, y, e.shiftKey, e.metaKey || e.ctrlKey, e.altKey);
          const cur = engine.cursor(x, y);
          e.currentTarget.style.cursor = cur === "rotate" ? ROTATE_CURSOR : cur;
          const s = sceneRef.current;
          reportCursor((x - s.panX) / s.zoom, (y - s.panY) / s.zoom);
        }}
        onPointerUp={(e) => {
          if (e.button === 1 || mmbPan.current) {
            mmbPan.current = null;
            return;
          }
          const drawing = viewOf(engine).tool === "text";
          engine.pointer_up();
          // A new text is there to be written in.
          if (drawing) editText();
        }}
        onPointerCancel={() => {
          mmbPan.current = null;
          engine.cancel_drag();
        }}
        onDoubleClick={onDoubleClick}
        onContextMenu={onContextMenu}
      />
      {ctxMenu && (
        <ContextMenu
          x={ctxMenu.x}
          y={ctxMenu.y}
          items={ctxItems()}
          onClose={() => setCtxMenu(null)}
        />
      )}
      <CommentsLayer
        scene={scene}
        comments={comments}
        mode={commentMode}
        onExitMode={onExitCommentMode}
        onAdd={onAddComment}
        onResolve={onResolveComment}
      />
      {Object.values(peers).map((p) => (
        <div
          key={p.id}
          data-testid="peer-cursor"
          className="pointer-events-none absolute z-10 transition-[left,top] duration-75"
          style={{ left: p.x * scene.zoom + scene.panX, top: p.y * scene.zoom + scene.panY }}
        >
          <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden>
            <path d="M2 1l5 13 2-5.5L14.5 7z" fill={p.color} stroke="#ffffff" strokeWidth="1.2" />
          </svg>
          <span
            className="mt-0.5 ml-3 block w-max rounded-full px-1.5 py-0.5 text-[10px] font-semibold text-white shadow-sm"
            style={{ background: p.color }}
          >
            {p.name}
          </span>
        </div>
      ))}
      {(() => {
        // A draggable angle handle for linear-gradient fills: a spoke
        // from the node center; dragging the dot re-aims the gradient.
        if (scene.selection.length !== 1 || scene.pathEdit != null || overlay) return null;
        const n = findNode(scene.nodes, scene.selection[0]);
        const g = n?.fills[0];
        if (!n || !g || g.kind !== "linear" || g.stops.length < 2) return null;
        // An exactly placed gradient doesn't run through the center.
        if (g.transform) return null;
        const cx = (n.x + n.w / 2) * scene.zoom + scene.panX;
        const cy = (n.y + n.h / 2) * scene.zoom + scene.panY;
        const rad = (g.angle * Math.PI) / 180;
        const len = (Math.min(n.w, n.h) / 2) * scene.zoom * 0.8;
        const hx = cx + Math.cos(rad) * len;
        const hy = cy + Math.sin(rad) * len;
        return (
          <>
            <svg className="pointer-events-none absolute inset-0 size-full">
              <line x1={cx} y1={cy} x2={hx} y2={hy} stroke="#0ea5e9" strokeWidth="1.5" />
            </svg>
            <span
              className="pointer-events-none absolute size-2 -translate-x-1/2 -translate-y-1/2 rounded-full border border-white bg-sky-500 shadow"
              style={{ left: cx, top: cy }}
            />
            <span
              data-testid="gradient-handle"
              title="Drag to aim the gradient"
              className="absolute size-3.5 -translate-x-1/2 -translate-y-1/2 cursor-grab rounded-full border-2 border-white bg-sky-500 shadow active:cursor-grabbing"
              style={{ left: hx, top: hy }}
              onPointerDown={(e) => {
                e.stopPropagation();
                e.currentTarget.setPointerCapture(e.pointerId);
                engine.begin_edit();
              }}
              onPointerMove={(e) => {
                if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
                const r = canvasRef.current!.getBoundingClientRect();
                const px = e.clientX - r.left;
                const py = e.clientY - r.top;
                const angle = (Math.atan2(py - cy, px - cx) * 180) / Math.PI;
                engine.set_paint_gradient_live(n.id, 0, g.kind, angle, JSON.stringify(g.stops));
              }}
              onPointerUp={(e) => {
                e.currentTarget.releasePointerCapture(e.pointerId);
                engine.commit_edit();
              }}
            />
          </>
        );
      })()}
      {overlay &&
        overlayNode &&
        overlay.kind === "text" &&
        (() => {
          // Align the editor's glyphs exactly with where the canvas drew
          // them. The canvas lays text in slots of the line height, with the em box
          // centered in each slot; CSS line boxes position glyphs by font
          // bounding box, so shift the whole editor by the measured
          // difference — both grids share the same period, so every line
          // stays aligned.
          const fs = overlayNode.fontSize * scene.zoom;
          const slh = overlayNode.fontSize * (overlayNode.lineHeight ?? 1.4) * scene.zoom;
          const m = fontMetrics(fs, overlayNode.fontFamily);
          const block = (engine.text_size(overlayNode.id)[1] ?? overlayNode.h) * scene.zoom;
          const boxTop = overlayNode.y * scene.zoom + scene.panY;
          const boxH = overlayNode.h * scene.zoom;
          const y0 =
            overlayNode.textValign === "top"
              ? boxTop
              : overlayNode.textValign === "bottom"
                ? boxTop + boxH - block
                : boxTop + (boxH - block) / 2;
          const top =
            y0 + (slh - fs) / 2 + m.emAscent - (slh - m.fbAscent - m.fbDescent) / 2 - m.fbAscent;
          return (
            <TextEditorOverlay
              key={overlayNode.id}
              engine={engine}
              node={overlayNode}
              zoom={scene.zoom}
              left={overlayNode.x * scene.zoom + scene.panX}
              top={top}
              width={overlayNode.w * scene.zoom}
              minHeight={Math.max(block, slh) + slh}
              lineHeight={slh}
              onClose={closeOverlay}
            />
          );
        })()}
      {overlay && overlayNode && overlay.kind === "name" && (
        <input
          autoFocus
          data-testid="frame-name-editor"
          defaultValue={overlayNode.name}
          onFocus={(e) => e.currentTarget.select()}
          onBlur={(e) => {
            engine.set_name(overlayNode.id, e.currentTarget.value || overlayNode.name);
            closeOverlay();
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            if (e.key === "Escape") closeOverlay();
            e.stopPropagation();
          }}
          className="absolute rounded-sm bg-white px-1 text-[11px] text-zinc-700 ring-1 ring-sky-400 outline-none"
          style={{
            left: overlayNode.x * scene.zoom + scene.panX - 4,
            top: overlayNode.y * scene.zoom + scene.panY - 20,
            width: 160,
          }}
        />
      )}
    </div>
  );
}
