//! Writing layers as PDF. Shapes stay vectors, and text stays text: it can
//! be selected, searched and copied, in the fonts it was set in.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use krilla::blend::BlendMode;
use krilla::color::rgb;
use krilla::destination::XyzDestination;
use krilla::error::KrillaError;
use krilla::geom::{Path, PathBuilder, Point, Size, Transform};
use krilla::image::Image;
use krilla::metadata::Metadata;
use krilla::num::NormalizedF32;
use krilla::outline::{Outline as Bookmarks, OutlineNode};
use krilla::page::PageSettings;
use krilla::paint::{self, Fill, LineCap, LineJoin, LinearGradient, RadialGradient, SpreadMethod, Stop, Stroke, StrokeDash};
use krilla::surface::Surface;
use krilla::text::{Font as PdfFont, GlyphId, KrillaGlyph, Tag};
use krilla::{Document, SerializeSettings};

use ligma_render::effects::Effect;
use ligma_render::geometry::export_box;
use ligma_render::render::{draw_node, Scene};
use ligma_render::svg_import::Skipped;
use ligma_render::tree::find_node;
use ligma_render::typeset::{map_el, FaceId, Glyph, Typesetter};
use ligma_render::*;

use crate::orientation::{exif_orientation, upright};
use crate::pictures::decode;
use crate::raster::{self, Developing, Raster, RasterPainter};

/// Acrobat refuses pages longer than this, 200 inches.
const MAX_PAGE: f64 = 14_400.0;
/// Pixels per point for shadows and blur, which PDF doesn't have: 300 per inch.
const EFFECT_SCALE: f64 = 300.0 / 72.0;

/// What a PDF needs from the app besides the layers.
pub struct Resources<'a> {
    pub type_: &'a mut Typesetter,
    /// The file behind an image layer.
    pub image: &'a dyn Fn(&str) -> Option<Arc<[u8]>>,
}

pub struct PdfExport {
    pub bytes: Vec<u8>,
    /// What couldn't be written as it looks, for telling the user.
    pub skipped: Vec<Skipped>,
}

/// Writes one page per layer in `pages`, each sized to its layer at one point
/// per document unit. Fails with a message for the user.
pub fn export_pdf(root: &[Node], pages: &[u32], title: &str, res: Resources) -> Result<PdfExport, String> {
    let nodes: Vec<&Node> = pages.iter().filter_map(|&id| find_node(root, id)).collect();
    if nodes.is_empty() {
        return Err("There is nothing to export.".to_string());
    }
    let mut assets = Assets {
        type_: res.type_,
        load: res.image,
        fonts: HashMap::new(),
        images: HashMap::new(),
        outlined: HashSet::new(),
        skipped: Vec::new(),
    };
    // A damaged picture or font only shows once the file is put together.
    // It is replaced, and the file is written again.
    loop {
        assets.skipped.clear();
        match write(root, &nodes, title, &mut assets) {
            Ok(bytes) => return Ok(PdfExport { bytes, skipped: assets.skipped }),
            Err(KrillaError::Image(image, ..) | KrillaError::SixteenBitImage(image, _)) => {
                let bad = assets.images.values_mut().find(|i| i.as_ref().is_some_and(|i| i.image == image));
                *bad.ok_or("A picture can't be written to PDF.")? = None;
            }
            Err(KrillaError::Font(font, _)) => {
                let bad = assets.fonts.iter().find(|(_, f)| f.as_ref() == Some(&font)).map(|(id, _)| *id);
                if !bad.is_some_and(|id| assets.outlined.insert(id)) {
                    return Err("A font can't be written to PDF.".to_string());
                }
            }
            Err(e) => return Err(format!("The PDF can't be written: {e}.")),
        }
    }
}

fn write(root: &[Node], nodes: &[&Node], title: &str, assets: &mut Assets) -> Result<Vec<u8>, KrillaError> {
    let mut doc = Document::new_with(SerializeSettings { enable_tagging: false, ..Default::default() });
    doc.set_metadata(Metadata::new().title(title.to_string()).creator("Ligma".to_string()));
    let mut bookmarks = Bookmarks::new();
    for (i, n) in nodes.iter().enumerate() {
        let (x0, y0, x1, y1) = export_box(n);
        let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
        let scale = (MAX_PAGE / w.max(h)).min(1.0);
        if scale < 1.0 {
            assets.skip("the size of pages longer than 200 inches");
        }
        let size = PageSettings::from_wh((w * scale) as f32, (h * scale) as f32);
        let mut page = doc.start_page_with(size.unwrap_or_default());
        let mut p = PdfPainter {
            surface: page.surface(),
            assets,
            m: Affine::scale(scale, scale).then_inner(Affine::translate(-x0, -y0)),
            scopes: Vec::new(),
            effect: None,
        };
        draw_node(&mut p, n, 1.0, &Scene { root, zoom: scale, skip_text: None, visible: None }, 0);
        drop(p);
        page.finish();
        bookmarks.push_child(OutlineNode::new(n.name.clone(), XyzDestination::new(i, Point::from_xy(0.0, 0.0))));
    }
    if nodes.len() > 1 {
        doc.set_outline(bookmarks);
    }
    doc.finish()
}

#[derive(Clone)]
struct Picture {
    image: Image,
    orientation: u8,
}

/// Fonts and pictures, shared by every page.
struct Assets<'a> {
    type_: &'a mut Typesetter,
    load: &'a dyn Fn(&str) -> Option<Arc<[u8]>>,
    fonts: HashMap<FaceId, Option<PdfFont>>,
    images: HashMap<String, Option<Picture>>,
    /// Fonts that can't be embedded. Their text is drawn as shapes.
    outlined: HashSet<FaceId>,
    skipped: Vec<Skipped>,
}

impl Assets<'_> {
    fn skip(&mut self, what: &'static str) {
        match self.skipped.iter_mut().find(|s| s.what == what) {
            Some(s) => s.count += 1,
            None => self.skipped.push(Skipped { what, count: 1 }),
        }
    }

    fn font(&mut self, id: FaceId) -> Option<PdfFont> {
        if self.outlined.contains(&id) {
            return None;
        }
        let type_ = &*self.type_;
        let load = || {
            let face = type_.face_file(id);
            PdfFont::new_variable(face.bytes.into(), face.index, &[(Tag::new(b"wght"), face.weight as f32)])
        };
        self.fonts.entry(id).or_insert_with(load).clone()
    }

    fn picture(&mut self, key: &str) -> Option<Picture> {
        if let Some(known) = self.images.get(key) {
            return known.clone();
        }
        let picture = (self.load)(key).and_then(|bytes| {
            use imagesize::ImageType;
            let kind = imagesize::image_type(&bytes).ok()?;
            let orientation = if kind == ImageType::Jpeg { exif_orientation(&bytes) } else { 1 };
            let data = krilla::Data::from(Arc::new(bytes) as Arc<dyn AsRef<[u8]> + Send + Sync>);
            let image = match kind {
                ImageType::Png => Image::from_png(data, true),
                ImageType::Jpeg => Image::from_jpeg(data, true),
                ImageType::Gif => Image::from_gif(data, true),
                ImageType::Webp => Image::from_webp(data, true),
                _ => return None,
            };
            Some(Picture { image: image.ok()?, orientation })
        });
        self.images.insert(key.to_string(), picture.clone());
        picture
    }
}

/// Draws a page. Positions stay in f64 until they are relative to the page:
/// PDF numbers are too short for layers far from the canvas origin.
struct PdfPainter<'s, 'a, 'b> {
    surface: Surface<'s>,
    assets: &'a mut Assets<'b>,
    m: Affine,
    /// The transform to go back to, and how many surface layers to close.
    scopes: Vec<(Affine, u8)>,
    effect: Option<OpenEffect>,
}

/// A layer on its way to becoming a shadow or a blurred picture.
struct OpenEffect {
    /// `None` when there isn't enough memory, or while it is lent out.
    drawing: Option<Raster>,
    effect: Developing,
    alpha: f64,
    /// Pushes since it began.
    depth: usize,
}

fn unit(v: f64) -> NormalizedF32 {
    NormalizedF32::new(v.clamp(0.0, 1.0) as f32).unwrap_or(NormalizedF32::ZERO)
}

/// A color and its opacity. Documents hold `#rrggbb`, at times with alpha.
fn color(css: &str) -> (rgb::Color, f64) {
    let hex = css.trim_start_matches('#');
    let long: String = if hex.len() == 3 || hex.len() == 4 { hex.chars().flat_map(|c| [c, c]).collect() } else { hex.to_string() };
    let byte = |i: usize| long.get(i * 2..i * 2 + 2).and_then(|s| u8::from_str_radix(s, 16).ok());
    let c = |i| byte(i).unwrap_or(0);
    (rgb::Color::new(c(0), c(1), c(2)), byte(3).map_or(1.0, |a| f64::from(a) / 255.0))
}

fn transform(m: Affine) -> Transform {
    Transform::from_row(m.a as f32, m.b as f32, m.c as f32, m.d as f32, m.e as f32, m.f as f32)
}

fn pdf_path(els: impl IntoIterator<Item = PathEl>) -> Option<Path> {
    let mut b = PathBuilder::new();
    for el in els {
        match el {
            PathEl::Move(x, y) => b.move_to(x as f32, y as f32),
            PathEl::Line(x, y) => b.line_to(x as f32, y as f32),
            PathEl::Quad(a, c, x, y) => b.quad_to(a as f32, c as f32, x as f32, y as f32),
            PathEl::Cubic(a, c, d, e, x, y) => b.cubic_to(a as f32, c as f32, d as f32, e as f32, x as f32, y as f32),
            PathEl::Close => b.close(),
        }
    }
    b.finish()
}

impl PdfPainter<'_, '_, '_> {
    /// Hands a call to the picture being drawn, if there is one.
    fn captured(&mut self, f: impl FnOnce(&mut RasterPainter)) -> bool {
        let Some(open) = &mut self.effect else { return false };
        if let Some(s) = open.drawing.take() {
            let load = self.assets.load;
            let image = |key: &str| decode(&load(key)?).ok().map(|i| i.to_rgba8());
            let mut p = RasterPainter { assets: raster::Assets { type_: self.assets.type_, image: &image }, s };
            f(&mut p);
            open.drawing = Some(p.s);
        }
        true
    }

    fn pushed(&mut self, f: impl FnOnce(&mut RasterPainter)) -> bool {
        if let Some(open) = &mut self.effect {
            open.depth += 1;
        }
        self.captured(f)
    }

    fn close_effect(&mut self) {
        let Some(OpenEffect { drawing, effect, alpha, .. }) = self.effect.take() else { return };
        let Some(drawing) = drawing else { return self.assets.skip("shadows and blur of very large layers") };
        let f = effect.frame;
        let image = Image::from_rgba8(raster::straight(&effect.finish(drawing)), f.w, f.h);
        let Some(size) = Size::from_wh(f.at.w as f32, f.at.h as f32) else { return };
        let m = self.m.then_inner(Affine::translate(f.at.x + f.shift.0, f.at.y + f.shift.1));
        self.surface.push_opacity(unit(alpha));
        self.surface.push_transform(&transform(m));
        self.surface.draw_image(image, size);
        self.surface.pop();
        self.surface.pop();
    }

    /// Gets the surface ready to draw something near (x, y). Returns the map
    /// to apply to its points first, and whether to `pop` afterwards.
    fn place(&mut self, x: f64, y: f64) -> (Affine, bool) {
        let m = self.m;
        if (m.a, m.b, m.c, m.d) == (1.0, 0.0, 0.0, 1.0) {
            return (m, false);
        }
        self.surface.push_transform(&transform(m.then_inner(Affine::translate(x, y))));
        (Affine::translate(-x, -y), true)
    }

    /// `at` maps the paint's box to where the outline is drawn.
    fn paint(&self, p: &Paint, b: Bounds, at: Affine) -> (paint::Paint, f64) {
        let mut stops: Vec<Stop> = p
            .stops
            .iter()
            .map(|s| {
                let (color, alpha) = color(&s.color);
                Stop { offset: unit(s.position), color: color.into(), opacity: unit(s.opacity * alpha) }
            })
            .collect();
        stops.sort_by_key(|s| s.offset);
        let (spread_method, anti_alias) = (SpreadMethod::Pad, true);
        match gradient_axis(p, b) {
            None => {
                let (color, alpha) = color(&p.color);
                (color.into(), alpha)
            }
            Some(GradientAxis::Linear { x0, y0, x1, y1 }) => {
                let ((x1, y1), (x2, y2)) = (at.apply(x0, y0), at.apply(x1, y1));
                let [x1, y1, x2, y2] = [x1, y1, x2, y2].map(|v| v as f32);
                let transform = Transform::identity();
                (LinearGradient { x1, y1, x2, y2, transform, spread_method, stops, anti_alias }.into(), 1.0)
            }
            Some(GradientAxis::Radial(m)) => {
                let transform = transform(at.then_inner(m));
                let (fx, fy, fr, cx, cy, cr) = (0.0, 0.0, 0.0, 0.0, 0.0, 1.0);
                (RadialGradient { fx, fy, fr, cx, cy, cr, transform, spread_method, stops, anti_alias }.into(), 1.0)
            }
        }
    }

    fn stroke_of(style: &StrokeStyle, paint: paint::Paint, alpha: f64) -> Stroke {
        let dashed = style.dashes.iter().sum::<f64>() > 0.0;
        Stroke {
            paint,
            width: style.width as f32,
            miter_limit: style.miter_limit.max(1.0) as f32,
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
            opacity: unit(alpha),
            dash: dashed.then(|| StrokeDash {
                array: style.dashes.iter().map(|d| d.max(0.0) as f32).collect(),
                offset: style.dash_offset as f32,
            }),
        }
    }

    /// Fills or strokes an outline. `ink` sets the surface's paint, given the
    /// map from the document to the outline's points.
    fn draw(&mut self, o: Outline, b: Bounds, ink: impl FnOnce(&mut Self, Affine)) {
        let (at, pushed) = self.place(b.x, b.y);
        let path = match o {
            Outline::Rect(r) => pdf_path(r.path().into_iter().map(|e| map_el(e, |x, y| at.apply(x, y)))),
            Outline::Path(els, _) => pdf_path(els.iter().map(|e| map_el(*e, |x, y| at.apply(x, y)))),
        };
        if let Some(path) = path {
            ink(self, at);
            self.surface.draw_path(&path);
        }
        if pushed {
            self.surface.pop();
        }
    }

    fn text(&mut self, run: &TextRun, fill: Option<Fill>, stroke: Option<Stroke>) {
        let shaped = self.assets.type_.shape(run.text, &run.font);
        let (ox, oy) = self.assets.type_.origin(run);
        for _ in shaped.glyphs.iter().filter(|g| g.id == 0) {
            self.assets.skip("characters that none of the fonts have");
        }
        let mut clusters: Vec<usize> = shaped.glyphs.iter().map(|g| g.cluster).collect();
        clusters.push(run.text.len());
        clusters.sort_unstable();
        clusters.dedup();
        let (at, pushed) = self.place(ox, oy);
        let (ox, oy) = at.apply(ox, oy);
        self.surface.set_fill(fill);
        self.surface.set_stroke(stroke);
        for glyphs in shaped.glyphs.chunk_by(|a, b| a.face == b.face) {
            self.glyphs(run, glyphs, &clusters, ox, oy);
        }
        if pushed {
            self.surface.pop();
        }
    }

    /// Draws neighboring glyphs of one font, from a baseline at (ox, oy).
    fn glyphs(&mut self, run: &TextRun, glyphs: &[Glyph], clusters: &[usize], ox: f64, oy: f64) {
        let size = run.font.size;
        let Some(font) = self.assets.font(glyphs[0].face) else {
            for g in glyphs {
                let outline = self.assets.type_.outline(g.face, g.id);
                let at = |x: f64, y: f64| (ox + (g.x + x) * size, oy + (g.y + y) * size);
                if let Some(path) = pdf_path(outline.iter().map(|e| map_el(*e, at))) {
                    self.surface.draw_path(&path);
                }
            }
            return;
        };
        let placed: Vec<KrillaGlyph> = glyphs
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let advance = glyphs.get(i + 1).map_or(0.0, |next| next.x - g.x);
                let next = clusters.partition_point(|&c| c <= g.cluster);
                let range = g.cluster..clusters.get(next).copied().unwrap_or(run.text.len());
                KrillaGlyph::new(GlyphId::new(g.id), advance as f32, 0.0, -g.y as f32, 0.0, range, None)
            })
            .collect();
        let slant = self.assets.type_.face_file(glyphs[0].face).slant;
        let mut start = (ox + glyphs[0].x * size, oy);
        if slant != 0.0 {
            // Leans to the right, around the baseline.
            let lean = Affine { c: -slant, e: start.0, f: start.1, ..Affine::IDENTITY };
            self.surface.push_transform(&transform(lean));
            start = (0.0, 0.0);
        }
        let start = Point::from_xy(start.0 as f32, start.1 as f32);
        self.surface.draw_glyphs(start, &placed, font, run.text, size as f32, false);
        if slant != 0.0 {
            self.surface.pop();
        }
    }
}

impl TextMeasure for PdfPainter<'_, '_, '_> {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        self.assets.type_.width(text, font)
    }
}

impl Painter for PdfPainter<'_, '_, '_> {
    fn push_transform(&mut self, m: Affine) {
        if self.pushed(|p| p.push_transform(m)) {
            return;
        }
        self.scopes.push((self.m, 0));
        self.m = self.m.then_inner(m);
    }

    fn push_clip(&mut self, r: RoundedRect) {
        if self.pushed(|p| p.push_clip(r)) {
            return;
        }
        let m = self.m;
        let path = pdf_path(r.path().into_iter().map(|e| map_el(e, |x, y| m.apply(x, y))));
        match path {
            Some(path) => {
                self.surface.push_clip_path(&path, &paint::FillRule::NonZero);
                self.scopes.push((m, 1));
            }
            None => self.scopes.push((m, 0)),
        }
    }

    fn push_blend(&mut self, mode: &str) {
        if self.pushed(|p| p.push_blend(mode)) {
            return;
        }
        self.surface.push_blend_mode(blend(mode));
        self.surface.push_isolated();
        self.scopes.push((self.m, 2));
    }

    fn push_effect(&mut self, look: u64, effect: Effect, ink: Bounds, alpha: f64) {
        if self.pushed(|p| p.push_effect(look, effect, ink, alpha)) {
            return;
        }
        let effect = Developing::new(effect, effect.frame(ink, self.m.mean_scale().max(1e-3) * EFFECT_SCALE));
        self.effect = Some(OpenEffect { drawing: effect.begin(), effect, alpha, depth: 0 });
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
        let Some((m, layers)) = self.scopes.pop() else { return };
        self.m = m;
        for _ in 0..layers {
            self.surface.pop();
        }
    }

    fn fill(&mut self, o: Outline, paint: &Paint, bounds: Bounds, alpha: f64) {
        if self.captured(|p| p.fill(o, paint, bounds, alpha)) {
            return;
        }
        let rule = match o {
            Outline::Path(_, FillRule::EvenOdd) => paint::FillRule::EvenOdd,
            _ => paint::FillRule::NonZero,
        };
        self.draw(o, bounds, |p, at| {
            let (ink, own) = p.paint(paint, bounds, at);
            p.surface.set_stroke(None);
            p.surface.set_fill(Some(Fill { paint: ink, opacity: unit(alpha * own), rule }));
        });
    }

    fn stroke(&mut self, o: Outline, css: &str, width: f64, alpha: f64) {
        if self.captured(|p| p.stroke(o, css, width, alpha)) {
            return;
        }
        let flat = Paint::solid(css, 1.0);
        let b = match o {
            Outline::Rect(r) => Bounds { x: r.x, y: r.y, w: r.w, h: r.h },
            Outline::Path(els, _) => match els.first() {
                Some(PathEl::Move(x, y)) => Bounds { x: *x, y: *y, w: 0.0, h: 0.0 },
                _ => return,
            },
        };
        self.stroke_styled(o, &flat, b, &StrokeStyle::plain(width), alpha);
    }

    fn stroke_styled(&mut self, o: Outline, paint: &Paint, bounds: Bounds, style: &StrokeStyle, alpha: f64) {
        if self.captured(|p| p.stroke_styled(o, paint, bounds, style, alpha)) {
            return;
        }
        if style.width <= 0.0 {
            return; // PDF would draw the thinnest line it can
        }
        self.draw(o, bounds, |p, at| {
            let (ink, own) = p.paint(paint, bounds, at);
            p.surface.set_fill(None);
            p.surface.set_stroke(Some(Self::stroke_of(style, ink, alpha * own)));
        });
    }

    fn fill_shadowed(&mut self, r: RoundedRect, paint: &Paint, bounds: Bounds, alpha: f64) {
        // The shadow belongs to the canvas, not to the artwork.
        self.fill(Outline::Rect(r), paint, bounds, alpha);
    }

    fn fill_text(&mut self, run: &TextRun, css: &str, alpha: f64) {
        if self.captured(|p| p.fill_text(run, css, alpha)) {
            return;
        }
        let (ink, own) = color(css);
        let fill = Fill { paint: ink.into(), opacity: unit(alpha * own), rule: paint::FillRule::NonZero };
        self.text(run, Some(fill), None);
    }

    fn stroke_text(&mut self, run: &TextRun, css: &str, width: f64, alpha: f64) {
        if self.captured(|p| p.stroke_text(run, css, width, alpha)) {
            return;
        }
        let (ink, own) = color(css);
        self.text(run, None, Some(Self::stroke_of(&StrokeStyle::plain(width), ink.into(), alpha * own)));
    }

    fn image(&mut self, key: &str, r: RoundedRect, alpha: f64) -> bool {
        let mut drawn = true;
        if self.captured(|p| drawn = p.image(key, r, alpha)) {
            return drawn;
        }
        let Some(Picture { image, orientation }) = self.assets.picture(key) else {
            self.assets.skip("pictures that can't be read");
            return false;
        };
        let (w, h) = image.size();
        let (mut w, mut h) = (f64::from(w), f64::from(h));
        let Some(stored) = Size::from_wh(w as f32, h as f32) else { return false };
        let turn = Affine::scale(1.0 / w, 1.0 / h);
        if orientation >= 5 {
            std::mem::swap(&mut w, &mut h);
        }
        // Covers the box, with the overflow cut off evenly.
        let k = (r.w / w).max(r.h / h);
        let (w, h) = (w * k, h * k);
        let cover = Affine { a: w, d: h, e: r.x + (r.w - w) / 2.0, f: r.y + (r.h - h) / 2.0, ..Affine::IDENTITY };
        let m = self.m.then_inner(cover).then_inner(Affine::from_array(upright(orientation))).then_inner(turn);
        self.push_clip(r);
        self.surface.push_opacity(unit(alpha));
        self.surface.push_transform(&transform(m));
        self.surface.draw_image(image, stored);
        self.surface.pop();
        self.surface.pop();
        self.pop();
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
        _ => BlendMode::Normal,
    }
}
