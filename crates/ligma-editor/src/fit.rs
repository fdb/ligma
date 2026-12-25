//! Text boxes that follow what is written in them.

use super::*;

impl Engine {
    /// Gives the engine the fonts it needs to size texts by. Without them,
    /// text boxes stay as they were drawn.
    pub fn set_measure(&mut self, measure: Box<dyn TextMeasure>) {
        self.measure = Some(measure);
    }

    /// Sets how a text's box follows its text: "fixed", "height" or "width".
    pub fn set_text_fit(&mut self, id: u32, fit: &str) {
        let fit = match fit {
            "fixed" => TextFit::Fixed,
            "height" => TextFit::Height,
            "width" => TextFit::Width,
            _ => return,
        };
        self.edit_text(id, |n| n.text_fit = fit);
    }

    /// Changes one text as one undo step, and its box along with it.
    pub(super) fn edit_text(&mut self, id: u32, change: impl FnOnce(&mut Node)) {
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            change(n);
        }
        self.refit(id);
        self.touch();
    }

    /// Changes the look of a range of characters. Spans are rebuilt from a
    /// style per character, so ranges may overlap in any way.
    pub(super) fn edit_span(&mut self, id: u32, start: usize, len: usize, change: impl Fn(&Node, &mut CharStyle)) {
        if len == 0 {
            return;
        }
        self.edit_text(id, |n| {
            let mut styles = char_styles(n);
            for c in styles.iter_mut().skip(start).take(len) {
                change(n, c);
            }
            n.spans = run_length_spans(&styles);
        });
    }

    /// Colors a range of characters while a color is being picked, within
    /// `begin_edit` and `commit_edit`.
    pub fn set_span_color_live(&mut self, id: u32, start: usize, len: usize, color: &str) {
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            let mut styles = char_styles(n);
            styles.iter_mut().skip(start).take(len).for_each(|c| c.color = color.to_string());
            n.spans = run_length_spans(&styles);
        }
        self.touch_doc();
        self.touch();
    }

    /// Sizes the selected texts again, after a font arrived that they were
    /// given here. Opening a document never changes it, so other texts keep
    /// the size they came with.
    pub fn fonts_changed(&mut self) {
        if self.edited {
            let mut changed = false;
            for id in self.selection.clone() {
                changed |= self.refit(id);
            }
            // Otherwise a font that only had to load would count as an edit,
            // and be saved as a version of its own.
            if changed {
                self.touch_doc();
            }
        }
        self.touch();
    }

    /// Sizes a layer's texts by what is in them, where they ask for it.
    /// Answers whether that changed anything.
    pub(super) fn refit(&mut self, id: u32) -> bool {
        let Some(m) = &mut self.measure else { return false };
        let Some(n) = find_node_mut(&mut self.nodes, id) else { return false };
        let changed = refit_subtree(n, m.as_mut());
        if changed {
            recompute_group_bounds(&mut self.nodes);
        }
        changed
    }
}

/// Changes what a text says. Until someone names the layer, it is called
/// after its text.
pub(super) fn rewrite(n: &mut Node, text: &str) {
    let numbered = n.name.strip_prefix("Text ").is_some_and(|i| i.parse::<u32>().is_ok());
    if numbered || title(&n.text).as_ref() == Some(&n.name) {
        if let Some(name) = title(text) {
            n.name = name;
        }
    }
    n.text = text.to_string();
}

/// The first line of a text, cut to what fits a list of layers.
fn title(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(line.chars().take(40).collect::<String>().trim_end().to_string())
}

fn refit_subtree(n: &mut Node, m: &mut dyn TextMeasure) -> bool {
    let mut changed = n.kind == NodeKind::Text && refit_text(n, m);
    for c in &mut n.children {
        changed |= refit_subtree(c, m);
    }
    changed
}

fn refit_text(n: &mut Node, m: &mut dyn TextMeasure) -> bool {
    if n.text_fit == TextFit::Fixed {
        return false;
    }
    let (w, h) = text_size(n, m);
    // A little width is left to click on while there is no text.
    let w = if n.text_fit == TextFit::Width { w.max(1.0) } else { n.w };
    if (w, h) == (n.w, n.h) {
        return false;
    }
    // The side the text is aligned to stays where it is, turned or not.
    let ax = match n.text_align.as_str() {
        "center" => 0.5,
        "right" => 1.0,
        _ => 0.0,
    };
    let ay = match n.text_valign.as_str() {
        "middle" => 0.5,
        "bottom" => 1.0,
        _ => 0.0,
    };
    let anchor = |n: &Node| {
        let (cx, cy) = n.center();
        rotate_point(n.x + n.w * ax, n.y + n.h * ay, cx, cy, n.rotation)
    };
    let was = anchor(n);
    (n.w, n.h) = (w, h);
    let now = anchor(n);
    n.x += was.0 - now.0;
    n.y += was.1 - now.1;
    true
}
