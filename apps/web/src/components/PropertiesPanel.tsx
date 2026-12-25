import { useRef, useState } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import { findNode, type GradientStop, type Paint, type Scene, type SceneNode } from "../types";
import { exportNode } from "../lib/exporter";
import { ensureFont, FONT_FAMILIES } from "../lib/fonts";
import { ColorPicker } from "./ColorPicker";
import { Icon } from "./Icon";
import { NumberField } from "./NumberField";

function Section({
  title,
  onAdd,
  children,
}: {
  title: string;
  onAdd?: () => void;
  children: React.ReactNode;
}) {
  return (
    <div className="border-b border-zinc-100 px-4 py-3">
      <div className="mb-2 flex items-center justify-between">
        <span className="text-[11px] font-semibold tracking-wide text-zinc-400 uppercase">
          {title}
        </span>
        {onAdd && (
          <button
            title={`Add ${title.toLowerCase()}`}
            onClick={onAdd}
            className="flex size-5 items-center justify-center rounded text-zinc-400 hover:bg-zinc-100 hover:text-zinc-700"
          >
            <Icon name="plus" size={12} />
          </button>
        )}
      </div>
      {children}
    </div>
  );
}

function PaintRow({
  engine,
  nodeId,
  kind,
  index,
  paint,
}: {
  engine: Engine;
  nodeId: number;
  kind: "fills" | "strokes";
  index: number;
  paint: Paint;
}) {
  const update = (color: string, opacity: number) =>
    engine.update_paint(nodeId, kind, index, color, opacity);
  const [pickerOpen, setPickerOpen] = useState(false);
  const swatchRef = useRef<HTMLButtonElement>(null);
  const isGradient =
    (paint.kind === "linear" || paint.kind === "radial") && paint.stops.length >= 2;
  const setGradient = (
    gkind: string,
    angle: number,
    stops: GradientStop[],
  ) => engine.set_paint_gradient(nodeId, index, gkind, angle, JSON.stringify(stops));

  return (
    <>
    <div className="mb-1.5 flex items-center gap-1.5 last:mb-0">
      <button
        ref={swatchRef}
        data-testid={`swatch-${kind}-${index}`}
        title="Edit color"
        onClick={() => setPickerOpen((o) => !o)}
        className="size-7 shrink-0 cursor-pointer rounded-md border border-zinc-200 bg-white p-0.5"
      >
        <span
          className="block size-full rounded-[4px]"
          style={{
            background: isGradient
              ? paint.kind === "radial"
                ? `radial-gradient(circle, ${paint.stops
                    .map((s) => `${s.color} ${s.position * 100}%`)
                    .join(", ")})`
                : `linear-gradient(${paint.angle + 90}deg, ${paint.stops
                    .map((s) => `${s.color} ${s.position * 100}%`)
                    .join(", ")})`
              : paint.color,
          }}
        />
      </button>
      {pickerOpen && (
        <ColorPicker
          color={paint.color}
          opacity={paint.opacity}
          documentColors={JSON.parse(engine.document_colors())}
          anchor={swatchRef.current!.getBoundingClientRect()}
          onGestureStart={() => engine.begin_edit()}
          onLive={(c, o) => engine.update_paint_live(nodeId, kind, index, c, o)}
          onGestureEnd={() => engine.commit_edit()}
          onSet={(c, o) => engine.update_paint(nodeId, kind, index, c, o)}
          onClose={() => setPickerOpen(false)}
        />
      )}
      <div className="flex h-7 min-w-0 flex-1 items-center rounded-md bg-zinc-100 px-2 focus-within:ring-1 focus-within:ring-sky-400">
        <input
          key={paint.color}
          defaultValue={paint.color.replace("#", "").toUpperCase()}
          onFocus={(e) => e.currentTarget.select()}
          onBlur={(e) => {
            const hex = e.currentTarget.value.replace("#", "");
            if (/^[0-9a-fA-F]{6}$/.test(hex)) update(`#${hex.toLowerCase()}`, paint.opacity);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            e.stopPropagation();
          }}
          className="w-full bg-transparent font-mono text-[11.5px] text-zinc-800 outline-none"
        />
      </div>
      <div className="flex h-7 w-14 shrink-0 items-center rounded-md bg-zinc-100 px-2 focus-within:ring-1 focus-within:ring-sky-400">
        <input
          key={paint.opacity}
          defaultValue={Math.round(paint.opacity * 100)}
          onFocus={(e) => e.currentTarget.select()}
          onBlur={(e) => {
            const v = parseFloat(e.currentTarget.value);
            if (!Number.isNaN(v)) update(paint.color, Math.min(100, Math.max(0, v)) / 100);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            e.stopPropagation();
          }}
          className="w-full bg-transparent font-mono text-[11.5px] text-zinc-800 outline-none"
        />
        <span className="text-[11px] text-zinc-400">%</span>
      </div>
      {kind === "fills" && (
        <button
          title={
            !isGradient
              ? "Switch to linear gradient"
              : paint.kind === "linear"
                ? "Switch to radial gradient"
                : "Switch to solid"
          }
          data-testid={`gradient-toggle-${index}`}
          onClick={() => {
            // Cycle: solid → linear → radial → solid.
            if (!isGradient) {
              setGradient("linear", 90, [
                { position: 0, color: paint.color },
                { position: 1, color: "#ffffff" },
              ]);
            } else if (paint.kind === "linear") {
              setGradient("radial", paint.angle, paint.stops);
            } else {
              update(paint.stops[0].color, paint.opacity);
            }
          }}
          className={`flex size-5 shrink-0 items-center justify-center rounded text-[10px] font-semibold ${
            isGradient ? "bg-sky-50 text-sky-600" : "text-zinc-400 hover:bg-zinc-100 hover:text-zinc-700"
          }`}
        >
          {paint.kind === "radial" ? "◉" : "◧"}
        </button>
      )}
      <button
        title="Remove"
        onClick={() => engine.remove_paint(nodeId, kind, index)}
        className="flex size-5 shrink-0 items-center justify-center rounded text-zinc-400 hover:bg-zinc-100 hover:text-zinc-700"
      >
        <Icon name="minus" size={12} />
      </button>
    </div>
    {isGradient && kind === "fills" && (
      <div className="mb-1.5 flex items-center gap-1.5">
        {paint.stops.slice(0, 2).map((s, si) => (
          <div
            key={si}
            className="flex h-7 min-w-0 flex-1 items-center rounded-md bg-zinc-100 px-2 focus-within:ring-1 focus-within:ring-sky-400"
          >
            <input
              key={s.color}
              data-testid={`gradient-stop-${si}`}
              defaultValue={s.color.replace("#", "").toUpperCase()}
              onFocus={(e) => e.currentTarget.select()}
              onBlur={(e) => {
                const hex = e.currentTarget.value.replace("#", "");
                if (!/^[0-9a-fA-F]{6}$/.test(hex)) return;
                const stops = paint.stops.map((p, i) =>
                  i === si ? { ...p, color: `#${hex.toLowerCase()}` } : p,
                );
                setGradient(paint.kind, paint.angle, stops);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") e.currentTarget.blur();
                e.stopPropagation();
              }}
              className="w-full bg-transparent font-mono text-[11.5px] text-zinc-800 outline-none"
            />
          </div>
        ))}
        <div className="flex h-7 w-14 shrink-0 items-center rounded-md bg-zinc-100 px-2 focus-within:ring-1 focus-within:ring-sky-400">
          <input
            key={paint.angle}
            data-testid="gradient-angle"
            defaultValue={Math.round(paint.angle)}
            onFocus={(e) => e.currentTarget.select()}
            onBlur={(e) => {
              const v = parseFloat(e.currentTarget.value);
              // Leaving the field alone keeps the exact, unrounded angle.
              if (!Number.isNaN(v) && v !== Math.round(paint.angle)) setGradient(paint.kind, v, paint.stops);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") e.currentTarget.blur();
              e.stopPropagation();
            }}
            className="w-full bg-transparent font-mono text-[11.5px] text-zinc-800 outline-none"
          />
          <span className="text-[11px] text-zinc-400">°</span>
        </div>
      </div>
    )}
    </>
  );
}

const SCALES = [0.5, 0.75, 1, 1.5, 2, 3, 4];

const BLEND_MODES = [
  "normal",
  "multiply",
  "screen",
  "overlay",
  "darken",
  "lighten",
  "color-dodge",
  "color-burn",
  "hard-light",
  "soft-light",
  "difference",
  "exclusion",
  "hue",
  "saturation",
  "color",
  "luminosity",
];

/** Caret for appearance-none selects, so they match the input chrome. */
const SelectCaret = () => (
  <span className="pointer-events-none absolute top-1/2 right-1.5 -translate-y-1/2 rotate-90 text-zinc-400">
    <Icon name="chevron" size={10} />
  </span>
);

function StyleSelect({
  title,
  value,
  options,
  onChange,
}: {
  title: string;
  value: string;
  options: Record<string, string>;
  onChange: (value: string) => void;
}) {
  return (
    <div className="relative">
      <select
        title={title}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="h-7 w-full appearance-none rounded-md bg-zinc-100 px-2 text-[11.5px] text-zinc-800 outline-none focus:ring-1 focus:ring-sky-400"
      >
        {Object.entries(options).map(([v, label]) => (
          <option key={v} value={v}>
            {label}
          </option>
        ))}
      </select>
      <SelectCaret />
    </div>
  );
}

function ExportSection({
  engine,
  node,
  onNotice,
}: {
  engine: Engine;
  node: SceneNode;
  onNotice: (message: string | null) => void;
}) {
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    const problems = [];
    for (const p of node.exportPresets) problems.push(await exportNode(engine, node, p));
    onNotice(problems.filter(Boolean).join(" ") || null);
    setBusy(false);
  };
  return (
    <Section title="Export" onAdd={() => engine.add_export_preset(node.id)}>
      {node.exportPresets.map((p, i) => (
        <div key={i} className="mb-1.5 flex items-center gap-1.5">
          <div className="relative flex-1">
            <select
              value={p.scale}
              onChange={(e) =>
                engine.set_export_preset(node.id, i, parseFloat(e.target.value), p.format)
              }
              className="h-7 w-full appearance-none rounded-md bg-zinc-100 px-2 text-[11.5px] text-zinc-800 outline-none focus:ring-1 focus:ring-sky-400"
            >
              {SCALES.map((s) => (
                <option key={s} value={s}>
                  {s}x
                </option>
              ))}
            </select>
            <SelectCaret />
          </div>
          <div className="relative flex-1">
            <select
              value={p.format}
              onChange={(e) => engine.set_export_preset(node.id, i, p.scale, e.target.value)}
              className="h-7 w-full appearance-none rounded-md bg-zinc-100 px-2 text-[11.5px] text-zinc-800 uppercase outline-none focus:ring-1 focus:ring-sky-400"
            >
              <option value="png">PNG</option>
              <option value="svg">SVG</option>
              <option value="pdf">PDF</option>
            </select>
            <SelectCaret />
          </div>
          <button
            title="Remove preset"
            onClick={() => engine.remove_export_preset(node.id, i)}
            className="flex size-5 shrink-0 items-center justify-center rounded text-zinc-400 hover:bg-zinc-100 hover:text-zinc-700"
          >
            <Icon name="minus" size={12} />
          </button>
        </div>
      ))}
      {node.exportPresets.length > 0 && (
        <button
          onClick={run}
          disabled={busy}
          className="mt-1 flex h-7 w-full items-center justify-center gap-1.5 rounded-md border border-zinc-200 text-[12px] font-medium text-zinc-700 transition-colors hover:border-sky-300 hover:text-sky-700 disabled:opacity-60"
        >
          <Icon name="download" size={12} />
          {busy ? "Exporting…" : `Export ${node.name}`}
        </button>
      )}
    </Section>
  );
}

const ALIGNS = [
  ["align-left", "left", "Align left"],
  ["align-hcenter", "hcenter", "Align horizontal centers"],
  ["align-right", "right", "Align right"],
  ["align-top", "top", "Align top"],
  ["align-vcenter", "vcenter", "Align vertical centers"],
  ["align-bottom", "bottom", "Align bottom"],
] as const;

function AlignRow({ engine }: { engine: Engine }) {
  return (
    <div className="flex items-center justify-between">
      {ALIGNS.map(([icon, mode, title]) => (
        <button
          key={mode}
          title={title}
          onClick={() => engine.align_selection(mode)}
          className="flex size-7 items-center justify-center rounded-md text-zinc-500 hover:bg-zinc-100 hover:text-zinc-800"
        >
          <Icon name={icon} size={14} />
        </button>
      ))}
    </div>
  );
}

export function PropertiesPanel({
  engine,
  scene,
  onNotice,
}: {
  engine: Engine;
  scene: Scene;
  onNotice: (message: string | null) => void;
}) {
  const selected = scene.selection
    .map((id) => findNode(scene.nodes, id))
    .filter((n): n is SceneNode => n !== null);

  if (selected.length === 0) {
    return (
      <aside className="w-60 shrink-0 border-l border-zinc-200 bg-white">
        <Section title="Design">
          <p className="text-[12px] leading-5 text-zinc-400">
            Select a layer to see its properties.
          </p>
        </Section>
      </aside>
    );
  }

  if (selected.length > 1) {
    return (
      <aside className="w-60 shrink-0 border-l border-zinc-200 bg-white">
        <Section title="Arrange">
          <AlignRow engine={engine} />
          {selected.length >= 3 && (
            <div className="mt-1 flex items-center gap-1">
              <button
                title="Distribute horizontally"
                onClick={() => engine.distribute_selection("h")}
                className="flex size-7 items-center justify-center rounded-md text-zinc-500 hover:bg-zinc-100 hover:text-zinc-800"
              >
                <Icon name="dist-h" size={14} />
              </button>
              <button
                title="Distribute vertically"
                onClick={() => engine.distribute_selection("v")}
                className="flex size-7 items-center justify-center rounded-md text-zinc-500 hover:bg-zinc-100 hover:text-zinc-800"
              >
                <Icon name="dist-v" size={14} />
              </button>
            </div>
          )}
        </Section>
        <Section title="Design">
          <p className="text-[12px] text-zinc-500">{selected.length} layers selected</p>
          <p className="mt-1 text-[11px] text-zinc-400">⌘G to group them</p>
        </Section>
      </aside>
    );
  }

  const n = selected[0];
  const common = { engine, nodeId: n.id };
  const isGroup = n.kind === "group";
  // X/Y display and edits are relative to the direct parent container
  // (the engine stores absolute world coordinates).
  const parentOf = (nodes: SceneNode[], id: number): SceneNode | null => {
    for (const p of nodes) {
      if (p.children.some((c) => c.id === id)) return p;
      const found = parentOf(p.children, id);
      if (found) return found;
    }
    return null;
  };
  const parent = parentOf(scene.nodes, n.id);
  const ox = parent?.x ?? 0;
  const oy = parent?.y ?? 0;

  return (
    <aside className="w-60 shrink-0 overflow-y-auto border-l border-zinc-200 bg-white">
      {engine.can_align() && (
        <Section title="Arrange">
          <AlignRow engine={engine} />
        </Section>
      )}
      <Section title={n.name}>
        <div className="grid grid-cols-2 gap-2">
          <NumberField label="X" title="X position" value={n.x - ox} field="x" {...common} />
          <NumberField label="Y" title="Y position" value={n.y - oy} field="y" {...common} />
          <NumberField label="W" title="Width" value={n.w} field="w" min={1} {...common} />
          <NumberField label="H" title="Height" value={n.h} field="h" min={1} {...common} />
          {!["group", "bool", "path"].includes(n.kind) && (
            <NumberField
              label="∠"
              title="Rotation"
              suffix="°"
              value={n.rotation}
              field="rotation"
              {...common}
            />
          )}
        </div>
      </Section>

      <Section title="Appearance">
        <div className="grid grid-cols-2 gap-2">
          <NumberField
            label="O"
            title="Opacity"
            suffix="%"
            value={n.opacity * 100}
            scale={0.01}
            min={0}
            max={100}
            field="opacity"
            {...common}
          />
          {(n.kind === "rect" || n.kind === "frame") && (
            <NumberField
              label="R"
              title="Corner radius"
              value={n.cornerRadius}
              min={0}
              field="cornerRadius"
              {...common}
            />
          )}
        </div>
        <div className="relative mt-2">
          <select
            data-testid="blend-mode"
            title="Blend mode"
            value={n.blendMode}
            onChange={(e) => engine.set_blend_mode(n.id, e.target.value)}
            className="h-7 w-full appearance-none rounded-md bg-zinc-100 px-2 text-[11.5px] text-zinc-800 outline-none focus:ring-1 focus:ring-sky-400"
          >
            {BLEND_MODES.map((m) => (
              <option key={m} value={m}>
                {m.charAt(0).toUpperCase() + m.slice(1).replace("-", " ")}
              </option>
            ))}
          </select>
          <SelectCaret />
        </div>
      </Section>

      {!isGroup && (
        <>
          <Section title="Fill" onAdd={() => engine.add_paint(n.id, "fills")}>
            {n.fills.length === 0 && (
              <p className="text-[11px] text-zinc-400">No fills. Click + to add one.</p>
            )}
            {n.fills.map((p, i) => (
              <PaintRow key={i} engine={engine} nodeId={n.id} kind="fills" index={i} paint={p} />
            ))}
          </Section>

          <Section title="Stroke" onAdd={() => engine.add_paint(n.id, "strokes")}>
            {n.strokes.length === 0 && (
              <p className="text-[11px] text-zinc-400">No strokes. Click + to add one.</p>
            )}
            {n.strokes.map((p, i) => (
              <PaintRow key={i} engine={engine} nodeId={n.id} kind="strokes" index={i} paint={p} />
            ))}
            {n.strokes.length > 0 && (
              <div className="mt-1.5 grid grid-cols-2 gap-2">
                <NumberField
                  label="W"
                  value={n.strokeWeight}
                  min={0}
                  field="strokeWeight"
                  {...common}
                />
                {n.kind !== "text" && (
                  <input
                    key={`${n.id}:${n.dashes.join(" ")}`}
                    data-testid="stroke-dashes"
                    title="Dash and gap lengths, such as 4 2"
                    placeholder="Dashes"
                    defaultValue={n.dashes.map((d) => +d.toFixed(2)).join(" ")}
                    onFocus={(e) => e.currentTarget.select()}
                    onBlur={(e) => {
                      if (e.currentTarget.value !== e.currentTarget.defaultValue)
                        engine.set_stroke_style(n.id, "dashes", e.currentTarget.value);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") e.currentTarget.blur();
                      e.stopPropagation();
                    }}
                    className="h-7 w-full min-w-0 rounded-md bg-zinc-100 px-2 font-mono text-[11.5px] text-zinc-800 outline-none placeholder:font-sans placeholder:text-zinc-400 focus:ring-1 focus:ring-sky-400"
                  />
                )}
                {n.kind !== "text" && (
                  <StyleSelect
                    title="Stroke ends"
                    value={n.strokeCap}
                    options={{ butt: "Flat ends", round: "Round ends", square: "Square ends" }}
                    onChange={(v) => engine.set_stroke_style(n.id, "cap", v)}
                  />
                )}
                {n.kind !== "text" && (
                  <StyleSelect
                    title="Stroke corners"
                    value={n.strokeJoin}
                    options={{ miter: "Sharp corners", round: "Round corners", bevel: "Cut corners" }}
                    onChange={(v) => engine.set_stroke_style(n.id, "join", v)}
                  />
                )}
              </div>
            )}
          </Section>
        </>
      )}

      {n.kind === "text" && (
        <Section title="Text">
          <textarea
            key={n.id}
            defaultValue={n.text}
            onBlur={(e) => engine.set_text(n.id, e.currentTarget.value)}
            onKeyDown={(e) => e.stopPropagation()}
            rows={2}
            className="mb-2 w-full resize-none rounded-md bg-zinc-100 px-2 py-1.5 text-[12px] text-zinc-800 outline-none focus:ring-1 focus:ring-sky-400"
          />
          <div className="relative mb-2">
            <select
              data-testid="font-family"
              title="Font family"
              value={n.fontFamily}
              onChange={(e) => {
                ensureFont(e.target.value);
                engine.set_font_family(n.id, e.target.value);
              }}
              className="h-7 w-full appearance-none rounded-md bg-zinc-100 px-2 text-[11.5px] text-zinc-800 outline-none focus:ring-1 focus:ring-sky-400"
              style={{ fontFamily: `'${n.fontFamily}', sans-serif` }}
            >
              {[...new Set([n.fontFamily, ...FONT_FAMILIES])].sort().map((f) => (
                <option key={f} value={f}>
                  {f}
                </option>
              ))}
            </select>
            <SelectCaret />
          </div>
          <div className="grid grid-cols-2 gap-2">
            <NumberField
              label="S"
              title="Font size"
              value={n.fontSize}
              min={1}
              field="fontSize"
              {...common}
            />
            <div className="flex items-center gap-0.5">
              {(["bold", "italic"] as const).map((f) => {
                const whole =
                  n.text.length > 0 &&
                  n.spans.some(
                    (s) =>
                      s.start === 0 &&
                      s.len >= n.text.length &&
                      (f === "bold" ? s.bold : s.italic),
                  );
                return (
                  <button
                    key={f}
                    data-testid={`text-${f}`}
                    title={f === "bold" ? "Bold all (⌘B on a selection while editing)" : "Italic all (⌘I on a selection while editing)"}
                    onClick={() => engine.set_span_style(n.id, 0, n.text.length, f, !whole)}
                    className={`flex size-7 items-center justify-center rounded-md text-[12px] ${
                      whole
                        ? "bg-sky-50 text-sky-600"
                        : "text-zinc-500 hover:bg-zinc-100 hover:text-zinc-800"
                    }`}
                  >
                    <span className={f === "bold" ? "font-bold" : "italic"}>
                      {f === "bold" ? "B" : "I"}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>
          <div className="mt-2 flex items-center justify-between">
            <div className="flex items-center gap-0.5">
              {(["left", "center", "right"] as const).map((a) => (
                <button
                  key={a}
                  title={`Align ${a}`}
                  data-testid={`text-align-${a}`}
                  onClick={() => engine.set_text_align(n.id, a)}
                  className={`flex size-7 items-center justify-center rounded-md ${
                    n.textAlign === a
                      ? "bg-sky-50 text-sky-600"
                      : "text-zinc-500 hover:bg-zinc-100 hover:text-zinc-800"
                  }`}
                >
                  <Icon name={a === "center" ? "align-hcenter" : `align-${a}`} size={14} />
                </button>
              ))}
            </div>
            <div className="flex items-center gap-0.5">
              {(["top", "middle", "bottom"] as const).map((v) => (
                <button
                  key={v}
                  title={`Align ${v}`}
                  data-testid={`text-valign-${v}`}
                  onClick={() => engine.set_text_valign(n.id, v)}
                  className={`flex size-7 items-center justify-center rounded-md ${
                    n.textValign === v
                      ? "bg-sky-50 text-sky-600"
                      : "text-zinc-500 hover:bg-zinc-100 hover:text-zinc-800"
                  }`}
                >
                  <Icon name={v === "middle" ? "align-vcenter" : `align-${v}`} size={14} />
                </button>
              ))}
            </div>
          </div>
        </Section>
      )}

      <ExportSection engine={engine} node={n} onNotice={onNotice} />
    </aside>
  );
}
