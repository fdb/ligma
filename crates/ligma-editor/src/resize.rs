//! The box around the selection: its handles, and resizing by them.

use super::*;

/// Corner handles clockwise from the top left, then the whole top, right,
/// bottom and left edges, which are grabbed without a visible handle.
pub(super) const HANDLES: [(f64, f64); 8] =
    [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)];

/// What the pointer started on and with.
pub(super) struct Grip {
    /// Copies of the layers as the drag began. Live values are worked out
    /// from these, so that repeated scaling never adds up errors.
    pub starts: Vec<Node>,
    pub from: Bounds,
    /// How far the box is turned, in degrees around its center.
    pub turn: f64,
    pub handle: usize,
    pub ox: f64,
    pub oy: f64,
}

/// One axis of a box while an edge of it is dragged.
struct Span {
    at: f64,
    size: f64,
    /// Which edge moves: 0 the near one, 1 the far one, 0.5 neither.
    edge: f64,
}

impl Span {
    fn drag(at: f64, size: f64, edge: f64, by: f64, centered: bool) -> Span {
        let grow = if edge == 0.5 { 0.0 } else { by * (edge * 2.0 - 1.0) };
        let mut s = Span { at, size, edge };
        s.resize(at, size, size + if centered { grow * 2.0 } else { grow }, centered);
        s
    }

    /// Takes a new size, holding the edge across from the dragged one, or
    /// the middle.
    fn resize(&mut self, at: f64, size: f64, to: f64, centered: bool) {
        let hold = if centered || self.edge == 0.5 { 0.5 } else { 1.0 - self.edge };
        self.at = at + (size - to) * hold;
        self.size = to;
    }

    fn moving(&self) -> f64 {
        self.at + self.size * self.edge
    }
}

impl Engine {
    /// The box the handles sit on, and how far it is turned around its
    /// center. A single turned layer keeps a box along its own sides.
    pub(super) fn selection_box(&self) -> Option<(Bounds, f64)> {
        if let [id] = self.selection[..] {
            let n = find_node(&self.nodes, id)?;
            return Some((Bounds::of(n), n.rotation));
        }
        let (x, y, x2, y2) = self.selection_bbox(&self.selection)?;
        Some((Bounds { x, y, w: x2 - x, h: y2 - y }, 0.0))
    }

    /// A screen point in the selection box's own space, with that box on
    /// screen as left, top, right and bottom.
    fn on_box(&self, sx: f64, sy: f64) -> Option<(f64, f64, [f64; 4])> {
        let (b, turn) = self.selection_box()?;
        let (z, px, py) = (self.zoom, self.pan_x, self.pan_y);
        let (x0, y0, x1, y1) = (b.x * z + px, b.y * z + py, (b.x + b.w) * z + px, (b.y + b.h) * z + py);
        let (sx, sy) = rotate_point(sx, sy, (x0 + x1) / 2.0, (y0 + y1) / 2.0, -turn);
        Some((sx, sy, [x0, y0, x1, y1]))
    }

    /// The resize handle under a screen point.
    pub(super) fn handle_at(&self, sx: f64, sy: f64) -> Option<usize> {
        let (sx, sy, [x0, y0, x1, y1]) = self.on_box(sx, sy)?;
        // A handle reaches less far into a small box, which leaves room to
        // drag the box itself.
        let reach = |out: f64, side: f64, grab: f64| out <= grab && -out <= grab.min(side / 4.0);
        let (w, h) = (x1 - x0, y1 - y0);
        let off = |hx: f64, hy: f64| {
            (if hx == 0.0 { x0 - sx } else { sx - x1 }, if hy == 0.0 { y0 - sy } else { sy - y1 })
        };
        let corner = HANDLES[..4].iter().position(|&(hx, hy)| {
            let (dx, dy) = off(hx, hy);
            reach(dx, w, 6.0) && reach(dy, h, 6.0)
        });
        if corner.is_some() {
            return corner;
        }
        // Whole edges can be grabbed between the corners.
        let (inx, iny) = (sx > x0 && sx < x1, sy > y0 && sy < y1);
        let band = 4.0;
        [(inx, y0 - sy, h), (iny, sx - x1, w), (inx, sy - y1, h), (iny, x0 - sx, w)]
            .iter()
            .position(|&(along, out, side)| along && reach(out, side, band))
            .map(|i| i + 4)
    }

    /// Whether a screen point is in the ring just outside a corner, which
    /// rotates.
    pub(super) fn rotate_zone_at(&self, sx: f64, sy: f64) -> bool {
        let Some((sx, sy, [x0, y0, x1, y1])) = self.on_box(sx, sy) else { return false };
        let outside = sx < x0 || sx > x1 || sy < y0 || sy > y1;
        outside
            && [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].iter().any(|&(cx, cy)| {
                let d = (sx - cx).hypot(sy - cy);
                d > 6.0 && d <= 22.0
            })
    }

    /// The cursor for a handle, turned along with the box.
    pub(super) fn handle_cursor(&self, handle: usize) -> &'static str {
        let turn = self.selection_box().map_or(0.0, |b| b.1);
        let (hx, hy) = HANDLES[handle];
        let angle = (hy - 0.5).atan2(hx - 0.5).to_degrees() + turn;
        match (angle / 45.0).round().rem_euclid(4.0) as u32 {
            0 => "ew-resize",
            1 => "nwse-resize",
            2 => "ns-resize",
            _ => "nesw-resize",
        }
    }

    /// Resizes what the grip holds for a pointer at a world point.
    pub(super) fn resize_drag(&mut self, g: &Grip, x: f64, y: f64, mods: Mods) {
        let b = g.from;
        let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
        // A turned box is dragged in its own space.
        let (x, y) = rotate_point(x, y, cx, cy, -g.turn);
        let (ox, oy) = rotate_point(g.ox, g.oy, cx, cy, -g.turn);
        let (hx, hy) = HANDLES[g.handle];
        let corner = hx != 0.5 && hy != 0.5;
        // Pictures keep their proportions unless Shift is held, because a
        // free resize crops them. Everything else is the other way around.
        let pictures = g.starts.iter().all(|s| s.kind == NodeKind::Image);
        let keep_ratio = corner && pictures != mods.shift && b.w > 0.0 && b.h > 0.0;
        let mut h = Span::drag(b.x, b.w, hx, x - ox, mods.alt);
        let mut v = Span::drag(b.y, b.h, hy, y - oy, mods.alt);

        self.guides.clear();
        if g.turn == 0.0 {
            let ids: Vec<u32> = g.starts.iter().map(|s| s.id).collect();
            let mut snapped = [None, None];
            for (i, (span, at, size)) in [(&mut h, b.x, b.w), (&mut v, b.y, b.h)].into_iter().enumerate() {
                if span.edge == 0.5 {
                    continue;
                }
                if !mods.ctrl && !keep_ratio {
                    snapped[i] = self.snap_edge(span.moving(), i == 0, &ids);
                }
                // Moving edges land on whole pixels, also when they have
                // nothing to snap to.
                let to = snapped[i].map_or(span.moving().round(), |s| s.0);
                let grow = (to - span.moving()) * (span.edge * 2.0 - 1.0);
                let total = span.size + if mods.alt { grow * 2.0 } else { grow };
                span.resize(at, size, total, mods.alt);
            }
            for (i, guide) in snapped.into_iter().enumerate() {
                let Some((pos, from, to)) = guide else { continue };
                let across = if i == 0 { &v } else { &h };
                let (lo, hi) = (across.at.min(across.at + across.size), across.at.max(across.at + across.size));
                self.guides.push(Guide { vertical: i == 0, pos, from: from.min(lo), to: to.max(hi) });
            }
        }
        if keep_ratio {
            // Follow whichever side changed more.
            let (fx, fy) = (h.size / b.w, v.size / b.h);
            let f = if (fx - 1.0).abs() >= (fy - 1.0).abs() { fx } else { fy }.abs();
            h.resize(b.x, b.w, b.w * f, mods.alt);
            v.resize(b.y, b.h, b.h * f, mods.alt);
        }
        for s in [&mut h, &mut v] {
            if s.size < 0.0 {
                s.at += s.size;
                s.size = -s.size;
            }
        }

        let fx = if b.w > 0.0 { h.size / b.w } else { 1.0 };
        let fy = if b.h > 0.0 { v.size / b.h } else { 1.0 };
        for s in &g.starts {
            let mut c = s.clone();
            if g.turn == 0.0 {
                resize_subtree(&mut c, b.x, b.y, h.at, v.at, fx, fy);
            } else {
                // The new box's center is where turning around the old one
                // puts it. What is inside a frame moves with its corner.
                let mid = rotate_point(h.at + h.size / 2.0, v.at + v.size / 2.0, cx, cy, g.turn);
                let corner = c.world_corners()[0];
                (c.x, c.y, c.w, c.h) = (mid.0 - h.size / 2.0, mid.1 - v.size / 2.0, h.size, v.size);
                let to = c.world_corners()[0];
                for child in &mut c.children {
                    shift_subtree(child, to.0 - corner.0, to.1 - corner.1);
                }
            }
            let id = c.id;
            if g.starts.len() == 1 {
                // A side sets the width that lines wrap at; any other handle
                // sets a size to keep.
                c.text_fit = match c.text_fit {
                    TextFit::Fixed => TextFit::Fixed,
                    _ if hy == 0.5 => TextFit::Height,
                    _ => TextFit::Fixed,
                };
            }
            if let Some(slot) = find_node_mut(&mut self.nodes, id) {
                *slot = c;
            }
            self.refit(id);
        }
        recompute_group_bounds(&mut self.nodes);
    }
}

/// Puts a resized layer's own box on whole pixels. Groups and paths keep
/// what is inside them exactly in proportion.
pub(super) fn settle_box(n: &mut Node) {
    if matches!(n.kind, NodeKind::Group | NodeKind::Bool | NodeKind::Path) {
        return;
    }
    n.w = n.w.round().max(1.0);
    n.h = n.h.round().max(1.0);
    if n.rotation == 0.0 {
        shift_subtree(n, n.x.round() - n.x, n.y.round() - n.y);
    }
}
