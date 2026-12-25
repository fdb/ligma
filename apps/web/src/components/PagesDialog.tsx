import { useEffect, useRef, useState } from "react";
import { max_pages, pages_text, parse_pages } from "../engine/pkg/ligma_core";
import { usePagesQuestion, type PagesQuestion } from "../lib/choosePages";

/** The side of the square that a preview fits in. */
const SIDE = 132;

/** Asks which pages of a file to open, whenever something wants to know. */
export function PagesDialog() {
  const question = usePagesQuestion();
  return question && <Chooser key={question.name} {...question} />;
}

/** What was typed as page numbers, or why it can't be used. */
function read(typed: string, count: number) {
  try {
    return { pages: [...parse_pages(typed, count)], problem: "" };
  } catch (e) {
    return { pages: [], problem: e instanceof Error ? e.message : String(e) };
  }
}

function Chooser({ name, reader, sizes, answer }: PagesQuestion) {
  const all = `1-${Math.min(sizes.length, max_pages())}`;
  const [typed, setTyped] = useState(all);
  const { pages, problem } = read(typed, sizes.length);
  const chosen = new Set(pages);
  /** Where a Shift-click starts from. */
  const from = useRef(0);
  const input = useRef<HTMLInputElement>(null);
  const previews = usePreviews(reader);

  useEffect(() => {
    input.current?.select();
    const before = document.activeElement as HTMLElement | null;
    input.current?.focus();
    return () => before?.focus();
  }, []);

  const choose = (next: Iterable<number>) =>
    setTyped(pages_text(new Uint32Array([...next].sort((a, b) => a - b))));

  const click = (page: number, e: React.MouseEvent) => {
    if (e.shiftKey) {
      const [a, b] = [Math.min(from.current, page), Math.max(from.current, page)];
      choose(Array.from({ length: b - a + 1 }, (_, i) => a + i));
      return;
    }
    from.current = page;
    if (!e.metaKey && !e.ctrlKey) return choose([page]);
    if (chosen.has(page)) chosen.delete(page);
    else chosen.add(page);
    choose(chosen);
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-zinc-900/20 p-6 font-sans text-[12px] text-zinc-700"
      onPointerDown={(e) => e.target === e.currentTarget && answer(null)}
      // Canvas shortcuts listen on window; keep them out of the dialog.
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Escape") answer(null);
      }}
    >
      <form
        role="dialog"
        aria-modal="true"
        aria-label={`Choose pages of ${name}`}
        className="flex max-h-full w-[42rem] flex-col rounded-xl border border-zinc-200 bg-white shadow-xl"
        onSubmit={(e) => {
          e.preventDefault();
          if (!problem) answer(pages);
        }}
      >
        <div className="border-b border-zinc-100 p-4">
          <h2 className="truncate text-[14px] font-semibold text-zinc-900">Choose pages of “{name}”</h2>
          <div className="mt-3 flex items-center gap-2">
            <label className="flex items-center gap-2">
              Pages
              <input
                ref={input}
                value={typed}
                onChange={(e) => setTyped(e.currentTarget.value)}
                placeholder="1-10, 12"
                aria-invalid={problem !== ""}
                className="h-7 w-44 rounded-md bg-zinc-100 px-2 text-zinc-800 outline-none focus:ring-1 focus:ring-sky-400 aria-invalid:ring-1 aria-invalid:ring-rose-400"
              />
            </label>
            <span className="text-zinc-400">of {sizes.length}</span>
            <button
              type="button"
              onClick={() => setTyped(all)}
              className="ml-auto h-7 rounded-md px-2 font-semibold text-sky-600 hover:bg-sky-50"
            >
              {sizes.length > max_pages() ? `First ${max_pages()} pages` : "All pages"}
            </button>
          </div>
        </div>
        <div
          ref={previews.list}
          className="grid min-h-0 flex-1 grid-cols-[repeat(auto-fill,minmax(148px,1fr))] gap-2 overflow-y-auto bg-zinc-50 p-3"
        >
          {sizes.map((size, page) => (
            <PageTile
              key={page}
              page={page}
              size={size}
              chosen={chosen.has(page)}
              drawing={previews.drawn.get(page)}
              onClick={(e) => click(page, e)}
              onDoubleClick={() => answer([page])}
            />
          ))}
        </div>
        <div className="flex items-center gap-2 border-t border-zinc-100 p-4">
          <p className={`flex-1 ${problem ? "text-rose-600" : "text-zinc-400"}`} role={problem ? "alert" : undefined}>
            {problem || "Every page becomes a frame. Click for one page, Shift-click for a range."}
          </p>
          <button
            type="button"
            onClick={() => answer(null)}
            className="h-7 rounded-md px-3 font-semibold text-zinc-600 hover:bg-zinc-100"
          >
            Cancel
          </button>
          <button
            disabled={problem !== ""}
            className="h-7 rounded-md bg-sky-500 px-3 font-semibold text-white hover:bg-sky-600 disabled:opacity-50"
          >
            {pages.length === 1 ? "Open 1 page" : `Open ${pages.length} pages`}
          </button>
        </div>
      </form>
    </div>
  );
}

function PageTile({
  page,
  size,
  chosen,
  drawing,
  onClick,
  onDoubleClick,
}: {
  page: number;
  size: { w: number; h: number };
  chosen: boolean;
  drawing?: ImageData | null;
  onClick: (e: React.MouseEvent) => void;
  onDoubleClick: () => void;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    if (!drawing || !canvas.current) return;
    canvas.current.width = drawing.width;
    canvas.current.height = drawing.height;
    canvas.current.getContext("2d")!.putImageData(drawing, 0, 0);
  }, [drawing]);
  const k = SIDE / Math.max(size.w, size.h, 1);
  return (
    <button
      type="button"
      data-page={page}
      aria-label={`Page ${page + 1}`}
      aria-pressed={chosen}
      onClick={onClick}
      onDoubleClick={onDoubleClick}
      className="flex flex-col items-center gap-1 rounded-lg p-2 text-zinc-500 outline-none hover:bg-zinc-100 focus-visible:ring-1 focus-visible:ring-sky-400 aria-pressed:bg-sky-100 aria-pressed:text-sky-700"
    >
      <span className="flex items-center justify-center" style={{ width: SIDE, height: SIDE }}>
        <canvas
          ref={canvas}
          data-drawn={drawing ? true : undefined}
          className="bg-white shadow ring-1 ring-zinc-200"
          style={{ width: Math.max(1, size.w * k), height: Math.max(1, size.h * k) }}
        />
      </span>
      {page + 1}
    </button>
  );
}

/** Draws the pages in sight, one after the other. */
function usePreviews(reader: PagesQuestion["reader"]) {
  const list = useRef<HTMLDivElement>(null);
  const [drawn, setDrawn] = useState<ReadonlyMap<number, ImageData | null>>(new Map());
  useEffect(() => {
    const side = Math.round(SIDE * Math.min(devicePixelRatio, 2));
    const waiting = new Set<number>();
    const asked = new Set<number>();
    let busy = false;
    let stopped = false;
    const work = async () => {
      if (busy) return;
      busy = true;
      while (waiting.size > 0 && !stopped) {
        const page = Math.min(...waiting);
        waiting.delete(page);
        asked.add(page);
        // A page that can't be drawn stays blank, and can still be opened.
        const picture = await reader.thumbnail(page, side).catch(() => null);
        if (!stopped) setDrawn((d) => new Map(d).set(page, picture));
      }
      busy = false;
    };
    const observer = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          const page = Number((e.target as HTMLElement).dataset.page);
          if (!e.isIntersecting) waiting.delete(page);
          else if (!asked.has(page)) waiting.add(page);
        }
        void work();
      },
      { root: list.current, rootMargin: "200px" },
    );
    for (const tile of list.current!.children) observer.observe(tile);
    return () => {
      stopped = true;
      observer.disconnect();
    };
  }, [reader]);
  return { list, drawn };
}
