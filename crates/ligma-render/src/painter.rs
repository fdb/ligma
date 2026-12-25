//! The drawing interface between the document and a platform's renderer.
//!
//! Coordinates are f64 in the current transform's space, y down. Every push
//! is matched by a [`Painter::pop`], so an implementation can keep one stack
//! or build a tree of layers.

use crate::effects::Effect;
use crate::model::{FillRule, Node, Paint, StrokeCap, StrokeJoin, fit_radii};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathEl {
    Move(f64, f64),
    Line(f64, f64),
    Quad(f64, f64, f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Close,
}

/// A 2D affine map: `x' = a·x + c·y + e`, `y' = b·x + d·y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    pub const IDENTITY: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn translate(x: f64, y: f64) -> Affine {
        Affine { e: x, f: y, ..Affine::IDENTITY }
    }

    pub fn scale(x: f64, y: f64) -> Affine {
        Affine { a: x, d: y, ..Affine::IDENTITY }
    }

    /// A clockwise turn of `deg` degrees around a pivot.
    pub fn rotate_about(deg: f64, cx: f64, cy: f64) -> Affine {
        let (s, c) = deg.to_radians().sin_cos();
        Affine { a: c, b: s, c: -s, d: c, e: cx - c * cx + s * cy, f: cy - s * cx - c * cy }
    }

    /// `self ∘ inner`: applies `inner` first.
    pub fn then_inner(self, inner: Affine) -> Affine {
        Affine {
            a: self.a * inner.a + self.c * inner.b,
            b: self.b * inner.a + self.d * inner.b,
            c: self.a * inner.c + self.c * inner.d,
            d: self.b * inner.c + self.d * inner.d,
            e: self.a * inner.e + self.c * inner.f + self.e,
            f: self.b * inner.e + self.d * inner.f + self.f,
        }
    }

    pub fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    /// The inverse map, or `None` when this one flattens the plane.
    pub fn inverse(self) -> Option<Affine> {
        let det = self.a * self.d - self.b * self.c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let inv = Affine {
            a: self.d / det,
            b: -self.b / det,
            c: -self.c / det,
            d: self.a / det,
            e: (self.c * self.f - self.d * self.e) / det,
            f: (self.b * self.e - self.a * self.f) / det,
        };
        [inv.a, inv.b, inv.c, inv.d, inv.e, inv.f].iter().all(|v| v.is_finite()).then_some(inv)
    }

    pub fn from_array([a, b, c, d, e, f]: [f64; 6]) -> Affine {
        Affine { a, b, c, d, e, f }
    }

    pub fn to_array(self) -> [f64; 6] {
        [self.a, self.b, self.c, self.d, self.e, self.f]
    }

    /// The factor stroke widths and font sizes scale by.
    pub fn mean_scale(self) -> f64 {
        (self.a * self.d - self.b * self.c).abs().sqrt()
    }

    /// The turn in radians, clockwise.
    pub fn rotation(self) -> f64 {
        self.b.atan2(self.a)
    }
}

/// An axis-aligned box in the current space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundedRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Corner radii clockwise from the top left.
    pub radii: [f64; 4],
}

impl RoundedRect {
    pub fn new(x: f64, y: f64, w: f64, h: f64, radius: f64) -> Self {
        RoundedRect { x, y, w, h, radii: fit_radii([radius; 4], w, h) }
    }

    pub fn of(n: &Node) -> Self {
        RoundedRect { x: n.x, y: n.y, w: n.w, h: n.h, radii: n.radii() }
    }

    /// The radius all corners have, if they have the same one.
    pub fn radius(&self) -> Option<f64> {
        let r = self.radii;
        r.iter().all(|v| *v == r[0]).then_some(r[0])
    }

    pub fn is_square(&self) -> bool {
        self.radii == [0.0; 4]
    }

    /// The outline as lines and curves.
    pub fn path(&self) -> Vec<PathEl> {
        let RoundedRect { x, y, w, h, radii: [a, b, c, d] } = *self;
        if self.is_square() {
            return vec![
                PathEl::Move(x, y),
                PathEl::Line(x + w, y),
                PathEl::Line(x + w, y + h),
                PathEl::Line(x, y + h),
                PathEl::Close,
            ];
        }
        // How far from the corner a circle's handles stop, per unit of radius.
        const K: f64 = 0.447_715_25;
        vec![
            PathEl::Move(x + a, y),
            PathEl::Line(x + w - b, y),
            PathEl::Cubic(x + w - b * K, y, x + w, y + b * K, x + w, y + b),
            PathEl::Line(x + w, y + h - c),
            PathEl::Cubic(x + w, y + h - c * K, x + w - c * K, y + h, x + w - c, y + h),
            PathEl::Line(x + d, y + h),
            PathEl::Cubic(x + d * K, y + h, x, y + h - d * K, x, y + h - d),
            PathEl::Line(x, y + a),
            PathEl::Cubic(x, y + a * K, x + a * K, y, x + a, y),
            PathEl::Close,
        ]
    }
}

/// What gets filled or stroked. Boxes stay boxes, so a renderer can use its
/// own rounded-rectangle primitive.
#[derive(Clone, Copy, Debug)]
pub enum Outline<'a> {
    Rect(RoundedRect),
    Path(&'a [PathEl], FillRule),
}

/// The box a gradient spans.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Bounds {
    pub fn of(n: &Node) -> Bounds {
        Bounds { x: n.x, y: n.y, w: n.w, h: n.h }
    }

    /// Maps the unit square onto the box. A flat box (a straight line)
    /// keeps a sliver of size, so the map stays invertible.
    pub fn unit_map(self) -> Affine {
        Affine { a: self.w.max(1e-3), b: 0.0, c: 0.0, d: self.h.max(1e-3), e: self.x, f: self.y }
    }
}

/// The geometry of a paint's gradient inside its box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientAxis {
    Linear { x0: f64, y0: f64, x1: f64, y1: f64 },
    /// Maps the unit circle to the ellipse where the last stop sits.
    Radial(Affine),
}

/// How an outline is stroked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeStyle<'a> {
    pub width: f64,
    pub cap: StrokeCap,
    pub join: StrokeJoin,
    pub miter_limit: f64,
    /// Alternating dash and gap lengths; empty is a solid stroke.
    pub dashes: &'a [f64],
    pub dash_offset: f64,
}

impl<'a> StrokeStyle<'a> {
    /// A solid line with flat ends and sharp corners.
    pub fn plain(width: f64) -> StrokeStyle<'static> {
        let (cap, join) = (StrokeCap::Butt, StrokeJoin::Miter);
        StrokeStyle { width, cap, join, miter_limit: 10.0, dashes: &[], dash_offset: 0.0 }
    }

    pub fn of(n: &'a Node) -> StrokeStyle<'a> {
        StrokeStyle {
            width: n.stroke_weight,
            cap: n.stroke_cap,
            join: n.stroke_join,
            miter_limit: n.miter_limit,
            dashes: &n.dashes,
            dash_offset: n.dash_offset,
        }
    }
}

/// Resolves a paint to gradient geometry, or `None` for a flat color.
pub fn gradient_axis(p: &Paint, b: Bounds) -> Option<GradientAxis> {
    if p.stops.len() < 2 {
        return None;
    }
    if let Some(t) = p.transform {
        let m = b.unit_map().then_inner(Affine::from_array(t));
        return match p.kind.as_str() {
            "radial" => Some(GradientAxis::Radial(m)),
            "linear" => {
                // Bands stay perpendicular to a canvas gradient's axis, so
                // a skewed one is redrawn as the axis with the same bands.
                let inv = m.inverse()?;
                let len2 = inv.a * inv.a + inv.c * inv.c;
                let (x0, y0) = (m.e, m.f);
                Some(GradientAxis::Linear { x0, y0, x1: x0 + inv.a / len2, y1: y0 + inv.c / len2 })
            }
            _ => None,
        };
    }
    let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
    match p.kind.as_str() {
        "radial" => {
            let r = (b.w.max(b.h) / 2.0).max(0.01);
            Some(GradientAxis::Radial(Affine { a: r, b: 0.0, c: 0.0, d: r, e: cx, f: cy }))
        }
        "linear" => {
            let (dy, dx) = p.angle.to_radians().sin_cos();
            let hl = (b.w / 2.0 * dx).abs() + (b.h / 2.0 * dy).abs();
            Some(GradientAxis::Linear {
                x0: cx - dx * hl,
                y0: cy - dy * hl,
                x1: cx + dx * hl,
                y1: cy + dy * hl,
            })
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font<'a> {
    pub family: &'a str,
    pub size: f64,
    /// From 1 to 1000; 400 is regular and 700 is bold.
    pub weight: u16,
    pub italic: bool,
    /// Extra room after every character, as a multiple of the size.
    pub spacing: f64,
}

impl Font<'_> {
    /// The font of the editor's own labels.
    pub fn label(size: f64) -> Font<'static> {
        Font { family: "Hanken Grotesk", size, weight: 400, italic: false, spacing: 0.0 }
    }
}

/// Where a run's `y` sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Baseline {
    /// The top of the em box.
    EmTop,
    Alphabetic,
}

/// One single-style piece of a line.
#[derive(Clone, Copy, Debug)]
pub struct TextRun<'a> {
    pub text: &'a str,
    pub font: Font<'a>,
    pub x: f64,
    pub y: f64,
    pub baseline: Baseline,
}

/// Measures text the way the matching renderer draws it.
pub trait TextMeasure {
    /// Advance width of `text`, in the font's own units of size.
    fn text_width(&mut self, text: &str, font: &Font) -> f64;
}

pub trait Painter: TextMeasure {
    fn push_transform(&mut self, m: Affine);
    /// Clips everything until the matching pop to a box in the current space.
    fn push_clip(&mut self, r: RoundedRect);
    /// Blends everything until the matching pop with a CSS blend mode.
    fn push_blend(&mut self, mode: &str);
    /// Draws everything until the matching pop as a picture with `effect`
    /// applied to it. `ink` is a box around those things. They look the same
    /// whenever `look` is the same, wherever they are.
    fn push_effect(&mut self, look: u64, effect: Effect, ink: Bounds, alpha: f64);
    fn pop(&mut self);

    fn fill(&mut self, o: Outline, paint: &Paint, bounds: Bounds, alpha: f64);
    /// Strokes with a flat color, butt caps and miter joins.
    fn stroke(&mut self, o: Outline, color: &str, width: f64, alpha: f64);
    /// Strokes with a node's own paint and stroke style. The default keeps
    /// only the color and width.
    fn stroke_styled(&mut self, o: Outline, paint: &Paint, bounds: Bounds, style: &StrokeStyle, alpha: f64) {
        let _ = bounds;
        self.stroke(o, &paint.color, style.width, alpha);
    }
    /// Fills a frame's box with a soft shadow beneath it.
    fn fill_shadowed(&mut self, r: RoundedRect, paint: &Paint, bounds: Bounds, alpha: f64);
    fn fill_text(&mut self, run: &TextRun, color: &str, alpha: f64);
    fn stroke_text(&mut self, run: &TextRun, color: &str, width: f64, alpha: f64);
    /// Draws an image covering `r`, center-cropped. Returns false while the
    /// image isn't available, and the caller draws a placeholder.
    fn image(&mut self, key: &str, r: RoundedRect, alpha: f64) -> bool;
}
