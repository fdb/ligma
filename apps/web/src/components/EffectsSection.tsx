import { useRef, useState } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import type { SceneNode, Shadow } from "../types";
import { ColorPicker } from "./ColorPicker";
import { Icon } from "./Icon";
import { NumberField } from "./NumberField";
import { each, Section, shared, StyleSelect } from "./panel";

/** Shadows and blur. */
export function EffectsSection({ engine, nodes }: { engine: Engine; nodes: SceneNode[] }) {
  const ids = nodes.map((n) => n.id);
  const shadows = shared(nodes, (n) => n.shadows ?? []);
  return (
    <Section title="Shadow" onAdd={() => each(engine, ids, (id) => engine.add_shadow(id, false))}>
      {shadows === null && (
        <p className="mb-2 text-[11px] text-zinc-400">
          The layers have different shadows. Click + to add one to each.
        </p>
      )}
      {shadows?.map((s, i) => (
        <ShadowRow key={i} engine={engine} ids={ids} index={i} shadow={s} />
      ))}
      <div className="flex items-center gap-2">
        <span className="flex-1 text-[12px] text-zinc-500">Layer blur</span>
        <NumberField
          label="B"
          title="Blur the layer itself"
          values={nodes.map((n) => n.blur ?? 0)}
          min={0}
          field="blur"
          engine={engine}
          ids={ids}
        />
      </div>
    </Section>
  );
}

function ShadowRow({
  engine,
  ids,
  index,
  shadow,
}: {
  engine: Engine;
  ids: number[];
  index: number;
  shadow: Shadow;
}) {
  const [open, setOpen] = useState(false);
  const swatch = useRef<HTMLButtonElement>(null);
  const set = (change: Partial<Shadow>) =>
    each(engine, ids, (id) =>
      engine.set_shadow(id, index, JSON.stringify({ ...shadow, ...change })),
    );
  const field = (label: string, title: string, part: keyof Shadow, more = {}) => (
    <NumberField
      label={label}
      title={title}
      values={ids.map(() => shadow[part] as number)}
      field={`shadow.${index}.${part}`}
      engine={engine}
      ids={ids}
      {...more}
    />
  );
  return (
    <div className="mb-3 flex flex-col gap-1.5" data-testid={`shadow-${index}`}>
      <div className="flex items-center gap-1.5">
        <button
          ref={swatch}
          title="Edit shadow color"
          onClick={() => setOpen((o) => !o)}
          className="size-7 shrink-0 rounded-md border border-zinc-200 bg-white p-0.5"
        >
          <span className="block size-full rounded-[4px]" style={{ background: shadow.color }} />
        </button>
        {open && (
          <ColorPicker
            color={shadow.color}
            opacity={shadow.opacity}
            documentColors={JSON.parse(engine.document_colors())}
            anchor={swatch.current!.getBoundingClientRect()}
            onGestureStart={() => engine.begin_edit()}
            onLive={(color, opacity) =>
              ids.forEach((id) =>
                engine.set_shadow_live(id, index, JSON.stringify({ ...shadow, color, opacity })),
              )
            }
            onGestureEnd={() => engine.commit_edit()}
            onSet={(color, opacity) => set({ color, opacity })}
            onClose={() => setOpen(false)}
          />
        )}
        <StyleSelect
          title="Kind of shadow"
          value={shadow.inner ? "inner" : "drop"}
          options={{ drop: "Drop shadow", inner: "Inner shadow" }}
          onChange={(kind) => set({ inner: kind === "inner" })}
        />
        <button
          title="Remove shadow"
          onClick={() => each(engine, ids, (id) => engine.remove_shadow(id, index))}
          className="flex size-5 shrink-0 items-center justify-center rounded text-zinc-400 hover:bg-zinc-100 hover:text-zinc-700"
        >
          <Icon name="minus" size={12} />
        </button>
      </div>
      <div className="flex gap-1.5">
        {field("X", "Shadow offset to the right", "x")}
        {field("Y", "Shadow offset down", "y")}
      </div>
      <div className="flex gap-1.5">
        {field("B", "Shadow blur", "blur", { min: 0 })}
        {field("S", "Shadow spread", "spread")}
      </div>
      <div className="flex gap-1.5">
        <NumberField
          label="O"
          title="Shadow opacity"
          suffix="%"
          values={ids.map(() => shadow.opacity * 100)}
          scale={0.01}
          min={0}
          max={100}
          field={`shadow.${index}.opacity`}
          engine={engine}
          ids={ids}
        />
        <span className="flex-1" />
      </div>
    </div>
  );
}
