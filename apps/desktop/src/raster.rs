//! PNG export: the same drawing code on a CPU canvas, with every blend mode
//! exact.

use std::cell::RefCell;

use ligma_editor::Engine;
use ligma_render::typeset::map_el;
use ligma_render::{
    Affine, Bounds, FillRule, Font, GradientAxis, Outline, Paint, Painter, PathEl, RoundedRect, StrokeCap,
    StrokeJoin, StrokeStyle, TextMeasure, TextRun, gradient_axis,
};
use tiny_skia::{
    BlendMode, Color, FillRule as SkRule, FilterQuality, GradientStop, IntSize, LineCap, LineJoin, LinearGradient,
    Mask, Path, PathBuilder, Pattern, Pixmap, PixmapPaint, RadialGradient, Shader, SpreadMode, Stroke, StrokeDash,
    Transform,
};

use crate::painter::{DrawCache, rounded_path};

/// The longest side of an exported picture. A larger one would need more
/// memory than most computers can give one image.
const MAX_SIDE: f64 = 16_384.0;

/// Draws one layer and everything in it, encoded as PNG.
pub fn export_png(engine: &Engine, id: u32, scale: f64, cache: &RefCell<DrawCache>) -> Result<Vec<u8>, String> {
    let (w, h) = engine.export_size(id).ok_or("This layer no longer exists.")?;
    let (w, h) = ((w * scale).ceil().max(1.0), (h * scale).ceil().max(1.0));
    if w > MAX_SIDE || h > MAX_SIDE {
        return Err(format!("{w} × {h} pixels is too large to export. The limit is {MAX_SIDE} on each side."));
    }
    let page = Pixmap::new(w as u32, h as u32).ok_or("There isn't enough memory for a picture this large.")?;
    let mut cache = cache.borrow_mut();
    let mut p = RasterPainter {
        cache: &mut cache,
        m: Affine::IDENTITY,
        clip: None,
        scopes: Vec::new(),
        pages: vec![page],
    };
    engine.render_export(&mut p, id, scale);
    let page = p.pages.swap_remove(0);
    page.encode_png().map_err(|e| format!("The PNG can't be written: {e}."))
}

enum Scope {
    Transform,
    Clip(Option<Mask>),
    Blend(BlendMode, Option<Mask>),
}

struct RasterPainter<'a> {
    cache: &'a mut DrawCache,
    m: Affine,
    clip: Option<Mask>,
    scopes: Vec<(Scope, Affine)>,
    pages: Vec<Pixmap>,
}

fn sk(m: Affine) -> Transform {
    Transform::from_row(m.a as f32, m.b as f32, m.c as f32, m.d as f32, m.e as f32, m.f as f32)
}

fn sk_color(css: &str, alpha: f64) -> Color {
    let v = u32::from_str_radix(css.trim_start_matches('#'), 16).unwrap_or(0);
    let c = |shift: u32| ((v >> shift) & 255) as f32 / 255.0;
    Color::from_rgba(c(16), c(8), c(0), alpha.clamp(0.0, 1.0) as f32).unwrap_or(Color::BLACK)
}

impl RasterPainter<'_> {
    fn page(&self) -> (u32, u32) {
        (self.pages[0].width(), self.pages[0].height())
    }

    /// A path in pixels. Transforming here keeps f64 precision for layers
    /// far from the origin.
    fn path(&self, els: &[PathEl]) -> Option<Path> {
        let mut b = PathBuilder::new();
        for e in els {
            match map_el(*e, |x, y| self.m.apply(x, y)) {
                PathEl::Move(x, y) => b.move_to(x as f32, y as f32),
                PathEl::Line(x, y) => b.line_to(x as f32, y as f32),
                PathEl::Quad(a, c, x, y) => b.quad_to(a as f32, c as f32, x as f32, y as f32),
                PathEl::Cubic(a, c, d, e, x, y) => {
                    b.cubic_to(a as f32, c as f32, d as f32, e as f32, x as f32, y as f32);
                }
                PathEl::Close => b.close(),
            }
        }
        b.finish()
    }

    fn shader(&self, paint: &Paint, bounds: Bounds, alpha: f64) -> Shader<'static> {
        let stops: Vec<GradientStop> = paint
            .stops
            .iter()
            .map(|s| GradientStop::new(s.position.clamp(0.0, 1.0) as f32, sk_color(&s.color, alpha * s.opacity)))
            .collect();
        let at = |x: f64, y: f64| tiny_skia::Point::from_xy(x as f32, y as f32);
        let flat = Shader::SolidColor(sk_color(&paint.color, alpha));
        match gradient_axis(paint, bounds) {
            None => flat,
            Some(GradientAxis::Linear { x0, y0, x1, y1 }) => {
                LinearGradient::new(at(x0, y0), at(x1, y1), stops, SpreadMode::Pad, sk(self.m)).unwrap_or(flat)
            }
            Some(GradientAxis::Radial(m)) => {
                let to_page = sk(self.m.then_inner(m));
                RadialGradient::new(at(0.0, 0.0), 0.0, at(0.0, 0.0), 1.0, stops, SpreadMode::Pad, to_page)
                    .unwrap_or(flat)
            }
        }
    }

    fn fill_els(&mut self, els: &[PathEl], rule: FillRule, shader: Shader) {
        let Some(path) = self.path(els) else { return };
        let paint = tiny_skia::Paint { shader, anti_alias: true, ..Default::default() };
        let rule = match rule {
            FillRule::NonZero => SkRule::Winding,
            FillRule::EvenOdd => SkRule::EvenOdd,
        };
        let page = self.pages.last_mut().expect("the page is never popped");
        page.fill_path(&path, &paint, rule, Transform::identity(), self.clip.as_ref());
    }

    fn stroke_els(&mut self, els: &[PathEl], style: &StrokeStyle, shader: Shader) {
        let Some(path) = self.path(els) else { return };
        let k = self.m.mean_scale();
        // Dashes come in pairs, so an odd list goes around twice.
        let rounds = if style.dashes.len() % 2 == 1 { 2 } else { 1 };
        let dashes: Vec<f32> = style.dashes.repeat(rounds).iter().map(|d| (d * k) as f32).collect();
        let stroke = Stroke {
            width: (style.width * k) as f32,
            miter_limit: style.miter_limit as f32,
            line_cap: match style.cap {
                StrokeCap::Butt => LineCap::Butt,
                StrokeCap::Round => LineCap::Round,
                StrokeCap::Square => LineCap::Square,
            },
            line_join: match style.join {
                StrokeJoin::Miter => LineJoin::Miter,
                StrokeJoin::Round => LineJoin::Round,
                StrokeJoin::Bevel => LineJoin::Bevel,
            },
            dash: StrokeDash::new(dashes, (style.dash_offset * k) as f32),
        };
        if stroke.width <= 0.0 {
            return;
        }
        let paint = tiny_skia::Paint { shader, anti_alias: true, ..Default::default() };
        let page = self.pages.last_mut().expect("the page is never popped");
        page.stroke_path(&path, &paint, &stroke, Transform::identity(), self.clip.as_ref());
    }

    fn stroke_outline(&mut self, o: Outline, style: &StrokeStyle, shader: Shader) {
        match o {
            Outline::Rect(r) => self.stroke_els(&rounded_path(r), style, shader),
            Outline::Path(path, _) => self.stroke_els(path, style, shader),
        }
    }
}

impl TextMeasure for RasterPainter<'_> {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        self.cache.type_.width(text, font)
    }
}

impl Painter for RasterPainter<'_> {
    fn push_transform(&mut self, m: Affine) {
        self.scopes.push((Scope::Transform, self.m));
        self.m = self.m.then_inner(m);
    }

    fn push_clip(&mut self, r: RoundedRect) {
        let outer = self.clip.take();
        let (w, h) = self.page();
        let mut mask = outer.clone().or_else(|| Mask::new(w, h));
        if let Some(mask) = mask.as_mut() {
            let path = self.path(&rounded_path(r));
            match (path, &outer) {
                (Some(p), None) => mask.fill_path(&p, SkRule::Winding, true, Transform::identity()),
                (Some(p), Some(_)) => mask.intersect_path(&p, SkRule::Winding, true, Transform::identity()),
                (None, _) => mask.clear(),
            }
        }
        self.clip = mask;
        self.scopes.push((Scope::Clip(outer), self.m));
    }

    fn push_blend(&mut self, mode: &str) {
        let (w, h) = self.page();
        // The layer is clipped as a whole when it lands, so nothing inside
        // it needs the outer clip too.
        let outer = self.clip.take();
        self.scopes.push((Scope::Blend(blend(mode), outer), self.m));
        self.pages.push(Pixmap::new(w, h).expect("the page has this size already"));
    }

    fn pop(&mut self) {
        let Some((scope, m)) = self.scopes.pop() else { return };
        self.m = m;
        match scope {
            Scope::Transform => {}
            Scope::Clip(outer) => self.clip = outer,
            Scope::Blend(blend_mode, outer) => {
                self.clip = outer;
                let Some(layer) = self.pages.pop() else { return };
                let paint = PixmapPaint { blend_mode, ..Default::default() };
                let page = self.pages.last_mut().expect("the page is never popped");
                page.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), self.clip.as_ref());
            }
        }
    }

    fn fill(&mut self, o: Outline, paint: &Paint, bounds: Bounds, alpha: f64) {
        let shader = self.shader(paint, bounds, alpha);
        match o {
            Outline::Rect(r) => self.fill_els(&rounded_path(r), FillRule::NonZero, shader),
            Outline::Path(path, rule) => self.fill_els(path, rule, shader),
        }
    }

    fn stroke(&mut self, o: Outline, css: &str, width: f64, alpha: f64) {
        self.stroke_outline(o, &StrokeStyle::plain(width), Shader::SolidColor(sk_color(css, alpha)));
    }

    fn stroke_styled(&mut self, o: Outline, paint: &Paint, bounds: Bounds, style: &StrokeStyle, alpha: f64) {
        let shader = self.shader(paint, bounds, alpha);
        self.stroke_outline(o, style, shader);
    }

    /// The shadow lifts frames off the editor's canvas; an export has none.
    fn fill_shadowed(&mut self, r: RoundedRect, paint: &Paint, bounds: Bounds, alpha: f64) {
        self.fill(Outline::Rect(r), paint, bounds, alpha);
    }

    fn fill_text(&mut self, run: &TextRun, css: &str, alpha: f64) {
        let path = self.cache.type_.run_path(run);
        self.fill_els(&path, FillRule::NonZero, Shader::SolidColor(sk_color(css, alpha)));
    }

    fn stroke_text(&mut self, run: &TextRun, css: &str, width: f64, alpha: f64) {
        let path = self.cache.type_.run_path(run);
        self.stroke_els(&path, &StrokeStyle::plain(width), Shader::SolidColor(sk_color(css, alpha)));
    }

    fn image(&mut self, key: &str, r: RoundedRect, alpha: f64) -> bool {
        let Some(img) = self.cache.images.rgba(key) else { return false };
        let (w, h) = img.dimensions();
        let mut data = img.into_raw();
        for px in data.chunks_exact_mut(4) {
            let a = u16::from(px[3]);
            for c in &mut px[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
        let Some(picture) = IntSize::from_wh(w, h).and_then(|s| Pixmap::from_vec(data, s)) else { return false };
        let cover = (r.w / f64::from(w)).max(r.h / f64::from(h));
        let (x, y) = (r.x + (r.w - f64::from(w) * cover) / 2.0, r.y + (r.h - f64::from(h) * cover) / 2.0);
        let place = self.m.then_inner(Affine { a: cover, d: cover, e: x, f: y, ..Affine::IDENTITY });
        let shader = Pattern::new(picture.as_ref(), SpreadMode::Pad, FilterQuality::Bicubic, alpha as f32, sk(place));
        self.fill_els(&rounded_path(r), FillRule::NonZero, shader);
        true
    }
}

fn blend(mode: &str) -> BlendMode {
    match mode {
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color-dodge" => BlendMode::ColorDodge,
        "color-burn" => BlendMode::ColorBurn,
        "hard-light" => BlendMode::HardLight,
        "soft-light" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        _ => BlendMode::SourceOver,
    }
}
