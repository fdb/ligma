//! Vector geometry: bezier flattening, path bounds and hit-testing,
//! shape outline contours, and the live boolean-group result.

use crate::clip::{region_clip, signed_area};
use crate::{fit_radii, Anchor, FillRule, Node, NodeKind, StrokeCap, StrokeJoin};

/// Samples per bezier segment when flattening (bounds, hit-testing).
pub const FLATTEN_STEPS: usize = 16;

pub fn cubic_point(p0: (f64, f64), c0: (f64, f64), c1: (f64, f64), p1: (f64, f64), t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        a * p0.0 + b * c0.0 + c * c1.0 + d * p1.0,
        a * p0.1 + b * c0.1 + c * c1.1 + d * p1.1,
    )
}

/// Flattens the path into a polyline (closing segment included if closed).
pub fn flatten_path(points: &[Anchor], closed: bool) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    if points.is_empty() {
        return out;
    }
    out.push((points[0].x, points[0].y));
    let segs = if closed { points.len() } else { points.len() - 1 };
    for i in 0..segs {
        let a = &points[i];
        let b = &points[(i + 1) % points.len()];
        for s in 1..=FLATTEN_STEPS {
            let t = s as f64 / FLATTEN_STEPS as f64;
            out.push(cubic_point(
                (a.x, a.y),
                (a.hx_out, a.hy_out),
                (b.hx_in, b.hy_in),
                (b.x, b.y),
                t,
            ));
        }
    }
    out
}

pub fn path_bounds(points: &[Anchor], closed: bool) -> (f64, f64, f64, f64) {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for a in points {
        (x0, y0, x1, y1) = (x0.min(a.x), y0.min(a.y), x1.max(a.x), y1.max(a.y));
    }
    for i in 0..segment_count(points, closed) {
        let (a, b) = (&points[i], &points[(i + 1) % points.len()]);
        for t in cubic_extrema(a.x, a.hx_out, b.hx_in, b.x)
            .into_iter()
            .chain(cubic_extrema(a.y, a.hy_out, b.hy_in, b.y))
            .flatten()
        {
            let (x, y) =
                cubic_point((a.x, a.y), (a.hx_out, a.hy_out), (b.hx_in, b.hy_in), (b.x, b.y), t);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    (x0, y0, x1 - x0, y1 - y0)
}

/// Where one coordinate of a bezier segment turns around, if it does
/// between its ends.
fn cubic_extrema(p0: f64, c0: f64, c1: f64, p1: f64) -> [Option<f64>; 2] {
    // The derivative, as a·t² + b·t + c.
    let a = p1 - p0 + 3.0 * (c0 - c1);
    let b = 2.0 * (p0 - 2.0 * c0 + c1);
    let c = c0 - p0;
    let inside = |t: f64| (t > 0.0 && t < 1.0).then_some(t);
    if a.abs() < 1e-12 {
        return [if b == 0.0 { None } else { inside(-c / b) }, None];
    }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return [None, None];
    }
    let root = disc.sqrt();
    [inside((-b + root) / (2.0 * a)), inside((-b - root) / (2.0 * a))]
}

/// The part of the document an export of a node shows: its box, grown to
/// include strokes that reach past it.
pub fn export_box(n: &Node) -> (f64, f64, f64, f64) {
    ink_bounds(n).unwrap_or_else(|| n.world_aabb())
}

/// The box around everything a node paints, with strokes, shadows and blur,
/// as `(x0, y0, x1, y1)`. `None` when it paints nothing.
pub fn ink_bounds(n: &Node) -> Option<(f64, f64, f64, f64)> {
    let (x0, y0, x1, y1) = plain_ink(n)?;
    // Three standard deviations hold all that can be seen of a blur.
    let soft = n.blur.max(0.0) * 1.5;
    let mut out = (x0 - soft, y0 - soft, x1 + soft, y1 + soft);
    for s in n.shadows.iter().filter(|s| !s.inner) {
        let reach = s.spread + s.blur.max(0.0) * 1.5;
        out.0 = out.0.min(x0 + s.x - reach);
        out.1 = out.1.min(y0 + s.y - reach);
        out.2 = out.2.max(x1 + s.x + reach);
        out.3 = out.3.max(y1 + s.y + reach);
    }
    Some(out)
}

/// The box around what a node paints before its own effects.
pub fn plain_ink(n: &Node) -> Option<(f64, f64, f64, f64)> {
    if !n.visible {
        return None;
    }
    let half = if n.strokes.is_empty() { 0.0 } else { n.stroke_weight.max(0.0) / 2.0 };
    match n.kind {
        NodeKind::Group => n.children.iter().filter_map(ink_bounds).reduce(|a, b| {
            (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
        }),
        NodeKind::Path | NodeKind::Bool => {
            let reach = if n.stroke_cap == StrokeCap::Square { half * 2f64.sqrt() } else { half };
            let mut b = (n.x - reach, n.y - reach, n.x + n.w + reach, n.y + n.h + reach);
            if half > 0.0 && n.stroke_join == StrokeJoin::Miter {
                let mut tip = |(x, y): (f64, f64)| {
                    b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
                };
                if n.kind == NodeKind::Bool {
                    for ring in bool_rings(n) {
                        let c: Vec<Anchor> = ring.iter().map(|&(x, y)| corner_anchor(x, y)).collect();
                        miter_tips(&c, true, half, n.miter_limit).for_each(&mut tip);
                    }
                } else {
                    for (c, closed) in n.contours() {
                        miter_tips(c, closed, half, n.miter_limit).for_each(&mut tip);
                    }
                }
            }
            Some(b)
        }
        _ => {
            let mut outer = Node::new(0, String::new(), NodeKind::Rect);
            (outer.x, outer.y) = (n.x - half, n.y - half);
            (outer.w, outer.h) = (n.w + 2.0 * half, n.h + 2.0 * half);
            outer.rotation = n.rotation;
            Some(outer.world_aabb())
        }
    }
}

/// The points of a stroke's mitered corners that reach past its width.
fn miter_tips(
    points: &[Anchor],
    closed: bool,
    half: f64,
    limit: f64,
) -> impl Iterator<Item = (f64, f64)> + '_ {
    let len = points.len();
    let joins = if closed { 0..len } else { 1..len.saturating_sub(1).max(1) };
    let unit = |from: (f64, f64), to: (f64, f64)| {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let d = dx.hypot(dy);
        (d > 1e-9).then(|| (dx / d, dy / d))
    };
    joins.filter_map(move |i| {
        let (prev, a, next) = (&points[(i + len - 1) % len], &points[i], &points[(i + 1) % len]);
        let at = (a.x, a.y);
        // Directions arriving at and leaving the corner; a missing handle
        // falls back to the neighbor's, then to the neighbor itself.
        let arrive = unit((a.hx_in, a.hy_in), at)
            .or_else(|| unit((prev.hx_out, prev.hy_out), at))
            .or_else(|| unit((prev.x, prev.y), at))?;
        let leave = unit(at, (a.hx_out, a.hy_out))
            .or_else(|| unit(at, (next.hx_in, next.hy_in)))
            .or_else(|| unit(at, (next.x, next.y)))?;
        let (bx, by) = (arrive.0 - leave.0, arrive.1 - leave.1);
        let l = bx.hypot(by);
        // Half the corner's inner angle has sine cos(turn / 2).
        let sine = (1.0 - (l / 2.0).powi(2)).max(0.0).sqrt();
        (l > 1e-6 && sine * limit >= 1.0)
            .then(|| (a.x + bx / l * half / sine, a.y + by / l * half / sine))
    })
}

/// Recomputes a path node's bounding box from its anchors.
pub fn sync_path_bounds(n: &mut Node) {
    if n.kind == NodeKind::Path && !n.points.is_empty() {
        let (mut x, mut y, mut x2, mut y2) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for (points, closed) in n.contours() {
            let (bx, by, bw, bh) = path_bounds(points, closed);
            x = x.min(bx);
            y = y.min(by);
            x2 = x2.max(bx + bw);
            y2 = y2.max(by + bh);
        }
        n.x = x;
        n.y = y;
        n.w = x2 - x;
        n.h = y2 - y;
    }
}

pub fn point_in_polygon(poly: &[(f64, f64)], x: f64, y: f64) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// How many polygon edges a leftward ray from the point crosses, and the
/// polygon's winding number around it.
pub fn crossings_and_winding(poly: &[(f64, f64)], x: f64, y: f64) -> (u32, i32) {
    let (mut crossings, mut winding) = (0, 0);
    for (i, &(xi, yi)) in poly.iter().enumerate() {
        let (xj, yj) = poly[(i + 1) % poly.len()];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            crossings += 1;
            winding += if yj > yi { 1 } else { -1 };
        }
    }
    (crossings, winding)
}

/// The contours of a non-zero path that still matter when it is filled
/// under the even-odd rule: those with paint on one side only. Contours
/// that cross each other keep their even-odd overlap.
fn nonzero_to_even_odd(contours: Vec<Vec<Anchor>>) -> Vec<Vec<Anchor>> {
    let flat: Vec<Vec<(f64, f64)>> = contours.iter().map(|c| flatten_path(c, true)).collect();
    let keep: Vec<bool> = flat
        .iter()
        .enumerate()
        .map(|(i, ring)| {
            let Some(&(x, y)) = ring.first() else { return false };
            let outside: i32 = flat
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != i)
                .map(|(_, other)| crossings_and_winding(other, x, y).1)
                .sum();
            let turn = if signed_area(ring) > 0.0 { 1 } else { -1 };
            (outside != 0) != (outside + turn != 0)
        })
        .collect();
    contours.into_iter().zip(keep).filter_map(|(c, k)| k.then_some(c)).collect()
}

pub fn dist_sq_to_segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let (dx, dy) = (bx - ax, by - ay);
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq > 0.0 {
        (((px - ax) * dx + (py - ay) * dy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (cx, cy) = (ax + t * dx, ay + t * dy);
    (px - cx) * (px - cx) + (py - cy) * (py - cy)
}

/// The number of bezier segments a contour draws.
pub fn segment_count(points: &[Anchor], closed: bool) -> usize {
    match points.len() {
        0 | 1 => 0,
        len => if closed { len } else { len - 1 },
    }
}

/// The closest segment of the contour within `tol` of the point, by
/// flattened-polyline distance.
pub fn nearest_segment(points: &[Anchor], closed: bool, x: f64, y: f64, tol: f64) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for i in 0..segment_count(points, closed) {
        let a = &points[i];
        let b = &points[(i + 1) % points.len()];
        let mut prev = (a.x, a.y);
        for s in 1..=FLATTEN_STEPS {
            let t = s as f64 / FLATTEN_STEPS as f64;
            let p = cubic_point((a.x, a.y), (a.hx_out, a.hy_out), (b.hx_in, b.hy_in), (b.x, b.y), t);
            let d = dist_sq_to_segment(x, y, prev.0, prev.1, p.0, p.1);
            if d <= tol * tol && best.map_or(true, |(_, bd)| d < bd) {
                best = Some((i, d));
            }
            prev = p;
        }
    }
    best.map(|(i, _)| i)
}

/// The on-curve midpoint (t = 0.5) of segment `i`.
pub fn segment_midpoint(points: &[Anchor], i: usize) -> (f64, f64) {
    let a = &points[i];
    let b = &points[(i + 1) % points.len()];
    cubic_point((a.x, a.y), (a.hx_out, a.hy_out), (b.hx_in, b.hy_in), (b.x, b.y), 0.5)
}

/// Splits segment `i` at parameter `t` (de Casteljau), inserting the new
/// anchor at `i + 1` without changing the curve's shape. A straight
/// segment gets a plain corner anchor so it stays line-like.
pub fn split_segment(points: &mut Vec<Anchor>, i: usize, t: f64) {
    let j = (i + 1) % points.len();
    let (a, b) = (points[i].clone(), points[j].clone());
    let straight = a.hx_out == a.x && a.hy_out == a.y && b.hx_in == b.x && b.hy_in == b.y;
    let new = if straight {
        let p = cubic_point((a.x, a.y), (a.hx_out, a.hy_out), (b.hx_in, b.hy_in), (b.x, b.y), t);
        corner_anchor(p.0, p.1)
    } else {
        let lerp = |p: (f64, f64), q: (f64, f64)| (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
        let (p0, c0) = ((a.x, a.y), (a.hx_out, a.hy_out));
        let (c1, p1) = ((b.hx_in, b.hy_in), (b.x, b.y));
        let (q0, q1, q2) = (lerp(p0, c0), lerp(c0, c1), lerp(c1, p1));
        let (r0, r1) = (lerp(q0, q1), lerp(q1, q2));
        let s = lerp(r0, r1);
        points[i].hx_out = q0.0;
        points[i].hy_out = q0.1;
        points[j].hx_in = q2.0;
        points[j].hy_in = q2.1;
        Anchor { x: s.0, y: s.1, hx_in: r0.0, hy_in: r0.1, hx_out: r1.0, hy_out: r1.1 }
    };
    points.insert(i + 1, new);
}

/// Precise hit test for a path node: within `tol` of the (flattened)
/// outline, or inside the fill when one is painted.
pub fn path_hit(n: &Node, x: f64, y: f64, tol: f64) -> bool {
    if n.points.len() < 2 {
        return false;
    }
    let reach = tol.max(n.stroke_weight / 2.0);
    let (mut crossings, mut winding) = (0, 0);
    for (contour, closed) in n.contours() {
        let flat = flatten_path(contour, closed);
        for w in flat.windows(2) {
            if dist_sq_to_segment(x, y, w[0].0, w[0].1, w[1].0, w[1].1) <= reach * reach {
                return true;
            }
        }
        // Fills close open contours implicitly.
        let (c, w) = crossings_and_winding(&flat, x, y);
        crossings += c;
        winding += w;
    }
    let inside = match n.fill_rule {
        FillRule::EvenOdd => crossings % 2 == 1,
        FillRule::NonZero => winding != 0,
    };
    !n.fills.is_empty() && inside
}


/// Bezier circle constant: handle length factor for a quarter arc.
pub const KAPPA: f64 = 0.5522847498;

pub fn corner_anchor(x: f64, y: f64) -> Anchor {
    Anchor { x, y, hx_in: x, hy_in: y, hx_out: x, hy_out: y }
}

/// A rectangle as a closed contour, clockwise from the top left; corner
/// radii in the same order become bezier arcs.
pub fn rect_contour(x: f64, y: f64, w: f64, h: f64, radii: [f64; 4]) -> Vec<Anchor> {
    let radii = fit_radii(radii, w, h);
    // Each corner, with the directions its sides arrive from and leave to.
    let corners = [
        ((x, y), (0.0, 1.0), (1.0, 0.0)),
        ((x + w, y), (-1.0, 0.0), (0.0, 1.0)),
        ((x + w, y + h), (0.0, -1.0), (-1.0, 0.0)),
        ((x, y + h), (1.0, 0.0), (0.0, -1.0)),
    ];
    let mut out = Vec::with_capacity(8);
    for ((cx, cy), from, to) in corners.into_iter().zip(radii).map(|((c, from, to), r)| {
        (c, (from.0 * r, from.1 * r), (to.0 * r, to.1 * r))
    }) {
        if from == to {
            out.push(corner_anchor(cx, cy));
            continue;
        }
        let (a, b) = ((cx + from.0, cy + from.1), (cx + to.0, cy + to.1));
        let bend = 1.0 - KAPPA;
        out.push(Anchor { hx_out: cx + from.0 * bend, hy_out: cy + from.1 * bend, ..corner_anchor(a.0, a.1) });
        out.push(Anchor { hx_in: cx + to.0 * bend, hy_in: cy + to.1 * bend, ..corner_anchor(b.0, b.1) });
    }
    // The contour begins on the top side.
    if out.len() > 4 && radii[0] > 0.0 {
        out.rotate_left(1);
    }
    out
}

/// An ellipse as four smooth anchors with kappa handles.
pub fn ellipse_contour(x: f64, y: f64, w: f64, h: f64) -> Vec<Anchor> {
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let (kx, ky) = (w / 2.0 * KAPPA, h / 2.0 * KAPPA);
    vec![
        Anchor { x: cx, y, hx_in: cx - kx, hy_in: y, hx_out: cx + kx, hy_out: y },
        Anchor { x: x + w, y: cy, hx_in: x + w, hy_in: cy - ky, hx_out: x + w, hy_out: cy + ky },
        Anchor { x: cx, y: y + h, hx_in: cx + kx, hy_in: y + h, hx_out: cx - kx, hy_out: y + h },
        Anchor { x, y: cy, hx_in: x, hy_in: cy + ky, hx_out: x, hy_out: cy - ky },
    ]
}

/// Applies a node's rotation to a contour built from its local box, so
/// boolean ops and flattening see the on-screen geometry.
fn rotate_contour(mut c: Vec<Anchor>, n: &Node) -> Vec<Anchor> {
    if n.rotation != 0.0 {
        let (cx, cy) = n.center();
        for a in &mut c {
            (a.x, a.y) = crate::model::rotate_point(a.x, a.y, cx, cy, n.rotation);
            (a.hx_in, a.hy_in) = crate::model::rotate_point(a.hx_in, a.hy_in, cx, cy, n.rotation);
            (a.hx_out, a.hy_out) =
                crate::model::rotate_point(a.hx_out, a.hy_out, cx, cy, n.rotation);
        }
    }
    c
}

/// Collects a node's outline contours for flattening (groups recurse;
/// text and images have no vector outline and contribute nothing).
pub fn collect_contours(n: &Node, out: &mut Vec<Vec<Anchor>>) {
    match n.kind {
        NodeKind::Rect | NodeKind::Frame | NodeKind::Component | NodeKind::Instance => {
            out.push(rotate_contour(rect_contour(n.x, n.y, n.w, n.h, n.radii()), n))
        }
        NodeKind::Ellipse => out.push(rotate_contour(ellipse_contour(n.x, n.y, n.w, n.h), n)),
        NodeKind::Path => {
            let contours: Vec<Vec<Anchor>> = n.contours().map(|(c, _)| c.clone()).collect();
            out.extend(match n.fill_rule {
                FillRule::NonZero if contours.len() > 1 => nonzero_to_even_odd(contours),
                _ => contours,
            });
        }
        NodeKind::Group => {
            for c in &n.children {
                collect_contours(c, out);
            }
        }
        NodeKind::Bool => {
            // The computed boolean result, as straight-line contours —
            // this is what flatten (⌘E) bakes into a real path.
            for ring in bool_rings(n) {
                out.push(ring.into_iter().map(|(x, y)| corner_anchor(x, y)).collect());
            }
        }
        NodeKind::Text | NodeKind::Image => {}
    }
}

pub fn bool_opcode(op: &str) -> u8 {
    match op {
        "intersect" => 0,
        "subtract" => 2,
        _ => 1, // union
    }
}

/// A node's outline as an even-odd region: every contour (including a
/// path's holes, a group's members, or a nested boolean's result),
/// flattened to polygon rings.
pub fn node_region(n: &Node) -> Vec<Vec<(f64, f64)>> {
    let mut contours = Vec::new();
    collect_contours(n, &mut contours);
    contours
        .iter()
        .filter(|c| c.len() >= 2)
        .map(|c| flatten_path(c, true))
        .collect()
}

/// Folds a list of regions through one boolean op, in order: the first
/// is the subject, each later one clips into the accumulated result.
pub fn fold_regions(regions: Vec<Vec<Vec<(f64, f64)>>>, opcode: u8) -> Vec<Vec<(f64, f64)>> {
    let mut acc: Option<Vec<Vec<(f64, f64)>>> = None;
    for region in regions {
        if region.is_empty() {
            continue;
        }
        acc = Some(match acc {
            None => region,
            Some(base) => region_clip(&base, &region, opcode),
        });
    }
    acc.unwrap_or_default()
}

/// The clip result of a bool node's children, as flattened polygon rings
/// filled under the even-odd rule. The first visible child is the
/// subject; each later child clips into the accumulated result, so 3+
/// children and shapes with holes both work.
pub fn bool_rings(n: &Node) -> Vec<Vec<(f64, f64)>> {
    let opcode = bool_opcode(&n.bool_op);
    fold_regions(
        n.children.iter().filter(|c| c.visible).map(node_region).collect(),
        opcode,
    )
}

