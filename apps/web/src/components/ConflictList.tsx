import type { Engine } from "../engine/pkg/ligma_core";
import type { Conflict, Scene } from "../types";

/** What was changed on two sides at once, with a choice for each. The file
 * already has one of the two, so nobody has to choose before going on. */
export function ConflictList({ engine, scene }: { engine: Engine; scene: Scene }) {
  // The scene is refreshed whenever the engine changes, conflicts included.
  void scene;
  const count = engine.conflict_count();
  if (!count) return null;
  const conflicts = JSON.parse(engine.conflicts()) as Conflict[];

  return (
    <section
      aria-label="Conflicts"
      data-testid="conflicts"
      className="absolute top-14 left-1/2 z-40 w-96 -translate-x-1/2 rounded-lg border border-zinc-200 bg-white text-[12px] shadow-lg"
    >
      <div className="flex items-center justify-between gap-3 border-b border-zinc-100 px-3 py-2">
        <h2 className="font-semibold text-zinc-900">
          Merged, {count} {count === 1 ? "conflict" : "conflicts"}
        </h2>
        <button
          onClick={() => engine.dismiss_conflicts()}
          className="font-medium text-sky-600 hover:text-sky-700"
        >
          Keep all as they are
        </button>
      </div>
      <ul className="max-h-64 overflow-y-auto py-1">
        {conflicts.map((c, i) => (
          <li key={`${c.id}/${c.name}/${c.what}`} className="px-3 py-1.5">
            <button
              disabled={!c.id}
              title={c.id ? "Select this layer" : undefined}
              onClick={() => engine.select(c.id, false)}
              className="mb-1 max-w-full truncate text-zinc-500 enabled:hover:text-sky-600"
            >
              <span className="font-medium text-zinc-800">{c.name}</span> {c.what}
            </button>
            <div className="grid grid-cols-2 gap-1.5">
              <Side
                label="Keep mine"
                value={c.mine}
                current={c.keptMine}
                onPick={() => engine.settle_conflict(i, true)}
              />
              <Side
                label="Keep theirs"
                value={c.theirs}
                current={!c.keptMine}
                onPick={() => engine.settle_conflict(i, false)}
              />
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}

interface SideProps {
  label: string;
  value: string;
  /** The file has this side now. */
  current: boolean;
  onPick: () => void;
}

function Side({ label, value, current, onPick }: SideProps) {
  return (
    <button
      onClick={onPick}
      title={value}
      className={`min-w-0 rounded-md border px-2 py-1 text-left hover:border-sky-400 ${
        current ? "border-sky-300 bg-sky-50" : "border-zinc-200"
      }`}
    >
      <span className="block font-medium text-zinc-700">{label}</span>
      <span className="block truncate text-[11px] text-zinc-500">{value}</span>
    </button>
  );
}
