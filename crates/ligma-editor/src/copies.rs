//! Duplicating layers, and carrying a look from one layer to others.

use super::*;

/// Room left between a frame and its duplicate.
const FRAME_GAP: f64 = 40.0;

/// The last duplicates made, and where the first of them came from.
pub(super) struct Copied {
    ids: Vec<u32>,
    from: (f64, f64),
}

impl Engine {
    /// Duplicates the selection in place, each copy right above its layer,
    /// and selects the copies.
    pub(super) fn copy_in_place(&mut self) {
        let mut ids = Vec::new();
        for id in self.tops() {
            let Some(path) = path_to(&self.nodes, id) else { continue };
            let index = *path.last().unwrap();
            let list = list_at(&mut self.nodes, &path);
            let mut copy = list[index].clone();
            assign_fresh_ids(&mut copy, &mut self.next_id);
            ids.push(copy.id);
            list.insert(index + 1, copy);
        }
        let first = ids.first().and_then(|&id| find_node(&self.nodes, id));
        self.copied = first.map(|n| Copied { ids: ids.clone(), from: (n.x, n.y) });
        self.selection = ids;
    }

    /// Duplicates the selection. Copies that were moved into place are
    /// repeated at the same distance, so that one well placed copy makes a
    /// row.
    pub fn duplicate_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        let tops = self.tops();
        let again = self.copied.as_ref().filter(|c| c.ids == tops).and_then(|c| {
            let n = find_node(&self.nodes, *c.ids.first()?)?;
            Some((n.x - c.from.0, n.y - c.from.1))
        });
        let (dx, dy) = again
            .filter(|&d| d != (0.0, 0.0))
            .or_else(|| self.beside_frames(&tops))
            .unwrap_or((16.0, 16.0));
        self.snapshot_now();
        self.copy_in_place();
        for id in self.selection.clone() {
            if let Some(n) = find_node_mut(&mut self.nodes, id) {
                shift_subtree(n, dx, dy);
            }
        }
        recompute_group_bounds(&mut self.nodes);
        self.touch();
    }

    /// How far to the right copies of top-level frames find a free spot.
    fn beside_frames(&self, ids: &[u32]) -> Option<(f64, f64)> {
        let is_frame = |n: &Node| matches!(n.kind, NodeKind::Frame | NodeKind::Component);
        let top = |id: &u32| self.nodes.iter().find(|n| n.id == *id).is_some_and(is_frame);
        if !ids.iter().all(top) {
            return None;
        }
        let (x, y, x2, y2) = self.selection_bbox(ids)?;
        let step = x2 - x + FRAME_GAP;
        let taken = |dx: f64| {
            self.nodes.iter().any(|n| is_frame(n) && n.visible && n.intersects(x + dx, y, x2 - x, y2 - y))
        };
        (1..=self.nodes.len() + 1).map(|i| step * i as f64).find(|&dx| !taken(dx)).map(|dx| (dx, 0.0))
    }

    /// Pastes the copied layers exactly where they were copied from.
    pub fn paste_in_place(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        self.snapshot_now();
        let mut copies = self.clipboard.clone();
        let mut ids = Vec::new();
        for copy in &mut copies {
            assign_fresh_ids(copy, &mut self.next_id);
            ids.push(copy.id);
        }
        // Back into the frame they lie in, unless they are frames.
        for copy in copies {
            let (cx, cy) = copy.center();
            let frame = match copy.kind {
                NodeKind::Frame | NodeKind::Component => None,
                _ => self.frame_at(cx, cy),
            };
            match frame.and_then(|id| find_node_mut(&mut self.nodes, id)) {
                Some(f) => f.children.push(copy),
                None => self.nodes.push(copy),
            }
        }
        self.selection = ids;
        self.touch();
    }

    /// The topmost open frame at a world point.
    fn frame_at(&self, x: f64, y: f64) -> Option<u32> {
        let holds = |f: &&Node| {
            matches!(f.kind, NodeKind::Frame | NodeKind::Component) && f.visible && !f.locked && f.contains(x, y)
        };
        self.nodes.iter().rev().find(holds).map(|f| f.id)
    }

    /// Remembers how the first selected layer looks.
    pub fn copy_style(&mut self) {
        let first = self.selection.first().and_then(|&id| find_node(&self.nodes, id));
        if let Some(n) = first {
            self.style = Some(Node { children: Vec::new(), points: Vec::new(), inner: Vec::new(), ..n.clone() });
        }
    }

    pub fn can_paste_style(&self) -> bool {
        self.style.is_some() && !self.selection.is_empty()
    }

    /// Gives the selected layers the remembered look: paints, strokes and
    /// effects, and between texts the type too.
    pub fn paste_style(&mut self) {
        let Some(from) = self.style.clone() else { return };
        if self.selection.is_empty() {
            return;
        }
        self.snapshot_now();
        for id in self.selection.clone() {
            let Some(n) = find_node_mut(&mut self.nodes, id) else { continue };
            n.opacity = from.opacity;
            n.blend_mode.clone_from(&from.blend_mode);
            n.shadows.clone_from(&from.shadows);
            n.blur = from.blur;
            // A group has no paints of its own, and an image none by default.
            if from.kind != NodeKind::Group && n.kind != NodeKind::Group {
                if from.kind != NodeKind::Image && n.kind != NodeKind::Image {
                    n.fills.clone_from(&from.fills);
                }
                n.strokes.clone_from(&from.strokes);
                n.stroke_weight = from.stroke_weight;
                n.stroke_cap = from.stroke_cap;
                n.stroke_join = from.stroke_join;
                n.miter_limit = from.miter_limit;
                n.dashes.clone_from(&from.dashes);
                n.dash_offset = from.dash_offset;
            }
            let has_corners = |k| matches!(k, NodeKind::Rect | NodeKind::Frame | NodeKind::Component | NodeKind::Image);
            if has_corners(from.kind) && has_corners(n.kind) {
                n.corner_radius = from.corner_radius;
                n.corner_radii = from.corner_radii;
            }
            if from.kind == NodeKind::Text && n.kind == NodeKind::Text {
                n.font_family.clone_from(&from.font_family);
                n.font_size = from.font_size;
                n.font_weight = from.font_weight;
                n.line_height = from.line_height;
                n.letter_spacing = from.letter_spacing;
                n.text_align.clone_from(&from.text_align);
            }
            self.refit(id);
        }
        self.touch();
    }
}
