import { useState } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import { findNode, type FrameSize, type NodeKind, type Scene, type SceneNode } from "../types";
import { exportNodes } from "../lib/exporter";
import { EffectsSection } from "./EffectsSection";
import { Icon } from "./Icon";
import { NumberField } from "./NumberField";
import { PaintRow } from "./PaintRow";
import { each, Section, SelectCaret, shared, StyleSelect, ToggleButton } from "./panel";
import { TextSection } from "./TextSection";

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

function ExportSection({
  engine,
  nodes,
  onNotice,
}: {
  engine: Engine;
  nodes: SceneNode[];
  onNotice: (message: string | null) => void;
}) {
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    onNotice(await exportNodes(engine, nodes));
    setBusy(false);
  };
  // The settings of several layers can differ, so they are only used.
  const node = nodes.length === 1 ? nodes[0] : null;
  const what = node?.name ?? `${nodes.length} layers`;
  const add = () => each(engine, nodes.map((n) => n.id), (id) => engine.add_export_preset(id));
  return (
    <Section title="Export" onAdd={add}>
      {node?.exportPresets.map((p, i) => (
        <div key={i} className="mb-1.5 flex items-center gap-1.5">
          <div className="relative flex-1">
            <select
              title="Scale"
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
              title="Format"
              value={p.format}
              onChange={(e) => engine.set_export_preset(node.id, i, p.scale, e.target.value)}
              className="h-7 w-full appearance-none rounded-md bg-zinc-100 px-2 text-[11.5px] text-zinc-800 uppercase outline-none focus:ring-1 focus:ring-sky-400"
            >
              <option value="png">PNG</option>
              <option value="jpg">JPG</option>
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
      {(!node || node.exportPresets.length > 0) && (
        <button
          onClick={run}
          disabled={busy}
          className="mt-1 flex h-7 w-full items-center justify-center gap-1.5 rounded-md border border-zinc-200 text-[12px] font-medium text-zinc-700 transition-colors hover:border-sky-300 hover:text-sky-700 disabled:opacity-60"
        >
          <Icon name="download" size={12} />
          {busy ? "Exporting…" : `Export ${what}`}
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

function Arrange({ engine, count }: { engine: Engine; count: number }) {
  return (
    <Section title="Arrange">
      <div className="flex items-center justify-between">
        {ALIGNS.map(([icon, mode, title]) => (
          <ToggleButton key={mode} title={title} onClick={() => engine.align_selection(mode)}>
            <Icon name={icon} size={14} />
          </ToggleButton>
        ))}
      </div>
      {count >= 3 && (
        <div className="mt-1 flex items-center gap-1">
          <ToggleButton
            title="Distribute horizontally"
            onClick={() => engine.distribute_selection("h")}
          >
            <Icon name="dist-h" size={14} />
          </ToggleButton>
          <ToggleButton
            title="Distribute vertically"
            onClick={() => engine.distribute_selection("v")}
          >
            <Icon name="dist-v" size={14} />
          </ToggleButton>
        </div>
      )}
    </Section>
  );
}

const frameSizes = (engine: Engine): FrameSize[] => JSON.parse(engine.frame_sizes());

/** Frames to start from, while the frame tool is chosen. */
function FrameSizes({
  engine,
  viewport,
}: {
  engine: Engine;
  viewport: () => { w: number; h: number };
}) {
  const sizes = frameSizes(engine);
  return [...new Set(sizes.map((f) => f.group))].map((group) => (
    <Section key={group} title={group}>
      {sizes
        .filter((f) => f.group === group)
        .map((f) => (
          <button
            key={f.name}
            onClick={() => {
              const { w, h } = viewport();
              engine.add_frame(f.name, f.w, f.h, w, h);
            }}
            className="-mx-1.5 flex h-7 w-[calc(100%+12px)] items-center justify-between rounded-md px-1.5 text-[12px] text-zinc-700 hover:bg-zinc-100"
          >
            {f.name}
            <span className="text-[11px] text-zinc-400">
              {f.w} × {f.h}
            </span>
          </button>
        ))}
    </Section>
  ));
}

/** The layer that directly holds another one. */
function parentOf(nodes: SceneNode[], id: number): SceneNode | null {
  for (const p of nodes) {
    if (p.children.some((c) => c.id === id)) return p;
    const found = parentOf(p.children, id);
    if (found) return found;
  }
  return null;
}

const CORNERS = [
  ["⌜", "Top left radius", "radiusTopLeft", 0],
  ["⌝", "Top right radius", "radiusTopRight", 1],
  ["⌞", "Bottom left radius", "radiusBottomLeft", 3],
  ["⌟", "Bottom right radius", "radiusBottomRight", 2],
] as const;

interface Props {
  engine: Engine;
  scene: Scene;
  viewport: () => { w: number; h: number };
  onNotice: (message: string | null) => void;
}

export function PropertiesPanel({ engine, scene, viewport, onNotice }: Props) {
  const nodes = scene.selection
    .map((id) => findNode(scene.nodes, id))
    .filter((n): n is SceneNode => n !== null);

  return (
    <aside
      data-testid="properties"
      className="w-60 shrink-0 overflow-y-auto border-l border-zinc-200 bg-white pb-16"
    >
      {scene.tool === "frame" ? (
        <FrameSizes engine={engine} viewport={viewport} />
      ) : nodes.length === 0 ? (
        <Section title="Design">
          <p className="text-[12px] leading-5 text-zinc-400">
            Select a layer to see its properties.
          </p>
        </Section>
      ) : (
        <Properties engine={engine} scene={scene} nodes={nodes} onNotice={onNotice} />
      )}
    </aside>
  );
}

function Properties({
  engine,
  scene,
  nodes,
  onNotice,
}: {
  engine: Engine;
  scene: Scene;
  nodes: SceneNode[];
  onNotice: (message: string | null) => void;
}) {
  const [splitCorners, setSplitCorners] = useState(false);
  const ids = nodes.map((n) => n.id);
  const common = { engine, ids };
  const all = (...kinds: NodeKind[]) => nodes.every((n) => kinds.includes(n.kind));
  const none = (...kinds: NodeKind[]) => !nodes.some((n) => kinds.includes(n.kind));
  // X and Y count from the frame or group that a layer lies in.
  const origins = nodes.map((n) => parentOf(scene.nodes, n.id));

  const hasCorners = all("rect", "frame", "component", "image");
  const ownCorners = nodes.some((n) => n.cornerRadii);
  const split = hasCorners && (ownCorners || splitCorners);

  return (
    <>
      {engine.can_align() && <Arrange engine={engine} count={nodes.length} />}
      <Section title={nodes.length === 1 ? nodes[0].name : `${nodes.length} layers`}>
        <div className="grid grid-cols-2 gap-2">
          <NumberField
            label="X"
            title="X position"
            values={nodes.map((n, i) => n.x - (origins[i]?.x ?? 0))}
            field="x"
            {...common}
          />
          <NumberField
            label="Y"
            title="Y position"
            values={nodes.map((n, i) => n.y - (origins[i]?.y ?? 0))}
            field="y"
            {...common}
          />
          <NumberField
            label="W"
            title="Width"
            values={nodes.map((n) => n.w)}
            field="w"
            min={1}
            {...common}
          />
          <NumberField
            label="H"
            title="Height"
            values={nodes.map((n) => n.h)}
            field="h"
            min={1}
            {...common}
          />
          {none("group", "bool", "path") && (
            <NumberField
              label="∠"
              title="Rotation"
              suffix="°"
              values={nodes.map((n) => n.rotation)}
              field="rotation"
              {...common}
            />
          )}
        </div>
        {all("frame") && <FrameSizeSelect engine={engine} nodes={nodes} />}
      </Section>

      <Section title="Appearance">
        <div className="flex items-center gap-2">
          <NumberField
            label="O"
            title="Opacity"
            suffix="%"
            values={nodes.map((n) => n.opacity * 100)}
            scale={0.01}
            min={0}
            max={100}
            field="opacity"
            {...common}
          />
          {hasCorners && !split && (
            <NumberField
              label="R"
              title="Corner radius"
              values={nodes.map((n) => n.cornerRadius)}
              min={0}
              field="cornerRadius"
              {...common}
            />
          )}
          {(!hasCorners || split) && <span className="flex-1" />}
          {hasCorners && (
            <ToggleButton
              title="A radius for each corner"
              on={split}
              onClick={() => {
                setSplitCorners(!split);
                if (ownCorners) {
                  // Back to one radius: the first corner's.
                  const first = new Map(
                    nodes.map((n) => [n.id, n.cornerRadii?.[0] ?? n.cornerRadius]),
                  );
                  each(engine, ids, (id) => engine.set_field(id, "cornerRadius", first.get(id)!));
                }
              }}
            >
              <Icon name="fit" size={13} />
            </ToggleButton>
          )}
        </div>
        {split && (
          <div className="mt-2 grid grid-cols-2 gap-2">
            {CORNERS.map(([label, title, field, i]) => (
              <NumberField
                key={field}
                label={label}
                title={title}
                values={nodes.map((n) => n.cornerRadii?.[i] ?? n.cornerRadius)}
                min={0}
                field={field}
                {...common}
              />
            ))}
          </div>
        )}
        <div className="mt-2 flex">
          <StyleSelect
            testId="blend-mode"
            title="Blend mode"
            value={shared(nodes, (n) => n.blendMode)}
            options={Object.fromEntries(
              BLEND_MODES.map((m) => [m, m.charAt(0).toUpperCase() + m.slice(1).replace("-", " ")]),
            )}
            onChange={(mode) => each(engine, ids, (id) => engine.set_blend_mode(id, mode))}
          />
        </div>
      </Section>

      {none("group") && (
        <>
          <Paints engine={engine} nodes={nodes} kind="fills" />
          <Paints engine={engine} nodes={nodes} kind="strokes" />
        </>
      )}
      {all("text") && <TextSection engine={engine} nodes={nodes} />}
      <EffectsSection engine={engine} nodes={nodes} />
      <ExportSection engine={engine} nodes={nodes} onNotice={onNotice} />
    </>
  );
}

/** Turns frames into one of the known sizes. */
function FrameSizeSelect({ engine, nodes }: { engine: Engine; nodes: SceneNode[] }) {
  const sizes = frameSizes(engine);
  const now = shared(nodes, (n) => sizes.findIndex((f) => f.w === n.w && f.h === n.h));
  const options = Object.fromEntries(sizes.map((f, i) => [i, `${f.name} (${f.w} × ${f.h})`]));
  return (
    <div className="mt-2 flex">
      <StyleSelect
        title="Frame size"
        value={now === null ? null : String(now)}
        options={now === -1 ? { ...options, "-1": "Custom size" } : options}
        onChange={(picked) => {
          const size = sizes[Number(picked)];
          if (size)
            each(
              engine,
              nodes.map((n) => n.id),
              (id) => engine.set_frame_size(id, size.w, size.h),
            );
        }}
      />
    </div>
  );
}

function Paints({
  engine,
  nodes,
  kind,
}: {
  engine: Engine;
  nodes: SceneNode[];
  kind: "fills" | "strokes";
}) {
  const ids = nodes.map((n) => n.id);
  const paints = shared(nodes, (n) => n[kind]);
  const [n] = nodes;
  const style = (field: string, value: string) =>
    each(engine, ids, (id) => engine.set_stroke_style(id, field, value));
  return (
    <Section
      title={kind === "fills" ? "Fill" : "Stroke"}
      onAdd={() =>
        paints
          ? each(engine, ids, (id) => engine.add_paint(id, kind))
          : engine.share_paints(Uint32Array.from(ids), kind)
      }
    >
      {paints === null && (
        <p className="text-[11px] text-zinc-400">
          The layers differ. Click + to give them all the first one's.
        </p>
      )}
      {paints?.length === 0 && (
        <p className="text-[11px] text-zinc-400">No {kind}. Click + to add one.</p>
      )}
      {paints?.map((p, i) => (
        <PaintRow key={i} engine={engine} ids={ids} kind={kind} index={i} paint={p} />
      ))}
      {kind === "strokes" && paints && paints.length > 0 && (
        <div className="mt-1.5 grid grid-cols-2 gap-2">
          <NumberField
            label="W"
            title="Stroke width"
            values={nodes.map((n) => n.strokeWeight)}
            min={0}
            field="strokeWeight"
            engine={engine}
            ids={ids}
          />
          {nodes.every((n) => n.kind !== "text") && (
            <>
              <input
                key={`${n.id}:${n.dashes.join(" ")}`}
                data-testid="stroke-dashes"
                title="Dash and gap lengths, such as 4 2"
                placeholder="Dashes"
                defaultValue={n.dashes.map((d) => +d.toFixed(2)).join(" ")}
                onFocus={(e) => e.currentTarget.select()}
                onBlur={(e) => {
                  if (e.currentTarget.value !== e.currentTarget.defaultValue)
                    style("dashes", e.currentTarget.value);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") e.currentTarget.blur();
                  e.stopPropagation();
                }}
                className="h-7 w-full min-w-0 rounded-md bg-zinc-100 px-2 font-mono text-[11.5px] text-zinc-800 outline-none placeholder:font-sans placeholder:text-zinc-400 focus:ring-1 focus:ring-sky-400"
              />
              <StyleSelect
                title="Stroke ends"
                value={shared(nodes, (n) => n.strokeCap)}
                options={{ butt: "Flat ends", round: "Round ends", square: "Square ends" }}
                onChange={(v) => style("cap", v)}
              />
              <StyleSelect
                title="Stroke corners"
                value={shared(nodes, (n) => n.strokeJoin)}
                options={{ miter: "Sharp corners", round: "Round corners", bevel: "Cut corners" }}
                onChange={(v) => style("join", v)}
              />
            </>
          )}
        </div>
      )}
    </Section>
  );
}
