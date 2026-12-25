/** What the sections of the properties panel are made of. Every control
 * works on all selected layers at once, and shows where they differ. */
import type { Engine } from "../engine/pkg/ligma_core";
import type { SceneNode } from "../types";
import { Icon } from "./Icon";

export const MIXED = "Mixed";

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

export function Section({
  title,
  onAdd,
  children,
}: {
  title: string;
  onAdd?: () => void;
  children: React.ReactNode;
}) {
  return (
    <div data-section={title} className="border-b border-zinc-100 px-4 py-3">
      <div className="mb-2 flex items-center justify-between">
        {/* On one line: a layer that gets a longer name must not push away the
            button that someone is pressing. */}
        <span className="truncate text-[11px] font-semibold tracking-wide text-zinc-400 uppercase">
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

/** Caret for appearance-none selects, so they match the input chrome. */
export const SelectCaret = () => (
  <span className="pointer-events-none absolute top-1/2 right-1.5 -translate-y-1/2 rotate-90 text-zinc-400">
    <Icon name="chevron" size={10} />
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
}: {
  title: string;
  value: string | null;
  options: Record<string, string>;
  onChange: (value: string) => void;
  testId?: string;
  style?: React.CSSProperties;
}) {
  return (
    <div className="relative min-w-0 flex-1">
      <select
        title={title}
        data-testid={testId}
        style={style}
        value={value ?? MIXED}
        onChange={(e) => onChange(e.target.value)}
        className="h-7 w-full appearance-none rounded-md bg-zinc-100 px-2 text-[11.5px] text-zinc-800 outline-none focus:ring-1 focus:ring-sky-400"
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

/** A button that shows whether it is on. */
export function ToggleButton({
  title,
  on = false,
  testId,
  onClick,
  children,
}: {
  title: string;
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
      className={`flex size-7 shrink-0 items-center justify-center rounded-md text-[12px] ${
        on ? "bg-sky-50 text-sky-600" : "text-zinc-500 hover:bg-zinc-100 hover:text-zinc-800"
      }`}
    >
      {children}
    </button>
  );
}
