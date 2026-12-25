import type { SaveState } from "../lib/useSync";

/** Says whether the file is saved. Quiet while there is nothing to do, and a
 * button that saves right away. */
export function SaveStatus({
  state,
  dirty,
  onSave,
}: {
  state: SaveState;
  dirty: boolean;
  onSave: () => void;
}) {
  const label = {
    idle: dirty ? "Save" : "Saved",
    saving: "Saving…",
    saved: "Saved ✓",
    error: "Retry save",
    offline: "Offline",
  }[state];
  return (
    <button
      onClick={onSave}
      disabled={state === "saving"}
      title={
        state === "offline"
          ? "No connection. Your changes are kept in this browser and saved when you're back online."
          : "Changes are saved as you work (⌘S)"
      }
      className={`h-6 shrink-0 rounded-[4px] px-1 hover:bg-well ${
        state === "error" ? "font-medium text-danger" : "text-mid hover:text-ink"
      }`}
    >
      {label}
    </button>
  );
}
