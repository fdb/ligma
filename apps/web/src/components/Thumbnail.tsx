import { useEffect, useRef, useState } from "react";
import { engineReady } from "../engine/ready";
import { fetchContent } from "../lib/content";
import type { DocMeta } from "../lib/documents";
import { Icon } from "./Icon";
import { Preview } from "./Preview";

/** Larger files would take too long to read for a small picture. */
const MAX_SIZE = 5_000_000;

/** A picture of a file, made once it scrolls into sight. */
export function Thumbnail({ doc }: { doc: DocMeta }) {
  const box = useRef<HTMLDivElement>(null);
  const [json, setJson] = useState<string | null>(null);
  const drawable = doc.current_version > 0 && doc.size < MAX_SIZE;

  useEffect(() => {
    if (!drawable) return;
    let gone = false;
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (!entry.isIntersecting) return;
        observer.disconnect();
        // Without a picture the file can still be opened.
        Promise.all([fetchContent(doc.id), engineReady()]).then(
          ([saved]) => !gone && setJson(saved.json),
          () => {},
        );
      },
      { rootMargin: "200px" },
    );
    observer.observe(box.current!);
    return () => {
      gone = true;
      observer.disconnect();
    };
  }, [doc.id, drawable]);

  return (
    <div
      ref={box}
      className="flex aspect-4/3 items-center justify-center overflow-hidden rounded-lg bg-canvas text-mid ring-1 ring-line group-hover:ring-2 group-hover:ring-accent group-focus-visible:ring-2 group-focus-visible:ring-accent"
    >
      {json ? (
        <Preview json={json} margin={16} testId="thumbnail" />
      ) : (
        !drawable && (doc.current_version === 0 ? "Empty" : <Icon name="frame" size={20} />)
      )}
    </div>
  );
}
