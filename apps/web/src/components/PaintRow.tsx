import { useRef, useState } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import type { GradientStop, Paint } from "../types";
import { ColorPicker } from "./ColorPicker";
import { Icon } from "./Icon";
import { each } from "./panel";

/** One fill or stroke, the same on every layer in `ids`. */
export function PaintRow({
  engine,
  ids,
  kind,
  index,
  paint,
}: {
  engine: Engine;
  ids: number[];
  kind: "fills" | "strokes";
  index: number;
  paint: Paint;
}) {
  const update = (color: string, opacity: number) =>
    each(engine, ids, (id) => engine.update_paint(id, kind, index, color, opacity));
  const [pickerOpen, setPickerOpen] = useState(false);
  const swatchRef = useRef<HTMLButtonElement>(null);
  const isGradient =
    (paint.kind === "linear" || paint.kind === "radial") && paint.stops.length >= 2;
  const setGradient = (gkind: string, angle: number, stops: GradientStop[]) =>
    each(engine, ids, (id) =>
      engine.set_paint_gradient(id, index, gkind, angle, JSON.stringify(stops)),
    );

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
            onLive={(c, o) => ids.forEach((id) => engine.update_paint_live(id, kind, index, c, o))}
            onGestureEnd={() => engine.commit_edit()}
            onSet={update}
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
              isGradient
                ? "bg-sky-50 text-sky-600"
                : "text-zinc-400 hover:bg-zinc-100 hover:text-zinc-700"
            }`}
          >
            {paint.kind === "radial" ? "◉" : "◧"}
          </button>
        )}
        <button
          title="Remove"
          onClick={() => each(engine, ids, (id) => engine.remove_paint(id, kind, index))}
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
                if (!Number.isNaN(v) && v !== Math.round(paint.angle))
                  setGradient(paint.kind, v, paint.stops);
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
