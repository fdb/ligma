//! Colors, gradients and the masks that make them fade out.

use hayro_interpret::color::AlphaColor;
use hayro_interpret::encode::EncodedShadingType;
use hayro_interpret::font::GlyphRun;
use hayro_interpret::gradient::SvgGradientKind;
use hayro_interpret::pattern::{Pattern, ShadingPattern};
use hayro_interpret::kurbo;
use hayro_interpret::{
    BlendMode, ClipPath, Device, DrawMode, DrawProps, Image, ImageDrawProps, MaskType, Paint as Ink, SoftMask,
};
use kurbo::{BezPath, Shape};
use ligma_render::artwork::place_gradient;
use ligma_render::model::*;
use ligma_render::painter::*;

/// A gradient before it belongs to a layer.
#[derive(Clone)]
pub struct Gradient {
    pub kind: &'static str,
    pub stops: Vec<GradientStop>,
    /// Maps gradient space, see [`Paint::transform`], to the document.
    pub world: Affine,
}

pub fn hex(c: AlphaColor) -> (String, f64) {
    let [r, g, b, a] = c.to_rgba8();
    (format!("#{r:02x}{g:02x}{b:02x}"), opacity(f64::from(a) / 255.0))
}

/// Recovers the opacity someone chose from what rounding left of it.
pub fn opacity(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub fn affine(m: kurbo::Affine) -> Affine {
    Affine::from_array(m.as_coeffs())
}

pub fn blend_mode(m: BlendMode) -> &'static str {
    match m {
        BlendMode::Normal => "normal",
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::HardLight => "hard-light",
        BlendMode::SoftLight => "soft-light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
    }
}

impl Gradient {
    /// Reads a linear or radial shading. Notes what is only close.
    pub fn new(p: &ShadingPattern, note: &mut dyn FnMut(&'static str)) -> Option<Gradient> {
        let encoded = p.encode();
        let EncodedShadingType::RadialAxial(shading) = &encoded.shading_type else { return None };
        let g = shading.as_svg_gradient(&encoded, 0.01)?;
        let mut stops: Vec<GradientStop> = Vec::new();
        for s in &g.stops {
            let [r, g, b, a] = s.color.map(|v| (f64::from(v).clamp(0.0, 1.0) * 255.0).round() as u8);
            stops.push(GradientStop {
                position: f64::from(s.offset).clamp(0.0, 1.0),
                color: format!("#{r:02x}{g:02x}{b:02x}"),
                opacity: opacity(f64::from(a) / 255.0),
            });
        }
        // Repeated stops add nothing.
        stops.dedup_by(|b, a| b.position == a.position && b.color == a.color && b.opacity == a.opacity);
        let (kind, inner) = match g.kind {
            SvgGradientKind::Linear { start, end } => {
                let d = end - start;
                ("linear", Affine { a: d.x, b: d.y, c: -d.y, d: d.x, e: start.x, f: start.y })
            }
            SvgGradientKind::Radial { start_center, start_radius, end_center, end_radius } => {
                let (mut from, mut to) = ((start_center, f64::from(start_radius)), (end_center, f64::from(end_radius)));
                if from.1 > to.1 {
                    std::mem::swap(&mut from, &mut to);
                    stops.reverse();
                    for s in &mut stops {
                        s.position = 1.0 - s.position;
                    }
                }
                let r = to.1;
                if r <= 0.0 {
                    return None;
                }
                if (to.0 - from.0).hypot() > 0.02 * r {
                    note("off-center highlights in radial gradients");
                }
                // Ligma's gradients start in the center.
                let hole = from.1 / r;
                for s in &mut stops {
                    s.position = hole + (1.0 - hole) * s.position;
                }
                ("radial", Affine { a: r, b: 0.0, c: 0.0, d: r, e: to.0.x, f: to.0.y })
            }
        };
        (stops.len() > 1).then(|| Gradient { kind, stops, world: affine(g.transform).then_inner(inner) })
    }

    /// As the paint of a layer.
    pub fn on(&self, n: &Node) -> Option<Paint> {
        let mut stops = self.stops.clone();
        let mut alpha = 1.0;
        let first = stops.first()?.opacity;
        if stops.iter().all(|s| s.opacity == first) {
            alpha = first;
            stops.iter_mut().for_each(|s| s.opacity = 1.0);
        }
        place_gradient(self.kind, stops, alpha, self.world, n)
    }

    /// A layer's paint, back in the document's coordinates.
    pub fn of(paint: &Paint, n: &Node) -> Option<Gradient> {
        let (kind, inner) = match gradient_axis(paint, Bounds::of(n))? {
            GradientAxis::Linear { x0, y0, x1, y1 } => {
                let (dx, dy) = (x1 - x0, y1 - y0);
                ("linear", Affine { a: dx, b: dy, c: -dy, d: dx, e: x0, f: y0 })
            }
            GradientAxis::Radial(m) => ("radial", m),
        };
        let (cx, cy) = n.center();
        let turn = Affine::rotate_about(n.rotation, cx, cy);
        Some(Gradient { kind, stops: paint.stops.clone(), world: turn.then_inner(inner) })
    }

    /// Whether both have their stops in the same places.
    fn lines_up(&self, other: &Gradient, size: f64) -> bool {
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() + (a.1 - b.1).abs() < 5e-3 * size;
        let at = |g: &Gradient, x, y| g.world.apply(x, y);
        self.kind == other.kind
            && near(at(self, 0.0, 0.0), at(other, 0.0, 0.0))
            && near(at(self, 1.0, 0.0), at(other, 1.0, 0.0))
            && (self.kind == "linear" || near(at(self, 0.0, 1.0), at(other, 0.0, 1.0)))
    }

    fn sample(&self, t: f64) -> ([f64; 3], f64) {
        let after = self.stops.iter().position(|s| s.position >= t).unwrap_or(self.stops.len() - 1);
        let (a, b) = (&self.stops[after.saturating_sub(1)], &self.stops[after]);
        let width = b.position - a.position;
        let k = if width > 0.0 { ((t - a.position) / width).clamp(0.0, 1.0) } else { 1.0 };
        let (ca, cb) = (rgb(&a.color), rgb(&b.color));
        (std::array::from_fn(|i| ca[i] + (cb[i] - ca[i]) * k), a.opacity + (b.opacity - a.opacity) * k)
    }
}

fn rgb(hex: &str) -> [f64; 3] {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    [16, 8, 0].map(|shift| f64::from(v >> shift & 255))
}

/// Moves a layer's gradients along when it gets another shape.
pub fn repaint(from: &Node, to: &mut Node) {
    let moved = |p: &Paint| match Gradient::of(p, from) {
        Some(g) => place_gradient(g.kind, g.stops, p.opacity, g.world, to).unwrap_or_else(|| p.clone()),
        None => p.clone(),
    };
    let fills = from.fills.iter().map(moved).collect();
    to.fills = fills;
}

// ----- masks -----

/// How a mask makes something see-through.
pub enum Fade {
    Flat(f64),
    /// Its stops only matter for their opacity.
    Gradient(Gradient),
}

/// Watches what a mask draws, to spot the simple ones.
#[derive(Default)]
struct Probe<'a> {
    shapes: Vec<(kurbo::Rect, Ink<'a>)>,
    complex: bool,
}

impl<'a> Device<'a> for Probe<'a> {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        self.complex |= !matches!(mode, DrawMode::Fill(_)) || props.soft_mask.is_some();
        let path = props.transform * path;
        self.shapes.push((path.bounding_box(), props.paint));
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, opacity: f32, mask: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {
        self.complex |= opacity != 1.0 || mask.is_some();
    }
    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {
        self.complex = true;
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {
        self.complex = true;
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

impl Fade {
    /// Reads a mask that is one plain color or gradient all over `area`.
    pub fn new(mask: &SoftMask, area: (f64, f64, f64, f64)) -> Option<Fade> {
        if mask.transfer_function().is_some() {
            return None;
        }
        let mut probe = Probe::default();
        mask.interpret(&mut probe);
        let slack = 0.01 * (area.2 - area.0).max(area.3 - area.1);
        let [(b, paint)] = probe.shapes.as_slice() else { return None };
        let covers = b.x0 <= area.0 + slack && b.y0 <= area.1 + slack && b.x1 >= area.2 - slack && b.y1 >= area.3 - slack;
        if probe.complex || !covers {
            return None;
        }
        let value = |[r, g, b]: [f64; 3], alpha: f64| match mask.mask_type() {
            MaskType::Alpha => alpha,
            MaskType::Luminosity => (0.3 * r + 0.59 * g + 0.11 * b) / 255.0 * alpha,
        };
        match paint {
            Ink::Color(c) => {
                let (color, alpha) = hex(c.to_rgba());
                Some(Fade::Flat(value(rgb(&color), alpha)))
            }
            Ink::Pattern(p) => {
                let Pattern::Shading(p) = &**p else { return None };
                let mut g = Gradient::new(p, &mut |_| {})?;
                for s in &mut g.stops {
                    s.opacity = opacity(value(rgb(&s.color), s.opacity));
                }
                Some(Fade::Gradient(g))
            }
        }
    }

    /// Applies the fade to a layer. False when a layer can't have it.
    pub fn apply(&self, n: &mut Node) -> bool {
        let fade = match self {
            Fade::Flat(f) => {
                n.opacity *= f;
                return true;
            }
            Fade::Gradient(g) => g,
        };
        if !matches!(n.kind, NodeKind::Rect | NodeKind::Ellipse | NodeKind::Path | NodeKind::Bool) {
            return false;
        }
        let size = n.w.max(n.h);
        let mut done = Vec::new();
        for p in n.fills.iter().chain(&n.strokes) {
            let mut faded = fade.clone();
            match Gradient::of(p, n) {
                None => faded.stops.iter_mut().for_each(|s| s.color = p.color.clone()),
                Some(own) if own.lines_up(fade, size) => {
                    let mut at: Vec<f64> = own.stops.iter().chain(&fade.stops).map(|s| s.position).collect();
                    at.sort_by(f64::total_cmp);
                    at.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
                    faded.stops = at
                        .into_iter()
                        .map(|t| {
                            let ([r, g, b], alpha) = own.sample(t);
                            let [r, g, b] = [r, g, b].map(|v| v.round() as u8);
                            GradientStop {
                                position: t,
                                color: format!("#{r:02x}{g:02x}{b:02x}"),
                                opacity: opacity(alpha * fade.sample(t).1),
                            }
                        })
                        .collect();
                }
                Some(_) => return false,
            }
            match place_gradient(faded.kind, faded.stops, p.opacity, faded.world, n) {
                Some(p) => done.push(p),
                None => return false,
            }
        }
        let strokes = done.split_off(n.fills.len());
        (n.fills, n.strokes) = (done, strokes);
        true
    }
}
