//! Bringing SVG artwork into the document.

use super::*;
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
        // Better to refuse artwork than to save a document that won't open.
        if !serde_json::to_string(&node).is_ok_and(|j| serde_json::from_str::<Node>(&j).is_ok()) {
            return Err("It has numbers in it that Ligma can't store.".to_string());
        }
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
