//! Putting text back together. A PDF places glyphs, often a word or a letter
//! at a time, and has no notion of lines.

use ligma_render::model::*;
use ligma_render::text::{run_length_spans, CharStyle};

use super::fonts::Face;
use ligma_render::artwork::is_bare;

/// What a glyph stands for, and where it goes on its line.
pub struct Cluster {
    pub text: String,
    pub style: CharStyle,
    pub size: f64,
    pub known: bool,
    /// Along the line, from its origin.
    pub start: f64,
    pub end: f64,
}

/// Glyphs on one baseline.
pub struct Line {
    pub x: f64,
    pub y: f64,
    /// Which way the baseline runs, as a unit vector.
    pub dir: (f64, f64),
    pub opacity: f64,
    /// Whether these glyphs are only outlined.
    pub stroked: bool,
    pub clusters: Vec<Cluster>,
}

/// A wider gap than this many ems ends a line: the next column or tab stop.
const COLUMN_GAP: f64 = 1.2;
/// A gap from this many ems is a space, even where the file has none.
const WORD_GAP: f64 = 0.17;

pub fn style(face: &Face, size: f64, color: &str) -> CharStyle {
    CharStyle { bold: false, weight: face.weight, italic: face.italic, color: color.to_string(), size, family: face.family.clone() }
}

impl Line {
    pub fn size(&self) -> f64 {
        self.clusters.iter().map(|c| c.size).fold(0.0, f64::max)
    }

    pub fn start(&self) -> f64 {
        self.clusters.iter().map(|c| c.start).fold(f64::MAX, f64::min)
    }

    pub fn end(&self) -> f64 {
        self.clusters.iter().map(|c| c.end).fold(f64::MIN, f64::max)
    }

    pub fn is_blank(&self) -> bool {
        self.clusters.iter().all(|c| c.text.trim().is_empty())
    }

    /// Roughly what the glyphs cover, as `(x0, y0, x1, y1)`.
    pub fn ink(&self) -> (f64, f64, f64, f64) {
        let (dx, dy) = self.dir;
        let size = self.size();
        let corner = |along: f64, down: f64| (self.x + dx * along - dy * down, self.y + dy * along + dx * down);
        let (s, e) = (self.start(), self.end());
        let c = [corner(s, -0.7 * size), corner(e, -0.7 * size), corner(s, 0.2 * size), corner(e, 0.2 * size)];
        c.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |b, p| {
            (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))
        })
    }

    /// Adds what follows on the same baseline. Gives it back when it belongs
    /// to a line of its own.
    pub fn join(&mut self, mut next: Line) -> Result<(), Line> {
        let size = self.size().max(next.size());
        let (dx, dy) = (next.x - self.x, next.y - self.y);
        let along = dx * self.dir.0 + dy * self.dir.1;
        let across = dy * self.dir.0 - dx * self.dir.1;
        let turned = (self.dir.0 - next.dir.0).abs() + (self.dir.1 - next.dir.1).abs();
        let gap = along + next.start() - self.end();
        // Where a font runs right to left, each piece goes before the last.
        let before = self.start() - (along + next.end());
        let fits = |gap: f64| (-0.35..COLUMN_GAP).contains(&(gap / size));
        if self.stroked || next.stroked || self.opacity != next.opacity
            || turned > 2e-3 || across.abs() > 0.03 * size
            || self.size() > 3.0 * next.size() || next.size() > 3.0 * self.size()
            || !(fits(gap) || fits(before) && next.is_rtl())
        {
            return Err(next);
        }
        for c in &mut next.clusters {
            (c.start, c.end) = (c.start + along, c.end + along);
        }
        self.clusters.append(&mut next.clusters);
        Ok(())
    }

    fn is_rtl(&self) -> bool {
        self.clusters.iter().any(|c| c.text.chars().any(is_rtl))
    }

    /// Splits the line where a row of spaces moves on to another column,
    /// which only lines up in the original font.
    pub fn columns(mut self) -> Vec<Line> {
        self.clusters.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut parts: Vec<Vec<Cluster>> = Vec::new();
        let mut end = f64::MAX;
        for c in std::mem::take(&mut self.clusters) {
            if c.text.trim().is_empty() {
                if let Some(part) = parts.last_mut() {
                    part.push(c);
                }
                continue;
            }
            let apart = c.start - end > COLUMN_GAP * c.size;
            end = c.end;
            match parts.last_mut() {
                Some(part) if !apart => part.push(c),
                _ => parts.push(vec![c]),
            }
        }
        parts.into_iter().map(|clusters| Line { clusters, ..self }).collect()
    }

    /// The line as a text layer. Notes what a text layer can't do.
    pub fn into_node(mut self, note: &mut dyn FnMut(&'static str)) -> Node {
        self.clusters.sort_by(|a, b| a.start.total_cmp(&b.start));
        let rtl = self.is_rtl();
        let tracking = tracking(&self.clusters);
        let mut clusters: Vec<Cluster> = Vec::with_capacity(self.clusters.len() + 8);
        for c in self.clusters {
            if let Some(last) = clusters.last() {
                let gap = c.start - last.end;
                let spaced = last.text.ends_with(char::is_whitespace) || c.text.starts_with(char::is_whitespace);
                if gap > (WORD_GAP + tracking) * last.size.min(c.size) && !spaced {
                    let (style, size) = (last.style.clone(), last.size);
                    let space = Cluster { text: " ".into(), style, size, known: last.known, start: last.end, end: c.start };
                    clusters.push(space);
                }
            }
            clusters.push(c);
        }
        let blank = |c: &Cluster| c.text.trim().is_empty();
        while clusters.last().is_some_and(blank) {
            clusters.pop();
        }
        let skip = clusters.iter().take_while(|c| blank(c)).count();
        clusters.drain(..skip);
        let start = clusters.first().map_or(0.0, |c| c.start);
        let end = clusters.iter().map(|c| c.end).fold(start, f64::max);
        if rtl {
            to_reading_order(&mut clusters);
        }

        // What most of the text looks like becomes the layer's own style.
        let mut votes: Vec<(&CharStyle, usize)> = Vec::new();
        for c in &clusters {
            match votes.iter_mut().find(|(s, _)| **s == c.style) {
                Some((_, n)) => *n += c.text.len(),
                None => votes.push((&c.style, c.text.len())),
            }
        }
        let base = votes.iter().max_by_key(|(_, n)| *n).map(|(s, _)| (*s).clone()).unwrap_or_default();
        let tallest = clusters.iter().map(|c| c.size).fold(0.0, f64::max);

        let mut n = Node::new(0, String::new(), NodeKind::Text);
        let mut styles = Vec::new();
        for c in &clusters {
            let mut s = c.style.clone();
            // Runs only store what differs from the layer.
            if (s.size - base.size).abs() < 0.01 * base.size {
                s.size = 0.0;
            }
            if s.weight == base.weight {
                s.weight = 0;
            }
            if s.family == base.family {
                s.family.clear();
            }
            if s.color == base.color {
                s.color.clear();
            }
            for ch in c.text.chars() {
                n.text.push(if ch.is_whitespace() { ' ' } else { ch });
                styles.push(s.clone());
            }
        }
        n.spans = run_length_spans(&styles);
        n.font_size = (base.size * 100.0).round() / 100.0;
        n.font_family = base.family.clone();
        n.font_weight = base.weight;
        n.letter_spacing = tracking;
        n.text_fit = TextFit::Width;
        n.text_valign = "top".to_string();
        n.text_align = if rtl { "right" } else { "left" }.to_string();
        let paint = Paint::solid(&base.color, self.opacity);
        if self.stroked { &mut n.strokes } else { &mut n.fills }.push(paint);

        n.w = (end - start).max(1.0);
        n.h = tallest * LINE_HEIGHT;
        let (dx, dy) = self.dir;
        let left = if rtl { end - n.w } else { start };
        // The baseline of a line's tallest run is one em below the box.
        let center = (left + n.w / 2.0, n.h / 2.0 - tallest);
        let (cx, cy) = (self.x + dx * center.0 - dy * center.1, self.y + dy * center.0 + dx * center.1);
        (n.x, n.y) = (cx - n.w / 2.0, cy - n.h / 2.0);
        n.rotation = ligma_render::artwork::snap_angle(dy.atan2(dx).to_degrees());
        if n.rotation.abs() < 0.01 {
            n.rotation = 0.0;
        }
        if n.text.chars().any(|c| ('\u{3040}'..'\u{a000}').contains(&c)) && dy.abs() > 0.99 {
            note("vertical text");
        }
        n
    }
}

/// The letters of a joined form, which other fonts draw their own way.
pub fn ligature(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{fb00}' => "ff",
        '\u{fb01}' => "fi",
        '\u{fb02}' => "fl",
        '\u{fb03}' => "ffi",
        '\u{fb04}' => "ffl",
        '\u{fb05}' | '\u{fb06}' => "st",
        _ => return None,
    })
}

/// The extra room between letters, as a multiple of the font size.
/// `clusters` are in the order they stand.
fn tracking(clusters: &[Cluster]) -> f64 {
    let blank = |c: &Cluster| c.text.trim().is_empty();
    let mut gaps: Vec<f64> = clusters
        .windows(2)
        .filter(|w| !blank(&w[0]) && !blank(&w[1]))
        .map(|w| (w[1].start - w[0].end) / w[0].size.min(w[1].size))
        .collect();
    if gaps.len() < 3 {
        return 0.0;
    }
    gaps.sort_by(f64::total_cmp);
    let middle = gaps[gaps.len() / 2];
    // Kerning moves some letters, but not most of them, and not evenly.
    let even = gaps.iter().filter(|g| (*g - middle).abs() < 0.01).count() * 2 > gaps.len();
    // Figures in columns are apart for another reason.
    let words = clusters.iter().filter(|c| c.text.chars().any(char::is_alphabetic)).count() * 2 > clusters.len();
    if !even || !words || middle.abs() < 0.004 || middle > 0.6 || clusters.iter().any(|c| c.text.chars().any(is_rtl)) {
        return 0.0;
    }
    (middle * 1000.0).round() / 1000.0
}

/// How far below the top of its box a text's first baseline is, in ems.
fn first_baseline(line_height: f64) -> f64 {
    (line_height - 1.0) / 2.0 + 0.8
}

/// Puts lines that stand evenly below one another into one text layer. They
/// keep their breaks, so nothing moves, whatever the font turns out to be.
pub fn paragraphs(nodes: Vec<Node>) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::with_capacity(nodes.len());
    for n in nodes {
        if !out.last_mut().is_some_and(|last| append_line(last, &n)) {
            out.push(n);
        }
    }
    out
}

fn append_line(block: &mut Node, line: &Node) -> bool {
    let plain = |n: &Node| {
        n.kind == NodeKind::Text && is_bare(n) && n.rotation == 0.0 && n.strokes.is_empty()
            && n.spans.iter().all(|s| s.size == 0.0)
    };
    if !plain(block)
        || !plain(line)
        || line.text.contains('\n')
        || block.font_size != line.font_size
        || block.font_family != line.font_family
        || block.font_weight != line.font_weight
        || (block.letter_spacing - line.letter_spacing).abs() > 0.01
        || block.fills != line.fills
    {
        return false;
    }
    let size = block.font_size;
    let baseline = |n: &Node| n.y + first_baseline(n.line_height) * size;
    let lines = block.text.matches('\n').count();
    let step = (baseline(line) - baseline(block)) / size;
    let leading = step / (lines + 1) as f64;
    if !(0.85..1.75).contains(&leading) || lines > 0 && (leading - block.line_height).abs() > 0.02 {
        return false;
    }
    let near = |a: f64, b: f64| (a - b).abs() < 0.04 * size;
    let align = |n: &Node| match n.text_align.as_str() {
        "left" => 0.0,
        "center" => 0.5,
        _ => 1.0,
    };
    let edge = |n: &Node, at: f64| n.x + n.w * at;
    // Two lines can still turn out to be centered. Lines that only end
    // together are more often justified than aligned to the right.
    let options: &[(&str, f64)] = match block.text_align.as_str() {
        "left" if lines == 0 && line.text_align == "left" => &[("left", 0.0), ("center", 0.5)],
        "left" => &[("left", 0.0)],
        "center" => &[("center", 0.5)],
        _ => &[("right", 1.0)],
    };
    let rtl = align(line) == 1.0;
    let Some((name, _)) = options
        .iter()
        .find(|(name, at)| near(edge(block, *at), edge(line, *at)) && (!rtl || *name == "right"))
    else {
        return false;
    };
    let top = baseline(block) - first_baseline(leading) * size;
    let start = block.text.chars().count() + 1;
    let right = (block.x + block.w).max(line.x + line.w);
    block.x = block.x.min(line.x);
    block.w = right - block.x;
    block.y = top;
    block.line_height = leading;
    block.h = leading * size * (lines + 2) as f64;
    block.text_align = name.to_string();
    block.text.push('\n');
    block.text.push_str(&line.text);
    block.spans.extend(line.spans.iter().cloned().map(|s| Span { start: s.start + start, ..s }));
    true
}

fn is_rtl(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}

/// Turns glyphs in the order they stand on the page, left to right, into the
/// order they are read in.
fn to_reading_order(clusters: &mut [Cluster]) {
    clusters.reverse();
    let forward = |c: &Cluster| c.text.chars().any(|c| c.is_alphanumeric() && !is_rtl(c));
    let mut i = 0;
    while i < clusters.len() {
        if !forward(&clusters[i]) {
            i += 1;
            continue;
        }
        // Words and numbers of the other direction, with the spaces and
        // marks between them.
        let mut end = i + 1;
        for (j, c) in clusters.iter().enumerate().skip(i + 1) {
            if forward(c) {
                end = j + 1;
            } else if c.text.chars().any(is_rtl) {
                break;
            }
        }
        clusters[i..end].reverse();
        i = end;
    }
}
