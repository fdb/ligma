//! SVG text as text layers: one per line or separately placed run.

use super::gradient::Placement;
use super::style::{Anchoring, Ink, Style};
use super::{snap_angle, style, Context, Importer, XmlNode};
use crate::model::*;
use crate::painter::*;

/// Characters that share a style.
struct Run {
    text: String,
    style: Style,
    /// Whether spaces at the edges are part of the text.
    keep_space: bool,
}

/// Runs drawn one after the other from one anchor point.
struct Chunk {
    x: f64,
    y: f64,
    runs: Vec<Run>,
}

/// Collects chunks while walking a text element.
struct Walk {
    chunks: Vec<Chunk>,
    /// Whether a space at the end of the text so far may still be dropped.
    after_space: bool,
}

impl<'a, 'i> Importer<'a, 'i> {
    pub(super) fn text(&mut self, el: XmlNode<'a, 'i>, ctx: &Context, out: &mut Vec<Node>) {
        let mut walk = Walk { chunks: vec![Chunk { x: 0.0, y: 0.0, runs: Vec::new() }], after_space: true };
        self.text_content(el, ctx, false, &mut walk);
        for chunk in walk.chunks {
            out.extend(self.text_node(chunk, ctx));
        }
    }

    fn text_content(&mut self, el: XmlNode<'a, 'i>, ctx: &Context, keep_space: bool, walk: &mut Walk) {
        let space = ("http://www.w3.org/XML/1998/namespace", "space");
        let keep_space = el.attribute(space).map_or(keep_space, |v| v == "preserve");
        let first = |name: &str, whole: f64| {
            let l = svgtypes::LengthListParser::from(el.attribute(name)?).next()?.ok()?;
            Some(l.number * style::unit_scale(l.unit, ctx.style.size, whole))
        };
        let (vw, vh) = ctx.viewport;
        let (x, y) = (first("x", vw), first("y", vh));
        let (dx, dy) = (first("dx", vw).unwrap_or(0.0), first("dy", vh).unwrap_or(0.0));
        if x.is_some() || y.is_some() || dx != 0.0 || dy != 0.0 {
            self.start_chunk(walk, x, y, dx, dy);
        }
        let positions = |name| el.attribute(name).map_or(0, |v| svgtypes::LengthListParser::from(v).count());
        if ["x", "y", "dx", "dy"].into_iter().any(|a| positions(a) > 1) || positions("rotate") > 0 {
            self.skip("positions of single letters");
        }
        if el.has_attribute("textLength") || ctx.style.spacing {
            self.skip("letter spacing");
        }
        if ctx.style.decoration {
            self.skip("underlines");
        }
        if ctx.style.small_caps {
            self.skip("small caps");
        }
        if ctx.style.vertical {
            self.skip("vertical text");
        }

        for c in el.children() {
            if let Some(t) = c.text().filter(|_| c.is_text()) {
                self.push_text(t, &ctx.style, keep_space, walk);
                continue;
            }
            match c.tag_name().name() {
                "tspan" | "a" | "textPath" => {
                    if c.tag_name().name() == "textPath" {
                        self.skip("text on a path");
                    }
                    let props = style::specified(c, &self.sheet);
                    if props.get("baseline-shift").is_some_and(|v| v != "baseline" && v != "0") {
                        self.skip("raised or lowered text");
                    }
                    if ctx.depth >= super::MAX_DEPTH || props.get("display").is_some_and(|d| d == "none") {
                        continue;
                    }
                    let ctx = Context {
                        style: self.compute(ctx, &props),
                        depth: ctx.depth + 1,
                        ..ctx.clone()
                    };
                    self.text_content(c, &ctx, keep_space, walk);
                }
                _ => {}
            }
        }
    }

    /// Moves on to a new anchor point, given what an element sets.
    fn start_chunk(&mut self, walk: &mut Walk, x: Option<f64>, y: Option<f64>, dx: f64, dy: f64) {
        let Some(last) = walk.chunks.last() else { return };
        let started = !last.runs.is_empty();
        let end = match last.runs.first().map(|r| r.style.anchor) {
            None | Some(Anchoring::End) => last.x,
            Some(Anchoring::Start) => last.x + self.advance(&last.runs),
            Some(Anchoring::Middle) => last.x + self.advance(&last.runs) / 2.0,
        };
        let next = Chunk { x: x.unwrap_or(end) + dx, y: y.unwrap_or(last.y) + dy, runs: Vec::new() };
        if started {
            walk.chunks.push(next);
            walk.after_space = true;
        } else if let Some(last) = walk.chunks.last_mut() {
            *last = next;
        }
    }

    fn push_text(&mut self, raw: &str, style: &Style, keep_space: bool, walk: &mut Walk) {
        let mut text = String::new();
        for c in raw.chars() {
            let c = if c.is_ascii_whitespace() { ' ' } else { c };
            if c == ' ' && !keep_space && walk.after_space {
                continue;
            }
            walk.after_space = c == ' ' && !keep_space;
            text.push(c);
        }
        if text.is_empty() {
            return;
        }
        if let Some(chunk) = walk.chunks.last_mut() {
            chunk.runs.push(Run { text, style: style.clone(), keep_space });
        }
    }

    fn advance(&mut self, runs: &[Run]) -> f64 {
        runs.iter()
            .map(|r| {
                let family = family(&r.style);
                let font = Font {
                    family: &family,
                    size: r.style.size,
                    weight: weight(&r.style),
                    italic: r.style.italic,
                    spacing: r.style.tracking / r.style.size,
                };
                self.measure.text_width(&r.text, &font)
            })
            .sum()
    }

    fn text_node(&mut self, mut chunk: Chunk, ctx: &Context) -> Option<Node> {
        // White space between elements ends up at the edges.
        if chunk.runs.iter().all(|r| r.text.trim().is_empty()) {
            return None;
        }
        chunk.runs.retain(|r| r.style.size > 0.0);
        if let Some(last) = chunk.runs.last_mut().filter(|r| !r.keep_space && r.text.ends_with(' ')) {
            last.text.pop();
        }
        chunk.runs.retain(|r| !r.text.is_empty());
        let base = chunk.runs.first()?.style.clone();

        let m = ctx.to_world;
        let scale = m.mean_scale();
        let (sx, sy) = (m.a.hypot(m.b), m.c.hypot(m.d));
        let uneven = (sx - sy).abs() > 0.01 * sx || (m.a * m.c + m.b * m.d).abs() > 0.01 * sx * sy;
        if uneven || m.a * m.d - m.b * m.c < 0.0 {
            self.skip("mirrored or stretched text");
        }
        if chunk.runs.iter().any(|r| (r.style.tracking / r.style.size - base.tracking / base.size).abs() > 1e-6) {
            self.skip("letter spacing that changes within a line");
        }

        let mut n = Node::new(0, String::new(), NodeKind::Text);
        n.text = chunk.runs.iter().map(|r| r.text.as_str()).collect();
        n.font_size = base.size * scale;
        n.font_family = family(&base);
        n.font_weight = weight(&base);
        n.letter_spacing = base.tracking / base.size;
        n.text_valign = "top".to_string();
        let mut start = 0;
        let mut tallest = n.font_size;
        for r in &chunk.runs {
            let len = r.text.chars().count();
            let mut span = Span {
                start,
                len,
                bold: false,
                italic: r.style.italic,
                color: String::new(),
                size: 0.0,
                family: String::new(),
                weight: 0,
            };
            match weight(&r.style) {
                w if w == n.font_weight => {}
                BOLD if n.font_weight < BOLD => span.bold = true,
                w => span.weight = w,
            }
            if r.style.size != base.size {
                span.size = r.style.size * scale;
                tallest = tallest.max(span.size);
            }
            if r.style.family != base.family {
                span.family = family(&r.style);
            }
            if r.style.fill != base.fill {
                match r.style.fill {
                    Ink::Color(c) => span.color = style::hex(c),
                    Ink::Server(..) => self.skip("gradients on text"),
                    Ink::None => self.skip("outlined words within filled text"),
                }
            }
            let plain = span.weight == 0
                && !span.bold
                && !span.italic
                && span.color.is_empty()
                && span.size == 0.0
                && span.family.is_empty();
            if !plain {
                n.spans.push(span);
            }
            start += len;
        }

        // The box hangs from the baseline the way text layout fills it:
        // the line is 1.4 times its tallest run, which sits in the middle
        // with its baseline 0.8em down.
        let width = self.advance(&chunk.runs) * scale;
        n.w = width.max(1.0);
        n.text_fit = TextFit::Width;
        n.h = tallest * LINE_HEIGHT;
        let (px, py) = m.apply(chunk.x, chunk.y + base.baseline * base.size);
        n.x = match base.anchor {
            Anchoring::Start => px,
            Anchoring::Middle => px - n.w / 2.0,
            Anchoring::End => px - n.w,
        };
        n.text_align = match base.anchor {
            Anchoring::Start => "left",
            Anchoring::Middle => "center",
            Anchoring::End => "right",
        }
        .to_string();
        n.y = py - tallest * (0.8 + (LINE_HEIGHT - 1.0) / 2.0);
        let turn = snap_angle(m.b.atan2(m.a).to_degrees());
        if turn != 0.0 {
            // Turning about the anchor point moves the box's center.
            let (cx, cy) = n.center();
            let (tx, ty) = rotate_point(cx, cy, px, py, turn);
            n.x += tx - cx;
            n.y += ty - cy;
            n.rotation = turn;
        }

        let at = Placement { user_box: Bounds::of(&n), to_world: Affine::IDENTITY, viewport: ctx.viewport };
        let ctx = Context { style: base, ..ctx.clone() };
        n.fills.extend(self.paint(&ctx.style.fill, ctx.style.fill_opacity, &n, &at));
        self.stroke(&mut n, &ctx, &at, false);
        for p in n.fills.iter_mut().chain(&mut n.strokes) {
            if !p.stops.is_empty() {
                self.skip("gradients on text");
                *p = Paint::solid(&p.color, p.opacity);
            }
        }
        n.visible = !ctx.style.hidden;
        ((!n.fills.is_empty() || !n.strokes.is_empty()) && super::is_sane(&n)).then_some(n)
    }
}

fn weight(s: &Style) -> u16 {
    s.weight.clamp(1, 1000) as u16
}

/// The font Ligma should ask for. Generic names stand for fonts the app
/// offers, because a document always names a real one.
fn family(s: &Style) -> String {
    let first = svgtypes::parse_font_families(&s.family).ok().and_then(|l| l.into_iter().next());
    match first {
        Some(svgtypes::FontFamily::Named(name))
            if !name.is_empty() && name.len() <= 64 && !name.contains(['<', '"', ';', '\'']) =>
        {
            name
        }
        Some(svgtypes::FontFamily::Serif) => "Source Serif 4".to_string(),
        Some(svgtypes::FontFamily::Monospace) => "JetBrains Mono".to_string(),
        _ => default_font_family(),
    }
}
