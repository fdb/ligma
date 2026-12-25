import { useEffect, useRef, useState } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import { evaluateExpression } from "../lib/expression";
import { each, MIXED, WELL } from "./panel";

interface Props {
  /** What it is in words, before the value. It takes a place of its own in a
   * `Row`. */
  word?: string;
  /** What it is in a letter, inside the well. */
  label?: string;
  /** The full name, which the label may shorten. */
  title?: string;
  suffix?: string;
  /** One display-space value per layer; the engine stores value * scale. */
  values: number[];
  scale?: number;
  min?: number;
  max?: number;
  engine: Engine;
  ids: number[];
  field: string;
  /** For a well with little room. */
  tight?: boolean;
}

const fmt = (v: number) => String(Math.round(v * 100) / 100);

/**
 * A Figma-style number control: type plain numbers or expressions (12*2,
 * (4+5)*3, 50%), nudge with arrow keys, or scrub by dragging the label —
 * pointer-captured, 1/px (shift = 10/px, alt = 0.1/px). A whole scrub
 * coalesces into a single undo step via the engine's edit transaction.
 */
export function NumberField({
  word,
  label,
  title,
  suffix,
  values,
  scale = 1,
  min = -Infinity,
  max = Infinity,
  engine,
  ids,
  field,
  tight = false,
}: Props) {
  const display = values.every((v) => fmt(v) === fmt(values[0])) ? fmt(values[0]) : MIXED;
  const [draft, setDraft] = useState(display);
  /** Someone is typing: a value that changes meanwhile, by a late frame or
   * another person's edit, must not replace what they typed. */
  const typing = useRef(false);
  useEffect(() => {
    if (!typing.current) setDraft(display);
  }, [display]);
  const inputRef = useRef<HTMLInputElement>(null);
  const scrub = useRef<{ downX: number; lastX: number; acc: number; started: boolean } | null>(
    null,
  );
  /** The values when a scrub began. */
  const from = useRef(values);

  const clamp = (v: number) => Math.min(max, Math.max(min, v));
  const set = (v: number) =>
    each(engine, ids, (id) => engine.set_field(id, field, clamp(v) * scale));
  const stepFor = (e: { shiftKey: boolean; altKey: boolean }) =>
    e.shiftKey ? 10 : e.altKey ? 0.1 : 1;

  const commitTyped = (raw: string) => {
    typing.current = false;
    const v = evaluateExpression(raw);
    if (v === null || fmt(clamp(v)) === display) {
      setDraft(display);
      return;
    }
    set(v);
  };

  const nudge = (e: React.KeyboardEvent, dir: 1 | -1) => {
    typing.current = false;
    const by = dir * stepFor(e);
    const typed = evaluateExpression(draft);
    if (typed !== null) set(typed + by);
    // Layers that differ keep their differences.
    else
      each(engine, ids, (id) =>
        engine.set_field(id, field, clamp(values[ids.indexOf(id)] + by) * scale),
      );
  };

  /** The word or the letter: dragging it changes the value. */
  const handle: React.ComponentProps<"span"> & { "data-scrub": string } = {
    "data-scrub": field,
    title,
    className: `cursor-ew-resize truncate text-mid select-none ${word ? "" : "w-4 shrink-0"}`,
    // Block label activation: a click on the label would focus the
    // input even after a scrub, stealing subsequent keyboard input.
    onClick: (e) => e.preventDefault(),
    onPointerDown: (e) => {
      e.preventDefault();
      e.currentTarget.setPointerCapture(e.pointerId);
      scrub.current = { downX: e.clientX, lastX: e.clientX, acc: 0, started: false };
    },
    onPointerMove: (e) => {
      const s = scrub.current;
      if (!s) return;
      if (!s.started) {
        if (Math.abs(e.clientX - s.downX) < 3) return;
        s.started = true;
        from.current = values;
        engine.begin_edit();
        document.body.style.cursor = "ew-resize";
      }
      const dx = e.clientX - s.lastX;
      s.lastX = e.clientX;
      // Layers that differ keep their differences. Stopping at the last
      // bound makes reversing direction take effect immediately.
      const [low, high] = [Math.min(...from.current), Math.max(...from.current)];
      s.acc = Math.min(max - low, Math.max(min - high, s.acc + dx * stepFor(e)));
      ids.forEach((id, i) =>
        engine.set_field_live(id, field, clamp(from.current[i] + s.acc) * scale),
      );
    },
    onPointerUp: () => {
      const s = scrub.current;
      scrub.current = null;
      if (s?.started) {
        engine.commit_edit();
        document.body.style.cursor = "";
      } else {
        inputRef.current?.focus();
      }
    },
    onPointerCancel: () => {
      if (scrub.current?.started) {
        engine.commit_edit();
        document.body.style.cursor = "";
      }
      scrub.current = null;
    },
  };

  return (
    <label className="contents">
      {word && <span {...handle}>{word}</span>}
      <span className={`${WELL} flex items-center ${tight ? "px-1.5" : "px-2"}`}>
        {label && <span {...handle}>{label}</span>}
        <input
          ref={inputRef}
          aria-label={title}
          value={draft}
          onChange={(e) => {
            typing.current = true;
            setDraft(e.target.value);
          }}
          onFocus={(e) => e.currentTarget.select()}
          onBlur={(e) => typing.current && commitTyped(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            if (e.key === "Escape") {
              typing.current = false;
              setDraft(display);
              e.currentTarget.blur();
            }
            if (e.key === "ArrowUp" || e.key === "ArrowDown") {
              e.preventDefault();
              nudge(e, e.key === "ArrowUp" ? 1 : -1);
            }
            e.stopPropagation();
          }}
          className="w-full min-w-0 bg-transparent outline-none"
        />
        {suffix && <span className="text-mid">{suffix}</span>}
      </span>
    </label>
  );
}
