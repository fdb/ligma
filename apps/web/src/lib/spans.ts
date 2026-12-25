import type { SceneNode, Span } from "../types";

/** One character's look. Zero and empty take the layer's own. Offsets here
 * count JavaScript's UTF-16 units; the engine's count characters. */
export interface CharStyle {
  weight: number;
  bold: boolean;
  italic: boolean;
  color: string;
  size: number;
  family: string;
}

export const PLAIN: CharStyle = {
  weight: 0,
  bold: false,
  italic: false,
  color: "",
  size: 0,
  family: "",
};

export const sameStyle = (a: CharStyle, b: CharStyle) =>
  a.weight === b.weight &&
  a.bold === b.bold &&
  a.italic === b.italic &&
  a.color === b.color &&
  a.size === b.size &&
  a.family === b.family;

/** The weight a character is drawn in. */
export function weightIn(c: CharStyle, n: SceneNode): number {
  const own = n.fontWeight ?? 400;
  return c.weight || (c.bold ? Math.max(700, own) : own);
}

export const isBold = (c: CharStyle, n: SceneNode) => weightIn(c, n) >= 600;

/** Bold on or off, as the engine's `set_span_style` does it. */
export function withBold(c: CharStyle, on: boolean, n: SceneNode): CharStyle {
  return { ...c, bold: on, weight: !on && (n.fontWeight ?? 400) >= 600 ? 400 : 0 };
}

/** A look for every UTF-16 unit of a text. */
export function charStyles(n: SceneNode): CharStyle[] {
  const chars = [...n.text];
  const looks = chars.map(() => ({ ...PLAIN }));
  for (const s of n.spans) {
    for (const c of looks.slice(s.start, s.start + s.len)) {
      c.bold ||= s.bold;
      c.italic ||= s.italic;
      c.color = s.color || c.color;
      c.size = s.size || c.size;
      c.family = s.family || c.family;
      c.weight = s.weight || c.weight;
    }
  }
  return chars.flatMap((c, i) => Array.from({ length: c.length }, () => looks[i]));
}

/** The other way around, as few spans as possible. */
export function toSpans(text: string, styles: CharStyle[]): Span[] {
  const spans: (Span & CharStyle)[] = [];
  let unit = 0;
  let last: CharStyle | null = null;
  [...text].forEach((c, i) => {
    const style = styles[unit] ?? PLAIN;
    unit += c.length;
    if (last && sameStyle(last, style)) {
      spans[spans.length - 1].len += 1;
    } else {
      spans.push({ start: i, len: 1, ...style });
    }
    last = style;
  });
  return spans.filter((s) => !sameStyle(s, PLAIN));
}
