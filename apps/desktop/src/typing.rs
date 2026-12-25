//! Typing on the canvas. The text stays drawn by the engine, so it looks the
//! same while it is edited; this adds the caret, the selection, and the
//! mapping between the pointer and characters. A text field out of sight
//! takes the keys, which brings the system's shortcuts and input methods.

use ligma_render::text::{Line, layout_text};
use ligma_render::typeset::Typesetter;
use ligma_render::{Affine, Bounds, Node, NodeKind, Outline, Paint, Painter, RoundedRect, rotate_point};
use rune::{Key, KeyEvent, TextEdit, Tx};

use crate::app::State;
use crate::painter::Measure;

pub const KEY: &str = "canvas-text";

pub struct Typing {
    pub id: u32,
    pub edit: TextEdit,
    /// Whether this session has started its undo step.
    changed: bool,
    /// The end of the selection the pointer went down on.
    grab: usize,
    /// The column that up and down aim for, in document units.
    column: Option<f64>,
}

impl State {
    pub fn start_typing(&mut self, id: u32, tx: &mut Tx) {
        self.open_text(id);
        if self.typing.is_some() {
            tx.focus(KEY, false);
        }
    }

    pub fn open_text(&mut self, id: u32) {
        let Some(n) = self.engine.node(id).filter(|n| n.kind == NodeKind::Text && !n.locked) else { return };
        let mut edit = TextEdit::new(n.text.clone());
        edit.set_selection(0, edit.text.len());
        self.engine.select(id, false);
        self.typing = Some(Typing { id, edit, changed: false, grab: 0, column: None });
    }

    /// Ends the session as one undo step. A text left empty is removed, as
    /// nothing would show where it is.
    pub fn end_typing(&mut self) {
        let Some(t) = self.typing.take() else { return };
        if t.changed {
            self.engine.commit_edit();
        }
        if t.edit.text.is_empty() && self.engine.node(t.id).is_some() {
            self.engine.select(t.id, false);
            self.engine.delete_selection();
        }
    }

    /// The field's text changed.
    pub fn typed(&mut self) {
        let Some(t) = &mut self.typing else { return };
        if self.engine.node(t.id).is_none_or(|n| n.text == t.edit.text) {
            return;
        }
        if !t.changed {
            self.engine.begin_edit();
            t.changed = true;
        }
        t.column = None;
        self.engine.set_text_live(t.id, &t.edit.text);
    }

    fn typing_layout(&self) -> Option<(&Typing, &Node, Vec<Line>)> {
        let t = self.typing.as_ref()?;
        let n = self.engine.node(t.id)?;
        let lines = layout_text(n, &mut Measure(&mut self.cache.borrow_mut().type_));
        Some((t, n, lines))
    }

    /// The byte offset nearest to a point of the canvas.
    fn text_at(&self, sx: f64, sy: f64) -> Option<usize> {
        let (_, n, lines) = self.typing_layout()?;
        let (x, y) = self.to_world(sx, sy);
        let (cx, cy) = n.center();
        let (x, y) = rotate_point(x, y, cx, cy, -n.rotation);
        let line = lines.iter().find(|l| y < l.y + l.height).or(lines.last())?;
        let c = nearest(line, x, n, &mut self.cache.borrow_mut().type_);
        Some(byte_of(&n.text, line.start + c))
    }

    /// Whether a point of the canvas is on the text being edited.
    pub fn over_typing(&self, sx: f64, sy: f64) -> bool {
        let (x, y) = self.to_world(sx, sy);
        self.typing.as_ref().and_then(|t| self.engine.node(t.id)).is_some_and(|n| n.contains(x, y))
    }

    pub fn press_text(&mut self, sx: f64, sy: f64, clicks: u32, shift: bool) {
        let Some(at) = self.text_at(sx, sy) else { return };
        let Some(t) = &mut self.typing else { return };
        t.column = None;
        match clicks {
            0 | 1 => {
                t.grab = if shift { t.edit.range().0 } else { at };
                t.edit.set_selection(t.grab, at);
            }
            2 => {
                let (a, b) = word(&t.edit.text, at);
                t.grab = a;
                t.edit.set_selection(a, b);
            }
            _ => {
                t.grab = 0;
                t.edit.set_selection(0, t.edit.text.len());
            }
        }
    }

    pub fn drag_text(&mut self, sx: f64, sy: f64) {
        let Some(at) = self.text_at(sx, sy) else { return };
        if let Some(t) = &mut self.typing {
            t.edit.set_selection(t.grab, at);
        }
    }

    /// Keys the hidden field can't handle, because it doesn't know how the
    /// text is laid out.
    pub fn typing_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let up = match ev.key {
            Key::Escape => {
                self.end_typing();
                tx.blur();
                return true;
            }
            Key::Command(c @ ('b' | 'i')) if !ev.mods.alt && !ev.mods.shift => {
                if let Some(id) = self.typing.as_ref().map(|t| t.id) {
                    self.toggle_style(&[id], if c == 'b' { "bold" } else { "italic" });
                }
                return true;
            }
            Key::Up => true,
            Key::Down => false,
            Key::Home | Key::End if !ev.mods.cmd => return self.line_edge(ev.key == Key::Home, ev.mods.shift),
            Key::Left | Key::Right if ev.mods.cmd && cfg!(target_os = "macos") => {
                return self.line_edge(ev.key == Key::Left, ev.mods.shift);
            }
            _ => {
                if let Some(t) = &mut self.typing {
                    t.column = None;
                }
                return false;
            }
        };
        let Some((t, n, lines)) = self.typing_layout() else { return false };
        let focus = t.edit.focus;
        let (to, column) = {
            let type_ = &mut self.cache.borrow_mut().type_;
            let c = n.text[..focus.min(n.text.len())].chars().count();
            let i = line_of(&lines, c);
            let x = t.column.unwrap_or_else(|| offset_x(&lines[i], c - lines[i].start, n, type_));
            let to = if ev.mods.cmd {
                if up { 0 } else { n.text.len() }
            } else {
                match if up { i.checked_sub(1) } else { Some(i + 1).filter(|&j| j < lines.len()) } {
                    Some(j) => byte_of(&n.text, lines[j].start + nearest(&lines[j], x, n, type_)),
                    None if up => 0,
                    None => n.text.len(),
                }
            };
            (to, x)
        };
        if let Some(t) = &mut self.typing {
            let from = if ev.mods.shift { t.edit.anchor } else { to };
            t.edit.set_selection(from, to);
            t.column = Some(column);
        }
        true
    }

    /// Moves to the start or end of the line the caret is on.
    fn line_edge(&mut self, start: bool, extend: bool) -> bool {
        let Some((t, n, lines)) = self.typing_layout() else { return false };
        let c = n.text.get(..t.edit.focus).map_or(0, |s| s.chars().count());
        let line = &lines[line_of(&lines, c)];
        let to = byte_of(&n.text, line.start + if start { 0 } else { line.text.chars().count() });
        if let Some(t) = &mut self.typing {
            let from = if extend { t.edit.anchor } else { to };
            t.edit.set_selection(from, to);
            t.column = None;
        }
        true
    }

    /// The characters a style button applies to: the selection while typing,
    /// or the whole text. As start and length.
    pub fn styled_range(&self, id: u32) -> Option<(usize, usize)> {
        let text = &self.engine.node(id)?.text;
        if let Some(t) = self.typing.as_ref().filter(|t| t.id == id) {
            let (a, b) = t.edit.range();
            if a != b && b <= text.len() {
                let start = text[..a].chars().count();
                return Some((start, text[a..b].chars().count()));
            }
        }
        Some((0, text.chars().count()))
    }

    /// Whether every character a style button applies to has a style.
    pub fn is_styled(&self, id: u32, style: &str) -> bool {
        let (Some(n), Some((start, len))) = (self.engine.node(id), self.styled_range(id)) else { return false };
        let styles = ligma_render::text::char_styles(n);
        len > 0 && styles.iter().skip(start).take(len).all(|c| if style == "bold" { c.weight_in(n) >= 600 } else { c.italic })
    }

    /// The characters selected while typing, if only some are. As start and
    /// length.
    pub fn selected_characters(&self) -> Option<(usize, usize)> {
        let t = self.typing.as_ref()?;
        let (a, b) = t.edit.range();
        if a == b { None } else { self.styled_range(t.id) }
    }

    /// Bold or italic, on the selected characters or whole texts.
    pub fn toggle_style(&mut self, ids: &[u32], style: &str) {
        let on = !ids.iter().all(|&id| self.is_styled(id, style));
        self.keep_typed();
        let ranges: Vec<_> = ids.iter().filter_map(|&id| Some((id, self.styled_range(id)?))).collect();
        self.engine.together(|e| {
            for (id, (start, len)) in ranges {
                e.set_span_style(id, start, len, style, on);
            }
        });
    }

    /// Makes what was typed so far an undo step of its own.
    pub fn keep_typed(&mut self) {
        if let Some(t) = &mut self.typing
            && std::mem::take(&mut t.changed)
        {
            self.engine.commit_edit();
        }
    }

    /// Runs a style change as an undo step of its own, between the typing
    /// before and after it.
    pub fn restyle(&mut self, id: u32, f: impl FnOnce(&mut ligma_editor::Engine, usize, usize)) {
        let Some((start, len)) = self.styled_range(id) else { return };
        self.keep_typed();
        f(&mut self.engine, start, len);
    }

    /// Draws the selection and caret over the document.
    pub fn draw_typing(&self, p: &mut dyn Painter, type_: &mut Typesetter) {
        let Some(t) = &self.typing else { return };
        let Some(n) = self.engine.node(t.id) else { return };
        let lines = layout_text(n, &mut Measure(type_));
        let ((px, py), z) = (self.engine.pan(), self.engine.zoom());
        let (cx, cy) = n.center();
        p.push_transform(Affine { a: z, d: z, e: px, f: py, ..Affine::IDENTITY });
        p.push_transform(Affine::rotate_about(n.rotation, cx, cy));
        let (a, b) = t.edit.range();
        let char_at = |byte: usize| n.text.get(..byte).map_or(0, |s| s.chars().count());
        let (from, to) = (char_at(a), char_at(b));
        let flat = Bounds { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        let mut bar = |x: f64, w: f64, l: &Line, css: &str, alpha: f64| {
            let r = RoundedRect::new(x, l.y, w, l.height, 0.0);
            p.fill(Outline::Rect(r), &Paint::solid(css, 1.0), flat, alpha);
        };
        for l in &lines {
            let end = l.start + l.text.chars().count();
            if from == to || from > end || to < l.start {
                continue;
            }
            let x0 = offset_x(l, from.max(l.start) - l.start, n, type_);
            let x1 = offset_x(l, to.min(end) - l.start, n, type_);
            // A selected line break shows as a sliver, so empty lines do too.
            let more = if to > end { 4.0 / z } else { 0.0 };
            bar(x0, x1 - x0 + more, l, "#0ea5e9", 0.25);
        }
        if from == to
            && let Some(l) = lines.get(line_of(&lines, from))
        {
            let w = 1.5 / z;
            bar(offset_x(l, from - l.start, n, type_) - w / 2.0, w, l, "#0284c7", 1.0);
        }
        p.pop();
        p.pop();
    }

    /// Where input methods should put their window: the caret, in canvas
    /// points.
    pub fn caret_point(&self) -> (f64, f64) {
        let Some((t, n, lines)) = self.typing_layout() else { return (0.0, 0.0) };
        let c = n.text.get(..t.edit.focus).map_or(0, |s| s.chars().count());
        let Some(l) = lines.get(line_of(&lines, c)) else { return (0.0, 0.0) };
        let x = offset_x(l, c - l.start, n, &mut self.cache.borrow_mut().type_);
        let (cx, cy) = n.center();
        let (x, y) = rotate_point(x, l.y, cx, cy, n.rotation);
        let ((px, py), z) = (self.engine.pan(), self.engine.zoom());
        (x * z + px, y * z + py)
    }
}

/// The line a character offset is on. A space the wrapping dropped belongs to
/// the end of the line before it.
fn line_of(lines: &[Line], c: usize) -> usize {
    lines.iter().rposition(|l| l.start <= c).unwrap_or(0)
}

/// The x position before the `c`-th character of a line.
fn offset_x(line: &Line, c: usize, n: &Node, type_: &mut Typesetter) -> f64 {
    let mut left = c;
    let mut end = match n.text_align.as_str() {
        "center" => n.x + n.w / 2.0,
        "right" => n.x + n.w,
        _ => n.x,
    };
    for run in &line.runs {
        let count = run.text.chars().count();
        if left <= count {
            let head: String = run.text.chars().take(left).collect();
            return run.x + type_.width(&head, &run.style.font(n));
        }
        left -= count;
        end = run.x + type_.width(&run.text, &run.style.font(n));
    }
    end
}

/// The gap between characters of a line nearest to `x`.
fn nearest(line: &Line, x: f64, n: &Node, type_: &mut Typesetter) -> usize {
    let count = line.text.chars().count();
    (0..=count)
        .map(|c| (c, (offset_x(line, c, n, type_) - x).abs()))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0, |(c, _)| c)
}

fn byte_of(text: &str, c: usize) -> usize {
    text.char_indices().nth(c).map_or(text.len(), |(i, _)| i)
}

/// The run of letters, or of anything else, around a byte offset.
fn word(text: &str, at: usize) -> (usize, usize) {
    let kind = |c: char| if c.is_alphanumeric() || c == '_' { 0 } else if c.is_whitespace() { 1 } else { 2 };
    let Some(k) = text[at..].chars().next().or_else(|| text[..at].chars().next_back()).map(kind) else {
        return (at, at);
    };
    let start = text[..at].char_indices().rev().take_while(|(_, c)| kind(*c) == k).last().map_or(at, |(i, _)| i);
    let end = text[at..].char_indices().find(|(_, c)| kind(*c) != k).map_or(text.len(), |(i, _)| at + i);
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::word;

    #[test]
    fn a_double_click_takes_the_word_under_it() {
        assert_eq!(word("one two, three", 5), (4, 7));
        assert_eq!(word("one two", 7), (4, 7));
        assert_eq!(word("één", 2), (0, 5));
        assert_eq!(word("", 0), (0, 0));
    }
}
