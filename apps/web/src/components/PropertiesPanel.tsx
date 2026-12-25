import { useMemo, useState } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import { findNode, type FrameSize, type NodeKind, type Scene, type SceneNode } from "../types";
import { exportNodes, exportPdf } from "../lib/exporter";
import { charStyles, weightIn } from "../lib/spans";
import { EffectsSection } from "./EffectsSection";
import { Icon } from "./Icon";
import { NumberField } from "./NumberField";
import { PaintRow } from "./PaintRow";
import {
  Buttons,
  each,
  PanelHead,
  RemoveButton,
  Row,
  Section,
  shared,
  StyleSelect,
  ToggleButton,
  WELL,
} from "./panel";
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
        <Row key={i}>
          <StyleSelect
            title="Scale"
            value={String(p.scale)}
            options={Object.fromEntries(SCALES.map((s) => [s, `${s}×`]))}
            onChange={(s) => engine.set_export_preset(node.id, i, parseFloat(s), p.format)}
          />
          <StyleSelect
            title="Format"
            value={p.format}
            options={{ png: "PNG", jpg: "JPG", svg: "SVG", pdf: "PDF" }}
            onChange={(format) => engine.set_export_preset(node.id, i, p.scale, format)}
          />
          <RemoveButton
            title="Remove preset"
            onClick={() => engine.remove_export_preset(node.id, i)}
          />
        </Row>
      ))}
      {(!node || node.exportPresets.length > 0) && (
        <button
          onClick={run}
          disabled={busy}
          className="h-7 truncate rounded-[5px] border border-line px-2 font-medium hover:bg-well disabled:opacity-60"
        >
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
  const buttons = (from: number) => (
    <Buttons>
      {ALIGNS.slice(from, from + 3).map(([icon, mode, title]) => (
        <ToggleButton key={mode} title={title} onClick={() => engine.align_selection(mode)}>
          <Icon name={icon} size={14} />
        </ToggleButton>
      ))}
    </Buttons>
  );
  return (
    <>
      <Row label="Align">
        {buttons(0)}
        {buttons(3)}
      </Row>
      {count >= 3 && (
        <Row label="Distribute">
          <Buttons>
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
          </Buttons>
        </Row>
      )}
    </>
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
  const groups = [...new Set(sizes.map((f) => f.group))].map((group) => (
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
            className="-mx-2 flex h-6.5 items-center justify-between rounded-[5px] px-2 hover:bg-well"
          >
            {f.name}
            <span className="text-mid">
              {f.w} × {f.h}
            </span>
          </button>
        ))}
    </Section>
  ));
  return (
    <>
      <PanelHead icon="frame" name="New frame" kind="Pick a size" />
      {groups}
    </>
  );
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
  ["Top left", "radiusTopLeft", 0],
  ["Top right", "radiusTopRight", 1],
  ["Bottom left", "radiusBottomLeft", 3],
  ["Bottom right", "radiusBottomRight", 2],
] as const;

const KINDS: Record<NodeKind, string> = {
  frame: "Frame",
  rect: "Rectangle",
  ellipse: "Ellipse",
  text: "Text",
  image: "Image",
  path: "Path",
  group: "Group",
  bool: "Shapes",
  component: "Component",
  instance: "Instance",
};

interface Props {
  engine: Engine;
  scene: Scene;
  docName: string;
  viewport: () => { w: number; h: number };
  onNotice: (message: string | null) => void;
}

export function PropertiesPanel({ engine, scene, docName, viewport, onNotice }: Props) {
  const nodes = scene.selection
    .map((id) => findNode(scene.nodes, id))
    .filter((n): n is SceneNode => n !== null);

  return (
    <aside
      data-testid="properties"
      className="w-65 shrink-0 overflow-y-auto border-l border-line bg-panel pb-6 [scrollbar-width:none]"
    >
      {scene.tool === "frame" ? (
        <FrameSizes engine={engine} viewport={viewport} />
      ) : nodes.length === 0 ? (
        <FileProperties engine={engine} scene={scene} name={docName} onNotice={onNotice} />
      ) : (
        <Properties engine={engine} scene={scene} nodes={nodes} onNotice={onNotice} />
      )}
    </aside>
  );
}

/** What the whole file uses, while no layer is selected. */
function FileProperties({
  engine,
  scene,
  name,
  onNotice,
}: {
  engine: Engine;
  scene: Scene;
  name: string;
  onNotice: (message: string | null) => void;
}) {
  const { nodes } = scene;
  const colors = useMemo(() => JSON.parse(engine.document_colors()) as string[], [engine, nodes]);
  const fonts = useMemo(() => fontsIn(nodes), [nodes]);
  const frames = [...engine.artboards()];
  return (
    <>
      <PanelHead icon="folder" name={name || "Untitled"} kind="File" />
      {nodes.length === 0 && (
        <Section title="Start here">
          <p className="leading-5 text-mid">
            Pick a tool above, or drop a picture, PDF or SVG on the canvas.
          </p>
        </Section>
      )}
      {colors.length > 0 && (
        <Section title="Colors in this file">
          <div className="grid grid-cols-7 gap-2 py-0.5">
            {colors.map((c) => (
              <button
                key={c}
                title={`Copy ${c.toUpperCase()}`}
                onClick={() =>
                  navigator.clipboard.writeText(c.toUpperCase()).then(
                    () => onNotice(`Copied ${c.toUpperCase()}`),
                    () => onNotice("The browser didn't allow copying."),
                  )
                }
                className="size-6.5 rounded-[5px] shadow-[inset_0_0_0_1px_rgb(128_128_128/0.35)]"
                style={{ background: c }}
              />
            ))}
          </div>
        </Section>
      )}
      {fonts.length > 0 && (
        <Section title="Fonts in this file">
          {fonts.map(([family, weights]) => (
            <div key={family} className="flex h-6 items-center justify-between gap-2">
              <span className="truncate">{family}</span>
              <span className="shrink-0 text-mid">
                {weights === 1 ? "1 weight" : `${weights} weights`}
              </span>
            </div>
          ))}
        </Section>
      )}
      {frames.length > 0 && (
        <Section title="Export">
          <button
            onClick={async () => onNotice(await exportPdf(engine, frames, name || "Untitled"))}
            className="h-7 rounded-[5px] border border-line px-2 font-medium hover:bg-well"
          >
            {frames.length === 1 ? "Export the frame to PDF" : `Export ${frames.length} frames to PDF`}
          </button>
        </Section>
      )}
    </>
  );
}

/** Each font family with the number of weights it is used in. */
function fontsIn(nodes: SceneNode[]): [string, number][] {
  const used = new Map<string, Set<number>>();
  const add = (family: string, weight: number) =>
    used.set(family, (used.get(family) ?? new Set()).add(weight));
  const walk = (list: SceneNode[]) => {
    for (const n of list) {
      if (n.kind === "text")
        for (const c of charStyles(n)) add(c?.family || n.fontFamily, weightIn(c, n));
      walk(n.children);
    }
  };
  walk(nodes);
  return [...used].map(([family, weights]): [string, number] => [family, weights.size]).sort();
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
  const kind = shared(nodes, (n) => n.kind);

  return (
    <>
      <PanelHead
        icon={kind ?? "layers"}
        name={nodes.length === 1 ? nodes[0].name : `${nodes.length} layers`}
        kind={kind ? KINDS[kind] : "Mixed"}
      />
      <div className="flex flex-col gap-1.5 px-3.5 pb-3">
        {engine.can_align() && <Arrange engine={engine} count={nodes.length} />}
        {all("frame") && <FrameSizeSelect engine={engine} nodes={nodes} />}
        <Row label="Position">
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
        </Row>
        <Row label="Size">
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
        </Row>
        {none("group", "bool", "path") && (
          <Row>
            <NumberField
              word="Rotation"
              title="Rotation"
              suffix="°"
              values={nodes.map((n) => n.rotation)}
              field="rotation"
              {...common}
            />
          </Row>
        )}
        {hasCorners && (
          <Row label={split ? "Corners" : undefined}>
            {split ? (
              <span className="text-mid">Each</span>
            ) : (
              <NumberField
                word="Corners"
                title="Corner radius"
                values={nodes.map((n) => n.cornerRadius)}
                min={0}
                field="cornerRadius"
                {...common}
              />
            )}
            <div className="flex h-6.5 w-7 items-center">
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
                <Icon name="corners" size={14} />
              </ToggleButton>
            </div>
          </Row>
        )}
        {split &&
          CORNERS.map(([word, field, i]) => (
            <Row key={field}>
              <NumberField
                word={word}
                title={`${word} radius`}
                values={nodes.map((n) => n.cornerRadii?.[i] ?? n.cornerRadius)}
                min={0}
                field={field}
                {...common}
              />
            </Row>
          ))}
      </div>

      {all("text") && <TextSection engine={engine} nodes={nodes} />}
      {none("group") && <Paints engine={engine} nodes={nodes} kind="fills" />}
      <Section title="Layer">
        <Row>
          <NumberField
            word="Opacity"
            title="Opacity"
            suffix="%"
            values={nodes.map((n) => n.opacity * 100)}
            scale={0.01}
            min={0}
            max={100}
            field="opacity"
            {...common}
          />
        </Row>
        <Row label="Blending">
          <StyleSelect
            wide
            testId="blend-mode"
            title="Blend mode"
            value={shared(nodes, (n) => n.blendMode)}
            options={Object.fromEntries(
              BLEND_MODES.map((m) => [m, m.charAt(0).toUpperCase() + m.slice(1).replace("-", " ")]),
            )}
            onChange={(mode) => each(engine, ids, (id) => engine.set_blend_mode(id, mode))}
          />
        </Row>
        <Row>
          <NumberField
            word="Blur"
            title="Blur the layer itself"
            values={nodes.map((n) => n.blur ?? 0)}
            min={0}
            field="blur"
            {...common}
          />
        </Row>
      </Section>
      {none("group") && <Paints engine={engine} nodes={nodes} kind="strokes" />}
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
    <Row label="Preset">
      <StyleSelect
        wide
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
    </Row>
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
        <p className="leading-5 text-mid">
          The layers differ. Click + to give them all the first one's.
        </p>
      )}
      {paints?.map((p, i) => (
        <PaintRow key={i} engine={engine} ids={ids} kind={kind} index={i} paint={p} />
      ))}
      {kind === "strokes" && paints && paints.length > 0 && (
        <>
          <Row>
            <NumberField
              word="Thickness"
              title="Stroke width"
              values={nodes.map((n) => n.strokeWeight)}
              min={0}
              field="strokeWeight"
              engine={engine}
              ids={ids}
            />
          </Row>
          {nodes.every((n) => n.kind !== "text") && (
            <>
              <Row label="Dashes">
                <input
                  key={`${n.id}:${n.dashes.join(" ")}`}
                  data-testid="stroke-dashes"
                  title="Dash and gap lengths, such as 4 2"
                  placeholder="None"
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
                  className={`${WELL} col-span-2 w-full px-2 placeholder:text-mid`}
                />
              </Row>
              <Row label="Ends">
                <StyleSelect
                  wide
                  title="Stroke ends"
                  value={shared(nodes, (n) => n.strokeCap)}
                  options={{ butt: "Flat", round: "Round", square: "Square" }}
                  onChange={(v) => style("cap", v)}
                />
              </Row>
              <Row label="Corners">
                <StyleSelect
                  wide
                  title="Stroke corners"
                  value={shared(nodes, (n) => n.strokeJoin)}
                  options={{ miter: "Sharp", round: "Round", bevel: "Cut off" }}
                  onChange={(v) => style("join", v)}
                />
              </Row>
            </>
          )}
        </>
      )}
    </Section>
  );
}
