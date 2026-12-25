import type { Engine } from "../engine/pkg/ligma_core";
import { ensureFont, FONT_FAMILIES, FONT_WEIGHTS } from "../lib/fonts";
import { charStyles, isBold, weightIn } from "../lib/spans";
import type { SceneNode } from "../types";
import { Icon } from "./Icon";
import { NumberField } from "./NumberField";
import { Buttons, each, Row, Section, shared, StyleSelect, ToggleButton, WELL } from "./panel";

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
          className={`${WELL} h-auto w-full resize-none px-2 py-1.5 leading-4`}
        />
      )}
      <Row label="Font">
        <StyleSelect
          wide
          testId="font-family"
          title="Font family"
          value={family}
          options={Object.fromEntries(families.map((f) => [f, f]))}
          onChange={(f) => {
            ensureFont(f);
            each(engine, ids, (id) => engine.set_font_family(id, f));
          }}
        />
      </Row>
      <Row label="Weight">
        <StyleSelect
          wide
          testId="font-weight"
          title="Font weight"
          value={weight === null ? null : String(weight)}
          options={weights}
          onChange={(w) => each(engine, ids, (id) => engine.set_font_weight(id, Number(w)))}
        />
      </Row>
      <Row label="Style">
        <Buttons>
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
            <span className="font-serif text-[13px] italic">I</span>
          </ToggleButton>
        </Buttons>
      </Row>
      <Row>
        <NumberField
          word="Font size"
          title="Font size"
          min={1}
          values={nodes.map((n) => n.fontSize)}
          field="fontSize"
          engine={engine}
          ids={ids}
        />
      </Row>
      <Row>
        <NumberField
          word="Line height"
          title="Line height"
          suffix="%"
          scale={0.01}
          min={10}
          values={nodes.map((n) => (n.lineHeight ?? 1.4) * 100)}
          field="lineHeight"
          engine={engine}
          ids={ids}
        />
      </Row>
      <Row>
        <NumberField
          word="Spacing"
          title="Letter spacing"
          suffix="%"
          scale={0.01}
          values={nodes.map((n) => (n.letterSpacing ?? 0) * 100)}
          field="letterSpacing"
          engine={engine}
          ids={ids}
        />
      </Row>
      <Row label="Paragraph">
        <Buttons>
          {(["left", "center", "right"] as const).map((a) => (
            <ToggleButton
              key={a}
              title={`Align text ${a}`}
              testId={`text-align-${a}`}
              on={align === a}
              onClick={() => each(engine, ids, (id) => engine.set_text_align(id, a))}
            >
              <Icon name={`text-${a}`} size={14} />
            </ToggleButton>
          ))}
        </Buttons>
        <Buttons>
          {(["top", "middle", "bottom"] as const).map((v) => (
            <ToggleButton
              key={v}
              title={`Align text ${v}`}
              testId={`text-valign-${v}`}
              on={valign === v}
              onClick={() => each(engine, ids, (id) => engine.set_text_valign(id, v))}
            >
              <Icon name={`text-${v}`} size={14} />
            </ToggleButton>
          ))}
        </Buttons>
      </Row>
      <Row label="Box">
        <Buttons>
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
        </Buttons>
      </Row>
    </Section>
  );
}
