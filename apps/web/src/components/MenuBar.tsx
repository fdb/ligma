import { useEffect, useRef, useState } from "react";
import { Icon } from "./Icon";

export interface MenuItem {
  label: string;
  shortcut?: string;
  disabled?: boolean;
  action: () => void;
}

export interface Menu {
  title: string;
  /** What the pointer is told, for a title that isn't a name. */
  hint?: string;
  items: (MenuItem | "---")[];
}

/** Classic Mac-style menu bar: click to open, hover to switch menus. With
 * `end` they open to the left, for menus at the right edge. */
export function MenuBar({ menus, end = false }: { menus: Menu[]; end?: boolean }) {
  const [open, setOpen] = useState<number | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (open === null) return;
    const onDown = (e: PointerEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(null);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(null);
    };
    window.addEventListener("pointerdown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  return (
    <div ref={ref} className="flex items-center">
      {menus.map((menu, i) => (
        <div key={i} className="relative">
          <button
            title={menu.hint}
            onClick={() => setOpen(open === i ? null : i)}
            onPointerEnter={() => open !== null && setOpen(i)}
            className={`flex h-7 items-center gap-1 rounded-[5px] px-2 ${
              open === i ? "bg-tint text-on-tint" : "hover:bg-well"
            }`}
          >
            {menu.title}
            {end && (
              <span className="rotate-90 text-mid">
                <Icon name="chevron" size={12} />
              </span>
            )}
          </button>
          {open === i && (
            <div className={`absolute top-8 z-50 min-w-52 rounded-lg border border-line bg-panel py-1.5 shadow-lg ${end ? "right-0" : "left-0"}`}>
              {menu.items.map((item, j) =>
                item === "---" ? (
                  <div key={j} className="mx-3 my-1.5 border-t border-line" />
                ) : (
                  <button
                    key={j}
                    disabled={item.disabled}
                    onClick={() => {
                      setOpen(null);
                      item.action();
                    }}
                    className="flex h-7 w-full items-center justify-between gap-6 px-3 text-left text-[12px] text-ink hover:bg-accent hover:text-on-accent disabled:pointer-events-none disabled:text-mid"
                  >
                    <span>{item.label}</span>
                    {item.shortcut && (
                      <span className="text-[11px] tracking-wide opacity-50">{item.shortcut}</span>
                    )}
                  </button>
                ),
              )}
            </div>
          )}
        </div>
      ))}
    </div>
  );
}
