//! The editor engine.
//!
//! Owns the document (a tree of nodes; top-level order is z-order), the
//! camera, the active tool's state machine, selection, undo history, and
//! the editor canvas. The app forwards raw input events and reads scene
//! snapshots; it never mutates document state directly.
//!
//! Coordinates are absolute document space everywhere, including children
//! of groups — a group's rect is derived as the union of its children.

use serde::{Deserialize, Serialize};

use ligma_render::clip::*;
use ligma_render::geometry::*;
pub use ligma_render::model::*;
use ligma_render::painter::*;
use ligma_render::render::*;
use ligma_render::text::*;
use ligma_render::tree::*;

mod access;
mod overlay;
mod spacing;

// v3 adds the optional `rotation` field; v2 documents load through the
// same serde path (the field defaults to 0).
const DOC_VERSION: u32 = 3;
// ----- tools & interaction -----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Select,
    Frame,
    Rect,
    Ellipse,
    Text,
    Pen,
    Hand,
}

impl Tool {
    fn as_str(self) -> &'static str {
        match self {
            Tool::Select => "select",
            Tool::Frame => "frame",
            Tool::Rect => "rect",
            Tool::Ellipse => "ellipse",
            Tool::Text => "text",
            Tool::Pen => "pen",
            Tool::Hand => "hand",
        }
    }

    fn from_str(s: &str) -> Tool {
        match s {
            "frame" => Tool::Frame,
            "rect" => Tool::Rect,
            "ellipse" => Tool::Ellipse,
            "text" => Tool::Text,
            "pen" => Tool::Pen,
            "hand" => Tool::Hand,
            _ => Tool::Select,
        }
    }
}

/// Corner handles, clockwise from top-left.
/// Resize handles: four corners (drawn as squares) then four mid-edge
/// grab bands (top, right, bottom, left — invisible, the whole edge).
const HANDLES: [(f64, f64); 8] = [
    (0.0, 0.0),
    (1.0, 0.0),
    (1.0, 1.0),
    (0.0, 1.0),
    (0.5, 0.0),
    (1.0, 0.5),
    (0.5, 1.0),
    (0.0, 0.5),
];

enum Drag {
    None,
    Pan {
        last_x: f64,
        last_y: f64,
    },
    Draw {
        id: u32,
        ox: f64,
        oy: f64,
    },
    Move {
        starts: Vec<(u32, f64, f64)>,
        ox: f64,
        oy: f64,
        moved: bool,
        alt_copied: bool,
        /// The node hit at pointer-down: a click (no drag) on one node of
        /// a multi-selection narrows the selection to it on release.
        pressed: u32,
    },
    Resize {
        /// Clones of the selected nodes at drag start; live values are
        /// recomputed from these so repeated scaling never accumulates error.
        starts: Vec<Node>,
        bx: f64,
        by: f64,
        bw: f64,
        bh: f64,
        handle: usize,
        ox: f64,
        oy: f64,
    },
    /// Rotating the selection around its bounding box center (drag starts
    /// in the ring just outside a corner handle).
    Rotate {
        /// Clones at drag start; live values recompute from these so the
        /// angle never accumulates error.
        starts: Vec<Node>,
        cx: f64,
        cy: f64,
        a0: f64,
        moved: bool,
    },
    Marquee {
        ox: f64,
        oy: f64,
        cx: f64,
        cy: f64,
        /// 0 selects among root nodes; a frame id restricts the rubber
        /// band to that frame's children (drag started on its body).
        scope: u32,
    },
}

/// Vector edit mode: double-clicking a path exposes its anchors for
/// direct manipulation. Anchor selection is by index into `points`.
struct PathEdit {
    id: u32,
    selected: Vec<usize>,
    drag: PathDrag,
    /// Segment under the cursor (index of its leading anchor); shows the
    /// highlight and the midpoint insert dot.
    hover_seg: Option<usize>,
}

enum PathDrag {
    None,
    /// Moving every selected anchor. Positions are recomputed from the
    /// drag-start clones so snapping never accumulates drift.
    Anchors { starts: Vec<(usize, Anchor)>, ox: f64, oy: f64, moved: bool },
    /// Dragging one control handle; `broken` (alt) frees it from its
    /// mirror, otherwise the opposite handle stays collinear.
    Handle { idx: usize, out: bool, broken: bool, moved: bool },
    /// Scaling the selected anchors by a corner of their bounding box;
    /// the opposite corner stays fixed.
    BoxScale {
        starts: Vec<(usize, Anchor)>,
        bx: f64,
        by: f64,
        bx2: f64,
        by2: f64,
        handle: usize,
        moved: bool,
    },
    /// Rotating the selected anchors around their bounding box center.
    BoxRotate { starts: Vec<(usize, Anchor)>, cx: f64, cy: f64, a0: f64, moved: bool },
    /// Rubber-band selecting anchors.
    Marquee { ox: f64, oy: f64, cx: f64, cy: f64 },
}

/// Screen-space grab radius for anchors and handle dots.
const ANCHOR_GRAB: f64 = 8.0;

/// Bounding box of the selected anchor points (handles excluded).
/// None unless at least two distinct anchors are selected.
fn anchors_bbox(n: &Node, selected: &[usize]) -> Option<(f64, f64, f64, f64)> {
    if selected.len() < 2 {
        return None;
    }
    let mut bbox: Option<(f64, f64, f64, f64)> = None;
    for &i in selected {
        if let Some(a) = n.points.get(i) {
            bbox = Some(match bbox {
                None => (a.x, a.y, a.x, a.y),
                Some((bx, by, bx2, by2)) => {
                    (bx.min(a.x), by.min(a.y), bx2.max(a.x), by2.max(a.y))
                }
            });
        }
    }
    bbox.filter(|(bx, by, bx2, by2)| bx2 > bx || by2 > by)
}

fn nearest_anchor(points: &[Anchor], x: f64, y: f64, grab: f64) -> Option<usize> {
    points
        .iter()
        .enumerate()
        .map(|(i, a)| (i, (a.x - x).hypot(a.y - y)))
        .filter(|&(_, d)| d <= grab)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// An in-progress pen path. Lives outside the document until committed,
/// so undo treats the whole path as one step.
struct PenState {
    anchors: Vec<Anchor>,
    /// Pointer position in world space, for the rubber-band preview.
    cur: (f64, f64),
    /// Dragging out the last anchor's handles (click-drag = smooth point).
    dragging: bool,
}

// ----- document & persistence -----

#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    nodes: Vec<Node>,
    next_id: u32,
}

/// The v1 document format: flat nodes with a single `fill` color string.
mod v1 {
    use serde::Deserialize;

    #[derive(Deserialize)]
    pub struct Document {
        pub nodes: Vec<Node>,
        pub next_id: u32,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Node {
        pub id: u32,
        pub name: String,
        pub kind: String,
        pub x: f64,
        pub y: f64,
        pub w: f64,
        pub h: f64,
        pub fill: String,
        pub opacity: f64,
        pub corner_radius: f64,
        pub text: String,
        pub font_size: f64,
    }
}

/// Parses JSON nested deeper than serde_json allows by default, which layers
/// grouped some 60 times over already are. The limit here is far past any
/// real document, and stops input that would exhaust the stack.
fn parse_deep(json: &str) -> Option<serde_json::Value> {
    const MAX_DEPTH: usize = 400;
    let (mut depth, mut in_text, mut escaped) = (0_usize, false, false);
    for b in json.bytes() {
        match b {
            _ if escaped => escaped = false,
            b'\\' if in_text => escaped = true,
            b'"' => in_text = !in_text,
            b'[' | b'{' if !in_text => depth += 1,
            b']' | b'}' if !in_text => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth > MAX_DEPTH {
            return None;
        }
    }
    let mut de = serde_json::Deserializer::from_str(json);
    de.disable_recursion_limit();
    let value = serde::Deserialize::deserialize(&mut de).ok()?;
    de.end().ok()?;
    Some(value)
}

/// Reads a document, migrating older formats forward as needed.
fn read_document(json: &str) -> Option<Document> {
    let value = parse_deep(json)?;
    let version = value.get("version").and_then(|v| v.as_u64()).unwrap_or(1);
    if version >= 2 {
        serde_json::from_value(value).ok()
    } else {
        serde_json::from_value(value).ok().map(migrate_v1)
    }
}

fn migrate_v1(doc: v1::Document) -> Document {
    let nodes = doc
        .nodes
        .into_iter()
        .map(|n| Node {
            id: n.id,
            name: n.name,
            kind: match n.kind.as_str() {
                "frame" => NodeKind::Frame,
                "ellipse" => NodeKind::Ellipse,
                "text" => NodeKind::Text,
                _ => NodeKind::Rect,
            },
            x: n.x,
            y: n.y,
            w: n.w,
            h: n.h,
            rotation: 0.0,
            visible: true,
            locked: false,
            fills: vec![Paint::solid(&n.fill, 1.0)],
            strokes: Vec::new(),
            stroke_weight: 1.0,
            opacity: n.opacity,
            blend_mode: default_blend_mode(),
            corner_radius: n.corner_radius,
            text: n.text,
            font_size: n.font_size,
            font_family: default_font_family(),
            text_align: default_text_align(),
            text_valign: default_text_valign(),
            image: String::new(),
            points: Vec::new(),
            closed: false,
            inner: Vec::new(),
            spans: Vec::new(),
            component: 0,
            bool_op: String::new(),
            export_presets: Vec::new(),
            children: Vec::new(),
        })
        .collect();
    Document { version: DOC_VERSION, nodes, next_id: doc.next_id }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SceneInfo<'a> {
    nodes: &'a [Node],
    selection: &'a [u32],
    hovered: Option<u32>,
    tool: &'static str,
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
    /// Id of the path in vector-edit mode, if any.
    path_edit: Option<u32>,
    generation: u32,
    doc_generation: u32,
}

/// A snap guide produced while dragging: a vertical or horizontal line in
/// world space, spanning the snapped boxes.
struct Guide {
    vertical: bool,
    pos: f64,
    from: f64,
    to: f64,
}

/// Picks the shorter of an alignment and an equal-spacing move. Drops the
/// alignment, and with it its guide, when the spacing move wins.
fn nearest_snap(align: &mut Option<(f64, f64, f64, f64)>, space: Option<f64>) -> f64 {
    let aligned = align.map(|a| a.0);
    match (aligned, space) {
        (Some(a), Some(s)) if a.abs() <= s.abs() + 1e-6 => a,
        (_, Some(s)) => {
            *align = None;
            s
        }
        (a, None) => a.unwrap_or(0.0),
    }
}

/// Undo steps kept however large the document is.
const MIN_UNDO_STEPS: usize = 20;
/// Approximate bytes of undo history kept beyond that.
const MAX_UNDO_WEIGHT: usize = 256 << 20;

/// One entry of the undo history.
struct Step {
    /// The document to go back to, or `None` if only the selection changed.
    nodes: Option<Vec<Node>>,
    selection: Vec<u32>,
}

impl Step {
    fn weight(&self) -> usize {
        std::mem::size_of::<Step>()
            + self.selection.len() * std::mem::size_of::<u32>()
            + self.nodes.as_deref().map_or(0, doc_weight)
    }
}

/// Roughly how many bytes a copy of these nodes takes.
fn doc_weight(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|n| {
            let anchors = n.points.len() + n.inner.iter().map(Vec::len).sum::<usize>();
            std::mem::size_of::<Node>()
                + 256 // short strings and paints
                + n.text.len()
                + anchors * std::mem::size_of::<Anchor>()
                + doc_weight(&n.children)
        })
        .sum()
}

pub struct Engine {
    nodes: Vec<Node>,
    next_id: u32,
    selection: Vec<u32>,
    hovered: Option<u32>,
    tool: Tool,
    pan_x: f64,
    pan_y: f64,
    zoom: f64,
    drag: Drag,
    pen: Option<PenState>,
    path_edit: Option<PathEdit>,
    guides: Vec<Guide>,
    /// Equal gaps around the dragged layers, each a line across the gap.
    gaps: Vec<Guide>,
    editing: Option<u32>,
    pending_undo: Option<Vec<Node>>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The selection as the undo history last knew it.
    settled: Vec<u32>,
    /// An edit was recorded since; the selection it left belongs to it.
    edited: bool,
    clipboard: Vec<Node>,
    generation: u32,
    doc_generation: u32,
}

impl Engine {
    pub fn new() -> Engine {
        Engine {
            nodes: Vec::new(),
            next_id: 1,
            selection: Vec::new(),
            hovered: None,
            tool: Tool::Select,
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
            drag: Drag::None,
            pen: None,
            path_edit: None,
            guides: Vec::new(),
            gaps: Vec::new(),
            editing: None,
            pending_undo: None,
            undo: Vec::new(),
            redo: Vec::new(),
            settled: Vec::new(),
            edited: false,
            clipboard: Vec::new(),
            generation: 0,
            doc_generation: 0,
        }
    }

    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// Bumped only by document mutations (never hover/selection/camera);
    /// the autosave debounce keys off this.
    pub fn doc_generation(&self) -> u32 {
        self.doc_generation
    }

    pub fn scene(&self) -> String {
        serde_json::to_string(&SceneInfo {
            nodes: &self.nodes,
            selection: &self.selection,
            hovered: self.hovered,
            tool: self.tool.as_str(),
            zoom: self.zoom,
            pan_x: self.pan_x,
            pan_y: self.pan_y,
            path_edit: self.path_edit.as_ref().map(|p| p.id),
            generation: self.generation,
            doc_generation: self.doc_generation,
        })
        .unwrap_or_default()
    }

    // ----- document persistence & migration -----

    pub fn to_json(&self) -> String {
        serde_json::to_string(&Document {
            version: DOC_VERSION,
            nodes: self.nodes.clone(),
            next_id: self.next_id,
        })
        .unwrap_or_else(|_| EMPTY_DOC.to_string())
    }

    /// Loads a document, migrating older formats forward as needed.
    pub fn load_json(&mut self, json: &str) -> bool {
        let Some(doc) = read_document(json) else { return false };
        self.nodes = doc.nodes;
        self.next_id = doc.next_id;
        recompute_group_bounds(&mut self.nodes);
        self.selection.clear();
        self.hovered = None;
        self.path_edit = None;
        self.undo.clear();
        self.redo.clear();
        self.settled.clear();
        self.edited = false;
        self.touch();
        true
    }

    // ----- tools -----

    pub fn set_tool(&mut self, tool: &str) {
        let next = Tool::from_str(tool);
        // Leaving the pen tool commits whatever was drawn so far.
        if self.tool == Tool::Pen && next != Tool::Pen {
            self.finish_pen(false);
        }
        // Picking a drawing tool leaves vector-edit mode.
        if next != Tool::Select {
            self.path_edit = None;
        }
        self.tool = next;
        self.touch();
    }

    // ----- pen tool -----

    /// True while a pen path is being drawn (anchors placed, not committed).
    pub fn pen_active(&self) -> bool {
        self.pen.is_some()
    }

    /// Commits the in-progress pen path as an open path (Enter/Escape).
    pub fn pen_commit(&mut self) {
        self.finish_pen(false);
    }

    /// Turns the accumulated pen anchors into a path node (one undo step)
    /// and returns to the select tool. Fewer than two anchors = discard.
    fn finish_pen(&mut self, closed: bool) {
        self.guides.clear();
        let Some(pen) = self.pen.take() else {
            return;
        };
        if pen.anchors.len() < 2 {
            self.touch();
            return;
        }
        self.snapshot_now();
        let (x, y, w, h) = path_bounds(&pen.anchors, closed);
        let id = self.add_node(NodeKind::Path, x, y, w.max(1.0), h.max(1.0));
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.points = pen.anchors;
            n.closed = closed;
            // Open paths read as lines: stroke only. Closing adds the fill.
            if !closed {
                n.fills.clear();
            }
            n.strokes = vec![Paint::solid("#18181b", 1.0)];
        }
        // Same frame parenting rule as drawn shapes: center inside a frame
        // nests the path under it.
        let center = find_node(&self.nodes, id).map(|n| (n.x + n.w / 2.0, n.y + n.h / 2.0));
        if let Some((cx, cy)) = center {
            let target = self
                .nodes
                .iter()
                .rev()
                .find(|f| {
                    matches!(f.kind, NodeKind::Frame | NodeKind::Component)
                        && f.id != id
                        && f.visible
                        && !f.locked
                        && f.contains(cx, cy)
                })
                .map(|f| f.id);
            if let Some(fid) = target {
                if let Some(pos) = self.nodes.iter().position(|n| n.id == id) {
                    let node = self.nodes.remove(pos);
                    if let Some(f) = find_node_mut(&mut self.nodes, fid) {
                        f.children.push(node);
                    }
                }
            }
        }
        self.selection = vec![id];
        self.tool = Tool::Select;
        self.touch();
    }

    /// Snaps a pen-tool point to the in-progress path's anchors, axis by
    /// axis (Figma's red alignment lines). Returns the snapped point and
    /// the guides to display.
    fn pen_snap(&self, x: f64, y: f64) -> (f64, f64, Vec<Guide>) {
        let mut guides = Vec::new();
        let (mut px, mut py) = (x, y);
        let Some(pen) = &self.pen else {
            return (x, y, guides);
        };
        let threshold = 6.0 / self.zoom;
        let (mut bx, mut by) = (threshold, threshold);
        // Cross-axis coordinate of the matched anchor, for the guide span.
        let (mut gx, mut gy): (Option<f64>, Option<f64>) = (None, None);
        for a in &pen.anchors {
            let d = (a.x - x).abs();
            if d < bx {
                bx = d;
                px = a.x;
                gx = Some(a.y);
            }
            let d = (a.y - y).abs();
            if d < by {
                by = d;
                py = a.y;
                gy = Some(a.x);
            }
        }
        if let Some(ay) = gx {
            guides.push(Guide { vertical: true, pos: px, from: ay.min(py), to: ay.max(py) });
        }
        if let Some(ax) = gy {
            guides.push(Guide { vertical: false, pos: py, from: ax.min(px), to: ax.max(px) });
        }
        (px, py, guides)
    }

    // ----- path editing (double-click a path) -----

    pub fn enter_path_edit(&mut self, id: u32) {
        let kind = find_node(&self.nodes, id).map(|n| n.kind);
        let convertible = matches!(kind, Some(NodeKind::Rect | NodeKind::Ellipse));
        if convertible {
            // Editing a primitive's points converts it to a real path
            // (Figma turns shapes into vectors on edit, too) — one undo
            // step restores the primitive.
            self.snapshot_now();
            if let Some(n) = find_node_mut(&mut self.nodes, id) {
                n.points = match n.kind {
                    NodeKind::Ellipse => ellipse_contour(n.x, n.y, n.w, n.h),
                    _ => rect_contour(n.x, n.y, n.w, n.h, n.corner_radius),
                };
                n.corner_radius = 0.0;
                n.closed = true;
                n.kind = NodeKind::Path;
            }
        }
        if convertible || kind == Some(NodeKind::Path) {
            self.path_edit =
                Some(PathEdit { id, selected: Vec::new(), drag: PathDrag::None, hover_seg: None });
            self.selection = vec![id];
            self.hovered = None;
            self.touch();
        }
    }

    pub fn exit_path_edit(&mut self) {
        if self.path_edit.take().is_some() {
            self.touch();
        }
    }

    pub fn path_edit_active(&self) -> bool {
        self.path_edit.is_some()
    }

    /// Double-click on an anchor while editing toggles corner <-> smooth.
    /// Returns false when no anchor sits under the (screen-space) point.
    pub fn path_toggle_anchor(&mut self, sx: f64, sy: f64) -> bool {
        let (x, y) = self.to_world(sx, sy);
        let grab = ANCHOR_GRAB / self.zoom;
        let Some(pe) = &self.path_edit else {
            return false;
        };
        let id = pe.id;
        let Some(n) = find_node(&self.nodes, id) else {
            return false;
        };
        let Some(i) = nearest_anchor(&n.points, x, y, grab) else {
            return false;
        };
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            let len = n.points.len();
            let a = &n.points[i];
            let smooth =
                a.hx_in != a.x || a.hy_in != a.y || a.hx_out != a.x || a.hy_out != a.y;
            if smooth {
                let a = &mut n.points[i];
                a.hx_in = a.x;
                a.hy_in = a.y;
                a.hx_out = a.x;
                a.hy_out = a.y;
            } else {
                // Corner -> smooth: collinear handles along the direction
                // between the neighbors, a third of each span long.
                let prev = if i == 0 { if n.closed { len - 1 } else { i } } else { i - 1 };
                let next = if i + 1 == len { if n.closed { 0 } else { i } } else { i + 1 };
                let (px, py) = (n.points[prev].x, n.points[prev].y);
                let (qx, qy) = (n.points[next].x, n.points[next].y);
                let a = &mut n.points[i];
                let (dx, dy) = (qx - px, qy - py);
                let d = dx.hypot(dy);
                if d > 0.0 {
                    let (ux, uy) = (dx / d, dy / d);
                    let dn = ((qx - a.x).hypot(qy - a.y) / 3.0).max(8.0);
                    let dp = ((px - a.x).hypot(py - a.y) / 3.0).max(8.0);
                    a.hx_out = a.x + ux * dn;
                    a.hy_out = a.y + uy * dn;
                    a.hx_in = a.x - ux * dp;
                    a.hy_in = a.y - uy * dp;
                }
            }
            sync_path_bounds(n);
        }
        recompute_group_bounds(&mut self.nodes);
        self.touch();
        true
    }

    /// The anchor-selection transform box zone under a world point:
    /// `(corner, rotate)` for a corner handle or the rotate ring just
    /// outside it. Anchors win over coinciding handles.
    fn path_box_hit(&self, x: f64, y: f64) -> Option<(usize, bool)> {
        let pe = self.path_edit.as_ref()?;
        let n = find_node(&self.nodes, pe.id)?;
        let grab = ANCHOR_GRAB / self.zoom;
        if nearest_anchor(&n.points, x, y, grab).is_some() {
            return None;
        }
        let (bx, by, bx2, by2) = anchors_bbox(n, &pe.selected)?;
        let corners = [(bx, by), (bx2, by), (bx2, by2), (bx, by2)];
        for (i, &(cx, cy)) in corners.iter().enumerate() {
            if (cx - x).hypot(cy - y) <= grab {
                return Some((i, false));
            }
        }
        if x < bx || x > bx2 || y < by || y > by2 {
            for (i, &(cx, cy)) in corners.iter().enumerate() {
                if (cx - x).hypot(cy - y) <= 20.0 / self.zoom {
                    return Some((i, true));
                }
            }
        }
        None
    }

    fn path_edit_pointer_down(&mut self, x: f64, y: f64, shift: bool, alt: bool) {
        let grab = ANCHOR_GRAB / self.zoom;
        let Some(pe) = &self.path_edit else {
            return;
        };
        let id = pe.id;
        let selected = pe.selected.clone();
        let Some(n) = find_node(&self.nodes, id) else {
            self.path_edit = None;
            return;
        };

        // Handle dots first — only selected anchors show them, and they
        // can sit within an anchor's own grab radius.
        for &i in &selected {
            let Some(a) = n.points.get(i) else {
                continue;
            };
            for (hx, hy, out) in [(a.hx_out, a.hy_out, true), (a.hx_in, a.hy_in, false)] {
                if (hx != a.x || hy != a.y) && (hx - x).hypot(hy - y) <= grab {
                    self.begin_mutation();
                    let pe = self.path_edit.as_mut().unwrap();
                    pe.drag = PathDrag::Handle { idx: i, out, broken: alt, moved: false };
                    return;
                }
            }
        }
        // Transform box around a multi-anchor selection: corner handles
        // scale the points, the ring just outside them rotates.
        if let Some((handle, rotate)) = self.path_box_hit(x, y) {
            let n = find_node(&self.nodes, id).unwrap();
            let (bx, by, bx2, by2) = anchors_bbox(n, &selected).unwrap();
            let starts: Vec<(usize, Anchor)> = selected
                .iter()
                .filter_map(|&i| n.points.get(i).map(|a| (i, a.clone())))
                .collect();
            self.begin_mutation();
            let pe = self.path_edit.as_mut().unwrap();
            pe.drag = if rotate {
                let (cx, cy) = ((bx + bx2) / 2.0, (by + by2) / 2.0);
                PathDrag::BoxRotate { starts, cx, cy, a0: (y - cy).atan2(x - cx), moved: false }
            } else {
                PathDrag::BoxScale { starts, bx, by, bx2, by2, handle, moved: false }
            };
            return;
        }
        if let Some(i) = nearest_anchor(&n.points, x, y, grab) {
            let pe = self.path_edit.as_mut().unwrap();
            if shift {
                if let Some(p) = pe.selected.iter().position(|&s| s == i) {
                    pe.selected.remove(p);
                } else {
                    pe.selected.push(i);
                }
            } else if !pe.selected.contains(&i) {
                pe.selected = vec![i];
            }
            self.begin_mutation();
            let starts: Vec<(usize, Anchor)> = {
                let pe = self.path_edit.as_ref().unwrap();
                let n = find_node(&self.nodes, pe.id).unwrap();
                pe.selected
                    .iter()
                    .filter_map(|&i| n.points.get(i).map(|a| (i, a.clone())))
                    .collect()
            };
            let pe = self.path_edit.as_mut().unwrap();
            pe.drag = PathDrag::Anchors { starts, ox: x, oy: y, moved: false };
            return;
        }
        // Midpoint dot on a segment: clicking inserts a new anchor there
        // (a true bezier split, so the curve keeps its shape) and starts
        // dragging it, so click-drag places and positions in one gesture.
        let mid_hit = (0..segment_count(&n.points, n.closed)).find(|&i| {
            let (mx, my) = segment_midpoint(&n.points, i);
            (mx - x).hypot(my - y) <= grab
        });
        if let Some(i) = mid_hit {
            self.begin_mutation();
            if let Some(n) = find_node_mut(&mut self.nodes, id) {
                split_segment(&mut n.points, i, 0.5);
                sync_path_bounds(n);
            }
            let start = find_node(&self.nodes, id)
                .and_then(|n| n.points.get(i + 1).cloned())
                .map(|a| (i + 1, a));
            let pe = self.path_edit.as_mut().unwrap();
            pe.selected = vec![i + 1];
            // moved starts true: the insert itself must commit on release
            // even if the pointer never travels.
            pe.drag =
                PathDrag::Anchors { starts: start.into_iter().collect(), ox: x, oy: y, moved: true };
            return;
        }
        // Segment body: drag the segment by moving both endpoint anchors.
        if let Some(i) = nearest_segment(&n.points, n.closed, x, y, grab) {
            let j = (i + 1) % n.points.len();
            let starts = vec![(i, n.points[i].clone()), (j, n.points[j].clone())];
            let pe = self.path_edit.as_mut().unwrap();
            pe.selected = vec![i, j];
            self.begin_mutation();
            let pe = self.path_edit.as_mut().unwrap();
            pe.drag = PathDrag::Anchors { starts, ox: x, oy: y, moved: false };
            return;
        }
        // Empty space: rubber-band anchors.
        let pe = self.path_edit.as_mut().unwrap();
        if !shift {
            pe.selected.clear();
        }
        pe.drag = PathDrag::Marquee { ox: x, oy: y, cx: x, cy: y };
    }

    fn path_edit_pointer_move(&mut self, x: f64, y: f64, shift: bool, ctrl: bool) {
        let Some(pe) = &mut self.path_edit else {
            return;
        };
        let id = pe.id;
        match &mut pe.drag {
            PathDrag::None => {
                // Track the hovered segment for the highlight + insert dot,
                // unless the pointer is over an anchor.
                let grab = ANCHOR_GRAB / self.zoom;
                let hover = find_node(&self.nodes, id).and_then(|n| {
                    if nearest_anchor(&n.points, x, y, grab).is_some() {
                        None
                    } else {
                        nearest_segment(&n.points, n.closed, x, y, grab)
                    }
                });
                pe.hover_seg = hover;
            }
            PathDrag::Anchors { starts, ox, oy, moved } => {
                let (mut dx, mut dy) = (x - *ox, y - *oy);
                *moved = *moved || dx != 0.0 || dy != 0.0;
                let starts = starts.clone();
                let moved_idx: Vec<usize> = starts.iter().map(|s| s.0).collect();

                // Snap dragged anchors to the path's stationary anchors,
                // axis by axis (same scheme as node-move snapping).
                let threshold = 6.0 / self.zoom;
                self.guides.clear();
                // (delta, snapped pos, other point's cross-axis, own cross-axis)
                let mut best_x: Option<(f64, f64, f64, f64)> = None;
                let mut best_y: Option<(f64, f64, f64, f64)> = None;
                if let Some(n) = find_node(&self.nodes, id).filter(|_| !ctrl) {
                    for (j, c) in n.points.iter().enumerate() {
                        if moved_idx.contains(&j) {
                            continue;
                        }
                        for (_, s) in &starts {
                            let d = c.x - (s.x + dx);
                            if d.abs() < threshold
                                && best_x.map_or(true, |(bd, ..)| d.abs() < bd.abs())
                            {
                                best_x = Some((d, c.x, c.y, s.y + dy));
                            }
                            let d = c.y - (s.y + dy);
                            if d.abs() < threshold
                                && best_y.map_or(true, |(bd, ..)| d.abs() < bd.abs())
                            {
                                best_y = Some((d, c.y, c.x, s.x + dx));
                            }
                        }
                    }
                }
                dx += best_x.map_or(0.0, |b| b.0);
                dy += best_y.map_or(0.0, |b| b.0);

                if let Some(n) = find_node_mut(&mut self.nodes, id) {
                    for (i, s) in &starts {
                        if let Some(a) = n.points.get_mut(*i) {
                            a.x = s.x + dx;
                            a.y = s.y + dy;
                            a.hx_in = s.hx_in + dx;
                            a.hy_in = s.hy_in + dy;
                            a.hx_out = s.hx_out + dx;
                            a.hy_out = s.hy_out + dy;
                        }
                    }
                    sync_path_bounds(n);
                }
                recompute_group_bounds(&mut self.nodes);
                if let Some((_, pos, oc, sc)) = best_x {
                    self.guides.push(Guide {
                        vertical: true,
                        pos,
                        from: oc.min(sc),
                        to: oc.max(sc),
                    });
                }
                if let Some((_, pos, oc, sc)) = best_y {
                    self.guides.push(Guide {
                        vertical: false,
                        pos,
                        from: oc.min(sc),
                        to: oc.max(sc),
                    });
                }
            }
            PathDrag::Handle { idx, out, broken, moved } => {
                let (idx, out, broken) = (*idx, *out, *broken);
                *moved = true;

                // Snap the handle to anchor x/y lines — most usefully its
                // own anchor's, for flat horizontal/vertical tangents.
                let threshold = 6.0 / self.zoom;
                self.guides.clear();
                let (mut hx, mut hy) = (x, y);
                let mut gx: Option<(f64, f64)> = None; // pos, other cross-axis
                let mut gy: Option<(f64, f64)> = None;
                if let Some(n) = find_node(&self.nodes, id).filter(|_| !ctrl) {
                    let (mut bx, mut by) = (threshold, threshold);
                    for c in &n.points {
                        let d = (c.x - x).abs();
                        if d < bx {
                            bx = d;
                            hx = c.x;
                            gx = Some((c.x, c.y));
                        }
                        let d = (c.y - y).abs();
                        if d < by {
                            by = d;
                            hy = c.y;
                            gy = Some((c.y, c.x));
                        }
                    }
                }

                if let Some(n) = find_node_mut(&mut self.nodes, id) {
                    if let Some(a) = n.points.get_mut(idx) {
                        if out {
                            a.hx_out = hx;
                            a.hy_out = hy;
                        } else {
                            a.hx_in = hx;
                            a.hy_in = hy;
                        }
                        if !broken {
                            // Keep the opposite handle collinear without
                            // changing its length.
                            let (ox, oy) =
                                if out { (a.hx_in, a.hy_in) } else { (a.hx_out, a.hy_out) };
                            let olen = (ox - a.x).hypot(oy - a.y);
                            let dlen = (hx - a.x).hypot(hy - a.y);
                            if olen > 0.0 && dlen > 0.0 {
                                let (ux, uy) = ((hx - a.x) / dlen, (hy - a.y) / dlen);
                                if out {
                                    a.hx_in = a.x - ux * olen;
                                    a.hy_in = a.y - uy * olen;
                                } else {
                                    a.hx_out = a.x - ux * olen;
                                    a.hy_out = a.y - uy * olen;
                                }
                            }
                        }
                    }
                    sync_path_bounds(n);
                }
                recompute_group_bounds(&mut self.nodes);
                if let Some((pos, oc)) = gx {
                    self.guides.push(Guide {
                        vertical: true,
                        pos,
                        from: oc.min(hy),
                        to: oc.max(hy),
                    });
                }
                if let Some((pos, oc)) = gy {
                    self.guides.push(Guide {
                        vertical: false,
                        pos,
                        from: oc.min(hx),
                        to: oc.max(hx),
                    });
                }
            }
            PathDrag::BoxScale { starts, bx, by, bx2, by2, handle, moved } => {
                let (bx, by, bx2, by2, handle) = (*bx, *by, *bx2, *by2, *handle);
                *moved = true;
                let starts = starts.clone();
                // The dragged corner follows the pointer; the opposite one
                // anchors the scale. Shift keeps the proportions.
                let corners = [(bx, by), (bx2, by), (bx2, by2), (bx, by2)];
                let (hx, hy) = corners[handle];
                let (ax, ay) = corners[(handle + 2) % 4];
                let mut fx = if hx != ax { (x - ax) / (hx - ax) } else { 1.0 };
                let mut fy = if hy != ay { (y - ay) / (hy - ay) } else { 1.0 };
                if shift {
                    let f = if (fx - 1.0).abs() >= (fy - 1.0).abs() { fx } else { fy };
                    fx = f;
                    fy = f;
                }
                if let Some(n) = find_node_mut(&mut self.nodes, id) {
                    for (i, s) in &starts {
                        if let Some(a) = n.points.get_mut(*i) {
                            a.x = ax + (s.x - ax) * fx;
                            a.y = ay + (s.y - ay) * fy;
                            a.hx_in = ax + (s.hx_in - ax) * fx;
                            a.hy_in = ay + (s.hy_in - ay) * fy;
                            a.hx_out = ax + (s.hx_out - ax) * fx;
                            a.hy_out = ay + (s.hy_out - ay) * fy;
                        }
                    }
                    sync_path_bounds(n);
                }
                recompute_group_bounds(&mut self.nodes);
            }
            PathDrag::BoxRotate { starts, cx, cy, a0, moved } => {
                let (cx, cy, a0) = (*cx, *cy, *a0);
                *moved = true;
                let starts = starts.clone();
                let mut deg = ((y - cy).atan2(x - cx) - a0).to_degrees();
                // Shift snaps the rotation to 15° steps.
                if shift {
                    deg = (deg / 15.0).round() * 15.0;
                }
                let (sin, cos) = deg.to_radians().sin_cos();
                let rot = |px: f64, py: f64| {
                    (cx + (px - cx) * cos - (py - cy) * sin, cy + (px - cx) * sin + (py - cy) * cos)
                };
                if let Some(n) = find_node_mut(&mut self.nodes, id) {
                    for (i, s) in &starts {
                        if let Some(a) = n.points.get_mut(*i) {
                            (a.x, a.y) = rot(s.x, s.y);
                            (a.hx_in, a.hy_in) = rot(s.hx_in, s.hy_in);
                            (a.hx_out, a.hy_out) = rot(s.hx_out, s.hy_out);
                        }
                    }
                    sync_path_bounds(n);
                }
                recompute_group_bounds(&mut self.nodes);
            }
            PathDrag::Marquee { ox, oy, cx, cy } => {
                *cx = x;
                *cy = y;
                let (mx, my) = (ox.min(*cx), oy.min(*cy));
                let (mw, mh) = ((*cx - *ox).abs(), (*cy - *oy).abs());
                if let Some(n) = find_node(&self.nodes, id) {
                    pe.selected = n
                        .points
                        .iter()
                        .enumerate()
                        .filter(|(_, a)| {
                            a.x >= mx && a.x <= mx + mw && a.y >= my && a.y <= my + mh
                        })
                        .map(|(i, _)| i)
                        .collect();
                }
            }
        }
    }

    fn path_edit_pointer_up(&mut self) {
        let Some(pe) = &mut self.path_edit else {
            return;
        };
        let commit = match std::mem::replace(&mut pe.drag, PathDrag::None) {
            PathDrag::Anchors { moved, .. }
            | PathDrag::Handle { moved, .. }
            | PathDrag::BoxScale { moved, .. }
            | PathDrag::BoxRotate { moved, .. } => moved,
            _ => false,
        };
        if commit {
            self.commit_mutation();
        } else {
            self.pending_undo = None;
        }
        self.guides.clear();
        self.touch();
    }

    /// Drops edit state whose node disappeared or shrank (undo, deletes).
    fn validate_path_edit(&mut self) {
        if let Some(pe) = &self.path_edit {
            match find_node(&self.nodes, pe.id) {
                Some(n) if n.kind == NodeKind::Path => {
                    let len = n.points.len();
                    if let Some(pe) = &mut self.path_edit {
                        pe.selected.retain(|&i| i < len);
                        pe.hover_seg = None;
                    }
                }
                _ => self.path_edit = None,
            }
        }
    }

    // ----- pointer input (screen coordinates) -----

    /// `ctrl` (Cmd on mac) disables snapping for pixel-perfect placement.
    pub fn pointer_down(&mut self, sx: f64, sy: f64, shift: bool, alt: bool, ctrl: bool) {
        self.settle_selection();
        let (x, y) = self.to_world(sx, sy);
        match self.tool {
            Tool::Hand => {
                self.drag = Drag::Pan { last_x: sx, last_y: sy };
            }
            Tool::Select => {
                if self.path_edit.is_some() {
                    self.path_edit_pointer_down(x, y, shift, alt);
                    self.touch();
                    return;
                }
                // Resize handles take priority, then frame labels, then
                // nodes, then marquee.
                if let Some(handle) = self.handle_at(sx, sy) {
                    let ids = self.selection.clone();
                    let (bx, by, bx2, by2) = self.selection_bbox(&ids).unwrap();
                    let starts: Vec<Node> =
                        ids.iter().filter_map(|&id| find_node(&self.nodes, id).cloned()).collect();
                    self.begin_mutation();
                    self.drag = Drag::Resize {
                        starts,
                        bx,
                        by,
                        bw: bx2 - bx,
                        bh: by2 - by,
                        handle,
                        ox: x,
                        oy: y,
                    };
                } else if self.rotate_zone_at(sx, sy) {
                    let ids = self.selection.clone();
                    let (bx, by, bx2, by2) = self.selection_bbox(&ids).unwrap();
                    let starts: Vec<Node> =
                        ids.iter().filter_map(|&id| find_node(&self.nodes, id).cloned()).collect();
                    self.begin_mutation();
                    let (cx, cy) = ((bx + bx2) / 2.0, (by + by2) / 2.0);
                    self.drag = Drag::Rotate {
                        starts,
                        cx,
                        cy,
                        a0: (y - cy).atan2(x - cx),
                        moved: false,
                    };
                } else if let Some(id) = self.hit_test(x, y).or_else(|| self.frame_label_hit(sx, sy)) {
                    // A deep-selected child stays the drag target while the
                    // pointer is over it, instead of popping back out to
                    // its group.
                    let under_pointer = |s: u32| {
                        find_node(&self.nodes, s)
                            .is_some_and(|n| n.visible && !n.locked && self.node_hit(n, x, y))
                    };
                    let id = self
                        .selection
                        .iter()
                        .copied()
                        .find(|&s| {
                            s != id && is_within(&self.nodes, id, s) && under_pointer(s)
                        })
                        .unwrap_or(id);
                    // So does a selected layer that another one covers. A
                    // click without a drag still selects the one on top.
                    let covered = !alt
                        && self
                            .selection
                            .iter()
                            .any(|&s| !is_within(&self.nodes, s, id) && under_pointer(s));
                    if shift {
                        if let Some(i) = self.selection.iter().position(|&s| s == id) {
                            self.selection.remove(i);
                        } else {
                            self.selection.push(id);
                        }
                    } else if !covered && !self.selection.contains(&id) {
                        self.selection = vec![id];
                    }
                    self.begin_mutation();
                    // Option-drag: duplicate in place and drag the copies;
                    // the originals stay put.
                    if alt {
                        let mut new_ids = Vec::new();
                        for sid in self.selection.clone() {
                            if let Some(path) = path_to(&self.nodes, sid) {
                                let index = *path.last().unwrap();
                                let list = list_at(&mut self.nodes, &path);
                                let mut copy = list[index].clone();
                                assign_fresh_ids(&mut copy, &mut self.next_id);
                                new_ids.push(copy.id);
                                list.insert(index + 1, copy);
                            }
                        }
                        self.selection = new_ids;
                    }
                    let starts = self
                        .selection
                        .iter()
                        .filter_map(|&sid| find_node(&self.nodes, sid).map(|n| (sid, n.x, n.y)))
                        .collect();
                    self.drag = Drag::Move {
                        starts,
                        ox: x,
                        oy: y,
                        moved: false,
                        alt_copied: alt,
                        pressed: if shift { 0 } else { id },
                    };
                } else {
                    // A non-empty frame's body is click-transparent, but a
                    // frame that is ALREADY selected still drags by it.
                    let dragging_selected = !shift
                        && !alt
                        && self.selection.iter().any(|&sid| {
                            find_node(&self.nodes, sid).is_some_and(|n| {
                                matches!(n.kind, NodeKind::Frame | NodeKind::Component)
                                    && n.contains(x, y)
                            })
                        });
                    if dragging_selected {
                        self.begin_mutation();
                        let starts = self
                            .selection
                            .iter()
                            .filter_map(|&sid| {
                                find_node(&self.nodes, sid).map(|n| (sid, n.x, n.y))
                            })
                            .collect();
                        self.drag = Drag::Move {
                            starts,
                            ox: x,
                            oy: y,
                            moved: false,
                            alt_copied: false,
                            pressed: 0,
                        };
                        self.touch();
                        return;
                    }
                    if !shift {
                        self.selection.clear();
                    }
                    // Inside a non-empty frame's body the rubber band
                    // scopes to that frame's children.
                    let scope = self
                        .nodes
                        .iter()
                        .rev()
                        .find(|f| {
                            matches!(f.kind, NodeKind::Frame | NodeKind::Component)
                                && !f.children.is_empty()
                                && f.visible
                                && !f.locked
                                && f.contains(x, y)
                        })
                        .map_or(0, |f| f.id);
                    self.drag = Drag::Marquee { ox: x, oy: y, cx: x, cy: y, scope };
                }
                self.touch();
            }
            Tool::Pen => {
                // Anchors land on the snapped position so clicks line up
                // with the guides shown during the preceding move.
                let (x, y) =
                    if ctrl { (x, y) } else { let (px, py, _) = self.pen_snap(x, y); (px, py) };
                // Clicking the first anchor again closes the path.
                let close_tol = 6.0 / self.zoom;
                if let Some(pen) = &self.pen {
                    if pen.anchors.len() >= 2 {
                        let f = &pen.anchors[0];
                        if (x - f.x).hypot(y - f.y) <= close_tol {
                            self.finish_pen(true);
                            return;
                        }
                    }
                }
                let pen = self.pen.get_or_insert_with(|| PenState {
                    anchors: Vec::new(),
                    cur: (x, y),
                    dragging: false,
                });
                pen.anchors.push(Anchor {
                    x,
                    y,
                    hx_in: x,
                    hy_in: y,
                    hx_out: x,
                    hy_out: y,
                });
                pen.dragging = true;
                self.touch();
            }
            tool => {
                self.begin_mutation();
                let kind = match tool {
                    Tool::Frame => NodeKind::Frame,
                    Tool::Ellipse => NodeKind::Ellipse,
                    Tool::Text => NodeKind::Text,
                    _ => NodeKind::Rect,
                };
                let id = self.add_node(kind, x, y, 0.0, 0.0);
                // Drawing that starts inside a frame parents the shape
                // immediately (children keep absolute coordinates), so the
                // outliner shows it in place from the first drag frame
                // instead of snapping it inside at pointer-up.
                if kind != NodeKind::Frame {
                    let target = self
                        .nodes
                        .iter()
                        .rev()
                        .find(|f| {
                            matches!(f.kind, NodeKind::Frame | NodeKind::Component)
                                && f.id != id
                                && f.visible
                                && !f.locked
                                && f.contains(x, y)
                        })
                        .map(|f| f.id);
                    if let Some(fid) = target {
                        if let Some(pos) = self.nodes.iter().position(|n| n.id == id) {
                            let node = self.nodes.remove(pos);
                            if let Some(f) = find_node_mut(&mut self.nodes, fid) {
                                f.children.push(node);
                            }
                        }
                    }
                }
                self.selection = vec![id];
                self.drag = Drag::Draw { id, ox: x, oy: y };
                self.touch();
            }
        }
    }

    /// `ctrl` (Cmd on mac) disables snapping for pixel-perfect movement.
    pub fn pointer_move(&mut self, sx: f64, sy: f64, shift: bool, ctrl: bool) {
        let (x, y) = self.to_world(sx, sy);
        if self.tool == Tool::Pen {
            // The rubber-band cursor snaps to placed anchors' x/y lines
            // (Figma's red alignment guides) unless ctrl bypasses it.
            let (px, py, guides) = if ctrl { (x, y, Vec::new()) } else { self.pen_snap(x, y) };
            if let Some(pen) = &mut self.pen {
                if pen.dragging {
                    pen.cur = (x, y);
                    self.guides.clear();
                    // Drag out symmetric handles: a smooth anchor.
                    if let Some(a) = pen.anchors.last_mut() {
                        a.hx_out = x;
                        a.hy_out = y;
                        a.hx_in = 2.0 * a.x - x;
                        a.hy_in = 2.0 * a.y - y;
                    }
                } else {
                    pen.cur = (px, py);
                    self.guides = guides;
                }
                self.touch();
            }
            return;
        }
        if self.path_edit.is_some() {
            self.path_edit_pointer_move(x, y, shift, ctrl);
            self.touch();
            return;
        }
        match &mut self.drag {
            Drag::None => {
                let hit = if self.tool == Tool::Select { self.hit_test(x, y) } else { None };
                if hit != self.hovered {
                    self.hovered = hit;
                    self.touch();
                }
                return;
            }
            Drag::Pan { last_x, last_y } => {
                self.pan_x += sx - *last_x;
                self.pan_y += sy - *last_y;
                *last_x = sx;
                *last_y = sy;
            }
            Drag::Draw { id, ox, oy } => {
                let (id, ox, oy) = (*id, *ox, *oy);
                let (mut dx, mut dy) = (x - ox, y - oy);
                // Shift constrains to a square (circle), in the direction
                // the pointer actually went.
                if shift {
                    let s = dx.abs().max(dy.abs());
                    dx = if dx < 0.0 { -s } else { s };
                    dy = if dy < 0.0 { -s } else { s };
                }
                if let Some(n) = find_node_mut(&mut self.nodes, id) {
                    n.x = ox.min(ox + dx);
                    n.y = oy.min(oy + dy);
                    n.w = dx.abs();
                    n.h = dy.abs();
                }
            }
            Drag::Move { starts, ox, oy, moved, .. } => {
                let (dx, dy) = (x - *ox, y - *oy);
                *moved = *moved || dx.abs() > 0.01 || dy.abs() > 0.01;
                let updates: Vec<(u32, f64, f64)> =
                    starts.iter().map(|&(id, nx, ny)| (id, nx + dx, ny + dy)).collect();
                let ids: Vec<u32> = starts.iter().map(|s| s.0).collect();
                for (id, nx, ny) in updates {
                    if let Some(n) = find_node_mut(&mut self.nodes, id) {
                        let (ddx, ddy) = (nx - n.x, ny - n.y);
                        shift_subtree(n, ddx, ddy);
                    }
                }
                recompute_group_bounds(&mut self.nodes);
                if ctrl {
                    self.guides.clear();
                    self.gaps.clear();
                } else {
                    self.apply_snapping(&ids);
                }
            }
            Drag::Resize { starts, bx, by, bw, bh, handle, ox, oy } => {
                let (bx, by, bw, bh, handle, ox, oy) =
                    (*bx, *by, *bw, *bh, *handle, *ox, *oy);
                let starts = starts.clone();
                let ids: Vec<u32> = starts.iter().map(|s| s.id).collect();
                // Images resize proportionally by default (Figma: the bitmap
                // is a fill, so free resize only crops); shift breaks the
                // lock. Everything else inverts: free by default, shift locks.
                let images = starts.iter().all(|s| s.kind == NodeKind::Image);
                let constrain = if images { !shift } else { shift };
                let (dx, dy) = (x - ox, y - oy);
                let (hx, hy) = HANDLES[handle];
                // A drag moves the edge(s) the handle sits on; the opposite
                // edge stays anchored. Mid-edge handles leave the other
                // axis alone.
                let (mut nx, mut nw) = if hx == 0.0 {
                    (bx + dx, bw - dx)
                } else if hx == 1.0 {
                    (bx, bw + dx)
                } else {
                    (bx, bw)
                };
                let (mut ny, mut nh) = if hy == 0.0 {
                    (by + dy, bh - dy)
                } else if hy == 1.0 {
                    (by, bh + dy)
                } else {
                    (by, bh)
                };
                // The dragged edge snaps to nearby edges/centers — most
                // usefully the parent frame's — unless proportions are
                // constrained (snapping one edge would break the ratio).
                self.guides.clear();
                if !constrain && !ctrl {
                    if hx != 0.5 {
                        let edge = if hx == 0.0 { nx } else { nx + nw };
                        if let Some((pos, from, to)) = self.snap_edge(edge, true, &ids) {
                            if hx == 0.0 {
                                nw += nx - pos;
                                nx = pos;
                            } else {
                                nw = pos - nx;
                            }
                            self.guides.push(Guide {
                                vertical: true,
                                pos,
                                from: from.min(ny),
                                to: to.max(ny + nh),
                            });
                        }
                    }
                    if hy != 0.5 {
                        let edge = if hy == 0.0 { ny } else { ny + nh };
                        if let Some((pos, from, to)) = self.snap_edge(edge, false, &ids) {
                            if hy == 0.0 {
                                nh += ny - pos;
                                ny = pos;
                            } else {
                                nh = pos - ny;
                            }
                            self.guides.push(Guide {
                                vertical: false,
                                pos,
                                from: from.min(nx),
                                to: to.max(nx + nw),
                            });
                        }
                    }
                }
                if nw < 0.0 {
                    nx += nw;
                    nw = -nw;
                }
                if nh < 0.0 {
                    ny += nh;
                    nh = -nh;
                }
                // Constrained resize keeps the original proportions,
                // following whichever axis changed more (corner handles only).
                if constrain && hx != 0.5 && hy != 0.5 && bw > 0.0 && bh > 0.0 {
                    let (fx, fy) = (nw / bw, nh / bh);
                    let f = if (fx - 1.0).abs() >= (fy - 1.0).abs() { fx } else { fy };
                    nw = bw * f;
                    nh = bh * f;
                    if hx == 0.0 {
                        nx = bx + bw - nw;
                    }
                    if hy == 0.0 {
                        ny = by + bh - nh;
                    }
                }
                let fx = if bw > 0.0 { nw / bw } else { 1.0 };
                let fy = if bh > 0.0 { nh / bh } else { 1.0 };
                let scaled: Vec<Node> = starts
                    .iter()
                    .map(|s| {
                        let mut c = s.clone();
                        resize_subtree(&mut c, bx, by, nx, ny, fx, fy);
                        c
                    })
                    .collect();
                for c in scaled {
                    if let Some(slot) = find_node_mut(&mut self.nodes, c.id) {
                        *slot = c;
                    }
                }
                recompute_group_bounds(&mut self.nodes);
            }
            Drag::Rotate { starts, cx, cy, a0, moved } => {
                let (cx, cy, a0) = (*cx, *cy, *a0);
                *moved = true;
                let starts = starts.clone();
                let mut deg = ((y - cy).atan2(x - cx) - a0).to_degrees();
                // Shift snaps the rotation to 15° steps.
                if shift {
                    deg = (deg / 15.0).round() * 15.0;
                }
                for s in starts {
                    let mut c = s.clone();
                    rotate_subtree(&mut c, cx, cy, deg);
                    if let Some(slot) = find_node_mut(&mut self.nodes, c.id) {
                        *slot = c;
                    }
                }
                recompute_group_bounds(&mut self.nodes);
            }
            Drag::Marquee { ox, oy, cx, cy, scope } => {
                *cx = x;
                *cy = y;
                let (mx, my) = (ox.min(*cx), oy.min(*cy));
                let (mw, mh) = ((*cx - *ox).abs(), (*cy - *oy).abs());
                let list: &[Node] = if *scope == 0 {
                    &self.nodes
                } else {
                    find_node(&self.nodes, *scope).map_or(&[][..], |n| &n.children)
                };
                self.selection = list
                    .iter()
                    .filter(|n| n.visible && !n.locked && n.intersects(mx, my, mw, mh))
                    .map(|n| n.id)
                    .collect();
            }
        }
        self.touch();
    }

    pub fn pointer_up(&mut self) {
        if self.tool == Tool::Pen {
            if let Some(pen) = &mut self.pen {
                if pen.dragging {
                    pen.dragging = false;
                    // A barely-moved drag is a click: keep it a corner.
                    let tol = 2.0 / self.zoom;
                    if let Some(a) = pen.anchors.last_mut() {
                        if (a.hx_out - a.x).hypot(a.hy_out - a.y) < tol {
                            a.hx_in = a.x;
                            a.hy_in = a.y;
                            a.hx_out = a.x;
                            a.hy_out = a.y;
                        }
                    }
                    self.touch();
                }
            }
            return;
        }
        if self.path_edit.is_some() {
            self.path_edit_pointer_up();
            return;
        }
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Draw { id, .. } => {
                if let Some(n) = find_node_mut(&mut self.nodes, id) {
                    // A click without a drag places a default-sized node.
                    if n.w < 4.0 && n.h < 4.0 {
                        let (w, h) = match n.kind {
                            NodeKind::Frame => (400.0, 300.0),
                            NodeKind::Text => (160.0, 24.0),
                            _ => (100.0, 100.0),
                        };
                        n.w = w;
                        n.h = h;
                    }
                    round_subtree(n);
                }
                // (Frame parenting happened at pointer-down, so the
                // outliner never shows the shape at the top level.)
                // A frame drawn around existing objects adopts everything
                // fully enclosed by it (Figma behavior). Children keep
                // absolute coordinates, so nothing shifts.
                if let Some(f) = find_node(&self.nodes, id) {
                    if f.kind == NodeKind::Frame {
                        let (fx, fy, fw, fh) = (f.x, f.y, f.w, f.h);
                        let mut adopted = Vec::new();
                        let mut i = 0;
                        while i < self.nodes.len() {
                            let n = &self.nodes[i];
                            let enclosed = n.id != id
                                && !matches!(n.kind, NodeKind::Frame | NodeKind::Component)
                                && n.x >= fx
                                && n.y >= fy
                                && n.x + n.w <= fx + fw
                                && n.y + n.h <= fy + fh;
                            if enclosed {
                                adopted.push(self.nodes.remove(i));
                            } else {
                                i += 1;
                            }
                        }
                        if !adopted.is_empty() {
                            if let Some(f) = find_node_mut(&mut self.nodes, id) {
                                f.children.extend(adopted);
                            }
                        }
                    }
                }
                self.commit_mutation();
                self.tool = Tool::Select;
            }
            Drag::Move { starts, moved, alt_copied, pressed, .. } => {
                if moved {
                    let ids: Vec<u32> = starts.iter().map(|s| s.0).collect();
                    for (id, _, _) in starts {
                        if let Some(n) = find_node_mut(&mut self.nodes, id) {
                            round_subtree(n);
                        }
                    }
                    self.reparent_dropped(&ids);
                    recompute_group_bounds(&mut self.nodes);
                    self.commit_mutation();
                } else if alt_copied {
                    // Option-click without a drag: discard the staged copies.
                    if let Some(snap) = self.pending_undo.take() {
                        self.nodes = snap;
                        self.retain_valid_selection();
                    }
                } else {
                    self.pending_undo = None;
                    // A plain click on one node of a multi-selection
                    // narrows the selection to it (Figma behavior).
                    if pressed != 0 {
                        self.selection = vec![pressed];
                    }
                }
            }
            Drag::Resize { starts, .. } => {
                for s in starts {
                    if let Some(n) = find_node_mut(&mut self.nodes, s.id) {
                        round_subtree(n);
                    }
                }
                recompute_group_bounds(&mut self.nodes);
                self.commit_mutation();
            }
            Drag::Rotate { moved, .. } => {
                if moved {
                    self.commit_mutation();
                } else {
                    self.pending_undo = None;
                }
            }
            Drag::Marquee { .. } => {
                self.pending_undo = None;
            }
            _ => {
                self.pending_undo = None;
            }
        }
        self.guides.clear();
        self.gaps.clear();
        self.touch();
    }

    /// Returns a CSS cursor for the current pointer position.
    pub fn cursor(&self, sx: f64, sy: f64) -> String {
        match self.tool {
            Tool::Hand => {
                if matches!(self.drag, Drag::Pan { .. }) { "grabbing" } else { "grab" }
            }
            Tool::Text => "text",
            Tool::Select => {
                if self.path_edit.is_some() {
                    // "rotate" is a sentinel the JS side maps to a custom
                    // cursor image (CSS has no rotate cursor).
                    let (x, y) = self.to_world(sx, sy);
                    match self.path_box_hit(x, y) {
                        Some((_, true)) => "rotate",
                        Some((0 | 2, false)) => "nwse-resize",
                        Some((_, false)) => "nesw-resize",
                        None => "default",
                    }
                } else {
                    match self.handle_at(sx, sy) {
                        Some(0) | Some(2) => "nwse-resize",
                        Some(1) | Some(3) => "nesw-resize",
                        Some(4) | Some(6) => "ns-resize",
                        Some(_) => "ew-resize",
                        None if self.rotate_zone_at(sx, sy) => "rotate",
                        None => "default",
                    }
                }
            }
            _ => "crosshair",
        }
        .to_string()
    }

    // ----- camera -----

    pub fn wheel(&mut self, dx: f64, dy: f64, zooming: bool, cx: f64, cy: f64) {
        if zooming {
            let factor = (-dy * 0.01).exp();
            self.zoom_around(self.zoom * factor, cx, cy);
        } else {
            self.pan_x -= dx;
            self.pan_y -= dy;
        }
        self.touch();
    }

    pub fn set_zoom(&mut self, zoom: f64, cx: f64, cy: f64) {
        self.zoom_around(zoom, cx, cy);
        self.touch();
    }

    pub fn zoom(&self) -> f64 {
        self.zoom
    }

    pub fn zoom_to_fit(&mut self, vw: f64, vh: f64) {
        if self.nodes.is_empty() {
            self.pan_x = vw / 2.0;
            self.pan_y = vh / 2.0;
            self.zoom = 1.0;
        } else {
            let boxes: Vec<(f64, f64, f64, f64)> =
                self.nodes.iter().map(|n| n.world_aabb()).collect();
            let min_x = boxes.iter().map(|b| b.0).fold(f64::MAX, f64::min);
            let min_y = boxes.iter().map(|b| b.1).fold(f64::MAX, f64::min);
            let max_x = boxes.iter().map(|b| b.2).fold(f64::MIN, f64::max);
            let max_y = boxes.iter().map(|b| b.3).fold(f64::MIN, f64::max);
            let (bw, bh) = ((max_x - min_x).max(1.0), (max_y - min_y).max(1.0));
            let margin = 64.0;
            self.zoom = ((vw - margin * 2.0) / bw)
                .min((vh - margin * 2.0) / bh)
                .clamp(0.05, 4.0);
            self.pan_x = (vw - bw * self.zoom) / 2.0 - min_x * self.zoom;
            self.pan_y = (vh - bh * self.zoom) / 2.0 - min_y * self.zoom;
        }
        self.touch();
    }

    // ----- selection -----

    pub fn select(&mut self, id: u32, shift: bool) {
        self.settle_selection();
        if shift {
            if let Some(i) = self.selection.iter().position(|&s| s == id) {
                self.selection.remove(i);
            } else {
                self.selection.push(id);
            }
        } else {
            self.selection = vec![id];
        }
        self.touch();
    }

    pub fn clear_selection(&mut self) {
        self.settle_selection();
        self.selection.clear();
        self.touch();
    }

    // ----- field edits (panel-driven) -----

    pub fn set_field(&mut self, id: u32, field: &str, value: f64) {
        self.snapshot_now();
        self.apply_field(id, field, value);
        self.touch();
    }

    // Scrubbing a number control fires many value changes that must
    // coalesce into a single undo step: begin_edit stages one snapshot,
    // set_field_live applies values without snapshotting, commit_edit
    // pushes the staged snapshot onto the undo stack.

    pub fn begin_edit(&mut self) {
        self.settle_selection();
        self.pending_undo = Some(self.nodes.clone());
    }

    pub fn set_field_live(&mut self, id: u32, field: &str, value: f64) {
        self.apply_field(id, field, value);
        self.touch_doc();
        self.touch();
    }

    pub fn commit_edit(&mut self) {
        self.commit_mutation();
        self.touch();
    }

    fn apply_field(&mut self, id: u32, field: &str, value: f64) {
        // Panel X/Y are relative to the direct parent container (Figma
        // semantics); geometry stays absolute world space internally.
        let (px, py) = parent_of(&self.nodes, id).map_or((0.0, 0.0), |p| (p.x, p.y));
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            match field {
                // Moving a group moves its subtree; its size is derived.
                "x" => {
                    let dx = px + value - n.x;
                    shift_subtree(n, dx, 0.0);
                }
                "y" => {
                    let dy = py + value - n.y;
                    shift_subtree(n, 0.0, dy);
                }
                // Resizing scales group children and bezier anchors about
                // the box's top-left (matching handle drags); frame
                // children stay put per their constraints.
                "w" => {
                    let f = value.max(1.0) / n.w.max(1.0);
                    let (bx, by) = (n.x, n.y);
                    resize_subtree(n, bx, by, bx, by, f, 1.0);
                    // The ratio round-trip (w * value/w) drifts in floating
                    // point; the node's own size is the typed value, exactly.
                    n.w = value.max(1.0);
                    sync_path_bounds(n);
                }
                "h" => {
                    let f = value.max(1.0) / n.h.max(1.0);
                    let (bx, by) = (n.x, n.y);
                    resize_subtree(n, bx, by, bx, by, 1.0, f);
                    n.h = value.max(1.0);
                    sync_path_bounds(n);
                }
                // Rotation pivots on the node's own center; the rigid
                // cascade keeps frame/group children world-true and bakes
                // into path anchors.
                "rotation" => {
                    let (cx, cy) = n.center();
                    let delta = value - n.rotation;
                    rotate_subtree(n, cx, cy, delta);
                }
                "opacity" => n.opacity = value.clamp(0.0, 1.0),
                "cornerRadius" => n.corner_radius = value.max(0.0),
                "fontSize" => n.font_size = value.max(1.0),
                "strokeWeight" => n.stroke_weight = value.max(0.0),
                _ => {}
            }
        }
        recompute_group_bounds(&mut self.nodes);
    }

    // ----- paints -----

    pub fn add_paint(&mut self, id: u32, kind: &str) {
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            let paint = Paint::solid("#d4d4d8", 1.0);
            if kind == "strokes" {
                n.strokes.push(Paint::solid("#18181b", 1.0));
            } else {
                n.fills.push(paint);
            }
        }
        self.touch();
    }

    pub fn remove_paint(&mut self, id: u32, kind: &str, index: usize) {
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            let list = if kind == "strokes" { &mut n.strokes } else { &mut n.fills };
            if index < list.len() {
                list.remove(index);
            }
        }
        self.touch();
    }

    pub fn update_paint(&mut self, id: u32, kind: &str, index: usize, color: &str, opacity: f64) {
        self.snapshot_now();
        self.update_paint_live(id, kind, index, color, opacity);
    }

    /// Live paint update during a color-picker drag: no undo snapshot —
    /// wrap the gesture in begin_edit/commit_edit so it coalesces into a
    /// single undo step (same contract as set_field_live).
    pub fn update_paint_live(
        &mut self,
        id: u32,
        kind: &str,
        index: usize,
        color: &str,
        opacity: f64,
    ) {
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            let list = if kind == "strokes" { &mut n.strokes } else { &mut n.fills };
            if let Some(p) = list.get_mut(index) {
                p.color = color.to_string();
                p.opacity = opacity.clamp(0.0, 1.0);
                p.kind = default_paint_kind();
                p.stops.clear();
            }
        }
        self.touch();
    }

    /// Turns fills[index] into a gradient ("linear" or "radial").
    /// `stops_json` is a JSON array of { position, color }; fewer than
    /// two stops are rejected.
    pub fn set_paint_gradient(
        &mut self,
        id: u32,
        index: usize,
        kind: &str,
        angle: f64,
        stops_json: &str,
    ) {
        if !["linear", "radial"].contains(&kind) {
            return;
        }
        let Ok(stops) = serde_json::from_str::<Vec<GradientStop>>(stops_json) else {
            return;
        };
        if stops.len() < 2 {
            return;
        }
        self.snapshot_now();
        self.apply_gradient(id, index, kind, angle, stops);
    }

    /// Live gradient update during a handle drag: no undo snapshot —
    /// wrap the gesture in begin_edit/commit_edit (same contract as
    /// set_field_live).
    pub fn set_paint_gradient_live(
        &mut self,
        id: u32,
        index: usize,
        kind: &str,
        angle: f64,
        stops_json: &str,
    ) {
        if !["linear", "radial"].contains(&kind) {
            return;
        }
        let Ok(stops) = serde_json::from_str::<Vec<GradientStop>>(stops_json) else {
            return;
        };
        if stops.len() < 2 {
            return;
        }
        self.touch_doc();
        self.apply_gradient(id, index, kind, angle, stops);
    }

    fn apply_gradient(
        &mut self,
        id: u32,
        index: usize,
        kind: &str,
        angle: f64,
        stops: Vec<GradientStop>,
    ) {
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            if let Some(p) = n.fills.get_mut(index) {
                p.kind = kind.to_string();
                p.angle = angle;
                p.color = stops[0].color.clone();
                p.stops = stops;
            }
        }
        self.touch();
    }

    /// Sets a node's blend mode (one of the CSS blend modes; "normal"
    /// resets). Unknown values are ignored.
    pub fn set_blend_mode(&mut self, id: u32, mode: &str) {
        if !BLEND_MODES.contains(&mode) {
            return;
        }
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.blend_mode = mode.to_string();
        }
        self.touch();
    }

    pub fn set_font_family(&mut self, id: u32, family: &str) {
        let family = family.trim();
        if family.is_empty() || family.len() > 80 || family.contains(['\'', '"', ';']) {
            return;
        }
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.font_family = family.to_string();
        }
        self.touch();
    }

    pub fn set_text_align(&mut self, id: u32, align: &str) {
        if !["left", "center", "right"].contains(&align) {
            return;
        }
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.text_align = align.to_string();
        }
        self.touch();
    }

    pub fn set_text_valign(&mut self, id: u32, valign: &str) {
        if !["top", "middle", "bottom"].contains(&valign) {
            return;
        }
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.text_valign = valign.to_string();
        }
        self.touch();
    }

    // ----- visibility & locking -----

    pub fn set_visible(&mut self, id: u32, visible: bool) {
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.visible = visible;
        }
        self.touch_doc();
        self.touch();
    }

    pub fn set_locked(&mut self, id: u32, locked: bool) {
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.locked = locked;
        }
        self.touch_doc();
        self.touch();
    }

    pub fn set_name(&mut self, id: u32, name: &str) {
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.name = name.to_string();
        }
        self.touch_doc();
        self.touch();
    }

    pub fn set_text(&mut self, id: u32, text: &str) {
        self.snapshot_now();
        self.apply_text(id, text);
        self.touch();
    }

    /// Text change while typing: no undo snapshot; wrap the session in
    /// begin_edit/commit_edit (same contract as set_field_live).
    pub fn set_text_live(&mut self, id: u32, text: &str) {
        self.apply_text(id, text);
        self.touch_doc();
        self.touch();
    }

    /// Replaces a node's text, keeping the style of every character that
    /// stays. Inserted characters take the style of the one before them.
    fn apply_text(&mut self, id: u32, text: &str) {
        let Some(n) = find_node_mut(&mut self.nodes, id) else { return };
        if !n.spans.is_empty() {
            let old: Vec<char> = n.text.chars().collect();
            let new: Vec<char> = text.chars().collect();
            let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
            let tail = old[head..]
                .iter()
                .rev()
                .zip(new[head..].iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            let mut styles = char_styles(n);
            let typed = head.checked_sub(1).or(Some(0)).and_then(|i| styles.get(i)).cloned().unwrap_or_default();
            let inserted = new.len() - head - tail;
            styles.splice(head..old.len() - tail, std::iter::repeat(typed).take(inserted));
            n.spans = run_length_spans(&styles);
        }
        n.text = text.to_string();
    }

    /// Replaces a text node's content and spans together, as one undo
    /// step — the styled inline editor commits through this. Hostile
    /// span payloads (oversized, markup-bearing) are dropped per span.
    pub fn set_text_styled(&mut self, id: u32, text: &str, spans_json: &str) {
        let Ok(mut spans) = serde_json::from_str::<Vec<Span>>(spans_json) else {
            return;
        };
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.text = text.to_string();
            let len = n.text.chars().count();
            spans.retain(|s| {
                s.len > 0
                    && s.start < len
                    && s.color.len() <= 32
                    && !s.color.contains(['<', '"', ';'])
                    && s.family.len() <= 64
                    && !s.family.contains(['<', '"', ';', '\''])
                    && (s.size == 0.0 || (1.0..=400.0).contains(&s.size))
            });
            for s in &mut spans {
                s.len = s.len.min(len - s.start);
            }
            n.spans = spans;
        }
        self.touch();
    }

    /// Toggles bold/italic over a char range of a text node. Spans are
    /// rebuilt from a per-char style map, so overlaps merge and split
    /// cleanly no matter how ranges are applied.
    pub fn set_span_style(&mut self, id: u32, start: usize, len: usize, field: &str, on: bool) {
        if len == 0 || !["bold", "italic"].contains(&field) {
            return;
        }
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            let chars = n.text.chars().count();
            let mut styles = char_styles(n);
            for c in styles.iter_mut().skip(start).take(len.min(chars.saturating_sub(start))) {
                if field == "bold" {
                    c.bold = on;
                } else {
                    c.italic = on;
                }
            }
            n.spans = run_length_spans(&styles);
        }
        self.touch();
    }

    /// Sets (or clears, with "") the fill-color override on a char range.
    pub fn set_span_color(&mut self, id: u32, start: usize, len: usize, color: &str) {
        if len == 0 || color.len() > 32 || color.contains(['<', '"', ';']) {
            return;
        }
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            let chars = n.text.chars().count();
            let mut styles = char_styles(n);
            for c in styles.iter_mut().skip(start).take(len.min(chars.saturating_sub(start))) {
                c.color = color.to_string();
            }
            n.spans = run_length_spans(&styles);
        }
        self.touch();
    }

    /// Sets (or clears, with 0) the font-size override on a char range.
    pub fn set_span_size(&mut self, id: u32, start: usize, len: usize, size: f64) {
        if len == 0 || !(size == 0.0 || (1.0..=400.0).contains(&size)) {
            return;
        }
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            let chars = n.text.chars().count();
            let mut styles = char_styles(n);
            for c in styles.iter_mut().skip(start).take(len.min(chars.saturating_sub(start))) {
                c.size = size;
            }
            n.spans = run_length_spans(&styles);
        }
        self.touch();
    }

    /// Sets (or clears, with "") the font-family override on a char range.
    pub fn set_span_family(&mut self, id: u32, start: usize, len: usize, family: &str) {
        if len == 0 || family.len() > 64 || family.contains(['<', '"', ';', '\'']) {
            return;
        }
        self.snapshot_now();
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            let chars = n.text.chars().count();
            let mut styles = char_styles(n);
            for c in styles.iter_mut().skip(start).take(len.min(chars.saturating_sub(start))) {
                c.family = family.to_string();
            }
            n.spans = run_length_spans(&styles);
        }
        self.touch();
    }

    // ----- grouping -----

    /// Groups the selection. All selected nodes must share a parent list;
    /// the group lands at the topmost member's z-position.
    pub fn group_selection(&mut self) {
        if self.selection.len() < 2 {
            return;
        }
        let mut paths: Vec<Vec<usize>> = Vec::new();
        for &id in &self.selection {
            match path_to(&self.nodes, id) {
                Some(p) => paths.push(p),
                None => return,
            }
        }
        let parent = paths[0][..paths[0].len() - 1].to_vec();
        if !paths.iter().all(|p| p[..p.len() - 1] == parent[..]) {
            return;
        }
        self.snapshot_now();

        let mut indices: Vec<usize> = paths.iter().map(|p| *p.last().unwrap()).collect();
        indices.sort_unstable();
        let insert_at = indices[indices.len() - 1] + 1 - indices.len();

        // Take children out in z-order (bottom to top).
        let full_parent_path = {
            let mut p = parent.clone();
            p.push(0); // dummy leaf so list_at returns the parent's list
            p
        };
        let list = list_at(&mut self.nodes, &full_parent_path);
        let mut children = Vec::new();
        for &i in indices.iter().rev() {
            children.insert(0, list.remove(i));
        }

        let id = self.next_id;
        self.next_id += 1;
        let name = format!("Group {}", count_kind(&self.nodes, NodeKind::Group) + 1);
        let mut group = Node {
            id,
            name,
            kind: NodeKind::Group,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            rotation: 0.0,
            visible: true,
            locked: false,
            fills: Vec::new(),
            strokes: Vec::new(),
            stroke_weight: 1.0,
            opacity: 1.0,
            blend_mode: default_blend_mode(),
            corner_radius: 0.0,
            text: String::new(),
            font_size: 16.0,
            font_family: default_font_family(),
            text_align: default_text_align(),
            text_valign: default_text_valign(),
            image: String::new(),
            points: Vec::new(),
            closed: false,
            inner: Vec::new(),
            spans: Vec::new(),
            component: 0,
            bool_op: String::new(),
            export_presets: Vec::new(),
            children,
        };
        recompute_group_bounds(std::slice::from_mut(&mut group));

        let list = list_at(&mut self.nodes, &full_parent_path);
        list.insert(insert_at.min(list.len()), group);
        self.selection = vec![id];
        self.touch();
    }

    /// Dissolves selected groups, splicing children back in place.
    pub fn ungroup_selection(&mut self) {
        let group_ids: Vec<u32> = self
            .selection
            .iter()
            .copied()
            .filter(|&id| {
                find_node(&self.nodes, id)
                    .map(|n| matches!(n.kind, NodeKind::Group | NodeKind::Bool))
                    .unwrap_or(false)
            })
            .collect();
        if group_ids.is_empty() {
            return;
        }
        self.snapshot_now();
        let mut new_selection = Vec::new();
        for id in group_ids {
            if let Some(path) = path_to(&self.nodes, id) {
                let index = *path.last().unwrap();
                let list = list_at(&mut self.nodes, &path);
                let group = list.remove(index);
                new_selection.extend(group.children.iter().map(|c| c.id));
                for (offset, child) in group.children.into_iter().enumerate() {
                    list.insert(index + offset, child);
                }
            }
        }
        recompute_group_bounds(&mut self.nodes);
        self.selection = new_selection;
        self.touch();
    }

    // ----- flatten & frame selection -----

    /// Merges the selected shapes into one path node whose contours fill
    /// under the even-odd rule (overlaps become holes — Figma's classic
    /// flatten look). Open paths are closed; text and images are skipped.
    pub fn flatten_selection(&mut self) {
        let mut contours: Vec<Vec<Anchor>> = Vec::new();
        let mut donors: Vec<u32> = Vec::new();
        let mut style: Option<Node> = None;
        for &id in &self.selection {
            if let Some(n) = find_node(&self.nodes, id) {
                let before = contours.len();
                collect_contours(n, &mut contours);
                contours.retain(|c| c.len() >= 2);
                if contours.len() > before {
                    donors.push(id);
                    if style.is_none() {
                        style = Some(n.clone());
                    }
                }
            }
        }
        let (Some(style), Some(&first)) = (style, donors.first()) else {
            return;
        };
        self.snapshot_now();

        // The flattened path takes the first donor's place in z-order.
        let insert_path = path_to(&self.nodes, first).unwrap();
        let insert_at = *insert_path.last().unwrap();
        let id = self.next_id;
        self.next_id += 1;
        let mut node = Node {
            id,
            name: format!("Path {}", count_kind(&self.nodes, NodeKind::Path) + 1),
            kind: NodeKind::Path,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            rotation: 0.0,
            visible: true,
            locked: false,
            fills: if style.fills.is_empty() && style.kind != NodeKind::Path {
                vec![Paint::solid("#d4d4d8", 1.0)]
            } else {
                style.fills.clone()
            },
            strokes: style.strokes.clone(),
            stroke_weight: style.stroke_weight,
            opacity: style.opacity,
            blend_mode: style.blend_mode.clone(),
            corner_radius: 0.0,
            text: String::new(),
            font_size: 16.0,
            font_family: default_font_family(),
            text_align: default_text_align(),
            text_valign: default_text_valign(),
            image: String::new(),
            points: contours.remove(0),
            closed: true,
            inner: contours,
            spans: Vec::new(),
            component: 0,
            bool_op: String::new(),
            export_presets: Vec::new(),
            children: Vec::new(),
        };
        sync_path_bounds(&mut node);
        let list = list_at(&mut self.nodes, &insert_path);
        list.insert(insert_at.min(list.len()), node);

        for did in donors {
            if let Some(p) = path_to(&self.nodes, did) {
                let i = *p.last().unwrap();
                list_at(&mut self.nodes, &p).remove(i);
            }
        }
        dissolve_empty_groups(&mut self.nodes);
        recompute_group_bounds(&mut self.nodes);
        self.selection = vec![id];
        self.path_edit = None;
        self.touch();
    }

    /// Pairwise pathfinder op on exactly two selected shapes: "union",
    /// "subtract" (top shape removed from the bottom one) or "intersect".
    /// Operates on the flattened outer outlines; the result is a
    /// multi-contour even-odd path, so holes and split pieces both work.
    pub fn boolean_selection(&mut self, op: &str) {
        let opcode = match op {
            "intersect" => 0,
            "union" => 1,
            "subtract" => 2,
            _ => return,
        };
        if self.selection.len() < 2 {
            return;
        }
        // Subject = the lowest shape in z-order (Figma semantics); the
        // others clip into the accumulated result from bottom to top.
        let mut ordered: Vec<(Vec<usize>, u32)> = self
            .selection
            .iter()
            .filter_map(|&id| path_to(&self.nodes, id).map(|p| (p, id)))
            .collect();
        if ordered.len() < 2 {
            return;
        }
        ordered.sort();
        let ids: Vec<u32> = ordered.into_iter().map(|(_, id)| id).collect();
        let sa = ids[0];
        let regions: Vec<Vec<Vec<(f64, f64)>>> = ids
            .iter()
            .filter_map(|&id| find_node(&self.nodes, id).map(node_region))
            .collect();
        if fold_regions(regions, opcode).is_empty() {
            return;
        }
        self.snapshot_now();

        // Non-destructive: the sources move into a boolean group whose
        // outline is recomputed from them live; ⌘E bakes it to a path.
        let style = find_node(&self.nodes, sa).unwrap().clone();
        let insert_path = path_to(&self.nodes, sa).unwrap();
        let insert_at = *insert_path.last().unwrap();
        let id = self.next_id;
        self.next_id += 1;
        let name = format!(
            "{} {}",
            match opcode {
                0 => "Intersect",
                2 => "Subtract",
                _ => "Union",
            },
            count_kind(&self.nodes, NodeKind::Bool) + 1
        );
        let node = Node {
            id,
            name,
            kind: NodeKind::Bool,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            rotation: 0.0,
            visible: true,
            locked: false,
            fills: if style.fills.is_empty() {
                vec![Paint::solid("#d4d4d8", 1.0)]
            } else {
                style.fills.clone()
            },
            strokes: style.strokes.clone(),
            stroke_weight: style.stroke_weight,
            opacity: style.opacity,
            blend_mode: style.blend_mode.clone(),
            corner_radius: 0.0,
            text: String::new(),
            font_size: 16.0,
            font_family: default_font_family(),
            text_align: default_text_align(),
            text_valign: default_text_valign(),
            image: String::new(),
            points: Vec::new(),
            closed: false,
            inner: Vec::new(),
            spans: Vec::new(),
            component: 0,
            bool_op: op.to_string(),
            export_presets: Vec::new(),
            children: Vec::new(),
        };
        let list = list_at(&mut self.nodes, &insert_path);
        list.insert(insert_at.min(list.len()), node);
        // Move the sources inside, subject (lowest z) first.
        for sid in ids {
            if let Some(p) = path_to(&self.nodes, sid) {
                let i = *p.last().unwrap();
                let child = list_at(&mut self.nodes, &p).remove(i);
                if let Some(b) = find_node_mut(&mut self.nodes, id) {
                    b.children.push(child);
                }
            }
        }
        dissolve_empty_groups(&mut self.nodes);
        recompute_group_bounds(&mut self.nodes);
        self.selection = vec![id];
        self.path_edit = None;
        self.touch();
    }

    /// Converts each selected shape's stroke into a filled ring path
    /// (outer + inner offset contours under the even-odd rule). The new
    /// path is filled with the first stroke paint; the body fill is gone.
    pub fn outline_stroke(&mut self) {
        // Collect convertible nodes first. Closed outlines become mitered
        // offset rings; open paths become capsule-union outlines with
        // round joins and round end caps.
        let mut jobs: Vec<(u32, Vec<Vec<(f64, f64)>>, Paint, Node)> = Vec::new();
        for &id in &self.selection {
            let Some(n) = find_node(&self.nodes, id) else {
                continue;
            };
            if n.strokes.is_empty() || n.stroke_weight <= 0.0 {
                continue;
            }
            let rings = if n.kind == NodeKind::Path && !n.closed && n.points.len() >= 2 {
                stroke_polyline(&flatten_path(&n.points, false), n.stroke_weight / 2.0)
            } else {
                let mut contours = Vec::new();
                collect_contours(n, &mut contours);
                let Some(first) = contours.into_iter().find(|c| c.len() >= 2) else {
                    continue;
                };
                let mut poly = simplify_polygon(&flatten_path(&first, true));
                if poly.len() < 3 {
                    continue;
                }
                if signed_area(&poly) < 0.0 {
                    poly.reverse();
                }
                vec![
                    offset_polygon(&poly, n.stroke_weight / 2.0),
                    offset_polygon(&poly, -n.stroke_weight / 2.0),
                ]
            };
            if rings.is_empty() || rings[0].len() < 3 {
                continue;
            }
            jobs.push((id, rings, n.strokes[0].clone(), n.clone()));
        }
        if jobs.is_empty() {
            return;
        }
        self.snapshot_now();
        let mut new_sel = Vec::new();
        for (id, mut rings, paint, style) in jobs {
            let outer = rings.remove(0);
            let to_anchors = |c: &[(f64, f64)]| -> Vec<Anchor> {
                c.iter().map(|&(x, y)| corner_anchor(x, y)).collect()
            };
            let nid = self.next_id;
            self.next_id += 1;
            let mut node = Node {
                id: nid,
                name: format!("{} (stroke)", style.name),
                kind: NodeKind::Path,
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
                rotation: 0.0,
                visible: style.visible,
                locked: false,
                fills: vec![paint],
                strokes: Vec::new(),
                stroke_weight: 0.0,
                opacity: style.opacity,
                blend_mode: style.blend_mode.clone(),
                corner_radius: 0.0,
                text: String::new(),
                font_size: 16.0,
                font_family: default_font_family(),
                text_align: default_text_align(),
                text_valign: default_text_valign(),
                image: String::new(),
                points: to_anchors(&outer),
                closed: true,
                inner: rings.iter().map(|r| to_anchors(r)).collect(),
                spans: Vec::new(),
                component: 0,
            bool_op: String::new(),
                export_presets: Vec::new(),
                children: Vec::new(),
            };
            sync_path_bounds(&mut node);
            if let Some(p) = path_to(&self.nodes, id) {
                let i = *p.last().unwrap();
                let list = list_at(&mut self.nodes, &p);
                if style.fills.is_empty() {
                    // Stroke-only shape: the ring replaces it.
                    list.remove(i);
                    list.insert(i.min(list.len()), node);
                } else {
                    // Keep the filled body underneath; the ring sits on top.
                    list[i].strokes.clear();
                    list.insert(i + 1, node);
                }
                new_sel.push(nid);
            }
        }
        dissolve_empty_groups(&mut self.nodes);
        recompute_group_bounds(&mut self.nodes);
        self.selection = new_sel;
        self.path_edit = None;
        self.touch();
    }

    /// Wraps the selection in a new frame sized to its bounding box.
    /// All selected nodes must share a parent list (like grouping).
    pub fn frame_selection(&mut self) {
        self.wrap_selection(NodeKind::Frame);
    }

    /// Converts the selection into a component (a reusable master).
    pub fn create_component(&mut self) {
        self.wrap_selection(NodeKind::Component);
    }

    /// Places an instance of the selected component beside it.
    pub fn create_instance(&mut self) {
        if self.selection.len() != 1 {
            return;
        }
        let Some(m) = find_node(&self.nodes, self.selection[0]) else {
            return;
        };
        if m.kind != NodeKind::Component {
            return;
        }
        let (mid, mx, my, mw, mh, mname) = (m.id, m.x, m.y, m.w, m.h, m.name.clone());
        self.snapshot_now();
        let id = self.add_node(NodeKind::Instance, mx + mw + 24.0, my, mw, mh);
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.component = mid;
            n.name = mname;
            n.fills.clear(); // the master paints the instance
        }
        self.selection = vec![id];
        self.touch();
    }

    fn wrap_selection(&mut self, kind: NodeKind) {
        if self.selection.is_empty() {
            return;
        }
        let mut paths: Vec<Vec<usize>> = Vec::new();
        for &id in &self.selection {
            match path_to(&self.nodes, id) {
                Some(p) => paths.push(p),
                None => return,
            }
        }
        let parent = paths[0][..paths[0].len() - 1].to_vec();
        if !paths.iter().all(|p| p[..p.len() - 1] == parent[..]) {
            return;
        }
        let Some((bx, by, bx2, by2)) = self.selection_bbox(&self.selection.clone()) else {
            return;
        };
        self.snapshot_now();

        let mut indices: Vec<usize> = paths.iter().map(|p| *p.last().unwrap()).collect();
        indices.sort_unstable();
        let insert_at = indices[indices.len() - 1] + 1 - indices.len();
        let full_parent_path = {
            let mut p = parent.clone();
            p.push(0);
            p
        };
        let list = list_at(&mut self.nodes, &full_parent_path);
        let mut children = Vec::new();
        for &i in indices.iter().rev() {
            children.insert(0, list.remove(i));
        }

        let id = self.next_id;
        self.next_id += 1;
        let name = match kind {
            NodeKind::Component => {
                format!("Component {}", count_kind(&self.nodes, NodeKind::Component) + 1)
            }
            _ => format!("Frame {}", count_kind(&self.nodes, NodeKind::Frame) + 1),
        };
        let frame = Node {
            id,
            name,
            kind,
            x: bx,
            y: by,
            w: bx2 - bx,
            h: by2 - by,
            rotation: 0.0,
            visible: true,
            locked: false,
            fills: vec![Paint::solid("#ffffff", 1.0)],
            strokes: Vec::new(),
            stroke_weight: 1.0,
            opacity: 1.0,
            blend_mode: default_blend_mode(),
            corner_radius: 0.0,
            text: String::new(),
            font_size: 16.0,
            font_family: default_font_family(),
            text_align: default_text_align(),
            text_valign: default_text_valign(),
            image: String::new(),
            points: Vec::new(),
            closed: false,
            inner: Vec::new(),
            spans: Vec::new(),
            component: 0,
            bool_op: String::new(),
            export_presets: Vec::new(),
            children,
        };
        let list = list_at(&mut self.nodes, &full_parent_path);
        list.insert(insert_at.min(list.len()), frame);
        self.selection = vec![id];
        self.touch();
    }

    // ----- align & distribute -----

    /// Aligns selected nodes within their joint bounding box.
    /// Modes: left, hcenter, right, top, vcenter, bottom.
    pub fn align_selection(&mut self, mode: &str) {
        let Some((bx, by, bx2, by2)) = self.align_box() else { return };
        self.snapshot_now();
        for id in self.selection.clone() {
            if let Some(n) = find_node_mut(&mut self.nodes, id) {
                let (x, y, x2, y2) = n.world_aabb();
                let (dx, dy) = match mode {
                    "left" => (bx - x, 0.0),
                    "hcenter" => ((bx + bx2 - x - x2) / 2.0, 0.0),
                    "right" => (bx2 - x2, 0.0),
                    "top" => (0.0, by - y),
                    "vcenter" => (0.0, (by + by2 - y - y2) / 2.0),
                    "bottom" => (0.0, by2 - y2),
                    _ => (0.0, 0.0),
                };
                shift_subtree(n, dx, dy);
            }
        }
        recompute_group_bounds(&mut self.nodes);
        self.touch();
    }

    pub fn can_align(&self) -> bool {
        self.align_box().is_some()
    }

    /// What layers align to: each other, or for a single one its frame.
    fn align_box(&self) -> Option<(f64, f64, f64, f64)> {
        match self.selection[..] {
            [] => None,
            [id] => parent_of(&self.nodes, id)
                .filter(|p| matches!(p.kind, NodeKind::Frame | NodeKind::Component))
                .map(Node::world_aabb),
            _ => self.selection_bbox(&self.selection),
        }
    }

    /// Distributes 3+ selected nodes with equal gaps along an axis ("h"/"v").
    pub fn distribute_selection(&mut self, axis: &str) {
        if self.selection.len() < 3 {
            return;
        }
        let horizontal = axis == "h";
        let mut items: Vec<(u32, f64, f64)> = self
            .selection
            .iter()
            .filter_map(|&id| {
                find_node(&self.nodes, id).map(|n| {
                    let (x, y, x2, y2) = n.world_aabb();
                    if horizontal { (id, x, x2 - x) } else { (id, y, y2 - y) }
                })
            })
            .collect();
        items.sort_by(|a, b| a.1.total_cmp(&b.1));
        let first_start = items[0].1;
        let last = items.last().unwrap();
        let span = (last.1 + last.2) - first_start;
        let total_size: f64 = items.iter().map(|i| i.2).sum();
        let gap = (span - total_size) / (items.len() - 1) as f64;

        self.snapshot_now();
        let mut cursor = first_start;
        for (id, pos, size) in items {
            let delta = cursor - pos;
            if let Some(n) = find_node_mut(&mut self.nodes, id) {
                if horizontal {
                    shift_subtree(n, delta, 0.0);
                } else {
                    shift_subtree(n, 0.0, delta);
                }
            }
            cursor += size + gap;
        }
        recompute_group_bounds(&mut self.nodes);
        self.touch();
    }

    // ----- canvas text editing & frame labels -----

    /// Solid colors used anywhere in the document (fills, strokes,
    /// gradient stops, text span colors), most frequent first, as a JSON
    /// array of hex strings. Feeds the picker's "document colors" row.
    pub fn document_colors(&self) -> String {
        fn add(counts: &mut Vec<(String, u32)>, c: &str) {
            if c.is_empty() {
                return;
            }
            match counts.iter_mut().find(|(k, _)| k == c) {
                Some(e) => e.1 += 1,
                None => counts.push((c.to_string(), 1)),
            }
        }
        fn walk(counts: &mut Vec<(String, u32)>, nodes: &[Node]) {
            for n in nodes {
                for p in n.fills.iter().chain(&n.strokes) {
                    add(counts, &p.color);
                    for s in &p.stops {
                        add(counts, &s.color);
                    }
                }
                for s in &n.spans {
                    add(counts, &s.color);
                }
                walk(counts, &n.children);
            }
        }
        let mut counts = Vec::new();
        walk(&mut counts, &self.nodes);
        counts.sort_by(|a, b| b.1.cmp(&a.1));
        counts.truncate(12);
        let colors: Vec<String> = counts.into_iter().map(|(c, _)| c).collect();
        serde_json::to_string(&colors).unwrap_or_else(|_| "[]".into())
    }

    /// Marks a node as being edited in an overlay; rendering skips it.
    /// Pass 0 to clear.
    pub fn set_editing_node(&mut self, id: u32) {
        self.editing = if id == 0 { None } else { Some(id) };
        self.touch();
    }

    /// The frame whose name label sits under a screen-space point.
    pub fn frame_label_at(&self, sx: f64, sy: f64) -> Option<u32> {
        self.frame_label_hit(sx, sy)
    }

    // ----- destructive ops -----

    pub fn delete_selection(&mut self) {
        // In vector-edit mode, Delete removes the selected anchors; the
        // node itself goes once fewer than two remain.
        if let Some(pe) = &self.path_edit {
            let id = pe.id;
            let mut sel = pe.selected.clone();
            if !sel.is_empty() {
                self.snapshot_now();
                sel.sort_unstable();
                sel.dedup();
                let mut remove_node = false;
                if let Some(n) = find_node_mut(&mut self.nodes, id) {
                    for &i in sel.iter().rev() {
                        if i < n.points.len() {
                            n.points.remove(i);
                        }
                    }
                    if n.points.len() < 2 {
                        remove_node = true;
                    } else {
                        sync_path_bounds(n);
                    }
                }
                if remove_node {
                    if let Some(path) = path_to(&self.nodes, id) {
                        let index = *path.last().unwrap();
                        list_at(&mut self.nodes, &path).remove(index);
                    }
                    self.path_edit = None;
                    self.selection.clear();
                } else if let Some(pe) = &mut self.path_edit {
                    pe.selected.clear();
                }
                dissolve_empty_groups(&mut self.nodes);
                recompute_group_bounds(&mut self.nodes);
                self.touch();
                return;
            }
        }
        if self.selection.is_empty() {
            return;
        }
        self.snapshot_now();
        for id in self.selection.clone() {
            if let Some(path) = path_to(&self.nodes, id) {
                let index = *path.last().unwrap();
                list_at(&mut self.nodes, &path).remove(index);
            }
        }
        dissolve_empty_groups(&mut self.nodes);
        recompute_group_bounds(&mut self.nodes);
        self.selection.clear();
        self.hovered = None;
        self.validate_path_edit();
        self.touch();
    }

    pub fn duplicate_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.snapshot_now();
        let mut new_ids = Vec::new();
        for id in self.selection.clone() {
            if let Some(path) = path_to(&self.nodes, id) {
                let index = *path.last().unwrap();
                let list = list_at(&mut self.nodes, &path);
                let mut copy = list[index].clone();
                assign_fresh_ids(&mut copy, &mut self.next_id);
                shift_subtree(&mut copy, 16.0, 16.0);
                new_ids.push(copy.id);
                list.insert(index + 1, copy);
            }
        }
        recompute_group_bounds(&mut self.nodes);
        self.selection = new_ids;
        self.touch();
    }

    /// Places an uploaded image as a new node (world coordinates) and
    /// selects it.
    pub fn add_image(&mut self, hash: &str, x: f64, y: f64, w: f64, h: f64) -> u32 {
        self.snapshot_now();
        let id = self.add_node(NodeKind::Image, x, y, w.max(1.0), h.max(1.0));
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.image = hash.to_string();
            n.fills.clear(); // the bitmap is the fill
            round_subtree(n);
        }
        self.selection = vec![id];
        self.touch();
        id
    }

    /// Adds a text with its box at (x, y).
    pub fn add_text(&mut self, text: &str, x: f64, y: f64, w: f64, h: f64) -> u32 {
        self.snapshot_now();
        let id = self.add_node(NodeKind::Text, x, y, w.max(1.0), h.max(1.0));
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.text = text.to_string();
            round_subtree(n);
        }
        self.selection = vec![id];
        self.touch();
        id
    }

    /// Moves a node to a new parent (0 = the root list), inserted before
    /// the sibling `before` in that parent's child list (0 = append, i.e.
    /// topmost). Children keep absolute coordinates, so nothing shifts.
    pub fn reparent(&mut self, id: u32, parent: u32, before: u32) {
        self.reparent_many(&[id], parent, before);
    }

    /// Reparents several nodes in one undo step, preserving their order
    /// (the outliner drags whole selections). Invalid moves are skipped.
    pub fn reparent_many(&mut self, ids: &[u32], parent: u32, before: u32) {
        let valid: Vec<u32> =
            ids.iter().copied().filter(|&id| self.can_reparent(id, parent)).collect();
        if valid.is_empty() {
            return;
        }
        self.snapshot_now();
        for &id in &valid {
            let path = path_to(&self.nodes, id).unwrap();
            let i = *path.last().unwrap();
            let node = list_at(&mut self.nodes, &path).remove(i);
            let list = if parent == 0 {
                &mut self.nodes
            } else {
                &mut find_node_mut(&mut self.nodes, parent).unwrap().children
            };
            let at = if before == 0 {
                list.len()
            } else {
                list.iter().position(|n| n.id == before).unwrap_or(list.len())
            };
            list.insert(at, node);
        }
        dissolve_empty_groups(&mut self.nodes);
        recompute_group_bounds(&mut self.nodes);
        self.retain_valid_selection();
        self.touch();
    }

    fn can_reparent(&self, id: u32, parent: u32) -> bool {
        if id == parent || find_node(&self.nodes, id).is_none() {
            return false;
        }
        // The target may not be inside the moved subtree.
        if let Some(n) = find_node(&self.nodes, id) {
            if parent != 0 && find_node(&n.children, parent).is_some() {
                return false;
            }
        }
        if parent != 0 {
            match find_node(&self.nodes, parent) {
                Some(p)
                    if matches!(
                        p.kind,
                        NodeKind::Frame | NodeKind::Group | NodeKind::Component | NodeKind::Bool
                    ) => {}
                _ => return false,
            }
        }
        true
    }

    /// After a move-drag, drops the dragged nodes into the topmost root
    /// frame under the selection's center, or back to the root when they
    /// land on open canvas. Runs inside the move's mutation, so the move
    /// and the reparent undo as one step. Children keep absolute
    /// coordinates, so nothing shifts.
    fn reparent_dropped(&mut self, ids: &[u32]) {
        let Some((bx, by, bx2, by2)) = self.selection_bbox(ids) else { return };
        let (cx, cy) = ((bx + bx2) / 2.0, (by + by2) / 2.0);
        let target = self
            .nodes
            .iter()
            .rev()
            .find(|f| {
                matches!(f.kind, NodeKind::Frame | NodeKind::Component)
                    && !ids.contains(&f.id)
                    && f.visible
                    && !f.locked
                    && f.contains(cx, cy)
            })
            .map_or(0, |f| f.id);
        for &id in ids {
            let Some(n) = find_node(&self.nodes, id) else { continue };
            // Frames don't nest (Figma 1.0 scope); group/bool members
            // travel with their container instead of escaping it.
            if matches!(n.kind, NodeKind::Frame | NodeKind::Component) {
                continue;
            }
            match parent_of(&self.nodes, id) {
                Some(p) if matches!(p.kind, NodeKind::Group | NodeKind::Bool) => continue,
                Some(p) if p.id == target => continue,
                None if target == 0 => continue,
                _ => {}
            }
            let path = path_to(&self.nodes, id).unwrap();
            let i = *path.last().unwrap();
            let node = list_at(&mut self.nodes, &path).remove(i);
            if target == 0 {
                self.nodes.push(node);
            } else if let Some(f) = find_node_mut(&mut self.nodes, target) {
                f.children.push(node);
            }
        }
    }

    // ----- clipboard & z-order -----

    /// Copies the selection into the engine's internal clipboard.
    pub fn copy_selection(&mut self) {
        let copies: Vec<Node> =
            self.selection.iter().filter_map(|&id| find_node(&self.nodes, id).cloned()).collect();
        if !copies.is_empty() {
            self.clipboard = copies;
        }
    }

    pub fn cut_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.copy_selection();
        self.delete_selection();
    }

    /// Pastes clipboard contents at a cascading offset, selecting the copies.
    pub fn paste_clipboard(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        self.snapshot_now();
        // Shift the clipboard itself so repeated pastes cascade.
        for n in &mut self.clipboard {
            shift_subtree(n, 16.0, 16.0);
        }
        let mut new_ids = Vec::new();
        let mut copies = self.clipboard.clone();
        for copy in &mut copies {
            assign_fresh_ids(copy, &mut self.next_id);
            new_ids.push(copy.id);
        }
        self.nodes.extend(copies);
        self.selection = new_ids;
        self.touch();
    }

    /// Pastes where the person is working: into the selected frame, or next
    /// to the selected layer inside its frame, and always within the `vw` by
    /// `vh` view. Copied frames stay at the top level.
    pub fn paste_in_view(&mut self, vw: f64, vh: f64) {
        let is_frame = |n: &Node| matches!(n.kind, NodeKind::Frame | NodeKind::Component);
        let target = match self.selection[..] {
            [id] if !self.clipboard.iter().any(is_frame) => find_node(&self.nodes, id)
                .filter(|n| is_frame(n))
                .or_else(|| parent_of(&self.nodes, id).filter(|p| is_frame(p)))
                .map(|f| (f.id, f.world_aabb())),
            _ => None,
        };
        self.paste_clipboard();
        let ids = self.selection.clone();
        let Some((x, y, x2, y2)) = self.selection_bbox(&ids) else { return };
        let (left, top) = self.to_world(0.0, 0.0);
        let (right, bottom) = self.to_world(vw, vh);
        let apart = |a: (f64, f64, f64, f64)| x2 <= a.0 || x >= a.2 || y2 <= a.1 || y >= a.3;
        // A frame that is itself out of view still takes what is pasted.
        let room = target.map(|t| t.1).unwrap_or((left, top, right, bottom));
        if apart(room) {
            let dx = ((room.0 + room.2 - x - x2) / 2.0).round();
            let dy = ((room.1 + room.3 - y - y2) / 2.0).round();
            // The clipboard moves along, so that the next paste cascades.
            for n in &mut self.clipboard {
                shift_subtree(n, dx, dy);
            }
            for &id in &ids {
                if let Some(n) = find_node_mut(&mut self.nodes, id) {
                    shift_subtree(n, dx, dy);
                }
            }
        }
        if let Some((frame, _)) = target {
            let at = self.nodes.len() - ids.len();
            let pasted = self.nodes.split_off(at);
            if let Some(f) = find_node_mut(&mut self.nodes, frame) {
                f.children.extend(pasted);
            }
            recompute_group_bounds(&mut self.nodes);
        }
        self.touch();
    }

    /// The copied nodes as a document, for other windows and programs.
    pub fn clipboard_json(&self) -> String {
        serde_json::to_string(&Document {
            version: DOC_VERSION,
            nodes: self.clipboard.clone(),
            next_id: self.next_id,
        })
        .unwrap_or_else(|_| EMPTY_DOC.to_string())
    }

    /// Takes nodes copied elsewhere, to be pasted with `paste_clipboard`.
    pub fn set_clipboard_json(&mut self, json: &str) -> bool {
        let Some(doc) = read_document(json).filter(|d| !d.nodes.is_empty()) else { return false };
        self.clipboard = doc.nodes;
        true
    }

    pub fn clipboard_len(&self) -> usize {
        self.clipboard.len()
    }

    pub fn bring_to_front(&mut self) {
        self.reorder_selection(true);
    }

    pub fn send_to_back(&mut self) {
        self.reorder_selection(false);
    }

    fn reorder_selection(&mut self, front: bool) {
        if self.selection.is_empty() {
            return;
        }
        self.snapshot_now();
        for id in self.selection.clone() {
            if let Some(path) = path_to(&self.nodes, id) {
                let index = *path.last().unwrap();
                let list = list_at(&mut self.nodes, &path);
                let node = list.remove(index);
                if front {
                    list.push(node);
                } else {
                    list.insert(0, node);
                }
            }
        }
        self.touch();
    }

    /// Topmost node under a screen-space point (for context menus).
    pub fn node_at(&self, sx: f64, sy: f64) -> Option<u32> {
        let (x, y) = self.to_world(sx, sy);
        self.hit_test(x, y)
    }

    /// Double-click "deep select": narrows the selection one container
    /// level along the hit chain under a screen point (group → child →
    /// grandchild…, Figma-style). Returns false at a leaf so callers can
    /// fall through to text or path editing.
    pub fn deep_select(&mut self, sx: f64, sy: f64) -> bool {
        let (x, y) = self.to_world(sx, sy);
        let mut chain: Vec<u32> = Vec::new();
        let mut list: &[Node] = &self.nodes;
        loop {
            let Some(n) = list
                .iter()
                .rev()
                .find(|n| n.visible && !n.locked && self.node_hit(n, x, y))
            else {
                break;
            };
            chain.push(n.id);
            if matches!(
                n.kind,
                NodeKind::Frame | NodeKind::Component | NodeKind::Group | NodeKind::Bool
            ) {
                list = &n.children;
            } else {
                break;
            }
        }
        if chain.is_empty() {
            return false;
        }
        // One level below the deepest currently-selected ancestor; with
        // no selection on the chain, behave like a plain click.
        let next = match chain.iter().rposition(|id| self.selection.contains(id)) {
            Some(i) if i + 1 < chain.len() => chain[i + 1],
            Some(_) => return false,
            None => chain[0],
        };
        self.settle_selection();
        self.selection = vec![next];
        self.touch();
        true
    }

    pub fn nudge(&mut self, dx: f64, dy: f64) {
        if self.selection.is_empty() {
            return;
        }
        self.snapshot_now();
        for id in self.selection.clone() {
            if let Some(n) = find_node_mut(&mut self.nodes, id) {
                shift_subtree(n, dx, dy);
            }
        }
        recompute_group_bounds(&mut self.nodes);
        self.touch();
    }

    // ----- export presets -----

    pub fn add_export_preset(&mut self, id: u32) {
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            n.export_presets.push(ExportPreset { scale: 1.0, format: ExportFormat::Png });
        }
        self.touch_doc();
        self.touch();
    }

    pub fn remove_export_preset(&mut self, id: u32, index: usize) {
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            if index < n.export_presets.len() {
                n.export_presets.remove(index);
            }
        }
        self.touch_doc();
        self.touch();
    }

    pub fn set_export_preset(&mut self, id: u32, index: usize, scale: f64, format: &str) {
        if let Some(n) = find_node_mut(&mut self.nodes, id) {
            if let Some(p) = n.export_presets.get_mut(index) {
                p.scale = scale.clamp(0.25, 8.0);
                p.format = if format == "svg" { ExportFormat::Svg } else { ExportFormat::Png };
            }
        }
        self.touch_doc();
        self.touch();
    }

    // ----- export rendering -----

    /// Draws one node's subtree at `scale`, with the node's top-left at the
    /// origin. Transparent background; no selection chrome.
    pub fn render_export(&self, p: &mut dyn Painter, id: u32, scale: f64) {
        if let Some(n) = find_node(&self.nodes, id) {
            p.push_transform(Affine::scale(scale, scale).then_inner(Affine::translate(-n.x, -n.y)));
            let scene = Scene { root: &self.nodes, zoom: scale, skip_text: None, visible: None };
            draw_node(p, n, 1.0, &scene, 0);
            p.pop();
        }
    }

    /// Serializes one node's subtree as a standalone SVG document.
    pub fn export_svg(&self, id: u32, measure: &mut dyn TextMeasure) -> String {
        ligma_render::svg::export_svg(&self.nodes, id, measure).unwrap_or_default()
    }

    // ----- undo -----

    pub fn undo(&mut self) {
        self.settle_selection();
        if let Some(step) = self.undo.pop() {
            let back = self.restore(step);
            self.redo.push(back);
        }
    }

    pub fn redo(&mut self) {
        self.settle_selection();
        if let Some(step) = self.redo.pop() {
            let back = self.restore(step);
            self.undo.push(back);
        }
    }

    /// Goes to a step of the history, and returns the step that leads back.
    fn restore(&mut self, step: Step) -> Step {
        let selection = std::mem::replace(&mut self.selection, step.selection);
        let nodes = step.nodes.map(|nodes| {
            self.touch_doc();
            std::mem::replace(&mut self.nodes, nodes)
        });
        self.retain_valid_selection();
        self.validate_path_edit();
        self.settled = self.selection.clone();
        self.edited = false;
        self.touch();
        Step { nodes, selection }
    }

    /// Records a changed selection as an undo step of its own, so that undo
    /// after a misclick brings the selection back instead of taking away the
    /// last edit. Everything that changes the selection or the document calls
    /// this first. The document stays the same, so redo stays possible.
    fn settle_selection(&mut self) {
        if std::mem::take(&mut self.edited) {
            self.settled = self.selection.clone();
        } else if self.settled != self.selection {
            let selection = std::mem::replace(&mut self.settled, self.selection.clone());
            self.undo.push(Step { nodes: None, selection });
        }
    }

    // ----- internals -----

    fn to_world(&self, sx: f64, sy: f64) -> (f64, f64) {
        ((sx - self.pan_x) / self.zoom, (sy - self.pan_y) / self.zoom)
    }

    fn zoom_around(&mut self, new_zoom: f64, cx: f64, cy: f64) {
        let new_zoom = new_zoom.clamp(0.02, 64.0);
        let scale = new_zoom / self.zoom;
        self.pan_x = cx - (cx - self.pan_x) * scale;
        self.pan_y = cy - (cy - self.pan_y) * scale;
        self.zoom = new_zoom;
    }

    /// Topmost node under a world-space point. Frame children are hit
    /// before the frame body; groups act as one unit. Hidden and locked
    /// nodes are not clickable.
    fn hit_test(&self, x: f64, y: f64) -> Option<u32> {
        for n in self.nodes.iter().rev() {
            if !n.visible || n.locked || !self.node_hit(n, x, y) {
                continue;
            }
            if matches!(n.kind, NodeKind::Frame | NodeKind::Component) {
                if let Some(c) = n
                    .children
                    .iter()
                    .rev()
                    .find(|c| c.visible && !c.locked && self.node_hit(c, x, y))
                {
                    return Some(c.id);
                }
                // A non-empty frame's body is click-transparent: only its
                // children, its label, or an empty frame hit directly.
                if !n.children.is_empty() {
                    continue;
                }
            }
            return Some(n.id);
        }
        None
    }

    /// Box containment for most nodes; paths test against the actual
    /// outline (with a zoom-aware grab tolerance) so empty bbox corners
    /// don't swallow clicks.
    fn node_hit(&self, n: &Node, x: f64, y: f64) -> bool {
        // Boolean groups hit against their computed result (even-odd),
        // so subtract holes don't swallow clicks.
        if n.kind == NodeKind::Bool {
            if !n.contains(x, y) {
                return false;
            }
            let mut inside = false;
            for ring in bool_rings(n) {
                if point_in_polygon(&ring, x, y) {
                    inside = !inside;
                }
            }
            return inside;
        }
        if n.kind != NodeKind::Path {
            return n.contains(x, y);
        }
        let tol = 4.0 / self.zoom;
        let inside_box = x >= n.x - tol
            && x <= n.x + n.w + tol
            && y >= n.y - tol
            && y <= n.y + n.h + tol;
        inside_box && path_hit(n, x, y, tol)
    }

    /// Resize handle under a screen-space point, on the selection's joint
    /// bounding box (works for single nodes, groups, and multi-selections).
    fn handle_at(&self, sx: f64, sy: f64) -> Option<usize> {
        if self.selection.is_empty() {
            return None;
        }
        let (bx, by, bx2, by2) = self.selection_bbox(&self.selection)?;
        let grab = 6.0;
        if let Some(i) = HANDLES[..4].iter().position(|(hx, hy)| {
            let px = (bx + hx * (bx2 - bx)) * self.zoom + self.pan_x;
            let py = (by + hy * (by2 - by)) * self.zoom + self.pan_y;
            (sx - px).abs() <= grab && (sy - py).abs() <= grab
        }) {
            return Some(i);
        }
        // Whole edges act as grab bands between the corner zones.
        let (x0, y0) = (bx * self.zoom + self.pan_x, by * self.zoom + self.pan_y);
        let (x1, y1) = (bx2 * self.zoom + self.pan_x, by2 * self.zoom + self.pan_y);
        let band = 4.0;
        let inx = sx > x0 + grab && sx < x1 - grab;
        let iny = sy > y0 + grab && sy < y1 - grab;
        if inx && (sy - y0).abs() <= band {
            return Some(4);
        }
        if iny && (sx - x1).abs() <= band {
            return Some(5);
        }
        if inx && (sy - y1).abs() <= band {
            return Some(6);
        }
        if iny && (sx - x0).abs() <= band {
            return Some(7);
        }
        None
    }

    /// Whether a screen-space point sits in the rotate ring just outside
    /// one of the selection bbox corners (beyond the resize grab).
    fn rotate_zone_at(&self, sx: f64, sy: f64) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let Some((bx, by, bx2, by2)) = self.selection_bbox(&self.selection) else {
            return false;
        };
        let (x0, y0) = (bx * self.zoom + self.pan_x, by * self.zoom + self.pan_y);
        let (x1, y1) = (bx2 * self.zoom + self.pan_x, by2 * self.zoom + self.pan_y);
        let outside = sx < x0 || sx > x1 || sy < y0 || sy > y1;
        outside
            && [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].iter().any(|&(cx, cy)| {
                let d = (sx - cx).hypot(sy - cy);
                d > 6.0 && d <= 22.0
            })
    }

    fn selection_bbox(&self, ids: &[u32]) -> Option<(f64, f64, f64, f64)> {
        let mut bbox: Option<(f64, f64, f64, f64)> = None;
        for &id in ids {
            if let Some(n) = find_node(&self.nodes, id) {
                let (nx, ny, nx2, ny2) = n.world_aabb();
                bbox = Some(match bbox {
                    None => (nx, ny, nx2, ny2),
                    Some((bx, by, bx2, by2)) => {
                        (bx.min(nx), by.min(ny), bx2.max(nx2), by2.max(ny2))
                    }
                });
            }
        }
        bbox
    }

    /// Nearest snap candidate for one moving edge coordinate, against the
    /// edges/centers of top-level nodes and of the moved nodes' direct
    /// parents (so a child's resize snaps to its frame). Returns the
    /// snapped position plus the candidate's perpendicular span for the
    /// guide line.
    fn snap_edge(&self, v: f64, vertical: bool, exclude: &[u32]) -> Option<(f64, f64, f64)> {
        let threshold = 6.0 / self.zoom;
        let mut best: Option<(f64, f64, f64, f64)> = None;
        let mut consider = |n: &Node| {
            let (nx, ny, nx2, ny2) = n.world_aabb();
            let cands = if vertical {
                [nx, (nx + nx2) / 2.0, nx2]
            } else {
                [ny, (ny + ny2) / 2.0, ny2]
            };
            let (from, to) = if vertical { (ny, ny2) } else { (nx, nx2) };
            for cand in cands {
                let d = cand - v;
                if d.abs() < threshold && best.map_or(true, |(bd, ..)| d.abs() < bd.abs()) {
                    best = Some((d, cand, from, to));
                }
            }
        };
        for n in &self.nodes {
            if n.visible && !exclude.contains(&n.id) {
                consider(n);
            }
        }
        for &id in exclude {
            if let Some(p) = parent_of(&self.nodes, id) {
                if p.visible {
                    consider(p);
                }
            }
        }
        best.map(|(_, pos, from, to)| (pos, from, to))
    }

    /// Snaps the moving selection's bounding box edges/centers to other
    /// top-level nodes, or its gaps to equal ones beside it, within a
    /// screen-space threshold, recording guides.
    fn apply_snapping(&mut self, moved_ids: &[u32]) {
        self.guides.clear();
        self.gaps.clear();
        let Some((bx, by, bx2, by2)) = self.selection_bbox(moved_ids) else {
            return;
        };
        let threshold = 6.0 / self.zoom;

        // (delta, snapped position, other box span on the perpendicular axis)
        let mut best_x: Option<(f64, f64, f64, f64)> = None;
        let mut best_y: Option<(f64, f64, f64, f64)> = None;
        // The top level, and inside a frame or group the neighbours there. A
        // group around the moved layers moves along, so it is no guide.
        let parent = moved_ids.first().and_then(|&id| parent_of(&self.nodes, id));
        let frame = parent.filter(|p| matches!(p.kind, NodeKind::Frame | NodeKind::Component));
        let siblings = parent.map_or(&[][..], |p| &p.children);
        let moves_along = |n: &Node| {
            !matches!(n.kind, NodeKind::Frame | NodeKind::Component)
                && moved_ids.iter().any(|&id| find_node(&n.children, id).is_some())
        };
        for n in self.nodes.iter().chain(frame).chain(siblings) {
            if !n.visible || moved_ids.contains(&n.id) || moves_along(n) {
                continue;
            }
            let (nx, ny, nx2, ny2) = n.world_aabb();
            for cand in [nx, (nx + nx2) / 2.0, nx2] {
                for own in [bx, (bx + bx2) / 2.0, bx2] {
                    let d = cand - own;
                    if d.abs() < threshold
                        && best_x.map_or(true, |(bd, ..)| d.abs() < bd.abs())
                    {
                        best_x = Some((d, cand, ny, ny2));
                    }
                }
            }
            for cand in [ny, (ny + ny2) / 2.0, ny2] {
                for own in [by, (by + by2) / 2.0, by2] {
                    let d = cand - own;
                    if d.abs() < threshold
                        && best_y.map_or(true, |(bd, ..)| d.abs() < bd.abs())
                    {
                        best_y = Some((d, cand, nx, nx2));
                    }
                }
            }
        }

        // Equal spacing counts only layers that sit side by side: the
        // neighbours in the same frame or group, or else the top level.
        let neighbours: Vec<spacing::Rect> = parent
            .map_or(&self.nodes, |p| &p.children)
            .iter()
            .filter(|n| n.visible && !moved_ids.contains(&n.id) && !moves_along(n))
            .map(Node::world_aabb)
            .collect();
        let flipped: Vec<spacing::Rect> = neighbours.iter().copied().map(spacing::flip).collect();
        let moving = (bx, by, bx2, by2);
        let dx = nearest_snap(&mut best_x, spacing::snap(moving, &neighbours, threshold));
        let dy = nearest_snap(
            &mut best_y,
            spacing::snap(spacing::flip(moving), &flipped, threshold),
        );
        if dx != 0.0 || dy != 0.0 {
            for &id in moved_ids {
                if let Some(n) = find_node_mut(&mut self.nodes, id) {
                    shift_subtree(n, dx, dy);
                }
            }
            recompute_group_bounds(&mut self.nodes);
        }
        if let Some((_, pos, from, to)) = best_x {
            self.guides.push(Guide {
                vertical: true,
                pos,
                from: from.min(by + dy),
                to: to.max(by2 + dy),
            });
        }
        if let Some((_, pos, from, to)) = best_y {
            self.guides.push(Guide {
                vertical: false,
                pos,
                from: from.min(bx + dx),
                to: to.max(bx2 + dx),
            });
        }
        let moved = (bx + dx, by + dy, bx2 + dx, by2 + dy);
        self.mark_gaps(false, &spacing::equal_gaps(moved, &neighbours));
        self.mark_gaps(true, &spacing::equal_gaps(spacing::flip(moved), &flipped));
    }

    /// Records a line across each gap, all on one level where the boxes allow.
    fn mark_gaps(&mut self, vertical: bool, gaps: &[spacing::Gap]) {
        let lo = gaps.iter().map(|g| g.lo).fold(f64::NEG_INFINITY, f64::max);
        let hi = gaps.iter().map(|g| g.hi).fold(f64::INFINITY, f64::min);
        self.gaps.extend(gaps.iter().map(|g| Guide {
            vertical,
            pos: if lo < hi { (lo + hi) / 2.0 } else { (g.lo + g.hi) / 2.0 },
            from: g.from,
            to: g.to,
        }));
    }

    /// Screen-space hit test for frame name labels (drawn above frames).
    fn frame_label_hit(&self, sx: f64, sy: f64) -> Option<u32> {
        for n in self.nodes.iter().rev() {
            if n.kind != NodeKind::Frame || !n.visible || n.locked {
                continue;
            }
            let (nx, ny, _, _) = n.world_aabb();
            let lx = nx * self.zoom + self.pan_x;
            let ly = ny * self.zoom + self.pan_y - 18.0;
            let lw = (n.name.chars().count() as f64) * 6.5 + 6.0;
            if sx >= lx && sx <= lx + lw && sy >= ly && sy <= ly + 16.0 {
                return Some(n.id);
            }
        }
        None
    }

    fn add_node(&mut self, kind: NodeKind, x: f64, y: f64, w: f64, h: f64) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let count = count_kind(&self.nodes, kind) + 1;
        let (name, fill) = match kind {
            NodeKind::Frame => (format!("Frame {count}"), "#ffffff"),
            NodeKind::Group => (format!("Group {count}"), "#ffffff"),
            NodeKind::Rect => (format!("Rectangle {count}"), "#d4d4d8"),
            NodeKind::Ellipse => (format!("Ellipse {count}"), "#d4d4d8"),
            NodeKind::Text => (format!("Text {count}"), "#18181b"),
            NodeKind::Image => (format!("Image {count}"), "#f4f4f5"),
            NodeKind::Path => (format!("Path {count}"), "#d4d4d8"),
            NodeKind::Component => (format!("Component {count}"), "#ffffff"),
            NodeKind::Instance => (format!("Instance {count}"), "#ffffff"),
            NodeKind::Bool => (format!("Boolean {count}"), "#d4d4d8"),
        };
        self.nodes.push(Node {
            id,
            name,
            kind,
            x,
            y,
            w,
            h,
            rotation: 0.0,
            visible: true,
            locked: false,
            fills: vec![Paint::solid(fill, 1.0)],
            strokes: Vec::new(),
            stroke_weight: 1.0,
            opacity: 1.0,
            blend_mode: default_blend_mode(),
            corner_radius: 0.0,
            text: if kind == NodeKind::Text { "Text".to_string() } else { String::new() },
            font_size: 16.0,
            font_family: default_font_family(),
            text_align: default_text_align(),
            text_valign: default_text_valign(),
            image: String::new(),
            points: Vec::new(),
            closed: false,
            inner: Vec::new(),
            spans: Vec::new(),
            component: 0,
            bool_op: String::new(),
            export_presets: Vec::new(),
            children: Vec::new(),
        });
        id
    }

    fn retain_valid_selection(&mut self) {
        let nodes = &self.nodes;
        self.selection.retain(|&id| find_node(nodes, id).is_some());
        self.hovered = None;
    }

    /// Stage an undo snapshot at the start of a drag; committed only if the
    /// drag actually changed the document.
    fn begin_mutation(&mut self) {
        self.pending_undo = Some(self.nodes.clone());
    }

    fn commit_mutation(&mut self) {
        if let Some(snap) = self.pending_undo.take() {
            self.push_undo(snap);
            self.touch_doc();
        }
    }

    /// Immediate snapshot for one-shot edits (panel fields, delete, nudge).
    fn snapshot_now(&mut self) {
        self.settle_selection();
        self.push_undo(self.nodes.clone());
        self.touch_doc();
    }

    /// Records an undo step. Each step is a whole copy of the document, so
    /// the oldest ones go once the history holds too much; the most recent
    /// steps always stay.
    fn push_undo(&mut self, snap: Vec<Node>) {
        self.undo.push(Step { nodes: Some(snap), selection: self.settled.clone() });
        self.edited = true;
        self.redo.clear();
        let mut weight = 0;
        let mut edits = 0;
        let keep = self
            .undo
            .iter()
            .rev()
            .take_while(|step| {
                weight += step.weight();
                edits += usize::from(step.nodes.is_some());
                edits <= MIN_UNDO_STEPS || weight <= MAX_UNDO_WEIGHT
            })
            .count();
        self.undo.drain(..self.undo.len() - keep);
    }

    fn touch(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    fn touch_doc(&mut self) {
        self.doc_generation = self.doc_generation.wrapping_add(1);
    }
}

