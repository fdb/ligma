//! Finding, selecting and measuring layers.

use super::*;

/// Containers whose layers can be selected one level down.
fn holds_layers(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Frame | NodeKind::Component | NodeKind::Group | NodeKind::Bool)
}

impl Engine {
    fn clickable(&self, n: &Node, x: f64, y: f64) -> bool {
        n.visible && !n.locked && self.node_hit(n, x, y)
    }

    /// The layer a click selects. Once someone is working inside a group,
    /// its other layers can be clicked directly, without going in again.
    pub(super) fn hit_near(&self, x: f64, y: f64) -> Option<u32> {
        let top = self.hit_test(x, y)?;
        let mut inside = self.selection.first().and_then(|&id| parent_of(&self.nodes, id));
        while let Some(p) = inside.filter(|p| p.id == top || is_within(&self.nodes, top, p.id)) {
            if let Some(n) = p.children.iter().rev().find(|n| self.clickable(n, x, y)) {
                return Some(n.id);
            }
            inside = parent_of(&self.nodes, p.id);
        }
        Some(top)
    }

    /// The innermost layer under a world point, however deep it sits.
    pub(super) fn deepest_at(&self, x: f64, y: f64) -> Option<u32> {
        fn walk(e: &Engine, list: &[Node], x: f64, y: f64) -> Option<u32> {
            for n in list.iter().rev().filter(|n| e.clickable(n, x, y)) {
                let clips = matches!(n.kind, NodeKind::Frame | NodeKind::Component);
                let inner = walk(e, &n.children, x, y);
                if inner.is_some() || !clips || n.children.is_empty() {
                    return inner.or(Some(n.id));
                }
            }
            None
        }
        walk(self, &self.nodes, x, y)
    }

    /// Selects what is inside the selected containers. Returns false when
    /// there is nothing to go into.
    pub fn select_children(&mut self) -> bool {
        let inside: Vec<u32> = self
            .tops()
            .iter()
            .filter_map(|&id| find_node(&self.nodes, id))
            .filter(|n| holds_layers(n))
            .flat_map(|n| &n.children)
            .filter(|n| n.visible && !n.locked)
            .map(|n| n.id)
            .collect();
        self.go_to(inside)
    }

    /// Selects the containers the selection is in.
    pub fn select_parent(&mut self) -> bool {
        let mut up: Vec<u32> = Vec::new();
        for id in self.tops() {
            if let Some(p) = parent_of(&self.nodes, id) {
                if !up.contains(&p.id) {
                    up.push(p.id);
                }
            }
        }
        self.go_to(up)
    }

    /// Selects the next layer down in the layer list, or the next one up,
    /// going around at the end.
    pub fn select_sibling(&mut self, down: bool) -> bool {
        let at = if down { self.tops().first().copied() } else { self.tops().last().copied() };
        let list = at.and_then(|id| parent_of(&self.nodes, id)).map_or(&self.nodes, |p| &p.children);
        let open: Vec<u32> = list.iter().filter(|n| n.visible && !n.locked).map(|n| n.id).collect();
        let n = open.len();
        if n == 0 {
            return false;
        }
        let next = match at.and_then(|id| open.iter().position(|&o| o == id)) {
            Some(i) if down => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
            None => n - 1,
        };
        let id = open[next];
        self.go_to(vec![id])
    }

    fn go_to(&mut self, ids: Vec<u32>) -> bool {
        if ids.is_empty() {
            return false;
        }
        self.settle_selection();
        self.selection = ids;
        self.touch();
        true
    }

    /// The sizes of the gaps marked on the canvas right now.
    pub fn measured(&self) -> Vec<f64> {
        self.gaps.iter().map(|g| g.to - g.from).collect()
    }

    /// The distances from the selection to a layer, or to the frame around
    /// it when the pointer is on nothing else.
    pub(super) fn distances(&self, to: Option<u32>) -> Vec<Guide> {
        let Some(a) = self.selection_bbox(&self.selection) else { return Vec::new() };
        let to = to.filter(|id| !self.selection.contains(id));
        let around = || self.selection.first().and_then(|&id| parent_of(&self.nodes, id));
        let Some(b) = to.and_then(|id| find_node(&self.nodes, id)).or_else(around).map(Node::world_aabb) else {
            return Vec::new();
        };
        let mut out = gaps_between((a.0, a.2), (b.0, b.2), (a.1, a.3), (b.1, b.3), false);
        out.extend(gaps_between((a.1, a.3), (b.1, b.3), (a.0, a.2), (b.0, b.2), true));
        out
    }
}

/// The gaps along one axis between two spans that don't touch, or between
/// the edges of spans that overlap. The line crosses both boxes where they
/// share space across the axis, or else starts from the middle of `a`.
fn gaps_between(a: (f64, f64), b: (f64, f64), a_across: (f64, f64), b_across: (f64, f64), vertical: bool) -> Vec<Guide> {
    let (lo, hi) = (a_across.0.max(b_across.0), a_across.1.min(b_across.1));
    let pos = if lo < hi { (lo + hi) / 2.0 } else { (a_across.0 + a_across.1) / 2.0 };
    let spans = if a.1 <= b.0 {
        vec![(a.1, b.0)]
    } else if b.1 <= a.0 {
        vec![(b.1, a.0)]
    } else {
        vec![(a.0.min(b.0), a.0.max(b.0)), (a.1.min(b.1), a.1.max(b.1))]
    };
    spans
        .into_iter()
        .filter(|(from, to)| to - from > 0.01)
        .map(|(from, to)| Guide { vertical, pos, from, to })
        .collect()
}
