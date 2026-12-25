import { useRef, useState } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import type { GradientStop, Paint } from "../types";
import { ColorPicker } from "./ColorPicker";
import { Icon } from "./Icon";
import { each, RemoveButton, WELL } from "./panel";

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
      <div className="grid grid-cols-[152px_48px_16px] items-center gap-x-2">
        <div className={`${WELL} flex items-center gap-2 pr-1 pl-1.25`}>
          <button
            ref={swatchRef}
            data-testid={`swatch-${kind}-${index}`}
            title="Edit color"
            onClick={() => setPickerOpen((o) => !o)}
            className="size-4 shrink-0 cursor-pointer rounded-[3px] bg-white"
          >
            <span
              className="block size-full rounded-[3px] shadow-[inset_0_0_0_1px_rgb(128_128_128/0.4)]"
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
            className="w-full min-w-0 bg-transparent outline-none"
          />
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
              className={`flex size-5 shrink-0 items-center justify-center rounded-[4px] ${
                isGradient ? "text-accent" : "text-mid hover:text-ink"
              }`}
            >
              <Icon name={isGradient ? paint.kind : "solid"} size={14} />
            </button>
          )}
        </div>
        <div className={`${WELL} flex items-center px-1.5`}>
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
            className="w-full min-w-0 bg-transparent outline-none"
          />
          <span className="text-mid">%</span>
        </div>
        <RemoveButton
          title="Remove"
          onClick={() => each(engine, ids, (id) => engine.remove_paint(id, kind, index))}
        />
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
      </div>
      {isGradient && kind === "fills" && (
        <div className="grid grid-cols-[72px_72px_72px] items-center gap-x-2">
          {paint.stops.slice(0, 2).map((s, si) => (
            <div key={si} className={`${WELL} flex items-center px-2`}>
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
                className="w-full min-w-0 bg-transparent outline-none"
              />
            </div>
          ))}
          <div className={`${WELL} flex items-center px-2`}>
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
              className="w-full min-w-0 bg-transparent outline-none"
            />
            <span className="text-mid">°</span>
          </div>
        </div>
      )}
    </>
  );
}
