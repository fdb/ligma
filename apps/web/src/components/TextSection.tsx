import type { Engine } from "../engine/pkg/ligma_core";
import { ensureFont, FONT_FAMILIES, FONT_WEIGHTS } from "../lib/fonts";
import { charStyles, isBold, weightIn } from "../lib/spans";
import type { SceneNode } from "../types";
import { Icon } from "./Icon";
import { NumberField } from "./NumberField";
import { each, Section, shared, StyleSelect, ToggleButton } from "./panel";

const FITS = [
  ["width", "fit-width", "As wide as the text"],
  ["height", "fit-height", "As high as the text"],
  ["fixed", "rect", "A size of its own"],
] as const;

export function TextSection({ engine, nodes }: { engine: Engine; nodes: SceneNode[] }) {
  const ids = nodes.map((n) => n.id);
  const looks = nodes.flatMap((n) => {
    const styles = charStyles(n);
    return (styles.length > 0 ? styles : [null]).map((c) => ({
      weight: c ? weightIn(c, n) : (n.fontWeight ?? 400),
      family: c?.family || n.fontFamily,
    }));
  });
  const one = <T,>(values: T[]) => (values.every((v) => v === values[0]) ? values[0] : null);
  const weight = one(looks.map((l) => l.weight));
  const family = one(looks.map((l) => l.family));
  const styled = (test: (n: SceneNode) => boolean) =>
    nodes.every((n) => n.text.length > 0 && test(n));
  const bold = styled((n) => charStyles(n).every((c) => isBold(c, n)));
  const italic = styled((n) => charStyles(n).every((c) => c.italic));
  const toggle = (field: "bold" | "italic", on: boolean) =>
    each(engine, ids, (id) => engine.set_span_style(id, 0, 1e9, field, on));
  const families = [...new Set([...(family ? [family] : []), ...FONT_FAMILIES])].sort();
  const weights: Record<string, string> = { ...FONT_WEIGHTS };
  if (weight !== null) weights[weight] ??= String(weight);
  const align = shared(nodes, (n) => n.textAlign);
  const valign = shared(nodes, (n) => n.textValign);
  const fit = shared(nodes, (n) => n.textFit ?? "fixed");

  return (
    <Section title="Text">
      {nodes.length === 1 && (
        <textarea
          key={`${nodes[0].id}:${nodes[0].text}`}
          defaultValue={nodes[0].text}
          onBlur={(e) => {
            if (e.currentTarget.value !== nodes[0].text)
              engine.set_text(nodes[0].id, e.currentTarget.value);
          }}
          onKeyDown={(e) => e.stopPropagation()}
          rows={2}
          className="mb-2 w-full resize-none rounded-md bg-zinc-100 px-2 py-1.5 text-[12px] text-zinc-800 outline-none focus:ring-1 focus:ring-sky-400"
        />
      )}
      <div className="mb-2 flex">
        <StyleSelect
          testId="font-family"
          title="Font family"
          value={family}
          options={Object.fromEntries(families.map((f) => [f, f]))}
          style={{ fontFamily: family ? `'${family}', sans-serif` : undefined }}
          onChange={(f) => {
            ensureFont(f);
            each(engine, ids, (id) => engine.set_font_family(id, f));
          }}
        />
      </div>
      <div className="mb-2 flex items-center gap-1">
        <StyleSelect
          testId="font-weight"
          title="Font weight"
          value={weight === null ? null : String(weight)}
          options={weights}
          onChange={(w) => each(engine, ids, (id) => engine.set_font_weight(id, Number(w)))}
        />
        <ToggleButton
          title="Bold all (⌘B on a selection while editing)"
          testId="text-bold"
          on={bold}
          onClick={() => toggle("bold", !bold)}
        >
          <span className="font-bold">B</span>
        </ToggleButton>
        <ToggleButton
          title="Italic all (⌘I on a selection while editing)"
          testId="text-italic"
          on={italic}
          onClick={() => toggle("italic", !italic)}
        >
          <span className="italic">I</span>
        </ToggleButton>
      </div>
      <div className="grid grid-cols-2 gap-2">
        <NumberField
          label="S"
          title="Font size"
          values={nodes.map((n) => n.fontSize)}
          min={1}
          field="fontSize"
          engine={engine}
          ids={ids}
        />
        <NumberField
          label="LH"
          title="Line height"
          suffix="%"
          values={nodes.map((n) => (n.lineHeight ?? 1.4) * 100)}
          scale={0.01}
          min={10}
          field="lineHeight"
          engine={engine}
          ids={ids}
        />
        <NumberField
          label="LS"
          title="Letter spacing"
          suffix="%"
          values={nodes.map((n) => (n.letterSpacing ?? 0) * 100)}
          scale={0.01}
          field="letterSpacing"
          engine={engine}
          ids={ids}
        />
        <div className="flex items-center justify-end gap-0.5">
          {FITS.map(([to, icon, title]) => (
            <ToggleButton
              key={to}
              title={title}
              testId={`text-fit-${to}`}
              on={fit === to}
              onClick={() => each(engine, ids, (id) => engine.set_text_fit(id, to))}
            >
              <Icon name={icon} size={14} />
            </ToggleButton>
          ))}
        </div>
      </div>
      <div className="mt-2 flex items-center justify-between">
        <div className="flex items-center gap-0.5">
          {(["left", "center", "right"] as const).map((a) => (
            <ToggleButton
              key={a}
              title={`Align ${a}`}
              testId={`text-align-${a}`}
              on={align === a}
              onClick={() => each(engine, ids, (id) => engine.set_text_align(id, a))}
            >
              <Icon name={a === "center" ? "align-hcenter" : `align-${a}`} size={14} />
            </ToggleButton>
          ))}
        </div>
        <div className="flex items-center gap-0.5">
          {(["top", "middle", "bottom"] as const).map((v) => (
            <ToggleButton
              key={v}
              title={`Align ${v}`}
              testId={`text-valign-${v}`}
              on={valign === v}
              onClick={() => each(engine, ids, (id) => engine.set_text_valign(id, v))}
            >
              <Icon name={v === "middle" ? "align-vcenter" : `align-${v}`} size={14} />
            </ToggleButton>
          ))}
        </div>
      </div>
    </Section>
  );
}
