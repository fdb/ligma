//! The drawing pass: walks a node tree and issues [`Painter`] calls. Shared
//! by the editor canvas and by exports, on every platform.

use std::hash::{DefaultHasher, Hash, Hasher};

use crate::effects::Effect;
use crate::geometry::{bool_rings, ellipse_contour, plain_ink};
use crate::model::*;
use crate::painter::*;
use crate::text::layout_text;
use crate::tree::find_node;

/// Shared state for one drawing pass.
pub struct Scene<'a> {
    /// The whole document, for resolving instances to their component.
    pub root: &'a [Node],
    /// Device-independent zoom, so placeholder outlines stay hairlines.
    pub zoom: f64,
    /// A text node whose text an inline editor is showing instead.
    pub skip_text: Option<u32>,
    /// World-space region being shown; nodes outside it are skipped.
    pub visible: Option<Bounds>,
}

/// Instances can reference their own ancestor; nesting stops here.
const MAX_INSTANCE_DEPTH: u32 = 8;

pub fn draw_node(
    p: &mut dyn Painter,
    n: &Node,
    parent_alpha: f64,
    scene: &Scene,
    depth: u32,
) {
    if !n.visible || (scene.skip_text == Some(n.id) && n.kind == NodeKind::Text) {
        return;
    }
    if scene.visible.is_some_and(|v| !on_screen(n, v)) {
        return;
    }
    let alpha = parent_alpha * n.opacity;
    let blended = n.blend_mode != "normal";
    if blended {
        p.push_blend(&n.blend_mode);
    }
    if n.shadows.is_empty() && n.blur <= 0.0 {
        draw_content(p, n, alpha, scene, depth);
    } else {
        draw_with_effects(p, n, alpha, scene, depth);
    }
    if blended {
        p.pop();
    }
}

/// Draws a node between its shadows, blurred if it is.
fn draw_with_effects(p: &mut dyn Painter, n: &Node, alpha: f64, scene: &Scene, depth: u32) {
    let Some((x0, y0, x1, y1)) = plain_ink(n) else { return };
    let ink = Bounds { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
    // An effect needs the whole layer, also what is off screen.
    let whole = Scene { visible: None, ..*scene };
    let look = |n: &Node| {
        let mut h = DefaultHasher::new();
        hash_look(n, (ink.x, ink.y), scene, depth, &mut h);
        h.finish()
    };
    // A frame with a solid ground casts the shadow of its box, whatever is
    // in it.
    let solid = |f: &Paint| f.stops.is_empty() && f.opacity >= 1.0;
    let boxed = matches!(n.kind, NodeKind::Frame | NodeKind::Component) && n.fills.iter().any(solid);
    let caster = boxed.then(|| Node { children: Vec::new(), ..n.clone() });
    let caster = caster.as_ref().unwrap_or(n);
    let key = if n.shadows.is_empty() { 0 } else { look(caster) };
    let cast = |p: &mut dyn Painter, inner: bool| {
        for s in n.shadows.iter().filter(|s| s.inner == inner) {
            p.push_effect(key, Effect::Shadow(s), ink, alpha * s.opacity);
            draw_content(p, caster, 1.0, &whole, depth);
            p.pop();
        }
    };
    cast(p, false);
    if n.blur > 0.0 {
        p.push_effect(look(n), Effect::Blur(n.blur), ink, alpha);
        draw_content(p, n, 1.0, &whole, depth);
        p.pop();
    } else {
        draw_content(p, n, alpha, scene, depth);
    }
    cast(p, true);
}

/// Everything that decides how a node looks, apart from where it is: places
/// count from `from`.
fn hash_look(n: &Node, from: (f64, f64), scene: &Scene, depth: u32, h: &mut DefaultHasher) {
    fn num(v: f64, h: &mut DefaultHasher) {
        v.to_bits().hash(h);
    }
    // Moving a layer changes the last digits of what is in it.
    let place = |x: f64, y: f64, h: &mut DefaultHasher| {
        [x - from.0, y - from.1].map(|v| (v * 1024.0).round() as i64).hash(h);
    };
    fn paints(list: &[Paint], h: &mut DefaultHasher) {
        for p in list {
            (&p.color, &p.kind).hash(h);
            num(p.opacity, h);
            num(p.angle, h);
            p.transform.iter().flatten().for_each(|v| num(*v, h));
            for s in &p.stops {
                s.color.hash(h);
                num(s.position, h);
                num(s.opacity, h);
            }
        }
        list.len().hash(h);
    }
    (n.id, n.visible, n.kind as u8, n.stroke_cap as u8, n.stroke_join as u8, n.fill_rule as u8, n.closed).hash(h);
    (&n.blend_mode, &n.text, &n.font_family, &n.text_align, &n.text_valign, &n.image, &n.bool_op).hash(h);
    (n.font_weight, n.text_fit as u8, &n.open_inner, scene.skip_text == Some(n.id)).hash(h);
    let more = [n.stroke_weight, n.miter_limit, n.dash_offset, n.opacity, n.font_size, n.line_height, n.letter_spacing];
    place(n.x, n.y, h);
    [n.w, n.h, n.rotation, n.blur].iter().chain(&more).chain(&n.dashes).chain(&n.radii()).for_each(|v| num(*v, h));
    paints(&n.fills, h);
    paints(&n.strokes, h);
    for (points, _) in n.contours() {
        points.len().hash(h);
        for a in points {
            [(a.x, a.y), (a.hx_in, a.hy_in), (a.hx_out, a.hy_out)].iter().for_each(|&(x, y)| place(x, y, h));
        }
    }
    for s in &n.spans {
        (s.start, s.len, s.bold, s.italic, &s.color, &s.family, s.weight).hash(h);
        num(s.size, h);
    }
    for s in &n.shadows {
        (s.inner, &s.color).hash(h);
        [s.x, s.y, s.blur, s.spread, s.opacity].iter().for_each(|v| num(*v, h));
    }
    if n.kind == NodeKind::Instance && depth < MAX_INSTANCE_DEPTH {
        if let Some(m) = find_node(scene.root, n.component) {
            hash_look(m, from, scene, depth + 1, h);
        }
    }
    n.children.len().hash(h);
    n.children.iter().for_each(|c| hash_look(c, from, scene, depth, h));
}

/// Draws a node and what is in it, without its blend mode and effects.
fn draw_content(p: &mut dyn Painter, n: &Node, alpha: f64, scene: &Scene, depth: u32) {
    // Rotation applies to this node's own geometry only: children keep
    // world-true coordinates (frames un-rotate before drawing theirs).
    let rotated = n.rotation != 0.0;
    let (cx, cy) = n.center();
    if rotated {
        p.push_transform(Affine::rotate_about(n.rotation, cx, cy));
    }
    let bounds = Bounds::of(n);
    let rect = RoundedRect::of(n);
    match n.kind {
        NodeKind::Group => {
            for c in &n.children {
                draw_node(p, c, alpha, scene, depth);
            }
        }
        NodeKind::Instance => {
            let master = find_node(scene.root, n.component)
                .filter(|m| m.kind == NodeKind::Component && depth < MAX_INSTANCE_DEPTH);
            match master {
                Some(m) => {
                    let fx = if m.w > 0.0 { n.w / m.w } else { 1.0 };
                    let fy = if m.h > 0.0 { n.h / m.h } else { 1.0 };
                    p.push_transform(Affine {
                        a: fx,
                        d: fy,
                        e: n.x - m.x * fx,
                        f: n.y - m.y * fy,
                        ..Affine::IDENTITY
                    });
                    // Instances keep drawing the master's committed text
                    // even while the master is being edited elsewhere, and
                    // the master may itself be off screen.
                    let inner = Scene { skip_text: None, visible: None, ..*scene };
                    draw_node(p, m, alpha, &inner, depth + 1);
                    p.pop();
                }
                None => placeholder(p, n, scene.zoom, alpha),
            }
        }
        NodeKind::Component | NodeKind::Frame => {
            for (i, paint) in n.fills.iter().enumerate() {
                let a = alpha * paint.opacity;
                if i == 0 {
                    p.fill_shadowed(rect, paint, bounds, a);
                } else {
                    p.fill(Outline::Rect(rect), paint, bounds, a);
                }
            }
            stroke_paints(p, n, alpha, Outline::Rect(rect));
            if !n.children.is_empty() {
                // The clip is set in the frame's rotated space, then the
                // rotation is undone so children draw at their stored
                // world coordinates.
                p.push_clip(rect);
                if rotated {
                    p.push_transform(Affine::rotate_about(-n.rotation, cx, cy));
                }
                for c in &n.children {
                    draw_node(p, c, alpha, scene, depth);
                }
                if rotated {
                    p.pop();
                }
                p.pop();
            }
        }
        NodeKind::Rect => {
            for paint in &n.fills {
                p.fill(Outline::Rect(rect), paint, bounds, alpha * paint.opacity);
            }
            stroke_paints(p, n, alpha, Outline::Rect(rect));
        }
        NodeKind::Ellipse => {
            let path = contour_path(&ellipse_contour(n.x, n.y, n.w, n.h), true);
            fill_and_stroke(p, n, alpha, &path, FillRule::NonZero);
        }
        NodeKind::Text => {
            let lines = layout_text(n, p);
            for run in lines.iter().flat_map(|l| &l.runs) {
                let tr = TextRun {
                    text: &run.text,
                    font: run.style.font(n),
                    x: run.x,
                    y: run.y,
                    baseline: Baseline::EmTop,
                };
                for paint in &n.fills {
                    let color = if run.style.color.is_empty() { &paint.color } else { &run.style.color };
                    p.fill_text(&tr, color, alpha * paint.opacity);
                }
                if n.stroke_weight > 0.0 {
                    for paint in &n.strokes {
                        p.stroke_text(&tr, &paint.color, n.stroke_weight, alpha * paint.opacity);
                    }
                }
            }
        }
        NodeKind::Path => {
            if n.points.len() >= 2 {
                fill_and_stroke(p, n, alpha, &node_path(n), n.fill_rule);
            }
        }
        NodeKind::Bool => {
            // The live clip of the children; the sources themselves are
            // never drawn, only their combined outline.
            let path = rings_path(&bool_rings(n));
            if !path.is_empty() {
                fill_and_stroke(p, n, alpha, &path, FillRule::EvenOdd);
            }
        }
        NodeKind::Image => {
            if !p.image(&n.image, rect, alpha) {
                placeholder(p, n, scene.zoom, alpha);
            }
            stroke_paints(p, n, alpha, Outline::Rect(rect));
        }
    }
    if rotated {
        p.pop();
    }
}

/// Whether any of a node's ink can fall inside the visible region.
fn on_screen(n: &Node, v: Bounds) -> bool {
    let soft = n.shadows.iter().map(|s| s.x.abs().max(s.y.abs()) + s.blur * 1.5 + s.spread);
    let effects = soft.fold(n.blur * 1.5, f64::max).max(0.0);
    // Groups and booleans draw children that carry their own strokes, so
    // each child decides for itself.
    if n.kind == NodeKind::Group {
        return true;
    }
    let mut pad = n.stroke_weight.max(0.0) * n.miter_limit.clamp(2.0, 12.0) / 2.0 + 8.0 + effects; // miter joins reach past the edge
    if n.kind == NodeKind::Text {
        // Text can overflow its box, at most by all of it on one line or
        // with every character on a line of its own.
        let size = n.spans.iter().map(|s| s.size).fold(n.font_size, f64::max);
        pad += n.text.chars().count() as f64 * size * 2.0;
    }
    n.intersects(v.x - pad, v.y - pad, v.w + pad * 2.0, v.h + pad * 2.0)
}

fn fill_and_stroke(p: &mut dyn Painter, n: &Node, alpha: f64, path: &[PathEl], rule: FillRule) {
    for paint in &n.fills {
        p.fill(Outline::Path(path, rule), paint, Bounds::of(n), alpha * paint.opacity);
    }
    stroke_paints(p, n, alpha, Outline::Path(path, rule));
}

fn stroke_paints(p: &mut dyn Painter, n: &Node, alpha: f64, o: Outline) {
    if n.stroke_weight <= 0.0 {
        return;
    }
    for paint in &n.strokes {
        p.stroke_styled(o, paint, Bounds::of(n), &StrokeStyle::of(n), alpha * paint.opacity);
    }
}

/// A crossed box for content that can't be drawn: a loading image or an
/// instance whose component is gone.
fn placeholder(p: &mut dyn Painter, n: &Node, zoom: f64, alpha: f64) {
    let b = Bounds { x: n.x, y: n.y, w: n.w, h: n.h };
    let r = Outline::Rect(RoundedRect::new(n.x, n.y, n.w, n.h, 0.0));
    p.fill(r, &Paint::solid("#f4f4f5", 1.0), b, alpha);
    p.stroke(r, "#d4d4d8", 1.0 / zoom, alpha);
    let cross = [PathEl::Move(n.x, n.y), PathEl::Line(n.x + n.w, n.y + n.h)];
    p.stroke(Outline::Path(&cross, FillRule::NonZero), "#d4d4d8", 1.0 / zoom, alpha);
}

/// Strokes a node's outline along its (possibly rotated) box.
pub fn stroke_node_outline(p: &mut dyn Painter, n: &Node, color: &str, width: f64) {
    if n.rotation == 0.0 {
        p.stroke(Outline::Rect(RoundedRect::new(n.x, n.y, n.w, n.h, 0.0)), color, width, 1.0);
        return;
    }
    let path = rings_path(&[n.world_corners().to_vec()]);
    p.stroke(Outline::Path(&path, FillRule::NonZero), color, width, 1.0);
}

/// A bezier contour as path elements.
pub fn contour_path(points: &[Anchor], closed: bool) -> Vec<PathEl> {
    let mut out = Vec::with_capacity(points.len() + 2);
    push_contour(&mut out, points, closed);
    out
}

/// Every contour of a path node as one path, so contour overlaps can
/// become holes.
pub fn node_path(n: &Node) -> Vec<PathEl> {
    let mut out = Vec::new();
    for (points, closed) in n.contours() {
        push_contour(&mut out, points, closed);
    }
    out
}

/// Closed polygon rings as one path.
pub fn rings_path(rings: &[Vec<(f64, f64)>]) -> Vec<PathEl> {
    let mut out = Vec::new();
    for ring in rings {
        let Some((&(x, y), rest)) = ring.split_first() else { continue };
        out.push(PathEl::Move(x, y));
        out.extend(rest.iter().map(|&(x, y)| PathEl::Line(x, y)));
        out.push(PathEl::Close);
    }
    out
}

fn push_contour(out: &mut Vec<PathEl>, points: &[Anchor], closed: bool) {
    let Some(first) = points.first() else { return };
    out.push(PathEl::Move(first.x, first.y));
    let segs = if closed { points.len() } else { points.len() - 1 };
    for i in 0..segs {
        let a = &points[i];
        let b = &points[(i + 1) % points.len()];
        let straight = a.hx_out == a.x && a.hy_out == a.y && b.hx_in == b.x && b.hy_in == b.y;
        out.push(if straight {
            PathEl::Line(b.x, b.y)
        } else {
            PathEl::Cubic(a.hx_out, a.hy_out, b.hx_in, b.hy_in, b.x, b.y)
        });
    }
    if closed {
        out.push(PathEl::Close);
    }
}
