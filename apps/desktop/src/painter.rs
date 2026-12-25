//! [`Painter`] on Rune. Geometry is mapped to screen points here and handed
//! to the GPU as Rune shapes; clips, blends, shadows and images become
//! elements around them. Glyph outlines go to Rune's curve shader, so text
//! stays sharp at every zoom without being rasterized first.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use ligma_formats::raster::{Assets, Developing, Raster, RasterPainter, straight};
use ligma_render::effects::{Effect, Pictures};
use ligma_render::typeset::{BundledFonts, FaceId, FontSource, Typesetter, map_el};
use ligma_render::{
    Affine, Baseline, Bounds, FillRule, Font, GradientAxis, Outline, Paint, Painter, PathEl, RoundedRect, StrokeCap,
    StrokeJoin, StrokeStyle, TextMeasure, TextRun, gradient_axis,
};
use rune_text_raster::outline::compile_diagram_path;
use rune::{BlendMode, Color, El, Shape, SurfaceFit, canvas, el};
use rune::shape::{
    Area, DiagramPathSpec, DiagramPathTransform, FillRule as RuneRule, Gradient, LineCap, LineJoin, Path, PathBudget,
    PathCommand, StrokeStyle as RuneStroke,
};

use crate::images::Images;

/// Glyph outlines are stored at this size and scaled to the one drawn, so a
/// glyph is prepared once for every zoom level.
const GLYPH_UNITS: f64 = 100.0;

/// Room for the most intricate letters, at any size on screen.
const GLYPH_BUDGET: PathBudget = PathBudget {
    max_curves_per_band: 256,
    max_total_curves: 1024,
    max_projected_area_px: f32::MAX,
    max_record_texels: 32_768,
    ..PathBudget::DEFAULT
};

/// How a letter reaches the screen.
#[derive(Clone)]
enum Letter {
    /// From its curves, in the shader.
    Curves(DiagramPathSpec),
    /// As triangles, for the few the shader can't take.
    Area(Rc<[PathEl]>),
    Blank,
}

/// Triangulated fills kept per generation; two generations are alive at once.
const AREA_CACHE: usize = 8192;

/// What survives from one frame to the next.
pub struct DrawCache {
    pub type_: Typesetter,
    pub images: Images,
    /// Shadows and blurred layers.
    effects: Pictures<rune::Pixels>,
    glyphs: HashMap<(FaceId, u32), Letter>,
    areas: HashMap<AreaKey, Area>,
    older_areas: HashMap<AreaKey, Area>,
}

type AreaKey = (u64, bool, i32);

impl DrawCache {
    pub fn new(fonts: Box<dyn FontSource>) -> Self {
        DrawCache {
            type_: Typesetter::new(fonts),
            images: Images::default(),
            effects: Pictures::default(),
            glyphs: HashMap::new(),
            areas: HashMap::new(),
            older_areas: HashMap::new(),
        }
    }

    fn glyph(&mut self, face: FaceId, id: u32) -> Letter {
        if let Some(letter) = self.glyphs.get(&(face, id)) {
            return letter.clone();
        }
        let outline = self.type_.outline(face, id);
        let letter = if outline.is_empty() { Letter::Blank } else { letter(outline) };
        self.glyphs.insert((face, id), letter.clone());
        letter
    }

    /// The triangles of a path under `m`. They are built once per path and
    /// zoom octave, at no less than the detail the screen can show, then
    /// moved into place each frame.
    fn area(&mut self, path: &[PathEl], rule: FillRule, m: Affine) -> Area {
        let scale = m.mean_scale().max(1e-6);
        let octave = scale.log2().ceil() as i32 + 1;
        let mut h = DefaultHasher::new();
        for e in path {
            hash_el(e, &mut h);
        }
        let key = (h.finish(), rule == FillRule::EvenOdd, octave);
        // Coordinates start near zero so f32 keeps its precision far from
        // the document's origin.
        let (ox, oy) = match path.first() {
            Some(PathEl::Move(x, y)) => (*x, *y),
            _ => (0.0, 0.0),
        };
        let k = f64::from(octave).exp2();
        let area = match self.areas.get(&key) {
            Some(a) => a.clone(),
            None => {
                let a = self.older_areas.remove(&key).unwrap_or_else(|| {
                    let local = Affine { a: k, d: k, e: -ox * k, f: -oy * k, ..Affine::IDENTITY };
                    Area::new(&rune_path(path, local), rune_rule(rule))
                });
                if self.areas.len() >= AREA_CACHE {
                    self.older_areas = std::mem::take(&mut self.areas);
                }
                self.areas.insert(key, a.clone());
                a
            }
        };
        let (x, y) = m.apply(ox, oy);
        area.transformed([m.a / k, m.b / k, m.c / k, m.d / k, x, y].map(|v| v as f32))
    }
}

/// Prepares an outline in ems for drawing.
fn letter(outline: Rc<[PathEl]>) -> Letter {
    let fits = |spec: &DiagramPathSpec| {
        compile_diagram_path(spec, DiagramPathTransform::from_scale_and_turn([1.0, 1.0], false), &GLYPH_BUDGET).is_ok()
    };
    let spec = DiagramPathSpec::new(commands(&outline));
    if fits(&spec) {
        return Letter::Curves(spec);
    }
    // Variable fonts build letters from overlapping parts, which the shader
    // refuses. Joined into one shape they pass.
    let joined = join_parts(&outline).map(|path| DiagramPathSpec::new(commands(&path)));
    joined.filter(fits).map_or(Letter::Area(outline), Letter::Curves)
}

fn commands(outline: &[PathEl]) -> Vec<PathCommand> {
    let at = |x: f64, y: f64| (x * GLYPH_UNITS, y * GLYPH_UNITS);
    let p = |x: f64, y: f64| [x as f32, y as f32];
    outline
        .iter()
        .map(|e| match map_el(*e, at) {
            PathEl::Move(x, y) => PathCommand::MoveTo(p(x, y)),
            PathEl::Line(x, y) => PathCommand::LineTo(p(x, y)),
            PathEl::Quad(cx, cy, x, y) => PathCommand::QuadTo(p(cx, cy), p(x, y)),
            PathEl::Cubic(ax, ay, bx, by, x, y) => PathCommand::CubicTo(p(ax, ay), p(bx, by), p(x, y)),
            PathEl::Close => PathCommand::Close,
        })
        .collect()
}

/// The outer edge of everything a path covers, with its curves kept.
fn join_parts(outline: &[PathEl]) -> Option<Vec<PathEl>> {
    let path: kurbo::BezPath = outline
        .iter()
        .map(|e| match *e {
            PathEl::Move(x, y) => kurbo::PathEl::MoveTo((x, y).into()),
            PathEl::Line(x, y) => kurbo::PathEl::LineTo((x, y).into()),
            PathEl::Quad(cx, cy, x, y) => kurbo::PathEl::QuadTo((cx, cy).into(), (x, y).into()),
            PathEl::Cubic(ax, ay, bx, by, x, y) => {
                kurbo::PathEl::CurveTo((ax, ay).into(), (bx, by).into(), (x, y).into())
            }
            PathEl::Close => kurbo::PathEl::ClosePath,
        })
        .collect();
    let joined = linesweeper::topology::Topology::from_path(&path, 1e-6).ok()?.contours(|winding| *winding != 0);
    let elements = joined.contours().flat_map(|c| c.path.elements());
    Some(
        elements
            .map(|e| match *e {
                kurbo::PathEl::MoveTo(p) => PathEl::Move(p.x, p.y),
                kurbo::PathEl::LineTo(p) => PathEl::Line(p.x, p.y),
                kurbo::PathEl::QuadTo(c, p) => PathEl::Quad(c.x, c.y, p.x, p.y),
                kurbo::PathEl::CurveTo(a, b, p) => PathEl::Cubic(a.x, a.y, b.x, b.y, p.x, p.y),
                kurbo::PathEl::ClosePath => PathEl::Close,
            })
            .collect(),
    )
}

fn hash_el(e: &PathEl, h: &mut DefaultHasher) {
    let mut put = |tag: u8, v: &[f64]| {
        tag.hash(h);
        for x in v {
            x.to_bits().hash(h);
        }
    };
    match *e {
        PathEl::Move(x, y) => put(0, &[x, y]),
        PathEl::Line(x, y) => put(1, &[x, y]),
        PathEl::Quad(a, b, x, y) => put(2, &[a, b, x, y]),
        PathEl::Cubic(a, b, c, d, x, y) => put(3, &[a, b, c, d, x, y]),
        PathEl::Close => put(4, &[]),
    }
}

fn rune_rule(rule: FillRule) -> RuneRule {
    match rule {
        FillRule::NonZero => RuneRule::NonZero,
        FillRule::EvenOdd => RuneRule::EvenOdd,
    }
}

fn rune_path(path: &[PathEl], m: Affine) -> Path {
    let p = |(x, y): (f64, f64)| [x as f32, y as f32];
    path.iter().fold(Path::new(), |out, e| match map_el(*e, |x, y| m.apply(x, y)) {
        PathEl::Move(x, y) => out.move_to(p((x, y))),
        PathEl::Line(x, y) => out.line_to(p((x, y))),
        PathEl::Quad(cx, cy, x, y) => out.quad_to(p((cx, cy)), p((x, y))),
        PathEl::Cubic(ax, ay, bx, by, x, y) => out.cubic_to(p((ax, ay)), p((bx, by)), p((x, y))),
        PathEl::Close => out.close(),
    })
}

/// A CSS color as documents store it; anything unreadable draws as black,
/// like a canvas that was never given a valid color.
pub fn color(css: &str, alpha: f64) -> Color {
    let c = match css {
        "transparent" | "none" => Color::TRANSPARENT,
        "white" => Color::WHITE,
        _ => rune::hex(css).unwrap_or(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }),
    };
    Color { a: c.a * alpha.clamp(0.0, 1.0) as f32, ..c }
}

/// Everything drawn between a push and its pop that needs its own element.
struct Layer {
    els: Vec<El>,
    shape: Shape,
    /// Glyphs at one scale, waiting to become an element.
    glyphs: Option<(f32, Shape)>,
}

impl Layer {
    fn new() -> Self {
        Layer { els: Vec::new(), shape: Shape::new(), glyphs: None }
    }
}

enum Scope {
    Transform,
    /// The box is as it was before turning. `view` is the one outside it.
    Clip { rect: [f32; 4], radii: [f32; 4], angle: f32, view: (f32, f32) },
    Blend(BlendMode),
}

/// The part two boxes share, as x, y, width and height.
fn overlap(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = ((a[0] + a[2]).min(b[0] + b[2]), (a[1] + a[3]).min(b[1] + b[3]));
    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
}

/// A box around a view after `m`.
fn bounds_of(m: Affine, view: (f32, f32)) -> [f32; 4] {
    let (w, h) = (f64::from(view.0), f64::from(view.1));
    let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| m.apply(x, y));
    let least = |v: [f64; 4]| v.into_iter().fold(f64::INFINITY, f64::min);
    let (x, y) = (least(corners.map(|c| c.0)), least(corners.map(|c| c.1)));
    let (w, h) = (-least(corners.map(|c| -c.0)) - x, -least(corners.map(|c| -c.1)) - y);
    [x as f32 - 1.0, y as f32 - 1.0, w as f32 + 2.0, h as f32 + 2.0]
}

pub struct RunePainter<'a> {
    cache: &'a mut DrawCache,
    view: (f32, f32),
    m: Affine,
    scopes: Vec<(Scope, Affine)>,
    layers: Vec<Layer>,
    effect: Option<OpenEffect>,
}

/// A layer on its way to becoming a shadow or a blurred picture.
struct OpenEffect {
    /// `None` when the picture is known already, or while it is lent out.
    drawing: Option<Raster>,
    known: Option<rune::Pixels>,
    effect: Developing,
    key: u64,
    alpha: f64,
    /// Whether a picture in it has yet to be read.
    incomplete: bool,
    /// Pushes since it began.
    depth: usize,
}

impl<'a> RunePainter<'a> {
    pub fn new(cache: &'a mut DrawCache, width: f32, height: f32) -> Self {
        RunePainter { cache, view: (width, height), m: Affine::IDENTITY, scopes: Vec::new(), layers: vec![Layer::new()], effect: None }
    }

    /// Runs drawing code that also measures text.
    pub fn with_type(&mut self, f: impl FnOnce(&mut Self, &mut Typesetter)) {
        let mut type_ = std::mem::replace(&mut self.cache.type_, Typesetter::new(Box::new(BundledFonts)));
        f(self, &mut type_);
        self.cache.type_ = type_;
    }

    /// The finished drawing, as one element filling the view.
    pub fn finish(mut self) -> El {
        while !self.scopes.is_empty() {
            self.pop();
        }
        self.flush();
        let els = self.layers.pop().map(|l| l.els).unwrap_or_default();
        self.sheet(0.0, 0.0).children(els).instant_changes().instant_entrances()
    }

    /// Hands a call to the picture being drawn, if there is one.
    fn captured(&mut self, f: impl FnOnce(&mut RasterPainter)) -> bool {
        let Some(open) = &mut self.effect else { return false };
        if let Some(s) = open.drawing.take() {
            let DrawCache { type_, images, .. } = &mut *self.cache;
            let mut p = RasterPainter { assets: Assets { type_, image: &|key| images.rgba(key) }, s };
            f(&mut p);
            open.drawing = Some(p.s);
        }
        true
    }

    fn close_effect(&mut self) {
        let Some(open) = self.effect.take() else { return };
        let f = open.effect.frame;
        let pixels = open.known.or_else(|| {
            let pixels = rune::Pixels::from_rgba(f.w, f.h, straight(&open.effect.finish(open.drawing?)));
            if !open.incomplete {
                self.cache.effects.put(open.key, &f, pixels.clone());
            }
            Some(pixels)
        });
        let Some(pixels) = pixels else { return };
        let r = RoundedRect::new(f.at.x + f.shift.0, f.at.y + f.shift.1, f.at.w, f.at.h, 0.0);
        let ([x, y, w, h], _, angle) = self.placed(r);
        let e = el().absolute(x, y).size(w, h).opacity(open.alpha as f32).pixels_fit(&pixels, SurfaceFit::Fill);
        self.push_el(if angle == 0.0 { e } else { e.rotate(angle) });
    }

    fn layer(&mut self) -> &mut Layer {
        self.layers.last_mut().expect("the bottom layer is never popped")
    }

    /// An element covering the view, for children in screen coordinates.
    fn sheet(&self, x: f32, y: f32) -> El {
        el().absolute(x, y).size(self.view.0, self.view.1)
    }

    fn flush_shape(&mut self) {
        let view = self.view;
        let l = self.layer();
        if !l.shape.is_empty() {
            let shape = std::mem::take(&mut l.shape);
            l.els.push(canvas(shape).absolute(0.0, 0.0).size(view.0, view.1));
        }
    }

    fn flush_glyphs(&mut self) {
        let view = self.view;
        let l = self.layer();
        if let Some((scale, shape)) = l.glyphs.take() {
            let size = (view.0 / scale, view.1 / scale); // covers the view once scaled
            l.els.push(canvas(shape).absolute(0.0, 0.0).size(size.0, size.1).origin(0.0, 0.0).scale(scale));
        }
    }

    fn flush(&mut self) {
        self.flush_shape();
        self.flush_glyphs();
    }

    fn draw(&mut self, f: impl FnOnce(Shape) -> Shape) {
        self.flush_glyphs();
        let l = self.layer();
        l.shape = f(std::mem::take(&mut l.shape));
    }

    fn push_el(&mut self, e: El) {
        self.flush();
        self.layer().els.push(e);
    }

    fn turned(&self) -> bool {
        self.m.b.abs() > 1e-9 || self.m.c.abs() > 1e-9
    }

    /// A box on screen: its rect before turning, corner radii, and turn.
    fn placed(&self, r: RoundedRect) -> ([f32; 4], [f32; 4], f32) {
        let m = self.m;
        let (w, h) = (r.w * m.a.hypot(m.b), r.h * m.c.hypot(m.d));
        let (cx, cy) = m.apply(r.x + r.w / 2.0, r.y + r.h / 2.0);
        let rect = [cx - w / 2.0, cy - h / 2.0, w, h].map(|v| v as f32);
        (rect, r.radii.map(|v| (v * m.mean_scale()) as f32), if self.turned() { m.rotation() as f32 } else { 0.0 })
    }

    fn gradient(&self, paint: &Paint, bounds: Bounds, alpha: f64) -> Option<Gradient> {
        let stops: Vec<(f32, Color)> =
            paint.stops.iter().map(|s| (s.position.clamp(0.0, 1.0) as f32, color(&s.color, alpha * s.opacity))).collect();
        let at = |x: f64, y: f64| {
            let (x, y) = self.m.apply(x, y);
            [x as f32, y as f32]
        };
        Some(match gradient_axis(paint, bounds)? {
            GradientAxis::Linear { x0, y0, x1, y1 } => Gradient::linear(at(x0, y0), at(x1, y1), stops),
            // Rune draws circles only, so an ellipse becomes the circle of its
            // average size.
            GradientAxis::Radial(m) => {
                let r = m.mean_scale() * self.m.mean_scale();
                Gradient::radial(at(m.e, m.f), r as f32, stops)
            }
        })
    }

    /// A box with a gradient across all of it, which the GPU shades per pixel
    /// instead of in bands.
    fn gradient_box(&mut self, r: RoundedRect, paint: &Paint, alpha: f64) {
        let ([x, y, w, h], [radius, ..], turn) = self.placed(r);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let stops: Vec<(f32, Color)> =
            paint.stops.iter().map(|s| (s.position.clamp(0.0, 1.0) as f32, color(&s.color, alpha * s.opacity))).collect();
        let e = el().absolute(x, y).size(w, h).radius(radius);
        let e = if paint.kind == "radial" {
            e.radial_gradient([0.5, 0.5], w.max(h) / 2.0, stops)
        } else {
            // Ligma counts from pointing right, CSS from pointing up.
            e.linear_gradient((paint.angle as f32 + 90.0).to_radians(), stops)
        };
        self.push_el(if turn == 0.0 { e } else { e.rotate(turn) });
    }

    fn pushed(&mut self, f: impl FnOnce(&mut RasterPainter)) -> bool {
        if let Some(open) = &mut self.effect {
            open.depth += 1;
        }
        self.captured(f)
    }

    fn fill_path(&mut self, path: &[PathEl], rule: FillRule, paint: &Paint, bounds: Bounds, alpha: f64) {
        let area = self.cache.area(path, rule, self.m);
        let gradient = self.gradient(paint, bounds, alpha);
        self.draw(|s| match gradient {
            Some(g) => s.fill_area_gradient(&area, g),
            None => s.fill_area(&area, color(&paint.color, alpha)),
        });
    }

    fn stroke_path(&mut self, path: &[PathEl], css: &str, style: &StrokeStyle, alpha: f64) {
        let path = rune_path(path, self.m);
        let k = self.m.mean_scale();
        let stroke = RuneStroke::new()
            .with_cap(match style.cap {
                StrokeCap::Butt => LineCap::Butt,
                StrokeCap::Round => LineCap::Round,
                StrokeCap::Square => LineCap::Square,
            })
            .with_join(match style.join {
                StrokeJoin::Miter => LineJoin::Miter,
                StrokeJoin::Round => LineJoin::Round,
                StrokeJoin::Bevel => LineJoin::Bevel,
            })
            .with_miter_limit(style.miter_limit as f32)
            .with_dash_array(style.dashes.iter().map(|d| (d * k) as f32).collect::<Vec<_>>())
            .with_dash_offset((style.dash_offset * k) as f32);
        self.draw(|s| s.stroke_path_styled(&path, (style.width * k) as f32, &stroke, color(css, alpha)));
    }

    fn stroke_outline(&mut self, o: Outline, css: &str, style: &StrokeStyle, alpha: f64) {
        match o {
            Outline::Rect(r) => self.stroke_path(&r.path(), css, style, alpha),
            Outline::Path(path, _) => self.stroke_path(path, css, style, alpha),
        }
    }
}

impl TextMeasure for RunePainter<'_> {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        self.cache.type_.width(text, font)
    }
}

impl Painter for RunePainter<'_> {
    fn push_transform(&mut self, m: Affine) {
        if self.pushed(|p| p.push_transform(m)) {
            return;
        }
        self.scopes.push((Scope::Transform, self.m));
        self.m = self.m.then_inner(m);
    }

    fn push_clip(&mut self, r: RoundedRect) {
        if self.pushed(|p| p.push_clip(r)) {
            return;
        }
        let (rect, radii, angle) = self.placed(r);
        let (view, m) = (self.view, self.m);
        if angle == 0.0 {
            // A frame zoomed far past the window only needs the part on it.
            let rect = if r.is_square() { overlap(rect, [-1.0, -1.0, view.0 + 2.0, view.1 + 2.0]) } else { rect };
            self.scopes.push((Scope::Clip { rect, radii, angle, view }, m));
        } else {
            // Rune's clips can't turn, so what is inside is drawn upright in
            // a view of its own, and that turns as a whole.
            let [x, y, w, h] = rect.map(f64::from);
            let back = Affine::rotate_about(-f64::from(angle).to_degrees(), x + w / 2.0, y + h / 2.0);
            let rect = if r.is_square() { overlap(rect, bounds_of(back, view)) } else { rect };
            self.view = (rect[2], rect[3]);
            self.m = Affine::translate(-f64::from(rect[0]), -f64::from(rect[1])).then_inner(back).then_inner(m);
            // Where the part that is left has its middle once turned.
            let (cx, cy) = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
            let (cx, cy) = back.inverse().unwrap_or(back).apply(f64::from(cx), f64::from(cy));
            let rect = [cx as f32 - rect[2] / 2.0, cy as f32 - rect[3] / 2.0, rect[2], rect[3]];
            self.scopes.push((Scope::Clip { rect, radii, angle, view }, m));
        }
        self.layers.push(Layer::new());
    }

    fn push_blend(&mut self, mode: &str) {
        if self.pushed(|p| p.push_blend(mode)) {
            return;
        }
        self.scopes.push((Scope::Blend(blend(mode)), self.m));
        self.layers.push(Layer::new());
    }

    fn push_effect(&mut self, look: u64, effect: Effect, ink: Bounds, alpha: f64) {
        if self.pushed(|p| p.push_effect(look, effect, ink, alpha)) {
            return;
        }
        // Pictures are made for the next power of two, so that zooming
        // reuses them, and for a screen with two pixels per point.
        let scale = 2.0 * self.m.mean_scale().max(1e-3).log2().ceil().exp2();
        let frame = effect.frame(ink, scale);
        let key = effect.key(look, &frame);
        let known = self.cache.effects.get(key, &frame);
        let effect = Developing::new(effect, frame);
        let drawing = if known.is_some() { None } else { effect.begin() };
        self.effect = Some(OpenEffect { drawing, known, effect, key, alpha, incomplete: false, depth: 0 });
    }

    fn pop(&mut self) {
        if let Some(open) = &mut self.effect {
            if open.depth == 0 {
                return self.close_effect();
            }
            open.depth -= 1;
            self.captured(|p| p.pop());
            return;
        }
        let Some((scope, m)) = self.scopes.pop() else { return };
        self.m = m;
        if matches!(scope, Scope::Transform) {
            return;
        }
        self.flush();
        if let Scope::Clip { view, .. } = scope {
            self.view = view;
        }
        let els = self.layers.pop().map(|l| l.els).unwrap_or_default();
        if els.is_empty() {
            return;
        }
        let e = match scope {
            Scope::Transform => return,
            Scope::Blend(mode) => self.sheet(0.0, 0.0).blend_mode(mode).children(els),
            Scope::Clip { rect: [x, y, w, h], radii, angle, .. } => {
                if w <= 0.0 || h <= 0.0 {
                    return;
                }
                let clip = el().absolute(x, y).size(w, h).clip_corners(radii);
                if angle == 0.0 {
                    clip.child(self.sheet(-x, -y).children(els))
                } else {
                    clip.rotate(angle).children(els)
                }
            }
        };
        self.push_el(e);
    }

    fn fill(&mut self, o: Outline, paint: &Paint, bounds: Bounds, alpha: f64) {
        if self.captured(|p| p.fill(o, paint, bounds, alpha)) {
            return;
        }
        match o {
            Outline::Rect(r) if r.radius().is_none() => self.fill_path(&r.path(), FillRule::NonZero, paint, bounds, alpha),
            Outline::Rect(r) if paint.transform.is_none() && spans(r, bounds) && (2..=16).contains(&paint.stops.len()) => {
                self.gradient_box(r, paint, alpha);
            }
            Outline::Rect(r) if !self.turned() => {
                let (rect, [radius, ..], _) = self.placed(r);
                let gradient = self.gradient(paint, bounds, alpha);
                self.draw(|s| match gradient {
                    Some(g) => s.rounded_rect_gradient(rect, radius, g),
                    None => s.rounded_rect(rect, radius, color(&paint.color, alpha)),
                });
            }
            Outline::Rect(r) => self.fill_path(&r.path(), FillRule::NonZero, paint, bounds, alpha),
            Outline::Path(path, rule) => self.fill_path(path, rule, paint, bounds, alpha),
        }
    }

    fn stroke(&mut self, o: Outline, css: &str, width: f64, alpha: f64) {
        if self.captured(|p| p.stroke(o, css, width, alpha)) {
            return;
        }
        self.stroke_outline(o, css, &StrokeStyle::plain(width), alpha);
    }

    /// Rune strokes in one color, so a gradient shows as its first.
    fn stroke_styled(&mut self, o: Outline, paint: &Paint, bounds: Bounds, style: &StrokeStyle, alpha: f64) {
        if self.captured(|p| p.stroke_styled(o, paint, bounds, style, alpha)) {
            return;
        }
        self.stroke_outline(o, &paint.color, style, alpha);
    }

    fn fill_shadowed(&mut self, r: RoundedRect, paint: &Paint, bounds: Bounds, alpha: f64) {
        if self.captured(|p| p.fill_shadowed(r, paint, bounds, alpha)) {
            return;
        }
        let ([x, y, w, h], [radius, ..], angle) = self.placed(r);
        let shade = color("#18181b", 0.1 * alpha);
        if angle == 0.0 && w > 0.0 && h > 0.0 {
            self.push_el(el().absolute(x, y).size(w, h).radius(radius).shadow(1.0, 3.0, shade));
        }
        self.fill(Outline::Rect(r), paint, bounds, alpha);
    }

    fn fill_text(&mut self, run: &TextRun, css: &str, alpha: f64) {
        if self.captured(|p| p.fill_text(run, css, alpha)) {
            return;
        }
        if self.turned() || (self.m.a - self.m.d).abs() > 1e-9 {
            let path = self.cache.type_.run_path(run);
            let flat = Bounds { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };
            return self.fill_path(&path, FillRule::NonZero, &Paint::solid(css, 1.0), flat, alpha);
        }
        let shaped = self.cache.type_.shape(run.text, &run.font);
        let rise = if run.baseline == Baseline::EmTop { shaped.ascent * run.font.size } else { 0.0 };
        let (x, y) = self.m.apply(run.x, run.y + rise);
        let em = self.m.mean_scale() * run.font.size;
        if em <= 0.0 || shaped.glyphs.is_empty() {
            return;
        }
        if x > f64::from(self.view.0)
            || x + (shaped.width + 1.0) * em < 0.0
            || y - em * 1.5 > f64::from(self.view.1)
            || y + em < 0.0
        {
            return;
        }
        let scale = (em / GLYPH_UNITS) as f32;
        self.flush_shape();
        if self.layer().glyphs.as_ref().is_some_and(|(s, _)| *s != scale) {
            self.flush_glyphs();
        }
        let ink = color(css, alpha);
        let mut shape = self.layer().glyphs.take().map(|(_, s)| s).unwrap_or_default();
        for g in &shaped.glyphs {
            let at = [(x / em + g.x) * GLYPH_UNITS, (y / em + g.y) * GLYPH_UNITS];
            match self.cache.glyph(g.face, g.id) {
                Letter::Curves(spec) => {
                    shape = shape.fill_diagram_path_at(spec, at.map(|v| v as f32), ink, GLYPH_BUDGET);
                }
                Letter::Area(outline) => {
                    let to = Affine { a: GLYPH_UNITS, d: GLYPH_UNITS, e: at[0], f: at[1], ..Affine::IDENTITY };
                    // One set of triangles for all sizes, fine enough for large ones.
                    let area = self.cache.area(&outline, FillRule::NonZero, to);
                    shape = shape.fill_area(&area, ink);
                }
                Letter::Blank => {}
            }
        }
        self.layer().glyphs = Some((scale, shape));
    }

    fn stroke_text(&mut self, run: &TextRun, css: &str, width: f64, alpha: f64) {
        if self.captured(|p| p.stroke_text(run, css, width, alpha)) {
            return;
        }
        let path = self.cache.type_.run_path(run);
        self.stroke_path(&path, css, &StrokeStyle::plain(width), alpha);
    }

    fn image(&mut self, key: &str, r: RoundedRect, alpha: f64) -> bool {
        let mut drawn = true;
        if self.captured(|p| drawn = p.image(key, r, alpha)) {
            if let (Some(open), false) = (&mut self.effect, drawn) {
                open.incomplete = true;
            }
            return drawn;
        }
        let Some(pixels) = self.cache.images.pixels(key) else { return false };
        let ([x, y, w, h], radii, angle) = self.placed(r);
        if w > 0.0 && h > 0.0 {
            let e = el().absolute(x, y).size(w, h).opacity(alpha as f32);
            let e = if r.radius().is_some() { e.radius(radii[0]) } else { e.clip_corners(radii) };
            let e = e.pixels_fit(&pixels, SurfaceFit::Fill);
            self.push_el(if angle == 0.0 { e } else { e.rotate(angle) });
        }
        true
    }
}

fn spans(r: RoundedRect, b: Bounds) -> bool {
    (r.x, r.y, r.w, r.h) == (b.x, b.y, b.w, b.h)
}

/// The blend modes a GPU can apply while drawing. The others need to read
/// what is underneath, which Rune doesn't offer yet, so they show as the
/// nearest one that works; exported PNGs use the exact mode.
fn blend(mode: &str) -> BlendMode {
    match mode {
        "multiply" | "darken" | "color-burn" => BlendMode::Multiply,
        "screen" | "color-dodge" => BlendMode::Screen,
        "lighten" => BlendMode::Lighten,
        _ => BlendMode::Normal,
    }
}

/// Whether [`blend`] shows a mode exactly.
pub fn blend_is_exact(mode: &str) -> bool {
    matches!(mode, "normal" | "multiply" | "screen" | "lighten")
}


/// Measures text without drawing any, for layout outside a frame.
pub struct Measure<'a>(pub &'a mut Typesetter);

impl TextMeasure for Measure<'_> {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        self.0.width(text, font)
    }
}

/// Lets an engine size texts with the fonts the canvas draws them in.
pub struct EngineMeasure(pub Rc<RefCell<DrawCache>>);

impl TextMeasure for EngineMeasure {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        self.0.borrow_mut().type_.width(text, font)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ligma_render::typeset::DEFAULT_FAMILY;

    /// Text has to reach the curve shader. The fallback cuts every glyph into
    /// triangles again on every frame.
    #[test]
    fn letters_are_drawn_from_their_curves() {
        let mut cache = DrawCache::new(Box::new(BundledFonts));
        let mut bad: Vec<char> = Vec::new();
        for weight in [400, 700] {
            let font = Font { size: 16.0, weight, italic: false, family: DEFAULT_FAMILY, spacing: 0.0 };
            let text: String = ('!'..='~').chain("éßŁ€&@§ﬁ".chars()).collect();
            let run = cache.type_.shape(&text, &font);
            for g in &run.glyphs {
                let letter = cache.glyph(g.face, g.id);
                if matches!(letter, Letter::Area(_)) {
                    bad.push(text[g.cluster..].chars().next().unwrap());
                }
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
}
