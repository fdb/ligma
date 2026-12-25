import { useRef, useState } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import type { SceneNode, Shadow } from "../types";
import { ColorPicker } from "./ColorPicker";
import { NumberField } from "./NumberField";
import { each, RemoveButton, Row, Section, shared, StyleSelect } from "./panel";

/** Shadows. */
export function EffectsSection({ engine, nodes }: { engine: Engine; nodes: SceneNode[] }) {
  const ids = nodes.map((n) => n.id);
  const shadows = shared(nodes, (n) => n.shadows ?? []);
  return (
    <Section title="Shadow" onAdd={() => each(engine, ids, (id) => engine.add_shadow(id, false))}>
      {shadows === null && (
        <p className="leading-5 text-mid">
          The layers have different shadows. Click + to add one to each.
        </p>
      )}
      {shadows?.map((s, i) => (
        <ShadowRow key={i} engine={engine} ids={ids} index={i} shadow={s} />
      ))}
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
  const field = (name: { word?: string; label?: string }, title: string, part: keyof Shadow, more = {}) => (
    <NumberField
      {...name}
      title={title}
      values={ids.map(() => shadow[part] as number)}
      field={`shadow.${index}.${part}`}
      engine={engine}
      ids={ids}
      {...more}
    />
  );
  return (
    <div className="flex flex-col gap-1.5" data-testid={`shadow-${index}`}>
      <div className="grid grid-cols-[152px_48px_16px] items-center gap-x-2">
        <div className="relative">
          <StyleSelect
            className="pl-7.5"
            title="Kind of shadow"
            value={shadow.inner ? "inner" : "drop"}
            options={{ drop: "Drop shadow", inner: "Inner shadow" }}
            onChange={(kind) => set({ inner: kind === "inner" })}
          />
          <button
            ref={swatch}
            title="Edit shadow color"
            onClick={() => setOpen((o) => !o)}
            className="absolute top-1.25 left-1.25 size-4 rounded-[3px] shadow-[inset_0_0_0_1px_rgb(128_128_128/0.4)]"
            style={{ background: shadow.color }}
          />
        </div>
        <NumberField
          title="Shadow opacity"
          suffix="%"
          tight
          values={ids.map(() => shadow.opacity * 100)}
          scale={0.01}
          min={0}
          max={100}
          field={`shadow.${index}.opacity`}
          engine={engine}
          ids={ids}
        />
        <RemoveButton
          title="Remove shadow"
          onClick={() => each(engine, ids, (id) => engine.remove_shadow(id, index))}
        />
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
      </div>
      <Row label="Offset">
        {field({ label: "X" }, "Shadow offset to the right", "x")}
        {field({ label: "Y" }, "Shadow offset down", "y")}
      </Row>
      <Row>{field({ word: "Blur" }, "Shadow blur", "blur", { min: 0 })}</Row>
      <Row>{field({ word: "Spread" }, "Shadow spread", "spread")}</Row>
    </div>
  );
}
