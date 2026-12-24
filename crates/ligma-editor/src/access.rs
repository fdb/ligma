//! Read access for native front ends, which look at the document directly
//! instead of through [`Engine::scene`]'s JSON.

use std::collections::BTreeSet;

use super::*;

impl Engine {
    /// Top-level nodes, back to front.
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn node(&self, id: u32) -> Option<&Node> {
        find_node(&self.nodes, id)
    }

    /// The container holding a node, or `None` at the top level.
    pub fn parent(&self, id: u32) -> Option<&Node> {
        parent_of(&self.nodes, id)
    }

    pub fn selection(&self) -> &[u32] {
        &self.selection
    }

    /// The selected node, when exactly one is selected.
    pub fn selected(&self) -> Option<&Node> {
        match self.selection[..] {
            [id] => self.node(id),
            _ => None,
        }
    }

    pub fn tool(&self) -> &'static str {
        self.tool.as_str()
    }

    pub fn pan(&self) -> (f64, f64) {
        (self.pan_x, self.pan_y)
    }

    /// The node whose text or name an inline editor is showing.
    pub fn editing_node(&self) -> Option<u32> {
        self.editing
    }

    /// Whether a pointer drag is changing something right now.
    pub fn dragging(&self) -> bool {
        !matches!(self.drag, Drag::None)
            || self.path_edit.as_ref().is_some_and(|p| !matches!(p.drag, PathDrag::None))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() || (!self.edited && self.settled != self.selection)
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Selects several nodes at once.
    pub fn set_selection(&mut self, ids: &[u32]) {
        self.selection = ids.iter().copied().filter(|&id| find_node(&self.nodes, id).is_some()).collect();
        self.touch();
    }

    /// Selects every unlocked sibling of the selection, or every unlocked
    /// top-level node.
    pub fn select_all(&mut self) {
        let list = self
            .selection
            .first()
            .and_then(|&id| parent_of(&self.nodes, id))
            .map_or(&self.nodes, |p| &p.children);
        self.selection = list.iter().filter(|n| n.visible && !n.locked).map(|n| n.id).collect();
        self.touch();
    }

    /// Centers and fits the selection in a viewport, or the whole document
    /// when nothing is selected.
    pub fn zoom_to_selection(&mut self, vw: f64, vh: f64) {
        let Some((x, y, x2, y2)) = self.selection_bbox(&self.selection) else {
            return self.zoom_to_fit(vw, vh);
        };
        let margin = 64.0;
        let (w, h) = ((x2 - x).max(1.0), (y2 - y).max(1.0));
        self.zoom = ((vw - margin * 2.0) / w).min((vh - margin * 2.0) / h).clamp(0.02, 16.0);
        self.pan_x = (vw - w * self.zoom) / 2.0 - x * self.zoom;
        self.pan_y = (vh - h * self.zoom) / 2.0 - y * self.zoom;
        self.touch();
    }

    /// Content hashes of every image the document uses.
    pub fn image_keys(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        collect_images(&self.nodes, &mut out);
        out
    }

    /// Content hashes of every image among the copied nodes.
    pub fn clipboard_image_keys(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        collect_images(&self.clipboard, &mut out);
        out
    }
}

fn collect_images(list: &[Node], out: &mut BTreeSet<String>) {
    for n in list {
        if !n.image.is_empty() {
            out.insert(n.image.clone());
        }
        collect_images(&n.children, out);
    }
}
