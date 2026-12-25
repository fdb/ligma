//! What every importer does with the shapes it reads: placing them as nodes,
//! and undoing what a file format needs several objects for.

use sha2::{Digest, Sha256};

use crate::geometry::*;
use crate::model::*;
use crate::painter::*;
use crate::tree::*;

/// Coordinates beyond this are garbage, and could overflow to infinity
/// once edited, which a saved document can't hold.
pub const MAX_COORD: f64 = 1e9;
/// Layers inside layers in the result: more than any real artwork has, and
/// well within what a document can hold wherever it lands.
pub const MAX_NESTING: usize = 40;
/// How many pages of a file are opened at a time: a design file, not a book.
pub const MAX_PAGES: usize = 200;

pub struct EmbeddedImage {
    /// The first 16 bytes of the SHA-256 of `bytes`, in hex: the name
    /// assets are stored under, and what image nodes refer to.
    pub hash: String,
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

impl EmbeddedImage {
    /// Names a bitmap by its content, and reads its size in pixels. `None`
    /// when it isn't in a format Ligma can show.
    pub fn new(bytes: Vec<u8>) -> Option<(EmbeddedImage, (f64, f64))> {
        let mime = match imagesize::image_type(&bytes).ok()? {
            imagesize::ImageType::Png => "image/png",
            imagesize::ImageType::Jpeg => "image/jpeg",
            imagesize::ImageType::Gif => "image/gif",
            imagesize::ImageType::Webp => "image/webp",
            #[allow(unreachable_patterns)]
            _ => return None,
        };
        let size = imagesize::blob_size(&bytes).ok()?;
        let digest = Sha256::digest(&bytes);
        let hash = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
        Some((EmbeddedImage { hash, mime, bytes }, (size.width as f64, size.height as f64)))
    }
}
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Skipped {
    /// A plural noun phrase, such as "pattern fills".
    pub what: &'static str,
    pub count: usize,
}

/// Counts one more thing that was left out.
pub fn skip(list: &mut Vec<Skipped>, what: &'static str) {
    match list.iter_mut().find(|s| s.what == what) {
        Some(s) => s.count += 1,
        None => list.push(Skipped { what, count: 1 }),
    }
}
/// One line of a path.
pub struct Contour {
    pub points: Vec<Anchor>,
    pub closed: bool,
}

// ----- placing -----

pub fn transform_points(points: &mut [Anchor], m: Affine) {
    for a in points {
        (a.x, a.y) = m.apply(a.x, a.y);
        (a.hx_in, a.hy_in) = m.apply(a.hx_in, a.hy_in);
        (a.hx_out, a.hy_out) = m.apply(a.hx_out, a.hy_out);
    }
}

/// A box under a transform that keeps its corners square, or `None` when
/// the transform doesn't.
pub fn place_box(kind: NodeKind, b: Bounds, radius: f64, m: Affine) -> Option<Node> {
    let (sx, sy) = (m.a.hypot(m.b), m.c.hypot(m.d));
    if sx <= 0.0 || sy <= 0.0 || (m.a * m.c + m.b * m.d).abs() > 1e-6 * sx * sy {
        return None;
    }
    if radius > 0.0 && (sx - sy).abs() > 1e-6 * sx {
        return None;
    }
    let (cx, cy) = m.apply(b.x + b.w / 2.0, b.y + b.h / 2.0);
    let (mut w, mut h) = (b.w * sx, b.h * sy);
    // Boxes and ellipses look the same mirrored or turned halfway, so the
    // turn reduces to (-90, 90], and a quarter turn to swapped sides.
    let mut turn = snap_angle(m.b.atan2(m.a).to_degrees().rem_euclid(180.0));
    if turn == 180.0 {
        turn = 0.0;
    } else if turn == 90.0 {
        (w, h, turn) = (h, w, 0.0);
    } else if turn > 90.0 {
        turn -= 180.0;
    }
    let mut n = Node::new(0, String::new(), kind);
    (n.x, n.y, n.w, n.h) = (cx - w / 2.0, cy - h / 2.0, w, h);
    n.rotation = turn;
    n.corner_radius = radius * sx;
    Some(n)
}

/// Removes the noise trigonometry leaves on round angles.
pub fn snap_angle(deg: f64) -> f64 {
    let r = (deg * 1e6).round() / 1e6;
    if r == 0.0 { 0.0 } else { r }
}

pub fn path_node(contours: Vec<Contour>, rule: FillRule) -> Option<Node> {
    let mut contours = contours.into_iter().filter(|c| c.points.len() >= 2);
    let first = contours.next()?;
    let mut n = Node::new(0, String::new(), NodeKind::Path);
    n.points = first.points;
    n.closed = first.closed;
    for (i, c) in contours.enumerate() {
        n.inner.push(c.points);
        if !c.closed {
            n.open_inner.push(i);
        }
    }
    n.fill_rule = rule;
    sync_path_bounds(&mut n);
    Some(n)
}

pub fn is_sane(n: &Node) -> bool {
    let ok = |v: f64| v.is_finite() && v.abs() < MAX_COORD;
    [n.x, n.y, n.w, n.h, n.rotation, n.corner_radius, n.font_size].into_iter().all(ok)
        && n.contours().flat_map(|(c, _)| c).all(|a| {
            [a.x, a.y, a.hx_in, a.hy_in, a.hx_out, a.hy_out].into_iter().all(ok)
        })
}

/// Whether a path is a plain rectangle with level sides.
fn is_upright_box(n: &Node) -> bool {
    if !n.inner.is_empty() || n.points.len() != 4 {
        return false;
    }
    let tolerance = 1e-6 * n.w.max(n.h);
    let near = |a: f64, b: f64| (a - b).abs() <= tolerance;
    let p = &n.points;
    p.iter().all(|a| near(a.hx_in, a.x) && near(a.hy_in, a.y) && near(a.hx_out, a.x) && near(a.hy_out, a.y))
        && (0..4).all(|i| {
            let (a, b) = (&p[i], &p[(i + 1) % 4]);
            // Sides alternate between level and upright.
            let level = near(p[0].y, p[1].y) == (i % 2 == 0);
            if level { near(a.y, b.y) } else { near(a.x, b.x) }
        })
}

/// The rectangle, rounded rectangle or ellipse that a single closed contour
/// draws, for formats that only know paths. Turned ones count too.
pub fn recognize(points: &[Anchor]) -> Option<Node> {
    let mut p: Vec<Anchor> = Vec::with_capacity(points.len());
    let extent = points.iter().map(|a| (a.x - points[0].x).abs().max((a.y - points[0].y).abs())).fold(0.0, f64::max);
    let tolerance = 2e-3 * extent;
    let near = |x: f64, y: f64| (x - y).abs() <= tolerance;
    // Paths often return to their start before closing.
    for a in points {
        match p.last_mut().filter(|b| near(a.x, b.x) && near(a.y, b.y)) {
            Some(b) => (b.hx_out, b.hy_out) = (a.hx_out, a.hy_out),
            None => p.push(a.clone()),
        }
    }
    if p.len() > 1 && near(p[0].x, p[p.len() - 1].x) && near(p[0].y, p[p.len() - 1].y) {
        let last = p.pop()?;
        (p[0].hx_in, p[0].hy_in) = (last.hx_in, last.hy_in);
    }
    if extent <= 0.0 || !matches!(p.len(), 4 | 6 | 8) {
        return None;
    }
    let straight = |i: usize| {
        let (a, b) = (&p[i], &p[(i + 1) % p.len()]);
        near(a.hx_out, a.x) && near(a.hy_out, a.y) && near(b.hx_in, b.x) && near(b.hy_in, b.y)
    };
    let to = |a: &Anchor, b: &Anchor| (b.x - a.x, b.y - a.y);
    let side = (0..p.len()).find(|i| straight(*i));
    let (dx, dy) = match side {
        Some(i) => to(&p[i], &p[(i + 1) % p.len()]),
        None => to(&p[0], &p[2]),
    };
    // Work in the shape's own directions, then turn the result back.
    let turn = Affine::rotate_about(dy.atan2(dx).to_degrees(), 0.0, 0.0);
    transform_points(&mut p, turn.inverse()?);
    let (x0, y0, w, h) = path_bounds(&p, true);
    let x1 = x0 + w;
    if w <= tolerance || h <= tolerance {
        return None;
    }
    let same = |shape: Vec<Anchor>| {
        let n = p.len();
        let flip = |a: &Anchor| Anchor { hx_in: a.hx_out, hy_in: a.hy_out, hx_out: a.hx_in, hy_out: a.hy_in, ..a.clone() };
        let reversed: Vec<Anchor> = shape.iter().rev().map(flip).collect();
        shape.len() == n
            && [shape, reversed].iter().any(|s| {
                (0..n).any(|k| {
                    (0..n).all(|i| {
                        let (a, b) = (&p[i], &s[(i + k) % n]);
                        let slack = 4.0 * tolerance;
                        near(a.x, b.x) && near(a.y, b.y)
                            && (a.hx_in - b.hx_in).abs() <= slack && (a.hy_in - b.hy_in).abs() <= slack
                            && (a.hx_out - b.hx_out).abs() <= slack && (a.hy_out - b.hy_out).abs() <= slack
                    })
                })
            })
    };
    let b = Bounds { x: x0, y: y0, w, h };
    if side.is_none() {
        return same(ellipse_contour(x0, y0, w, h)).then(|| place_box(NodeKind::Ellipse, b, 0.0, turn))?;
    }
    // The first curve from the side found is a corner.
    let radius = p.iter().map(|a| (a.x - x0).min(x1 - a.x)).fold(0.0, f64::max);
    let mut shape = rect_contour(x0, y0, w, h, [radius; 4]);
    // Half circles at the ends leave no side between two corners.
    shape.dedup_by(|b, a| {
        let same = near(a.x, b.x) && near(a.y, b.y);
        if same {
            (a.hx_out, a.hy_out) = (b.hx_out, b.hy_out);
        }
        same
    });
    if shape.len() == p.len() + 1 {
        let last = shape.pop()?;
        (shape[0].hx_in, shape[0].hy_in) = (last.hx_in, last.hy_in);
    }
    same(shape).then(|| place_box(NodeKind::Rect, b, if radius <= tolerance { 0.0 } else { radius }, turn))?
}

/// The frame that cuts off what lies outside a shape, when a frame can.
pub fn clip_frame(mut shape: Node) -> Option<Node> {
    match shape.kind {
        NodeKind::Rect => {}
        NodeKind::Ellipse if (shape.w - shape.h).abs() < 1e-6 * shape.w => shape.corner_radius = shape.w / 2.0,
        NodeKind::Path if is_upright_box(&shape) => {}
        _ => return None,
    }
    shape.kind = NodeKind::Frame;
    shape.points.clear();
    shape.closed = false;
    Some(shape)
}
/// A gradient as the paint of a placed node. `world` maps gradient space (see
/// [`Paint::transform`]) to the document. A gradient too small or too large
/// to draw becomes its last color.
pub fn place_gradient(
    kind: &str,
    stops: Vec<GradientStop>,
    opacity: f64,
    world: Affine,
    n: &Node,
) -> Option<Paint> {
    let last = stops.last()?;
    let flat = Paint::solid(&last.color, opacity * last.opacity);
    let radial = kind == "radial";
    if world.inverse().is_none() {
        return Some(flat);
    }

    // Paints live in the node's box, which its rotation turns.
    let (cx, cy) = n.center();
    let boxed = Bounds::of(n);
    let node_space = Affine::rotate_about(-n.rotation, cx, cy).then_inner(world);
    let mut paint = Paint {
        color: stops[0].color.clone(),
        opacity,
        kind: kind.to_string(),
        stops,
        angle: if radial { 0.0 } else { node_space.b.atan2(node_space.a).to_degrees() },
        transform: None,
    };
    // Gradients Ligma would place the same way itself stay simple.
    let placed = boxed.unit_map().inverse()?.then_inner(node_space).to_array();
    let simple = gradient_axis(&paint, boxed);
    paint.transform = Some(placed);
    let exact = gradient_axis(&paint, boxed);
    // Too far away to draw, or to store.
    let drawable = |a| match a {
        GradientAxis::Linear { x0, y0, x1, y1 } => [x0, y0, x1, y1].iter().all(|v| v.abs() < MAX_COORD),
        GradientAxis::Radial(m) => m.to_array().iter().all(|v| v.abs() < MAX_COORD),
    };
    if !placed.iter().all(|v| v.abs() < MAX_COORD) || !exact.is_some_and(drawable) {
        return Some(flat);
    }
    if simple.zip(exact).is_some_and(|(a, b)| same_axis(a, b, 1e-3 * boxed.w.max(boxed.h))) {
        paint.transform = None;
        paint.angle = (paint.angle * 1e3).round() / 1e3;
    }
    Some(paint)
}

/// Whether an exact gradient lands where the simple one would.
fn same_axis(simple: GradientAxis, exact: GradientAxis, tolerance: f64) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() <= tolerance;
    match (simple, exact) {
        (
            GradientAxis::Linear { x0, y0, x1, y1 },
            GradientAxis::Linear { x0: ex0, y0: ey0, x1: ex1, y1: ey1 },
        ) => near(x0, ex0) && near(y0, ey0) && near(x1, ex1) && near(y1, ey1),
        // The simple one is a circle, which looks the same at any turn.
        (GradientAxis::Radial(c), GradientAxis::Radial(m)) => {
            near(c.e, m.e)
                && near(c.f, m.f)
                && near(c.a, m.a.hypot(m.b))
                && near(c.a, m.c.hypot(m.d))
                && near(0.0, (m.a * m.c + m.b * m.d) / c.a)
        }
        _ => false,
    }
}
// ----- tidying -----

/// Dissolves the containers more than `levels` below a node, keeping what is
/// in them. Returns how many there were.
pub fn flatten_below(node: &mut Node, levels: usize) -> usize {
    if levels > 0 {
        return node.children.iter_mut().map(|c| flatten_below(c, levels - 1)).sum();
    }
    let mut dissolved = 0;
    while node.children.iter().any(|c| !c.children.is_empty()) {
        for c in std::mem::take(&mut node.children) {
            if c.children.is_empty() {
                node.children.push(c);
            } else {
                dissolved += 1;
                node.children.extend(c.children);
            }
        }
    }
    dissolved
}

/// Whether everything the nodes paint lies inside the frame, give or take
/// a sliver that isn't worth a clip.
pub fn fits(frame: &Node, nodes: &[Node]) -> bool {
    if frame.rotation != 0.0 || frame.corner_radius > 0.0 {
        return false;
    }
    let slack = 0.005 * frame.w.max(frame.h);
    nodes.iter().filter_map(ink_bounds).all(|(x0, y0, x1, y1)| {
        x0 >= frame.x - slack
            && y0 >= frame.y - slack
            && x1 <= frame.x + frame.w + slack
            && y1 <= frame.y + frame.h + slack
    })
}

pub fn same_box(a: &Node, b: &Node) -> bool {
    let t = 1e-4 * a.w.max(a.h).max(1.0);
    let near = |a: f64, b: f64| (a - b).abs() <= t;
    near(a.x, b.x)
        && near(a.y, b.y)
        && near(a.w, b.w)
        && near(a.h, b.h)
        && near(a.corner_radius, b.corner_radius)
        && (a.rotation - b.rotation).abs() < 1e-3
}

/// Puts nodes inside a frame, which clips them to its box.
pub fn into_frame(mut frame: Node, mut nodes: Vec<Node>) -> Node {
    // A bitmap clipped to its own box only needs the corners.
    if let [image] = nodes.as_mut_slice() {
        let radius = std::mem::replace(&mut image.corner_radius, frame.corner_radius);
        if image.kind == NodeKind::Image && radius == 0.0 && same_box(image, &frame) {
            return nodes.remove(0);
        }
        image.corner_radius = radius;
    }
    frame.children = nodes;
    frame
}

/// Whether a node carries nothing but its geometry and paint.
pub fn is_bare(n: &Node) -> bool {
    n.name.is_empty() && n.opacity == 1.0 && n.blend_mode == "normal" && n.visible
}

/// Undoes what SVG needs several elements for: a shape with more than one
/// paint, a frame with a background, a clip with nothing to cut off.
pub fn tidy(nodes: Vec<Node>) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::with_capacity(nodes.len());
    for mut n in nodes {
        if let Some(prev) = out.last_mut() {
            if absorb(prev, &mut n) {
                continue;
            }
        }
        out.push(n);
    }
    for n in &mut out {
        let clip_only = n.kind == NodeKind::Frame && n.fills.is_empty() && n.strokes.is_empty();
        if clip_only && is_bare(n) && fits(n, &n.children) {
            if n.children.len() == 1 {
                if let Some(only) = n.children.pop() {
                    *n = only;
                }
            } else {
                n.kind = NodeKind::Group;
                recompute_group_bounds(std::slice::from_mut(n));
            }
        }
    }
    out
}

/// Merges `n` into the layer right below it when one layer can paint both.
pub fn absorb(prev: &mut Node, n: &mut Node) -> bool {
    if !is_bare(prev) || !is_bare(n) || !same_box(prev, n) {
        return false;
    }
    let background = matches!(prev.kind, NodeKind::Rect) && n.kind == NodeKind::Frame;
    if background && n.fills.is_empty() && n.strokes.is_empty() {
        prev.kind = NodeKind::Frame;
        prev.children = std::mem::take(&mut n.children);
        return true;
    }
    if prev.kind != n.kind || !prev.children.is_empty() || !n.children.is_empty() || !same_outline(prev, n) {
        return false;
    }
    // Fills paint before strokes, so a fill can't follow a stroke.
    if !prev.strokes.is_empty() && !n.fills.is_empty() {
        return false;
    }
    let same_stroke = StrokeStyle::of(prev) == StrokeStyle::of(n);
    if !prev.strokes.is_empty() && !n.strokes.is_empty() && !same_stroke {
        return false;
    }
    if !n.strokes.is_empty() {
        prev.stroke_weight = n.stroke_weight;
        prev.stroke_cap = n.stroke_cap;
        prev.stroke_join = n.stroke_join;
        prev.miter_limit = n.miter_limit;
        prev.dashes = std::mem::take(&mut n.dashes);
        prev.dash_offset = n.dash_offset;
    }
    if prev.fills.is_empty() {
        prev.fill_rule = n.fill_rule;
    }
    prev.fills.append(&mut n.fills);
    prev.strokes.append(&mut n.strokes);
    true
}

fn same_outline(a: &Node, b: &Node) -> bool {
    match a.kind {
        NodeKind::Rect | NodeKind::Ellipse => true,
        NodeKind::Image => false,
        NodeKind::Text => {
            // Run colors only show in fills, and stroke copies omit them.
            let runs = |n: &Node| -> Vec<_> {
                let mut spans = n.spans.clone();
                for s in &mut spans {
                    s.color.clear();
                }
                spans.iter().map(|s| (s.start, s.len, s.weight, s.italic, s.size.to_bits(), s.family.clone())).collect()
            };
            a.text == b.text
                && a.font_size == b.font_size
                && a.font_family == b.font_family
                && a.font_weight == b.font_weight
                && a.letter_spacing == b.letter_spacing
                && a.text_align == b.text_align
                && (runs(a) == runs(b) || a.strokes.is_empty() && b.fills.is_empty() && b.spans.is_empty())
        }
        NodeKind::Path => {
            let t = 1e-4 * a.w.max(a.h).max(1.0);
            let near = |a: f64, b: f64| (a - b).abs() <= t;
            (a.fill_rule == b.fill_rule || a.fills.is_empty() || b.fills.is_empty())
                && a.contours().count() == b.contours().count()
                && a.contours().zip(b.contours()).all(|((p, pc), (q, qc))| {
                    pc == qc
                        && p.len() == q.len()
                        && p.iter().zip(q).all(|(p, q)| {
                            near(p.x, q.x)
                                && near(p.y, q.y)
                                && near(p.hx_in, q.hx_in)
                                && near(p.hy_in, q.hy_in)
                                && near(p.hx_out, q.hx_out)
                                && near(p.hy_out, q.hy_out)
                        })
                })
        }
        _ => false,
    }
}
