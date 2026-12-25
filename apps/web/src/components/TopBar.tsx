import { useRef } from "react";
import { Link, useNavigate } from "@tanstack/react-router";
import type { Engine } from "../engine/pkg/ligma_core";
import { copyLayers } from "../lib/clipboard";
import { copyPng, exportPdf } from "../lib/exporter";
import { IMPORTABLE, middleOf, placeFiles } from "../lib/import";
import { standaloneSvg } from "../lib/svg";
import type { Scene, Tool } from "../types";
import { createDocument } from "../lib/documents";
import { AccountMenu } from "./AccountMenu";
import { DocName } from "./DocName";
import { Icon } from "./Icon";
import { MenuBar, type Menu } from "./MenuBar";

const tools: { id: Tool; icon: string; label: string; key: string }[] = [
  { id: "select", icon: "select", label: "Move", key: "V" },
  { id: "frame", icon: "frame", label: "Frame", key: "F" },
  { id: "rect", icon: "rect", label: "Rectangle", key: "R" },
  { id: "ellipse", icon: "ellipse", label: "Ellipse", key: "O" },
  { id: "pen", icon: "pen", label: "Pen", key: "P" },
  { id: "text", icon: "text", label: "Text", key: "T" },
  { id: "hand", icon: "hand", label: "Hand", key: "H" },
];

interface Props {
  engine: Engine;
  scene: Scene;
  readOnly: boolean;
  /** Whether this person may add comments. */
  canComment: boolean;
  onShare: () => void;
  onHistory: () => void;
  /** Made without an account, so it will be deleted unless claimed. */
  unclaimed: boolean;
  docName: string;
  onRename: (name: string) => void;
  onSave: () => void;
  onNotice: (message: string | null) => void;
  commentMode: boolean;
  onToggleCommentMode: () => void;
  viewport: () => { w: number; h: number };
}

export function TopBar({
  engine,
  scene,
  readOnly,
  canComment,
  onShare,
  onHistory,
  unclaimed,
  docName,
  onRename,
  onSave,
  onNotice,
  commentMode,
  onToggleCommentMode,
  viewport,
}: Props) {
  const navigate = useNavigate();
  const fileInput = useRef<HTMLInputElement>(null);
  const artworkInput = useRef<HTMLInputElement>(null);
  const zoomAroundCenter = (zoom: number) => {
    const { w, h } = viewport();
    engine.set_zoom(zoom, w / 2, h / 2);
  };

  const place = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const files = [...(e.currentTarget.files ?? [])];
    e.currentTarget.value = "";
    if (files.length > 0) onNotice(await placeFiles(engine, files, middleOf(engine, viewport())));
  };

  const frames = [...engine.artboards()];
  const single = scene.selection.length === 1;
  const multi = scene.selection.length >= 2;
  const align = (mode: string) => ({
    label: `Align ${mode === "hcenter" ? "horizontal centers" : mode === "vcenter" ? "vertical centers" : mode}`,
    disabled: !engine.can_align(),
    action: () => engine.align_selection(mode),
  });

  const zooms: Menu["items"] = [
    { label: "Zoom in", action: () => zoomAroundCenter(scene.zoom * 1.25) },
    { label: "Zoom out", action: () => zoomAroundCenter(scene.zoom / 1.25) },
    {
      label: "Zoom to 100%",
      shortcut: "⌘0",
      action: () => zoomAroundCenter(1),
    },
    {
      label: "Zoom to fit",
      shortcut: "⇧1",
      action: () => {
        const { w, h } = viewport();
        engine.zoom_to_fit(w, h);
      },
    },
    {
      label: "Zoom to selection",
      shortcut: "⇧2",
      disabled: scene.selection.length === 0,
      action: () => {
        const { w, h } = viewport();
        engine.zoom_to_selection(w, h);
      },
    },
  ];

  const menus: Menu[] = [
    {
      title: "File",
      items: [
        {
          label: "New design file",
          action: async () => {
            navigate({ to: "/d/$docId", params: { docId: await createDocument() } });
          },
        },
        { label: "Import SVG, PDF or Illustrator…", action: () => artworkInput.current?.click() },
        { label: "Place images…", action: () => fileInput.current?.click() },
        {
          label: "Export frames to PDF…",
          disabled: frames.length === 0,
          action: async () => {
            const chosen = frames.filter((id) => scene.selection.includes(id));
            const pages = chosen.length > 0 ? chosen : frames;
            onNotice(await exportPdf(engine, pages, docName || "Untitled"));
          },
        },
        { label: "Save", shortcut: "⌘S", action: onSave },
        { label: "Version history…", action: onHistory },
      ],
    },
    {
      title: "Edit",
      items: [
        { label: "Undo", shortcut: "⌘Z", action: () => engine.undo() },
        { label: "Redo", shortcut: "⇧⌘Z", action: () => engine.redo() },
        "---",
        {
          label: "Copy",
          shortcut: "⌘C",
          disabled: scene.selection.length === 0,
          action: () => copyLayers(engine),
        },
        {
          label: "Cut",
          shortcut: "⌘X",
          disabled: scene.selection.length === 0,
          action: () => copyLayers(engine, true),
        },
        {
          label: "Paste",
          shortcut: "⌘V",
          disabled: engine.clipboard_len() === 0,
          action: () => {
            const { w, h } = viewport();
            engine.paste_in_view(w, h);
          },
        },
        {
          label: "Paste in place",
          shortcut: "⇧⌘V",
          disabled: engine.clipboard_len() === 0,
          action: () => engine.paste_in_place(),
        },
        {
          label: "Duplicate",
          shortcut: "⌘D",
          disabled: scene.selection.length === 0,
          action: () => engine.duplicate_selection(),
        },
        {
          label: "Delete",
          shortcut: "⌫",
          disabled: scene.selection.length === 0,
          action: () => engine.delete_selection(),
        },
        "---",
        { label: "Select all", shortcut: "⌘A", action: () => engine.select_all() },
        {
          label: "Copy style",
          shortcut: "⌥⌘C",
          disabled: scene.selection.length === 0,
          action: () => engine.copy_style(),
        },
        {
          label: "Paste style",
          shortcut: "⌥⌘V",
          disabled: scene.selection.length === 0 || !engine.can_paste_style(),
          action: () => engine.paste_style(),
        },
        {
          label: "Copy as PNG",
          disabled: !single,
          action: async () => onNotice(await copyPng(engine, scene.selection[0])),
        },
        {
          label: "Copy as SVG",
          disabled: !single,
          action: async () =>
            navigator.clipboard.writeText(await standaloneSvg(engine, scene.selection[0])),
        },
      ],
    },
    { title: "View", items: zooms },
    {
      title: "Object",
      items: [
        {
          label: "Bring forward",
          shortcut: "⌘]",
          disabled: scene.selection.length === 0,
          action: () => engine.bring_forward(),
        },
        {
          label: "Send backward",
          shortcut: "⌘[",
          disabled: scene.selection.length === 0,
          action: () => engine.send_backward(),
        },
        {
          label: "Bring to front",
          shortcut: "]",
          disabled: scene.selection.length === 0,
          action: () => engine.bring_to_front(),
        },
        {
          label: "Send to back",
          shortcut: "[",
          disabled: scene.selection.length === 0,
          action: () => engine.send_to_back(),
        },
        "---",
        {
          label: "Flip horizontal",
          shortcut: "⇧H",
          disabled: scene.selection.length === 0,
          action: () => engine.flip_selection(true),
        },
        {
          label: "Flip vertical",
          shortcut: "⇧V",
          disabled: scene.selection.length === 0,
          action: () => engine.flip_selection(false),
        },
        "---",
        {
          label: "Group selection",
          shortcut: "⌘G",
          disabled: !multi,
          action: () => engine.group_selection(),
        },
        {
          label: "Ungroup",
          shortcut: "⇧⌘G",
          disabled: scene.selection.length === 0,
          action: () => engine.ungroup_selection(),
        },
        {
          label: "Frame selection",
          shortcut: "⌥⌘G",
          disabled: scene.selection.length === 0,
          action: () => engine.frame_selection(),
        },
        {
          label: "Flatten",
          shortcut: "⌘E",
          disabled: scene.selection.length === 0,
          action: () => engine.flatten_selection(),
        },
        "---",
        {
          label: "Union",
          disabled: scene.selection.length < 2,
          action: () => engine.boolean_selection("union"),
        },
        {
          label: "Subtract",
          disabled: scene.selection.length < 2,
          action: () => engine.boolean_selection("subtract"),
        },
        {
          label: "Intersect",
          disabled: scene.selection.length < 2,
          action: () => engine.boolean_selection("intersect"),
        },
        {
          label: "Outline stroke",
          disabled: scene.selection.length === 0,
          action: () => engine.outline_stroke(),
        },
        "---",
        {
          label: "Create component",
          shortcut: "⌥⌘K",
          disabled: scene.selection.length === 0,
          action: () => engine.create_component(),
        },
        {
          label: "Create instance",
          disabled: scene.selection.length !== 1,
          action: () => engine.create_instance(),
        },
        "---",
        align("left"),
        align("hcenter"),
        align("right"),
        align("top"),
        align("vcenter"),
        align("bottom"),
        "---",
        {
          label: "Distribute horizontally",
          disabled: scene.selection.length < 3,
          action: () => engine.distribute_selection("h"),
        },
        {
          label: "Distribute vertically",
          disabled: scene.selection.length < 3,
          action: () => engine.distribute_selection("v"),
        },
      ],
    },
  ];

  return (
    <header className="relative z-10 grid h-11 shrink-0 grid-cols-[1fr_auto_1fr] items-center border-b border-line bg-panel px-3">
      <input
        ref={fileInput}
        type="file"
        accept="image/*"
        multiple
        className="hidden"
        data-testid="image-input"
        onChange={place}
      />
      <input
        ref={artworkInput}
        type="file"
        accept={IMPORTABLE}
        multiple
        className="hidden"
        data-testid="artwork-input"
        onChange={place}
      />
      <div className="flex items-center gap-1">
        <Link
          to="/"
          title="Back to your files"
          className="mr-1.5 flex size-5.5 items-center justify-center rounded-[5px] bg-accent text-on-accent hover:brightness-110"
        >
          <svg width="12" height="12" viewBox="0 0 14 14" fill="currentColor" aria-hidden>
            <path d="M3 1.5h2.5v8.5H11v2.5H3z" />
          </svg>
        </Link>
        {readOnly ? (
          <DocName name={docName} readOnly onRename={onRename} />
        ) : (
          <MenuBar menus={menus} />
        )}
      </div>

      <div className="flex items-center gap-0.5">
        {readOnly && <span className="px-2 text-mid">View only</span>}
        {!readOnly &&
          tools.map((t) => (
            <Tool
              key={t.id}
              icon={t.icon}
              title={`${t.label} (${t.key})`}
              on={!commentMode && scene.tool === t.id}
              onClick={() => {
                if (commentMode) onToggleCommentMode();
                engine.set_tool(t.id);
              }}
            />
          ))}
      </div>

      <div className="flex items-center justify-end gap-1">
        {canComment && (
          <Tool
            icon="comment"
            title="Comment (C)"
            testId="comment-tool"
            on={commentMode}
            onClick={onToggleCommentMode}
          />
        )}
        <MenuBar
          end
          menus={[{ title: `${Math.round(scene.zoom * 100)}%`, hint: "Zoom", items: zooms }]}
        />
        <button
          onClick={onShare}
          className="mx-1.5 h-7 rounded-md bg-accent px-3.5 font-semibold text-on-accent hover:brightness-110"
        >
          Share
        </button>
        <AccountMenu signInLabel={unclaimed ? "Sign in to keep this" : undefined} />
      </div>
    </header>
  );
}

function Tool({
  icon,
  title,
  on,
  testId,
  onClick,
}: {
  icon: string;
  title: string;
  on: boolean;
  testId?: string;
  onClick: () => void;
}) {
  return (
    <button
      title={title}
      aria-label={title}
      aria-pressed={on}
      data-testid={testId}
      onClick={onClick}
      className={`flex h-7.5 w-8 items-center justify-center rounded-md ${
        on ? "bg-tint text-on-tint" : "hover:bg-well"
      }`}
    >
      <Icon name={icon} />
    </button>
  );
}
