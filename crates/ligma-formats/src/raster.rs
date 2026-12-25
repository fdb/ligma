//! Drawing layers into pixels on the CPU, with every blend mode exact: PNG and
//! JPEG export, and the pictures behind shadows and blur.

use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, RgbaImage};
use ligma_render::effects::{Effect, Frame};
use ligma_render::geometry::{export_box, ink_bounds};
use ligma_render::render::{draw_node, Scene};
use ligma_render::tree::find_node;
use ligma_render::typeset::{map_el, Typesetter};
use ligma_render::{
    Affine, Bounds, FillRule, Font, GradientAxis, Node, Outline, Paint, Painter, PathEl, RoundedRect, Shadow, StrokeCap,
    StrokeJoin, StrokeStyle, TextMeasure, TextRun, gradient_axis,
};
use tiny_skia::{
    BlendMode, Color, FillRule as SkRule, FilterQuality, GradientStop, IntSize, LineCap, LineJoin, LinearGradient,
    Mask, Path, PathBuilder, Pattern, Pixmap, PixmapPaint, RadialGradient, Shader, SpreadMode, Stroke, StrokeDash,
    Transform,
};

/// The longest side of an exported picture. A larger one would need more
/// memory than most computers can give one image.
const MAX_SIDE: f64 = 16_384.0;

/// How much of a picture JPEG keeps, out of 100. The web app uses the same.
const JPEG_QUALITY: u8 = 92;

/// What shows between the layers of an overview, as on the canvas.
const BACKDROP: &str = "#e9e9ec";

/// Draws one layer and everything in it, encoded as PNG.
pub fn export_png(root: &[Node], id: u32, scale: f64, assets: Assets) -> Result<Vec<u8>, String> {
    let page = export(root, id, scale, assets)?;
    page.encode_png().map_err(|e| format!("The PNG can't be written: {e}."))
}

/// Draws one layer and everything in it, encoded as JPEG. That has no
/// transparency, so what shows through is white.
pub fn export_jpg(root: &[Node], id: u32, scale: f64, assets: Assets) -> Result<Vec<u8>, String> {
    let page = export(root, id, scale, assets)?;
    page_as_jpg(&page).map_err(|e| format!("The JPEG can't be written: {e}."))
}

fn page_as_jpg(page: &Pixmap) -> image::ImageResult<Vec<u8>> {
    let mut rgb = Vec::with_capacity(page.pixels().len() * 3);
    for p in page.pixels() {
        let white = 255 - p.alpha();
        rgb.extend([p.red() + white, p.green() + white, p.blue() + white]);
    }
    encode_jpg(&rgb, page.width(), page.height())
}

/// A small picture of the whole document, for file browsers: PNG, or JPEG
/// when that is much smaller. `side` is its longest side in pixels. `None`
/// when there is nothing to see.
pub fn overview(root: &[Node], side: f64, assets: Assets) -> Option<Vec<u8>> {
    let shown: Vec<&Node> = root.iter().filter(|n| n.visible).collect();
    let boxes = shown.iter().filter_map(|n| ink_bounds(n));
    let (x0, y0, x1, y1) = boxes.reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))?;
    let longest = (x1 - x0).max(y1 - y0);
    if !longest.is_finite() || longest <= 0.0 {
        return None;
    }
    // One artboard fills the picture. Several lie on the canvas.
    let margin = if shown.len() == 1 { 0.0 } else { longest * 0.04 };
    let around = (x0 - margin, y0 - margin, x1 + margin, y1 + margin);
    let scale = (side / (longest + 2.0 * margin)).min(2.0);
    let page = draw(root, &shown, around, scale, Some(sk_color(BACKDROP, 1.0)), assets).ok()?;
    let png = page.encode_png().ok()?;
    if png.len() < 200_000 {
        return Some(png);
    }
    let jpg = page_as_jpg(&page).ok()?;
    Some(if jpg.len() < png.len() / 2 { jpg } else { png })
}

/// Encodes red, green and blue bytes as JPEG.
pub fn encode_jpg(rgb: &[u8], w: u32, h: u32) -> image::ImageResult<Vec<u8>> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY).encode(rgb, w, h, ExtendedColorType::Rgb8)?;
    Ok(out)
}

fn export(root: &[Node], id: u32, scale: f64, assets: Assets) -> Result<Pixmap, String> {
    let n = find_node(root, id).ok_or("This layer no longer exists.")?;
    draw(root, &[n], export_box(n), scale, None, assets)
}

/// Draws layers inside a box of the document.
fn draw(
    root: &[Node],
    nodes: &[&Node],
    (x0, y0, x1, y1): (f64, f64, f64, f64),
    scale: f64,
    backdrop: Option<Color>,
    assets: Assets,
) -> Result<Pixmap, String> {
    let (w, h) = (x1 - x0, y1 - y0);
    let (w, h) = ((w * scale).ceil().max(1.0), (h * scale).ceil().max(1.0));
    if w > MAX_SIDE || h > MAX_SIDE {
        return Err(format!("{w} × {h} pixels is too large to export. The limit is {MAX_SIDE} on each side."));
    }
    let mut page = Pixmap::new(w as u32, h as u32).ok_or("There isn't enough memory for a picture this large.")?;
    if let Some(color) = backdrop {
        page.fill(color);
    }
    let m = Affine::scale(scale, scale).then_inner(Affine::translate(-x0, -y0));
    let mut p = RasterPainter { assets, s: Raster::on(page, m) };
    for n in nodes {
        draw_node(&mut p, n, 1.0, &Scene { root, zoom: scale, skip_text: None, visible: None }, 0);
    }
    Ok(p.s.pages.swap_remove(0))
}

enum Scope {
    Transform,
    Clip(Option<Mask>),
    Blend(BlendMode, Option<Mask>),
}

/// A drawing in progress.
pub struct Raster {
    m: Affine,
    clip: Option<Mask>,
    scopes: Vec<(Scope, Affine)>,
    pages: Vec<Pixmap>,
    /// Where this drawing goes, if it is one that gets an effect.
    outer: Option<Box<(Raster, Developing, f64)>>,
}

/// An effect and the picture it is for.
pub struct Developing {
    shadow: Option<Shadow>,
    blur: f64,
    pub frame: Frame,
}

impl Developing {
    pub fn new(effect: Effect, frame: Frame) -> Self {
        match effect {
            Effect::Shadow(s) => Developing { shadow: Some(s.clone()), blur: 0.0, frame },
            Effect::Blur(blur) => Developing { shadow: None, blur, frame },
        }
    }

    /// An empty drawing for what gets the effect.
    pub fn begin(&self) -> Option<Raster> {
        let f = &self.frame;
        let m = Affine { a: f.k, d: f.k, e: -f.at.x * f.k, f: -f.at.y * f.k, ..Affine::IDENTITY };
        Some(Raster::on(Pixmap::new(f.w, f.h)?, m))
    }

    /// Applies the effect to the finished drawing.
    pub fn finish(&self, mut drawing: Raster) -> Pixmap {
        let mut page = drawing.pages.swap_remove(0);
        let effect = self.shadow.as_ref().map_or(Effect::Blur(self.blur), Effect::Shadow);
        effect.apply(page.data_mut(), &self.frame);
        page
    }
}

/// A picture's pixels, with the colors as they are and not multiplied by
/// alpha.
pub fn straight(page: &Pixmap) -> Vec<u8> {
    let each = |p: &tiny_skia::PremultipliedColorU8| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    };
    page.pixels().iter().flat_map(each).collect()
}

impl Raster {
    fn on(page: Pixmap, m: Affine) -> Self {
        Raster { m, clip: None, scopes: Vec::new(), pages: vec![page], outer: None }
    }
}

/// What drawing needs besides the layers.
pub struct Assets<'a> {
    pub type_: &'a mut Typesetter,
    /// The pixels of a picture, the right way up.
    pub image: &'a dyn Fn(&str) -> Option<RgbaImage>,
}

pub struct RasterPainter<'a> {
    pub assets: Assets<'a>,
    pub s: Raster,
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
        (self.s.pages[0].width(), self.s.pages[0].height())
    }

    /// A path in pixels. Transforming here keeps f64 precision for layers
    /// far from the origin.
    fn path(&self, els: &[PathEl]) -> Option<Path> {
        let mut b = PathBuilder::new();
        for e in els {
            match map_el(*e, |x, y| self.s.m.apply(x, y)) {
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
                LinearGradient::new(at(x0, y0), at(x1, y1), stops, SpreadMode::Pad, sk(self.s.m)).unwrap_or(flat)
            }
            Some(GradientAxis::Radial(m)) => {
                let to_page = sk(self.s.m.then_inner(m));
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
        let page = self.s.pages.last_mut().expect("the page is never popped");
        page.fill_path(&path, &paint, rule, Transform::identity(), self.s.clip.as_ref());
    }

    fn stroke_els(&mut self, els: &[PathEl], style: &StrokeStyle, shader: Shader) {
        let Some(path) = self.path(els) else { return };
        let k = self.s.m.mean_scale();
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
        let page = self.s.pages.last_mut().expect("the page is never popped");
        page.stroke_path(&path, &paint, &stroke, Transform::identity(), self.s.clip.as_ref());
    }

    fn stroke_outline(&mut self, o: Outline, style: &StrokeStyle, shader: Shader) {
        match o {
            Outline::Rect(r) => self.stroke_els(&r.path(), style, shader),
            Outline::Path(path, _) => self.stroke_els(path, style, shader),
        }
    }
}

impl TextMeasure for RasterPainter<'_> {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        self.assets.type_.width(text, font)
    }
}

impl Painter for RasterPainter<'_> {
    fn push_transform(&mut self, m: Affine) {
        self.s.scopes.push((Scope::Transform, self.s.m));
        self.s.m = self.s.m.then_inner(m);
    }

    fn push_clip(&mut self, r: RoundedRect) {
        let outer = self.s.clip.take();
        let (w, h) = self.page();
        let mut mask = outer.clone().or_else(|| Mask::new(w, h));
        if let Some(mask) = mask.as_mut() {
            let path = self.path(&r.path());
            match (path, &outer) {
                (Some(p), None) => mask.fill_path(&p, SkRule::Winding, true, Transform::identity()),
                (Some(p), Some(_)) => mask.intersect_path(&p, SkRule::Winding, true, Transform::identity()),
                (None, _) => mask.clear(),
            }
        }
        self.s.clip = mask;
        self.s.scopes.push((Scope::Clip(outer), self.s.m));
    }

    fn push_blend(&mut self, mode: &str) {
        let (w, h) = self.page();
        // The layer is clipped as a whole when it lands, so nothing inside
        // it needs the outer clip too.
        let outer = self.s.clip.take();
        self.s.scopes.push((Scope::Blend(blend(mode), outer), self.s.m));
        self.s.pages.push(Pixmap::new(w, h).expect("the page has this size already"));
    }

    fn push_effect(&mut self, _: u64, effect: Effect, ink: Bounds, alpha: f64) {
        let effect = Developing::new(effect, effect.frame(ink, self.s.m.mean_scale().max(1e-3)));
        let inner = effect.begin().unwrap_or_else(|| Raster::on(Pixmap::new(1, 1).expect("one pixel"), self.s.m));
        let outer = std::mem::replace(&mut self.s, inner);
        self.s.outer = Some(Box::new((outer, effect, alpha)));
    }

    fn pop(&mut self) {
        if self.s.scopes.is_empty() {
            let Some(outer) = self.s.outer.take() else { return };
            let (outer, effect, alpha) = *outer;
            let page = effect.finish(std::mem::replace(&mut self.s, outer));
            let f = effect.frame;
            let to = Affine { a: 1.0 / f.k, d: 1.0 / f.k, e: f.at.x + f.shift.0, f: f.at.y + f.shift.1, ..Affine::IDENTITY };
            let place = sk(self.s.m.then_inner(to));
            let shader = Pattern::new(page.as_ref(), SpreadMode::Pad, FilterQuality::Bilinear, alpha as f32, place);
            let r = RoundedRect::new(f.at.x + f.shift.0, f.at.y + f.shift.1, f.at.w, f.at.h, 0.0);
            return self.fill_els(&r.path(), FillRule::NonZero, shader);
        }
        let Some((scope, m)) = self.s.scopes.pop() else { return };
        self.s.m = m;
        match scope {
            Scope::Transform => {}
            Scope::Clip(outer) => self.s.clip = outer,
            Scope::Blend(blend_mode, outer) => {
                self.s.clip = outer;
                let Some(layer) = self.s.pages.pop() else { return };
                let paint = PixmapPaint { blend_mode, ..Default::default() };
                let page = self.s.pages.last_mut().expect("the page is never popped");
                page.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), self.s.clip.as_ref());
            }
        }
    }

    fn fill(&mut self, o: Outline, paint: &Paint, bounds: Bounds, alpha: f64) {
        let shader = self.shader(paint, bounds, alpha);
        match o {
            Outline::Rect(r) => self.fill_els(&r.path(), FillRule::NonZero, shader),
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
        let path = self.assets.type_.run_path(run);
        self.fill_els(&path, FillRule::NonZero, Shader::SolidColor(sk_color(css, alpha)));
    }

    fn stroke_text(&mut self, run: &TextRun, css: &str, width: f64, alpha: f64) {
        let path = self.assets.type_.run_path(run);
        self.stroke_els(&path, &StrokeStyle::plain(width), Shader::SolidColor(sk_color(css, alpha)));
    }

    fn image(&mut self, key: &str, r: RoundedRect, alpha: f64) -> bool {
        let Some(img) = (self.assets.image)(key) else { return false };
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
        let place = self.s.m.then_inner(Affine { a: cover, d: cover, e: x, f: y, ..Affine::IDENTITY });
        let shader = Pattern::new(picture.as_ref(), SpreadMode::Pad, FilterQuality::Bicubic, alpha as f32, sk(place));
        self.fill_els(&r.path(), FillRule::NonZero, shader);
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
