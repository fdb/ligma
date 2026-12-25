//! Bringing artwork from other files into the document.

use std::collections::BTreeSet;

use super::*;
use ligma_render::artwork::MAX_PAGES;
use ligma_render::svg_import::{import_svg, EmbeddedImage, Skipped};

/// What an import left for the caller to deal with.
pub struct Imported {
    /// The new layer, already selected.
    pub id: u32,
    /// Bitmaps the artwork uses, to store under their hash.
    pub images: Vec<EmbeddedImage>,
    /// What the document can't hold, for telling the user.
    pub skipped: Vec<Skipped>,
}

impl Engine {
    /// Adds an SVG's artwork as one layer named `name`, with its page
    /// centered on a world point, as a single undo step. It lands inside
    /// the frame under that point, if there is one. Fails with a message
    /// for the user, leaving the document alone.
    pub fn import_svg(
        &mut self,
        svg: &str,
        name: &str,
        x: f64,
        y: f64,
        measure: &mut dyn TextMeasure,
    ) -> Result<Imported, String> {
        let art = import_svg(svg, measure)?;
        let mut node =
            art.node.ok_or_else(|| "This SVG has nothing in it that Ligma can show.".to_string())?;
        check_storable(&node)?;
        self.snapshot_now();
        self.path_edit = None;
        shift_subtree(&mut node, x - art.width / 2.0, y - art.height / 2.0);
        if node.name.is_empty() {
            node.name = name.to_string();
        }
        Names::default().fill_in(&mut node, &self.nodes);
        assign_fresh_ids(&mut node, &mut self.next_id);
        let id = node.id;
        self.nodes.push(node);
        self.reparent_dropped(&[id]);
        self.selection = vec![id];
        self.tool = Tool::Select;
        self.touch();
        Ok(Imported { id, images: art.images, skipped: art.skipped })
    }

    /// Adds the pages of a file as frames, in the arrangement they have, as
    /// a single undo step. They are centered on a world point, or stand
    /// beside everything else if that spot is taken, and come into view.
    /// Fails with a message for the user, leaving the document alone.
    pub fn import_pages(
        &mut self,
        mut pages: Vec<Node>,
        name: &str,
        (x, y): (f64, f64),
        (vw, vh): (f64, f64),
    ) -> Result<Vec<u32>, String> {
        let boxes = |list: &[Node]| {
            list.iter().map(Node::world_aabb).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
        };
        let around = boxes(&pages).ok_or_else(|| "There are no pages in it.".to_string())?;
        for page in &pages {
            check_storable(page)?;
        }
        let (w, h) = (around.2 - around.0, around.3 - around.1);
        let (mut left, mut top) = ((x - w / 2.0).round(), (y - h / 2.0).round());
        let taken = |b: (f64, f64, f64, f64)| b.0 < left + w && left < b.2 && b.1 < top + h && top < b.3;
        if self.nodes.iter().map(Node::world_aabb).any(taken) {
            if let Some(others) = boxes(&self.nodes) {
                (left, top) = ((others.2 + artboards::FRAME_GAP).round(), others.1.round());
            }
        }
        self.snapshot_now();
        self.path_edit = None;
        if let [page] = pages.as_mut_slice() {
            if page.name.is_empty() {
                page.name = name.to_string();
            }
        }
        let mut names = Names::default();
        for page in &mut pages {
            shift_subtree(page, left - around.0, top - around.1);
            names.fill_in(page, &self.nodes);
            assign_fresh_ids(page, &mut self.next_id);
        }
        let ids: Vec<u32> = pages.iter().map(|p| p.id).collect();
        self.nodes.append(&mut pages);
        self.selection = ids.clone();
        self.tool = Tool::Select;
        self.zoom_to_selection(vw, vh);
        self.touch();
        Ok(ids)
    }
}

/// Reads which pages of a file someone typed, such as `1-10, 12` or `5-`.
/// They count from 0 in the answer, in order. Fails with a message for the
/// user.
pub fn parse_pages(typed: &str, count: usize) -> Result<Vec<usize>, String> {
    let mut chosen = BTreeSet::new();
    let typed = typed.replace(['–', '—'], "-");
    let parts: Vec<&str> = typed.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()).collect();
    for part in parts {
        let page = |s: &str, none: usize| match s.trim() {
            "" => Ok(none),
            s => s.parse::<usize>().map_err(|_| format!("“{part}” isn't a page or a range such as 1-10.")),
        };
        let (from, to) = match part.split_once('-') {
            Some(("", "")) => return Err("Type pages such as 1-10, 12.".to_string()),
            Some((from, to)) => (page(from, 1)?, page(to, count)?),
            None => (page(part, 1)?, page(part, 1)?),
        };
        let (from, to) = (from.min(to), from.max(to));
        if from == 0 || to > count {
            return Err(format!("This file has pages 1 to {count}."));
        }
        chosen.extend(from - 1..to);
    }
    match chosen.len() {
        0 => Err("Choose at least one page.".to_string()),
        n if n > MAX_PAGES => Err(format!("Ligma opens up to {MAX_PAGES} pages at a time.")),
        _ => Ok(chosen.into_iter().collect()),
    }
}

/// The shortest way to type pages, which count from 0 and are in order.
pub fn pages_text(pages: &[usize]) -> String {
    let runs = pages.chunk_by(|a, b| a + 1 == *b);
    let text = |run: &[usize]| match run {
        [one] => format!("{}", one + 1),
        [first, .., last] => format!("{}-{}", first + 1, last + 1),
        [] => String::new(),
    };
    runs.map(text).collect::<Vec<_>>().join(", ")
}

/// Better to refuse artwork than to save a document that won't open.
fn check_storable(node: &Node) -> Result<(), String> {
    match serde_json::to_string(node).map(|json| serde_json::from_str::<Node>(&json)) {
        Ok(Ok(_)) => Ok(()),
        _ => Err("It has numbers in it that Ligma can't store.".to_string()),
    }
}

/// Numbers unnamed layers the way drawing them would.
#[derive(Default)]
struct Names {
    counts: Vec<(NodeKind, usize)>,
}

impl Names {
    fn fill_in(&mut self, n: &mut Node, existing: &[Node]) {
        let i = self.counts.iter().position(|(k, _)| *k == n.kind).unwrap_or_else(|| {
            self.counts.push((n.kind, count_kind(existing, n.kind)));
            self.counts.len() - 1
        });
        self.counts[i].1 += 1;
        if n.name.is_empty() {
            n.name = match n.kind {
                NodeKind::Text => n.text.trim().chars().take(40).collect(),
                kind => format!("{} {}", kind_label(kind), self.counts[i].1),
            };
        }
        for c in &mut n.children {
            self.fill_in(c, existing);
        }
    }
}
