//! The editor canvas: the document under the camera, with selection
//! outlines, handles, guides and tool previews on top.

use super::resize::HANDLES;
use super::*;
use crate::theme::{Theme, theme};

const GUIDE: &str = "#f43f5e";

/// Draws editor chrome in world coordinates at screen-constant sizes.
struct Chrome<'a> {
    p: &'a mut dyn Painter,
    zoom: f64,
    t: &'static Theme,
}

impl Chrome<'_> {
    fn fill_box(&mut self, x: f64, y: f64, w: f64, h: f64, color: &str, alpha: f64) {
        let r = RoundedRect::new(x, y, w, h, 0.0);
        self.p.fill(Outline::Rect(r), &Paint::solid(color, 1.0), Bounds { x, y, w, h }, alpha);
    }

    fn stroke_box(&mut self, x: f64, y: f64, w: f64, h: f64, px: f64, color: &str) {
        let r = RoundedRect::new(x, y, w, h, 0.0);
        self.p.stroke(Outline::Rect(r), color, px / self.zoom, 1.0);
    }

    fn path(&mut self, path: &[PathEl], px: f64, color: &str) {
        self.p.stroke(Outline::Path(path, FillRule::NonZero), color, px / self.zoom, 1.0);
    }

    fn line(&mut self, a: (f64, f64), b: (f64, f64), px: f64, color: &str) {
        self.path(&[PathEl::Move(a.0, a.1), PathEl::Line(b.0, b.1)], px, color);
    }

    /// A square handle `size` screen pixels wide, centered on a point.
    fn square(&mut self, x: f64, y: f64, size: f64, fill: &str) {
        let s = size / self.zoom;
        self.fill_box(x - s / 2.0, y - s / 2.0, s, s, fill, 1.0);
        self.stroke_box(x - s / 2.0, y - s / 2.0, s, s, 1.0, self.t.select);
    }

    fn circle(&mut self, x: f64, y: f64, radius: f64) -> Vec<PathEl> {
        let r = radius / self.zoom;
        contour_path(&ellipse_contour(x - r, y - r, r * 2.0, r * 2.0), true)
    }

    fn dot(&mut self, x: f64, y: f64, radius: f64) {
        let path = self.circle(x, y, radius);
        let r = radius / self.zoom;
        let b = Bounds { x: x - r, y: y - r, w: r * 2.0, h: r * 2.0 };
        self.p.fill(Outline::Path(&path, FillRule::NonZero), &Paint::solid("#ffffff", 1.0), b, 1.0);
        self.path(&path, 1.0, self.t.select);
    }

    /// A line across a gap, with a tick at each end.
    fn gap(&mut self, g: &Guide) {
        let at = |along: f64, across: f64| {
            if g.vertical { (across, along) } else { (along, across) }
        };
        let tick = 4.0 / self.zoom;
        self.line(at(g.from, g.pos), at(g.to, g.pos), 1.0, GUIDE);
        for end in [g.from, g.to] {
            self.line(at(end, g.pos - tick), at(end, g.pos + tick), 1.0, GUIDE);
        }
    }

    fn marquee(&mut self, ox: f64, oy: f64, cx: f64, cy: f64) {
        let (x, y, w, h) = (ox.min(cx), oy.min(cy), (cx - ox).abs(), (cy - oy).abs());
        self.fill_box(x, y, w, h, self.t.select, 0.08);
        self.stroke_box(x, y, w, h, 1.0, self.t.select);
    }
}

impl Engine {
    /// Draws the canvas at a size in screen points. The painter's space on
    /// entry is screen points with the origin at the canvas's top-left.
    pub fn render(&self, p: &mut dyn Painter, width: f64, height: f64) {
        self.shown.set(Some((width, height)));
        let t = theme(self.dark.get());
        let screen = Bounds { x: 0.0, y: 0.0, w: width, h: height };
        p.fill(
            Outline::Rect(RoundedRect::new(0.0, 0.0, width, height, 0.0)),
            &Paint::solid(t.canvas, 1.0),
            screen,
            1.0,
        );
        p.push_transform(Affine {
            a: self.zoom,
            d: self.zoom,
            e: self.pan_x,
            f: self.pan_y,
            ..Affine::IDENTITY
        });
        let (x, y) = self.to_world(0.0, 0.0);
        let scene = Scene {
            root: &self.nodes,
            zoom: self.zoom,
            skip_text: self.editing,
            visible: Some(Bounds { x, y, w: width / self.zoom, h: height / self.zoom }),
        };
        for n in &self.nodes {
            draw_node(p, n, 1.0, &scene, 0);
        }

        let mut c = Chrome { p, zoom: self.zoom, t };
        if let Some(n) = self
            .hovered
            .filter(|id| !self.selection.contains(id))
            .and_then(|id| find_node(&self.nodes, id))
        {
            stroke_node_outline(c.p, n, t.select_soft, 1.5 / self.zoom);
        }
        // Vector-edit mode replaces the selection chrome with anchors.
        match &self.path_edit {
            None => self.draw_selection(&mut c),
            Some(pe) => self.draw_path_edit(&mut c, pe),
        }
        if let Drag::Marquee { ox, oy, cx, cy, .. } = self.drag {
            c.marquee(ox, oy, cx, cy);
        }
        for g in &self.guides {
            let (a, b) = if g.vertical {
                ((g.pos, g.from), (g.pos, g.to))
            } else {
                ((g.from, g.pos), (g.to, g.pos))
            };
            c.line(a, b, 1.0, GUIDE);
        }
        for g in &self.gaps {
            c.gap(g);
        }
        if let Some(pen) = &self.pen {
            draw_pen(&mut c, pen);
        }
        p.pop();
        self.draw_frame_labels(p);
        self.draw_gap_sizes(p);
        self.draw_selection_size(p);
    }

    /// Draws all layers as large as they fit, without anything around them.
    pub fn render_preview(&self, p: &mut dyn Painter, width: f64, height: f64, margin: f64) {
        let Some((zoom, e, f)) = self.fit(width, height, margin, 0.0001) else { return };
        p.push_transform(Affine { a: zoom, d: zoom, e, f, ..Affine::IDENTITY });
        let scene = Scene { root: &self.nodes, zoom, skip_text: None, visible: None };
        for n in &self.nodes {
            draw_node(p, n, 1.0, &scene, 0);
        }
        p.pop();
    }

    /// Outlines, then resize handles on the joint bounding box.
    fn draw_selection(&self, c: &mut Chrome) {
        for n in find_nodes(&self.nodes, &self.selection) {
            stroke_node_outline(c.p, n, c.t.select, 1.5 / self.zoom);
        }
        let Some((b, turn)) = self.selection_box() else { return };
        if self.selection.len() > 1 {
            c.stroke_box(b.x, b.y, b.w, b.h, 1.0, c.t.select);
        }
        c.p.push_transform(Affine::rotate_about(turn, b.x + b.w / 2.0, b.y + b.h / 2.0));
        for &(hx, hy) in &HANDLES[..4] {
            c.square(b.x + hx * b.w, b.y + hy * b.h, 7.0, "#ffffff");
        }
        c.p.pop();
    }

    fn draw_path_edit(&self, c: &mut Chrome, pe: &PathEdit) {
        let Some(n) = find_node(&self.nodes, pe.id) else { return };
        c.path(&contour_path(&n.points, n.closed), 1.0, c.t.select);
        // Hovered segment: a brighter stroke plus the midpoint dot that
        // inserts a new anchor when clicked.
        if let (PathDrag::None, Some(i)) = (&pe.drag, pe.hover_seg) {
            if i < segment_count(&n.points, n.closed) {
                let a = &n.points[i];
                let b = &n.points[(i + 1) % n.points.len()];
                c.path(&contour_path(&[a.clone(), b.clone()], false), 2.0, c.t.select_soft);
                let (mx, my) = segment_midpoint(&n.points, i);
                c.dot(mx, my, 4.0);
            }
        }
        for a in pe.selected.iter().filter_map(|&i| n.points.get(i)) {
            for (hx, hy) in [(a.hx_in, a.hy_in), (a.hx_out, a.hy_out)] {
                if hx != a.x || hy != a.y {
                    c.line((a.x, a.y), (hx, hy), 1.0, c.t.mid);
                    c.dot(hx, hy, 3.5);
                }
            }
        }
        for (i, a) in n.points.iter().enumerate() {
            c.square(a.x, a.y, 7.0, if pe.selected.contains(&i) { c.t.select } else { "#ffffff" });
        }
        if let PathDrag::Marquee { ox, oy, cx, cy } = pe.drag {
            c.marquee(ox, oy, cx, cy);
        }
        // Transform box around a multi-anchor selection: corner handles
        // scale; the ring outside them rotates.
        if let Some((bx, by, bx2, by2)) = anchors_bbox(n, &pe.selected) {
            c.stroke_box(bx, by, bx2 - bx, by2 - by, 1.0, c.t.select);
            for (x, y) in [(bx, by), (bx2, by), (bx2, by2), (bx, by2)] {
                c.square(x, y, 7.0, "#ffffff");
            }
        }
    }

    /// The size of each equal gap, in screen space beside its line.
    fn draw_gap_sizes(&self, p: &mut dyn Painter) {
        let font = Font::label(11.0);
        for g in &self.gaps {
            let size = ((g.to - g.from) * 10.0).round() / 10.0;
            let text = size.to_string();
            let (w, h) = (p.text_width(&text, &font) + 8.0, 16.0);
            let mid = (g.from + g.to) / 2.0;
            let (x, y) = if g.vertical {
                (g.pos * self.zoom + self.pan_x + 8.0, mid * self.zoom + self.pan_y - h / 2.0)
            } else {
                (mid * self.zoom + self.pan_x - w / 2.0, g.pos * self.zoom + self.pan_y + 8.0)
            };
            let pill = Outline::Rect(RoundedRect::new(x, y, w, h, 3.0));
            p.fill(pill, &Paint::solid(GUIDE, 1.0), Bounds { x, y, w, h }, 1.0);
            let baseline = Baseline::Alphabetic;
            p.fill_text(&TextRun { text: &text, font, x: x + 4.0, y: y + 12.0, baseline }, "#ffffff", 1.0);
        }
    }

    /// The width and height of what is selected, in screen space under it.
    fn draw_selection_size(&self, p: &mut dyn Painter) {
        if self.path_edit.is_some() || self.editing.is_some() || self.pen.is_some() {
            return;
        }
        let Some((b, turn)) = self.selection_box() else { return };
        let t = theme(self.dark.get());
        let font = Font::label(11.0);
        let round = |v: f64| (v * 100.0).round() / 100.0;
        let text = format!("{} × {}", round(b.w), round(b.h));
        let (w, h) = (p.text_width(&text, &font) + 12.0, 18.0);
        // Under the lowest corner, however the box is turned.
        let (sin, cos) = turn.to_radians().sin_cos();
        let reach = (b.w * sin.abs() + b.h * cos.abs()) / 2.0;
        let x = (b.x + b.w / 2.0) * self.zoom + self.pan_x - w / 2.0;
        let y = (b.y + b.h / 2.0 + reach) * self.zoom + self.pan_y + 8.0;
        let pill = Outline::Rect(RoundedRect::new(x, y, w, h, 4.0));
        p.fill(pill, &Paint::solid(t.accent, 1.0), Bounds { x, y, w, h }, 1.0);
        let run = TextRun { text: &text, font, x: x + 6.0, y: y + 13.0, baseline: Baseline::Alphabetic };
        p.fill_text(&run, t.on_accent, 1.0);
    }

    /// Frame names, in screen space so they stay readable at any zoom.
    fn draw_frame_labels(&self, p: &mut dyn Painter) {
        let t = theme(self.dark.get());
        let font = Font::label(11.0);
        for n in &self.nodes {
            if n.kind != NodeKind::Frame || !n.visible || self.editing == Some(n.id) {
                continue;
            }
            // Above the visual (rotated) box, not the local one.
            let (nx, ny, _, _) = n.world_aabb();
            let run = TextRun {
                text: &n.name,
                font,
                x: nx * self.zoom + self.pan_x,
                y: ny * self.zoom + self.pan_y - 6.0,
                baseline: Baseline::Alphabetic,
            };
            let selected = self.selection.contains(&n.id);
            p.fill_text(&run, if selected { t.accent } else { t.mid }, 1.0);
        }
    }
}

/// The path so far, a rubber band to the cursor, anchor dots, and a ring on
/// the first anchor once clicking it would close the path.
fn draw_pen(c: &mut Chrome, pen: &PenState) {
    let Some(last) = pen.anchors.last() else { return };
    let mut path = contour_path(&pen.anchors, false);
    if !pen.dragging {
        let (x, y) = pen.cur;
        path.push(PathEl::Cubic(last.hx_out, last.hy_out, x, y, x, y));
    }
    c.path(&path, 1.5, c.t.select);
    for (i, a) in pen.anchors.iter().enumerate() {
        c.square(a.x, a.y, 6.0, "#ffffff");
        if i == 0 && pen.anchors.len() >= 2 {
            let ring = c.circle(a.x, a.y, 6.0);
            c.path(&ring, 1.5, c.t.select);
        }
    }
}
