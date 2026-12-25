/** What the sections of the properties panel are made of. Every control
 * works on all selected layers at once, and shows where they differ. */
import { Children } from "react";
import type { Engine } from "../engine/pkg/ligma_core";
import type { SceneNode } from "../types";
import { Icon } from "./Icon";

export const MIXED = "Mixed";

/** What a value sits in. */
export const WELL =
  "h-6.5 min-w-0 rounded-[5px] bg-well text-[12px] text-ink outline-none focus:ring-1 focus:ring-accent focus-within:ring-1 focus-within:ring-accent";

/** The value all layers share, or null where they differ. */
export function shared<T>(nodes: SceneNode[], get: (n: SceneNode) => T): T | null {
  const first = get(nodes[0]);
  const key = JSON.stringify(first);
  return nodes.every((n) => JSON.stringify(get(n)) === key) ? first : null;
}

/** Runs an edit on every layer, as one undo step. */
export function each(engine: Engine, ids: number[], edit: (id: number) => void) {
  engine.begin_together();
  try {
    ids.forEach(edit);
  } finally {
    engine.end_together();
  }
}

/** The top of the panel: what the rest of it is about. */
export function PanelHead({ icon, name, kind }: { icon: string; name: string; kind: string }) {
  return (
    <div className="flex h-11 items-center gap-2 px-3.5">
      <span className="text-mid">
        <Icon name={icon} size={14} />
      </span>
      <span className="min-w-0 flex-1 truncate text-[13px] font-semibold">{name}</span>
      <span className="shrink-0 text-mid">{kind}</span>
    </div>
  );
}

/** Only its title and button while there is nothing in it. */
export function Section({
  title,
  onAdd,
  children,
}: {
  title: string;
  onAdd?: () => void;
  children?: React.ReactNode;
}) {
  const filled = Children.toArray(children).length > 0;
  return (
    <div
      data-section={title}
      className={`flex flex-col gap-1.5 border-t border-line px-3.5 pt-1.5 ${filled ? "pb-3" : "pb-1.5"}`}
    >
      <div className="flex h-7 items-center justify-between">
        <span className="font-semibold">{title}</span>
        {onAdd && (
          <button
            title={`Add ${title.toLowerCase()}`}
            onClick={onAdd}
            className="-mr-1.5 flex size-6.5 items-center justify-center rounded-[5px] text-mid hover:bg-well hover:text-ink"
          >
            <Icon name="plus" size={14} />
          </button>
        )}
      </div>
      {children}
    </div>
  );
}

/** What it is in words, then two controls or a wide one. */
export function Row({ label, children }: { label?: string; children: React.ReactNode }) {
  return (
    <div className="grid grid-cols-[72px_72px_72px] items-center gap-x-2">
      {label !== undefined && <span className="truncate text-mid">{label}</span>}
      {children}
    </div>
  );
}

/** Caret for appearance-none selects, so they match the input chrome. */
const SelectCaret = () => (
  <span className="pointer-events-none absolute top-1/2 right-1.5 -translate-y-1/2 rotate-90 text-mid">
    <Icon name="chevron" size={12} />
  </span>
);

/** A select that shows "Mixed" when `value` is null. */
export function StyleSelect({
  title,
  value,
  options,
  onChange,
  testId,
  style,
  wide = false,
  className = "",
}: {
  title: string;
  value: string | null;
  options: Record<string, string>;
  onChange: (value: string) => void;
  testId?: string;
  style?: React.CSSProperties;
  /** Takes the room of two controls in a row. */
  wide?: boolean;
  className?: string;
}) {
  return (
    <div className={`relative min-w-0 ${wide ? "col-span-2" : ""}`}>
      <select
        title={title}
        data-testid={testId}
        style={style}
        value={value ?? MIXED}
        onChange={(e) => onChange(e.target.value)}
        className={`${WELL} w-full appearance-none truncate pr-5 pl-2 ${className}`}
      >
        {value === null && (
          <option value={MIXED} disabled>
            {MIXED}
          </option>
        )}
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

/** A few buttons in one well. */
export function Buttons({ children }: { children: React.ReactNode }) {
  return <div className="flex h-6.5 rounded-[5px] bg-well p-0.5">{children}</div>;
}

/** A button that shows whether it is on. */
export function ToggleButton({
  title,
  on,
  testId,
  onClick,
  children,
}: {
  title: string;
  /** Left out for a button that does something once. */
  on?: boolean;
  testId?: string;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      title={title}
      aria-label={title}
      aria-pressed={on}
      data-testid={testId}
      onClick={onClick}
      className={`flex h-5.5 min-w-0 flex-1 items-center justify-center rounded-[4px] ${
        on ? "bg-raised text-ink shadow-[0_0_0_1px_rgb(0_0_0/0.08)]" : "text-mid hover:text-ink active:bg-raised"
      }`}
    >
      {children}
    </button>
  );
}

/** Takes something out of a list. */
export function RemoveButton({ title, onClick }: { title: string; onClick: () => void }) {
  return (
    <button
      title={title}
      onClick={onClick}
      className="flex h-6.5 w-4 items-center justify-center justify-self-end rounded-[5px] text-mid hover:bg-well hover:text-ink"
    >
      <Icon name="minus" size={14} />
    </button>
  );
}
