//! Rich-text span helpers: per-character style maps, run-length
//! span rebuilding, line segmentation, and canvas font specs.

use crate::model::{BOLD, TextFit};
use crate::painter::{Font, TextMeasure};
use crate::{Node, Span};

/// The full style of one character, resolved from the node's spans.
/// `size == 0.0` / empty `family` mean "inherit from the node".
#[derive(Clone, PartialEq, Default)]
pub struct CharStyle {
    pub bold: bool,
    pub italic: bool,
    pub color: String,
    pub size: f64,
    pub family: String,
    pub weight: u16,
}

impl CharStyle {
    pub fn is_plain(&self) -> bool {
        !self.bold
            && !self.italic
            && self.color.is_empty()
            && self.size == 0.0
            && self.family.is_empty()
            && self.weight == 0
    }

    /// The actual font weight for this run inside `n`.
    pub fn weight_in(&self, n: &Node) -> u16 {
        match self.weight {
            0 if self.bold => BOLD.max(n.font_weight),
            0 => n.font_weight,
            w => w,
        }
    }

    /// The actual font size for this run inside `n`.
    pub fn size_in(&self, n: &Node) -> f64 {
        if self.size > 0.0 { self.size } else { n.font_size }
    }

    /// The actual font family for this run inside `n`.
    pub fn family_in<'a>(&'a self, n: &'a Node) -> &'a str {
        if self.family.is_empty() { &n.font_family } else { &self.family }
    }
}

/// Re-encodes a per-char style map as minimal spans.
pub fn run_length_spans(styles: &[CharStyle]) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < styles.len() {
        let st = styles[i].clone();
        let start = i;
        while i < styles.len() && styles[i] == st {
            i += 1;
        }
        if !st.is_plain() {
            spans.push(Span {
                start,
                len: i - start,
                bold: st.bold,
                italic: st.italic,
                color: st.color,
                size: st.size,
                family: st.family,
                weight: st.weight,
            });
        }
    }
    spans
}

/// The per-char style map for a text node (resolved from its spans).
pub fn char_styles(n: &Node) -> Vec<CharStyle> {
    let chars = n.text.chars().count();
    let mut styles = vec![CharStyle::default(); chars];
    for s in &n.spans {
        for c in styles.iter_mut().skip(s.start).take(s.len) {
            c.bold |= s.bold;
            c.italic |= s.italic;
            if !s.color.is_empty() {
                c.color = s.color.clone();
            }
            if s.size > 0.0 {
                c.size = s.size;
            }
            if !s.family.is_empty() {
                c.family = s.family.clone();
            }
            if s.weight > 0 {
                c.weight = s.weight;
            }
        }
    }
    styles
}

/// Splits one wrapped line (starting at char `off` in the node's text)
/// into maximal same-style segments.
pub fn line_segments(styles: &[CharStyle], line: &str, off: usize) -> Vec<(String, CharStyle)> {
    let mut segs: Vec<(String, CharStyle)> = Vec::new();
    for (i, ch) in line.chars().enumerate() {
        let st = styles.get(off + i).cloned().unwrap_or_default();
        match segs.last_mut() {
            Some(s) if s.1 == st => s.0.push(ch),
            _ => segs.push((ch.to_string(), st)),
        }
    }
    segs
}

/// The tallest font size on a wrapped line (the node's own size when the
/// line is empty or unstyled) — drives that line's slot height and the
/// shared baseline.
pub fn line_max_size(n: &Node, styles: &[CharStyle], line: &str, off: usize) -> f64 {
    let mut max = n.font_size;
    for i in 0..line.chars().count() {
        if let Some(st) = styles.get(off + i) {
            max = max.max(st.size_in(n));
        }
    }
    max
}

impl CharStyle {
    pub fn font<'a>(&'a self, n: &'a Node) -> Font<'a> {
        Font {
            family: self.family_in(n),
            size: self.size_in(n),
            weight: self.weight_in(n),
            italic: self.italic,
            spacing: n.letter_spacing,
        }
    }
}

/// One styled piece of a laid-out line.
#[derive(Clone, PartialEq)]
pub struct LineRun {
    pub text: String,
    pub style: CharStyle,
    pub x: f64,
    /// Top of this run's em box; runs on one line share a baseline.
    pub y: f64,
}

/// A wrapped line: its text, slot, and styled runs.
#[derive(Clone, PartialEq)]
pub struct Line {
    pub text: String,
    /// Char offset of the line's first character in the node's text.
    pub start: usize,
    pub y: f64,
    pub height: f64,
    pub baseline: f64,
    pub runs: Vec<LineRun>,
}

/// Room for rounding, so that a box measured to fit its text still does.
const SLACK: f64 = 0.01;

/// Greedy word wrap measuring every run with its own span font, so size
/// and family overrides reflow the text correctly. Explicit newlines are
/// hard breaks; a word longer than the box gets its own overflowing line.
/// Char offsets walk in lockstep with the node's text (spaces and newlines
/// count). Returns each line with the offset of its first character.
pub fn wrap_text(n: &Node, styles: &[CharStyle], m: &mut (impl TextMeasure + ?Sized)) -> Vec<(String, usize)> {
    let mut measure = |s: &str, from: usize| -> f64 {
        line_segments(styles, s, from)
            .iter()
            .map(|(seg, st)| m.text_width(seg, &st.font(n)))
            .sum()
    };
    let mut lines = Vec::new();
    let mut off = 0; // char offset of the current paragraph
    for para in n.text.split('\n') {
        let mut line = String::new();
        let mut line_off = off;
        let mut word_off = off;
        for word in para.split(' ') {
            let first = word_off == line_off;
            let cand = if first { word.to_string() } else { format!("{line} {word}") };
            if first || n.text_fit == TextFit::Width || measure(&cand, line_off) <= n.w + SLACK {
                line = cand;
            } else {
                lines.push((std::mem::take(&mut line), line_off));
                line_off = word_off;
                line = word.to_string();
            }
            word_off += word.chars().count() + 1; // +1: the space
        }
        lines.push((line, line_off));
        off += para.chars().count() + 1; // +1: the newline
    }
    lines
}

/// Lays a text node out inside its box: wrapping, alignment and baselines.
/// Each line's slot is the line height times its tallest run; runs share an approximate
/// baseline 0.8em below the tallest run's em top.
pub fn layout_text(n: &Node, m: &mut (impl TextMeasure + ?Sized)) -> Vec<Line> {
    let styles = char_styles(n);
    let wrapped = wrap_text(n, &styles, m);
    let heights: Vec<f64> = wrapped
        .iter()
        .map(|(line, off)| line_max_size(n, &styles, line, *off) * n.line_height)
        .collect();
    let block: f64 = heights.iter().sum();
    let mut y = match n.text_valign.as_str() {
        "top" => n.y,
        "bottom" => n.y + n.h - block,
        _ => n.y + (n.h - block) / 2.0,
    };
    let mut out = Vec::with_capacity(wrapped.len());
    for ((text, start), height) in wrapped.into_iter().zip(heights) {
        let max_size = line_max_size(n, &styles, &text, start);
        let segs = line_segments(&styles, &text, start);
        let widths: Vec<f64> = segs.iter().map(|(s, st)| m.text_width(s, &st.font(n))).collect();
        let total: f64 = widths.iter().sum();
        let mut x = match n.text_align.as_str() {
            "center" => n.x + (n.w - total) / 2.0,
            "right" => n.x + n.w - total,
            _ => n.x,
        };
        let mut runs = Vec::with_capacity(segs.len());
        for ((text, style), w) in segs.into_iter().zip(widths) {
            let size = style.size_in(n);
            let ry = y + (height - max_size) / 2.0 + 0.8 * (max_size - size);
            runs.push(LineRun { text, style, x, y: ry });
            x += w;
        }
        let baseline = y + (height - max_size) / 2.0 + 0.8 * max_size;
        out.push(Line { text, start, y, height, baseline, runs });
        y += height;
    }
    out
}

/// The size of a text's lines: the widest one, and all of them together.
/// Without a width to wrap at, lines break only where the text says so.
pub fn text_size(n: &Node, m: &mut (impl TextMeasure + ?Sized)) -> (f64, f64) {
    layout_text(n, m).iter().fold((0.0, 0.0), |(w, h): (f64, f64), line| {
        let wide = line.runs.iter().map(|r| m.text_width(&r.text, &r.style.font(n))).sum();
        (w.max(wide), h + line.height)
    })
}
