//! The drawing interface between the document and a platform's renderer.
//!
//! Coordinates are f64 in the current transform's space, y down. Every push
//! is matched by a [`Painter::pop`], so an implementation can keep one stack
//! or build a tree of layers.

use crate::model::Paint;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathEl {
    Move(f64, f64),
    Line(f64, f64),
    Quad(f64, f64, f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillRule {
    NonZero,
    EvenOdd,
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

    /// The factor stroke widths and font sizes scale by.
    pub fn mean_scale(self) -> f64 {
        (self.a * self.d - self.b * self.c).abs().sqrt()
    }

    /// The turn in radians, clockwise.
    pub fn rotation(self) -> f64 {
        self.b.atan2(self.a)
    }
}

/// An axis-aligned box in the current space, with one corner radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundedRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub radius: f64,
}

impl RoundedRect {
    pub fn new(x: f64, y: f64, w: f64, h: f64, radius: f64) -> Self {
        RoundedRect { x, y, w, h, radius: radius.min(w / 2.0).min(h / 2.0).max(0.0) }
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

/// The geometry of a paint's gradient inside its box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientAxis {
    Linear { x0: f64, y0: f64, x1: f64, y1: f64 },
    Radial { cx: f64, cy: f64, r: f64 },
}

/// Resolves a paint to gradient geometry, or `None` for a flat color.
pub fn gradient_axis(p: &Paint, b: Bounds) -> Option<GradientAxis> {
    if p.stops.len() < 2 {
        return None;
    }
    let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
    match p.kind.as_str() {
        "radial" => Some(GradientAxis::Radial { cx, cy, r: (b.w.max(b.h) / 2.0).max(0.01) }),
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
    pub bold: bool,
    pub italic: bool,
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
    fn pop(&mut self);

    fn fill(&mut self, o: Outline, paint: &Paint, bounds: Bounds, alpha: f64);
    fn stroke(&mut self, o: Outline, color: &str, width: f64, alpha: f64);
    /// Fills a frame's box with a soft shadow beneath it.
    fn fill_shadowed(&mut self, r: RoundedRect, paint: &Paint, bounds: Bounds, alpha: f64);
    fn fill_text(&mut self, run: &TextRun, color: &str, alpha: f64);
    fn stroke_text(&mut self, run: &TextRun, color: &str, width: f64, alpha: f64);
    /// Draws an image covering `r`, center-cropped. Returns false while the
    /// image isn't available, and the caller draws a placeholder.
    fn image(&mut self, key: &str, r: RoundedRect, alpha: f64) -> bool;
}
