//! Reading PDF files into document nodes, and Illustrator files, which hold a
//! PDF of the artwork unless they were saved without one.
//!
//! A PDF is a list of drawing instructions. Rectangles, ellipses, lines of
//! text and backgrounds are recognized again, clips become frames where a
//! frame can do the same, and what remains is a path. What the model can't
//! hold is left out or approximated, and listed in [`PdfImport::skipped`].

mod fonts;
mod paint;
mod pictures;
mod text;

use std::collections::BTreeSet;

use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use hayro_interpret::font::{Glyph, GlyphRun, PositionedGlyph};
use hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro_interpret::hayro_syntax::object::dict::keys::{ACTUAL_TEXT, NAME, OC};
use hayro_interpret::hayro_syntax::object::{self, Dict};
use hayro_interpret::hayro_syntax::{LoadPdfError, Pdf};
use hayro_interpret::kurbo::{self, BezPath};
use hayro_interpret::pattern::Pattern;
use hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, Paint as Ink, SoftMask, StrokeProps, TransformExt,
};
use ligma_render::artwork::*;
use ligma_render::clip::signed_area;
use ligma_render::geometry::{corner_anchor, ink_bounds, node_region};
use ligma_render::model::*;
use ligma_render::painter::*;
use ligma_render::tree::recompute_group_bounds;

use fonts::Fonts;
use paint::{affine, blend_mode, hex, repaint, Fade, Gradient};
use pictures::{Pictures, Pixels};
use text::{Cluster, Line};

/// How many pages stand side by side, before the next ones go below.
const PAGES_ACROSS: usize = 10;
/// Layers in one import, after which the rest is left out.
const MAX_NODES: usize = 100_000;
/// The space between pages on the canvas.
const PAGE_GAP: f64 = 80.0;
/// Cutting shapes takes time that grows with both outlines' points.
const MAX_CUT: usize = 250_000;

pub struct PdfImport {
    /// A frame for each page, in rows from the origin. Every id is 0,
    /// and unnamed layers have an empty name.
    pub pages: Vec<Node>,
    /// Bitmaps the pages use, to store under their hash.
    pub images: Vec<EmbeddedImage>,
    /// What was left out or approximated, and how often.
    pub skipped: Vec<Skipped>,
    /// The font families the text asks for that aren't among those given.
    pub missing_fonts: Vec<String>,
}

/// Whether a file's first bytes are those of a PDF.
pub fn is_pdf(bytes: &[u8]) -> bool {
    bytes.get(..1024).unwrap_or(bytes).windows(5).any(|w| w == b"%PDF-")
}

/// Reads a whole PDF or Illustrator file. `families` are the fonts the app
/// has. Fails with a message for the user when there is nothing to import.
pub fn import_pdf(bytes: Vec<u8>, families: &[String]) -> Result<PdfImport, String> {
    let file = PdfFile::open(bytes)?;
    let pages: Vec<usize> = (0..file.sizes().len()).collect();
    file.import(&pages, families)
}

/// A PDF or Illustrator file to choose pages from.
pub struct PdfFile {
    pdf: Pdf,
}

/// A small picture of a page, as red, green, blue and alpha bytes.
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl PdfFile {
    /// Fails with a message for the user when it isn't a file with pages.
    pub fn open(bytes: Vec<u8>) -> Result<PdfFile, String> {
        let pdf = read(bytes)?;
        if pdf.pages().is_empty() {
            return Err("This PDF has no pages.".to_string());
        }
        Ok(PdfFile { pdf })
    }

    /// The width and height of every page.
    pub fn sizes(&self) -> Vec<(f32, f32)> {
        self.pdf.pages().iter().map(|p| p.render_dimensions()).collect()
    }

    /// Draws a page, counted from 0, as the file means it to look, to fit in a
    /// square of `side` pixels.
    pub fn thumbnail(&self, page: usize, side: u16) -> Option<Thumbnail> {
        let page = self.pdf.pages().get(page)?;
        let (w, h) = page.render_dimensions();
        let k = f32::from(side) / w.max(h).max(1.0);
        // Even a very narrow page is a pixel wide.
        let fit = |size: f32| (size * k).max(1.0) / size.max(1e-3);
        let fit = PixmapSettings { x_scale: fit(w), y_scale: fit(h), bg_color: WHITE };
        let cache = RenderCache::new();
        let map = render(page, &cache, &InterpreterSettings::default(), &RenderSettings::default(), &fit);
        let (width, height) = (u32::from(map.width()), u32::from(map.height()));
        // On white, nothing is see-through.
        Some(Thumbnail { width, height, rgba: map.data_as_u8_slice().to_vec() })
    }

    /// Turns pages, counted from 0, into layers.
    pub fn import(&self, chosen: &[usize], families: &[String]) -> Result<PdfImport, String> {
        import(&self.pdf, chosen, families)
    }
}

fn read(bytes: Vec<u8>) -> Result<Pdf, String> {
    if !is_pdf(&bytes) {
        return Err(if bytes.starts_with(b"%!PS") {
            "It's a PostScript file. Save it as PDF first.".to_string()
        } else {
            "This file isn't a PDF.".to_string()
        });
    }
    Pdf::new(bytes).map_err(|e| match e {
        LoadPdfError::Decryption(_) => "It's protected with a password.".to_string(),
        LoadPdfError::Invalid => "This PDF is damaged.".to_string(),
    })
}

fn import(pdf: &Pdf, chosen: &[usize], families: &[String]) -> Result<PdfImport, String> {
    let mut importer = Importer {
        fonts: Fonts::new(pdf, families),
        pictures: Pictures::default(),
        skipped: Vec::new(),
        missing: BTreeSet::new(),
        budget: MAX_NODES,
        page: Bounds { x: 0.0, y: 0.0, w: 0.0, h: 0.0 },
        open: Vec::new(),
        hidden: false,
        marks: Vec::new(),
    };
    let mut pages = Vec::new();
    let (mut x, mut y, mut row) = (0.0, 0.0, 0.0f64);
    for _ in MAX_PAGES..chosen.len() {
        importer.skip("pages after the first 200");
    }
    let chosen = chosen.iter().take(MAX_PAGES).filter_map(|&i| Some((i, pdf.pages().get(i)?)));
    for (i, page) in chosen {
        let mut frame = importer.page(page);
        if pdf.pages().len() > 1 {
            frame.name = format!("Page {}", i + 1);
        }
        if !pages.is_empty() && pages.len() % PAGES_ACROSS == 0 {
            (x, y, row) = (0.0, y + row + PAGE_GAP, 0.0);
        }
        ligma_render::tree::shift_subtree(&mut frame, x, y);
        x += frame.w + PAGE_GAP;
        row = row.max(frame.h);
        pages.push(frame);
    }
    if let [page] = pages.as_slice() {
        if saved_without_pdf(page) {
            return Err("It was saved in Illustrator without PDF content. \
                Save it again with “Create PDF Compatible File” switched on."
                .to_string());
        }
    }
    if pages.is_empty() {
        return Err("It doesn't have these pages.".to_string());
    }
    Ok(PdfImport {
        pages,
        images: importer.pictures.images,
        skipped: importer.skipped,
        missing_fonts: importer.missing.into_iter().collect(),
    })
}

/// Illustrator puts a notice in the place of artwork it didn't write as PDF.
fn saved_without_pdf(page: &Node) -> bool {
    fn text(n: &Node, out: &mut String) {
        out.extend(n.text.chars().filter(|c| c.is_alphanumeric()));
        n.children.iter().for_each(|c| text(c, out));
    }
    let mut all = String::new();
    text(page, &mut all);
    all.contains("savedwithoutPDFContent")
}

/// Something drawn, before it is certain that nothing will be added to it.
struct Layer {
    node: Node,
    /// The glyphs of a text layer. `node` only has its properties then.
    line: Option<Line>,
    /// What it covers, as `(x0, y0, x1, y1)`.
    ink: (f64, f64, f64, f64),
}

enum Kind<'a> {
    /// Cuts off what is outside a shape. No shape cuts off everything.
    Clip(Option<Node>),
    /// Acts on its contents as a whole.
    Group { opacity: f64, blend: &'static str, mask: Option<SoftMask<'a>> },
    /// A named layer of the original document. It may end before the clips
    /// inside it do.
    Named { name: String, ended: bool },
}

struct Open<'a> {
    kind: Kind<'a>,
    layers: Vec<Layer>,
}

struct Importer<'a> {
    fonts: Fonts,
    pictures: Pictures,
    skipped: Vec<Skipped>,
    missing: BTreeSet<String>,
    budget: usize,
    page: Bounds,
    /// What is being drawn into, innermost last. The page is at the bottom.
    open: Vec<Open<'a>>,
    /// Whether the page has text that isn't drawn.
    hidden: bool,
    /// The marked content around the current point: what it says.
    marks: Vec<Mark>,
}

/// What a stretch of marked content tells about what is in it.
enum Mark {
    Nothing,
    /// It is a layer of the original document.
    Layer,
    /// It reads as this text, which the first glyph takes.
    Text(String),
}

impl<'a> Importer<'a> {
    fn skip(&mut self, what: &'static str) {
        skip(&mut self.skipped, what);
    }

    fn page(&mut self, page: &'a hayro_interpret::hayro_syntax::page::Page<'a>) -> Node {
        let (w, h) = page.render_dimensions();
        self.page = Bounds { x: 0.0, y: 0.0, w: f64::from(w).max(1.0), h: f64::from(h).max(1.0) };
        let rect = kurbo::Rect::new(0.0, 0.0, self.page.w, self.page.h);
        let cache = InterpreterCache::new();
        let transform = page.initial_transform(true).to_kurbo();
        let mut context = Context::new(transform, rect, &cache, page.xref(), InterpreterSettings::default());
        self.open = vec![Open { kind: Kind::Clip(None), layers: Vec::new() }];
        self.marks.clear();
        self.hidden = false;
        interpret_page(page, &mut context, self);
        while self.open.len() > 1 {
            self.close();
        }
        let layers = self.open.pop().map(|o| o.layers).unwrap_or_default();

        let mut frame = Node::new(0, String::new(), NodeKind::Frame);
        (frame.w, frame.h) = (self.page.w, self.page.h);
        frame.fills.push(Paint::solid("#ffffff", 1.0));
        frame.children = self.settle_all(layers);
        // A backdrop drawn over the whole page is the page's own color.
        while let Some(first) = frame.children.first() {
            let solid = |n: &Node| matches!(n.fills.as_slice(), [p] if p.stops.is_empty() && p.opacity == 1.0);
            let backdrop = first.kind == NodeKind::Rect
                && is_bare(first)
                && solid(first)
                && first.strokes.is_empty()
                && first.corner_radius == 0.0
                && covers(first, &self.page_box());
            if !backdrop {
                break;
            }
            frame.fills = frame.children.remove(0).fills;
        }
        for _ in 0..flatten_below(&mut frame, MAX_NESTING) {
            self.skip("groups nested too deeply");
        }
        frame
    }

    fn page_box(&self) -> Node {
        let mut n = Node::new(0, String::new(), NodeKind::Rect);
        (n.x, n.y, n.w, n.h) = (self.page.x, self.page.y, self.page.w, self.page.h);
        n
    }

    // ----- layers -----

    fn add(&mut self, node: Node) {
        if let Some(ink) = ink_bounds(&node).filter(|_| is_sane(&node)) {
            self.push(Layer { node, line: None, ink });
        }
    }

    /// Puts a layer on top, or into the one below when they are one thing.
    fn push(&mut self, mut layer: Layer) {
        let Some(open) = self.open.last_mut() else { return };
        if let Some(last) = open.layers.last_mut() {
            let bare = is_bare(&last.node) && is_bare(&layer.node);
            match (last.line.as_mut(), layer.line.take()) {
                (Some(line), Some(next)) if bare => match line.join(next) {
                    Ok(()) => {
                        last.ink = line.ink();
                        return;
                    }
                    Err(next) => layer.line = Some(next),
                },
                (None, None) => {
                    let paintless = |n: &Node| n.kind == NodeKind::Frame && n.fills.is_empty() && n.strokes.is_empty();
                    let one_clip = bare && paintless(&last.node) && paintless(&layer.node);
                    if one_clip && same_box(&last.node, &layer.node) {
                        last.node.children.append(&mut layer.node.children);
                        return;
                    }
                    if absorb(&mut last.node, &mut layer.node) {
                        last.ink = union(last.ink, layer.ink);
                        return;
                    }
                }
                (_, line) => layer.line = line,
            }
        }
        if self.budget == 0 {
            return self.skip("layers beyond the size limit");
        }
        self.budget -= 1;
        open.layers.push(layer);
    }

    fn settle(&mut self, layer: Layer) -> Vec<Node> {
        let Layer { node, line: Some(line), .. } = layer else { return vec![layer.node] };
        let mut parts = Vec::new();
        for part in line.columns() {
            let mut n = part.into_node(&mut |what| skip(&mut self.skipped, what));
            n.name = node.name.clone();
            n.opacity = node.opacity;
            n.blend_mode = node.blend_mode.clone();
            parts.push(n);
        }
        parts
    }

    fn settle_all(&mut self, layers: Vec<Layer>) -> Vec<Node> {
        text::paragraphs(layers.into_iter().flat_map(|l| self.settle(l)).filter(is_sane).collect())
    }

    /// Ends the innermost container and hands its layers to the one around.
    fn close(&mut self) {
        let Some(Open { kind, layers }) = self.open.pop() else { return };
        let layers = match kind {
            Kind::Clip(_) if layers.is_empty() => layers,
            Kind::Clip(shape) => self.clip(shape, layers),
            Kind::Group { opacity, blend, mask } => self.group(opacity, blend, mask, layers),
            Kind::Named { name, .. } => {
                let mut nodes = self.settle_all(layers);
                match nodes.as_mut_slice() {
                    [] => vec![],
                    [only] if only.name.is_empty() => {
                        only.name = name;
                        nodes.into_iter().filter_map(as_layer).collect()
                    }
                    _ => group_of(nodes, name).into_iter().collect(),
                }
            }
        };
        for l in layers {
            self.push(l);
        }
        // A layer that ended inside a clip is only complete now.
        if matches!(self.open.last(), Some(Open { kind: Kind::Named { ended: true, .. }, .. })) {
            self.close();
        }
    }

    fn group(&mut self, opacity: f64, blend: &'static str, mask: Option<SoftMask<'a>>, mut layers: Vec<Layer>) -> Vec<Layer> {
        let Some(ink) = layers.iter().map(|l| l.ink).reduce(union) else { return layers };
        let fade = mask.map(|m| Fade::new(&m, ink));
        if opacity == 1.0 && blend == "normal" && fade.is_none() {
            return layers;
        }
        // Properties move onto a layer that is alone.
        let single = matches!(layers.as_slice(), [l] if blend == "normal" || l.node.blend_mode == "normal");
        if !single {
            let nodes = self.settle_all(layers);
            layers = group_of(nodes, String::new()).into_iter().collect();
        }
        for l in &mut layers {
            l.node.opacity *= opacity;
            if blend != "normal" {
                l.node.blend_mode = blend.to_string();
            }
            self.fade(&mut l.node, l.line.is_some(), fade.as_ref());
        }
        layers
    }

    fn fade(&mut self, n: &mut Node, is_text: bool, fade: Option<&Option<Fade>>) {
        let done = match fade {
            None => true,
            Some(None) => false,
            Some(Some(f @ Fade::Flat(_))) => f.apply(n),
            Some(Some(f)) => !is_text && f.apply(n),
        };
        if !done {
            self.skip("transparency masks");
        }
    }

    // ----- clipping -----

    fn clip(&mut self, shape: Option<Node>, layers: Vec<Layer>) -> Vec<Layer> {
        let Some(shape) = shape else { return vec![] };
        let (x0, y0, x1, y1) = shape.world_aabb();
        let clip = (x0, y0, x1, y1);
        // What is completely outside doesn't show.
        let mut layers: Vec<Layer> = layers.into_iter().filter(|l| overlap(l.ink, clip)).collect();
        if layers.iter().all(|l| contains(&shape, l.ink)) {
            return layers;
        }
        // A color or gradient behind a clip is really the clip's own fill.
        let mut whole = true;
        for l in &mut layers {
            if l.line.is_none() && covers(&l.node, &shape) {
                let mut n = shape.clone();
                repaint(&l.node, &mut n);
                (n.opacity, n.blend_mode) = (l.node.opacity, l.node.blend_mode.clone());
                n.name = std::mem::take(&mut l.node.name);
                *l = Layer { node: n, line: None, ink: clip };
            } else {
                whole &= contains(&shape, l.ink);
            }
        }
        if whole {
            return layers;
        }
        if let Some(mut frame) = clip_frame(shape.clone()) {
            // The page cuts off the same parts already.
            if covers(&frame, &self.page_box()) {
                return layers;
            }
            let ink = intersection(layers.iter().map(|l| l.ink).reduce(union).unwrap_or(clip), clip);
            if let [Layer { node, line: None, .. }] = layers.as_slice() {
                // A clip inside the same clip.
                if node.kind == NodeKind::Frame && same_box(node, &frame) {
                    return layers;
                }
            }
            frame = into_frame(frame, self.settle_all(layers));
            return vec![Layer { node: frame, line: None, ink }];
        }
        let mut whole = true;
        for l in &mut layers {
            if contains(&shape, l.ink) {
                continue;
            }
            match cut(l, &shape) {
                Some(Some(ink)) => l.ink = ink,
                Some(None) => l.node.visible = false,
                None => whole = false,
            }
        }
        layers.retain(|l| l.node.visible);
        if whole {
            return layers;
        }
        self.skip("clipping shapes other than rectangles and circles");
        let mut frame = Node::new(0, String::new(), NodeKind::Frame);
        (frame.x, frame.y, frame.w, frame.h) = (x0, y0, x1 - x0, y1 - y0);
        frame.children = self.settle_all(layers);
        vec![Layer { node: frame, line: None, ink: clip }]
    }

    // ----- shapes -----

    fn paint(&mut self, ink: &Ink<'a>, n: &Node) -> Option<Paint> {
        let p = match ink {
            Ink::Color(c) => {
                let (color, opacity) = hex(c.to_rgba());
                return (opacity > 0.0).then(|| Paint::solid(&color, opacity));
            }
            Ink::Pattern(p) => p,
        };
        let shading = match &**p {
            Pattern::Shading(s) => s,
            Pattern::Tiling(_) => {
                self.skip("pattern fills");
                return None;
            }
        };
        if let Some(g) = Gradient::new(shading, &mut |what| skip(&mut self.skipped, what)) {
            return g.on(n);
        }
        // Anything else becomes its average color.
        self.skip("mesh gradients, now one color");
        let (x0, y0, x1, y1) = n.world_aabb();
        let area = kurbo::Rect::new(x0, y0, x1.max(x0 + 1.0), y1.max(y0 + 1.0));
        let (mut sum, mut weight) = ([0f32; 3], 0f32);
        let mut count = 0;
        shading.encode().sample_texture(area, 24.0 / area.width().max(area.height()) as f32, |[r, g, b, a]| {
            for (s, v) in sum.iter_mut().zip([r, g, b]) {
                *s += v * a;
            }
            weight += a;
            count += 1;
        });
        if weight <= 0.0 {
            return None;
        }
        let [r, g, b] = sum.map(|v| (v / weight * 255.0).round().clamp(0.0, 255.0) as u8);
        Some(Paint::solid(&format!("#{r:02x}{g:02x}{b:02x}"), paint::opacity(f64::from(weight / count as f32))))
    }

    /// A shading that only a bitmap can show, for a plain box.
    fn shaded_box(&mut self, ink: &Ink<'a>, n: &Node) -> Option<Node> {
        let Ink::Pattern(p) = ink else { return None };
        let Pattern::Shading(s) = &**p else { return None };
        let boxed = n.kind == NodeKind::Rect && n.rotation == 0.0 && n.corner_radius == 0.0;
        if !boxed || Gradient::new(s, &mut |_| {}).is_some() {
            return None;
        }
        let clipped = intersection((n.x, n.y, n.x + n.w, n.y + n.h), (0.0, 0.0, self.page.w, self.page.h));
        let area = kurbo::Rect::new(clipped.0, clipped.1, clipped.2, clipped.3);
        if area.width() <= 0.0 || area.height() <= 0.0 {
            return None;
        }
        let t = s.encode().render_texture(area, (1024.0 / area.width().max(area.height())) as f32);
        let png = Pixels { width: t.width as usize, height: t.height as usize, rgba: t.data }.encode()?;
        let (image, _) = EmbeddedImage::new(png)?;
        let mut out = Node::new(0, String::new(), NodeKind::Image);
        (out.x, out.y, out.w, out.h) = (area.x0, area.y0, area.width(), area.height());
        out.image = image.hash.clone();
        self.pictures.push(image);
        Some(out)
    }

    fn stroke(&mut self, n: &mut Node, ink: &Ink<'a>, s: &StrokeProps, m: kurbo::Affine) {
        let Some(paint) = self.paint(ink, n) else { return };
        let m = affine(m);
        let scale = m.mean_scale();
        let (sx, sy) = (m.a.hypot(m.b), m.c.hypot(m.d));
        if (sx - sy).abs() > 0.02 * sx.max(sy) {
            self.skip("strokes of uneven width");
        }
        n.strokes.push(paint);
        // Zero asks for the thinnest line there is.
        n.stroke_weight = round(if s.line_width > 0.0 { f64::from(s.line_width) * scale } else { 0.5 });
        n.stroke_cap = match s.line_cap {
            kurbo::Cap::Butt => StrokeCap::Butt,
            kurbo::Cap::Round => StrokeCap::Round,
            kurbo::Cap::Square => StrokeCap::Square,
        };
        n.stroke_join = match s.line_join {
            kurbo::Join::Miter => StrokeJoin::Miter,
            kurbo::Join::Round => StrokeJoin::Round,
            kurbo::Join::Bevel => StrokeJoin::Bevel,
        };
        n.miter_limit = f64::from(s.miter_limit);
        n.dashes = s.dash_array.iter().map(|d| round(f64::from(*d) * scale)).collect();
        if n.dashes.iter().all(|d| *d <= 0.0) {
            n.dashes.clear();
        }
        n.dash_offset = if n.dashes.is_empty() { 0.0 } else { round(f64::from(s.dash_offset) * scale) };
    }

    fn draw(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        let (fill, stroke) = match mode {
            DrawMode::Fill(rule) => (Some(*rule), None),
            DrawMode::Stroke(s) => (None, Some(s)),
            DrawMode::FillAndStroke(rule, s) => (Some(*rule), Some(s)),
            DrawMode::Invisible => return,
        };
        let rule = fill.unwrap_or(hayro_interpret::FillRule::EvenOdd);
        let Some(mut n) = outline(&(props.transform * path), rule, stroke.is_none()) else { return };
        if fill.is_some() {
            match self.shaded_box(&props.paint, &n) {
                Some(picture) => n = picture,
                None => n.fills.extend(self.paint(&props.paint, &n)),
            }
        }
        if let Some(s) = stroke {
            self.stroke(&mut n, &props.paint, s, props.transform);
        }
        if n.fills.is_empty() && n.strokes.is_empty() && n.kind != NodeKind::Image {
            return;
        }
        self.composite(&mut n, false, props.blend_mode, props.soft_mask);
        self.add(n);
    }

    fn composite(&mut self, n: &mut Node, is_text: bool, blend: BlendMode, mask: Option<SoftMask<'a>>) {
        if blend != BlendMode::Normal {
            n.blend_mode = blend_mode(blend).to_string();
        }
        if let Some(mask) = mask {
            let area = ink_bounds(n).unwrap_or(n.world_aabb());
            let fade = Fade::new(&mask, area);
            self.fade(n, is_text, Some(&fade));
        }
    }

    // ----- text -----

    fn glyphs(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        if matches!(mode, DrawMode::Invisible) {
            // Scans have a layer of it, to search in.
            if !self.hidden {
                self.skip("pages with invisible text");
            }
            self.hidden = true;
            return;
        }
        let plain = run.writing_mode() == WritingMode::Horizontal;
        let mut line: Option<Line> = None;
        let mut shapes = BezPath::new();
        for g in run.glyphs() {
            let m = props.transform * g.transform();
            match &**g {
                Glyph::Outline(o) => match self.cluster(g, m, &props.paint).filter(|_| plain) {
                    Some((mut next, stands)) => {
                        next.stroked = matches!(mode, DrawMode::Stroke(_));
                        if stands {
                            let rest = match line.as_mut() {
                                Some(l) => l.join(next).err(),
                                None => Some(next),
                            };
                            if let Some(rest) = rest {
                                self.text_line(line.replace(rest), &props, mode);
                            }
                        }
                    }
                    None => shapes.extend(m * o.outline()),
                },
                Glyph::Type3(t) => {
                    self.text_line(line.take(), &props, mode);
                    self.skip("letters drawn as pictures or shapes");
                    t.interpret(self, props.transform, g.transform(), &props.paint);
                }
            }
        }
        self.text_line(line, &props, mode);
        if shapes.segments().next().is_some() {
            self.skip("text without readable characters, now shapes");
            let props = DrawProps { transform: kurbo::Affine::IDENTITY, ..props };
            self.draw(&shapes, props, mode);
        }
    }

    /// One glyph as a line of its own, or `None` when the file doesn't say
    /// which character it is. The flag is false when there is nothing to add.
    fn cluster(&mut self, g: &PositionedGlyph<'a>, m: kurbo::Affine, ink: &Ink<'a>) -> Option<(Line, bool)> {
        let Glyph::Outline(o) = &**g else { return None };
        let mark = self.marks.iter_mut().rev().find_map(|m| match m {
            Mark::Text(t) => Some(std::mem::take(t)),
            _ => None,
        });
        let marked = mark.is_some();
        let text = match mark {
            Some(text) => text,
            None => match o.as_unicode()? {
                BfString::Char(c) => match text::ligature(c) {
                    Some(letters) => letters.to_string(),
                    None => c.to_string(),
                },
                BfString::String(s) => s,
            },
        };
        let readable = |c: char| !matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{fffd}') && !c.is_control();
        if !text.chars().all(|c| readable(c) || c.is_whitespace()) {
            // Symbol fonts put their pictures at private characters.
            return None;
        }
        let m = affine(m);
        let em = (m.c.hypot(m.d) * 1000.0, m.a.hypot(m.b) * 1000.0);
        if !(em.0 > 0.0 && em.1 > 0.0 && em.0.is_finite()) {
            return None;
        }
        // Mirrored, slanted or strongly stretched letters only work as shapes.
        let upright = m.a * m.d - m.b * m.c < 0.0;
        let slant = (m.a * m.c + m.b * m.d).abs() / (m.a.hypot(m.b) * m.c.hypot(m.d));
        if !upright || slant > 0.4 || !(0.7..1.45).contains(&(em.1 / em.0)) {
            return None;
        }
        let mut face = self.fonts.face(o);
        face.italic |= slant > 0.1;
        if !face.known && !face.family.is_empty() {
            self.missing.insert(face.family.clone());
        }
        let (color, opacity) = match ink {
            Ink::Color(c) => hex(c.to_rgba()),
            Ink::Pattern(_) => {
                self.skip("gradients on text");
                let mut spot = Node::new(0, String::new(), NodeKind::Rect);
                (spot.x, spot.y, spot.w, spot.h) = (m.e, m.f - em.0, em.0, em.0);
                let p = self.paint(ink, &spot)?;
                let color = p.stops.get(p.stops.len() / 2).map_or(p.color, |s| s.color.clone());
                (color, p.opacity)
            }
        };
        let size = round(em.0);
        let width = f64::from(o.advance_width().unwrap_or(500.0)).max(0.0) / 1000.0 * em.1;
        let cluster = Cluster {
            style: text::style(&face, size, &color),
            size,
            known: face.known,
            start: 0.0,
            end: width,
            text,
        };
        let stands = (marked || !cluster.text.is_empty()) && opacity > 0.0;
        let len = m.a.hypot(m.b);
        let dir = (m.a / len, m.b / len);
        Some((Line { x: m.e, y: m.f, dir, opacity, stroked: false, clusters: vec![cluster] }, stands))
    }

    fn text_line(&mut self, line: Option<Line>, props: &DrawProps<'a>, mode: &DrawMode) {
        let Some(line) = line.filter(|l| !l.is_blank()) else { return };
        let mut n = Node::new(0, String::new(), NodeKind::Text);
        if let DrawMode::Stroke(s) = mode {
            n.stroke_weight = round(f64::from(s.line_width) * affine(props.transform).mean_scale());
        }
        self.composite(&mut n, true, props.blend_mode, props.soft_mask.clone());
        let ink = line.ink();
        if [ink.0, ink.1, ink.2, ink.3].iter().all(|v| v.is_finite()) {
            self.push(Layer { node: n, line: Some(line), ink });
        }
    }
}

impl<'a> Device<'a> for Importer<'a> {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        self.draw(path, props, mode);
    }

    fn push_clip_path(&mut self, clip: &ClipPath) {
        let shape = outline(&clip.path, clip.fill, true).filter(is_sane);
        self.open.push(Open { kind: Kind::Clip(shape), layers: Vec::new() });
    }

    fn pop_clip(&mut self) {
        // A layer that began inside the clip can't go on outside it.
        while let Some(o) = self.open.last().filter(|_| self.open.len() > 1) {
            let clip = matches!(o.kind, Kind::Clip(_));
            self.close();
            if clip {
                break;
            }
        }
    }

    fn push_transparency_group(&mut self, opacity: f32, mask: Option<SoftMask<'a>>, blend: BlendMode, _: bool, knockout: bool) {
        if knockout {
            self.skip("knockout groups, where shapes erase what is behind them");
        }
        let kind = Kind::Group { opacity: paint::opacity(opacity.into()), blend: blend_mode(blend), mask };
        self.open.push(Open { kind, layers: Vec::new() });
    }

    fn pop_transparency_group(&mut self) {
        while let Some(o) = self.open.last().filter(|_| self.open.len() > 1) {
            let group = matches!(o.kind, Kind::Group { .. });
            self.close();
            if group {
                break;
            }
        }
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        self.glyphs(run, props, mode);
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let skipped = &mut self.skipped;
        let Some(p) = self.pictures.add(&image, props.transform, &mut |what| skip(skipped, what)) else { return };
        let m = p.to_world;
        let mut n = Node::new(0, String::new(), NodeKind::Image);
        (n.w, n.h) = (m.a.hypot(m.b), m.c.hypot(m.d));
        let (cx, cy) = m.apply(0.5, 0.5);
        (n.x, n.y) = (cx - n.w / 2.0, cy - n.h / 2.0);
        n.rotation = snap_angle(m.b.atan2(m.a).to_degrees());
        n.image = p.hash;
        self.composite(&mut n, false, props.blend_mode, props.soft_mask);
        self.add(n);
    }

    fn begin_marked_content(&mut self, tag: &[u8], properties: Option<&Dict<'_>>) {
        let string = |key| properties?.get::<object::String>(key).map(|s| pdf_text(s.as_bytes()));
        if let Some(name) = string(NAME).map(|s| s.trim().to_string()).filter(|s| tag == OC && !s.is_empty()) {
            self.marks.push(Mark::Layer);
            self.open.push(Open { kind: Kind::Named { name, ended: false }, layers: Vec::new() });
        } else {
            self.marks.push(string(ACTUAL_TEXT).map_or(Mark::Nothing, Mark::Text));
        }
    }

    fn end_marked_content(&mut self) {
        if !matches!(self.marks.pop(), Some(Mark::Layer)) {
            return;
        }
        if matches!(self.open.last(), Some(Open { kind: Kind::Named { .. }, .. })) {
            return self.close();
        }
        let named = self.open.iter_mut().rev().find_map(|o| match &mut o.kind {
            Kind::Named { ended, .. } if !*ended => Some(ended),
            _ => None,
        });
        if let Some(ended) = named {
            *ended = true;
        }
    }
}

// ----- geometry -----

type Box4 = (f64, f64, f64, f64);

fn union(a: Box4, b: Box4) -> Box4 {
    (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
}

fn intersection(a: Box4, b: Box4) -> Box4 {
    (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3))
}

fn overlap(a: Box4, b: Box4) -> bool {
    a.0 <= b.2 && b.0 <= a.2 && a.1 <= b.3 && b.1 <= a.3
}

/// Keeps noise from unit conversions out of the numbers people see.
fn round(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Whether a shape without dents has a box completely inside it, give or
/// take a sliver.
fn contains(shape: &Node, (x0, y0, x1, y1): Box4) -> bool {
    let round_x = match shape.kind {
        NodeKind::Rect => shape.corner_radius,
        NodeKind::Ellipse => shape.w.min(shape.h) / 2.0,
        _ => return false,
    };
    let slack = (0.005 * shape.w.max(shape.h)).clamp(0.05, 1.0);
    let (cx, cy) = shape.center();
    [(x0 + slack, y0 + slack), (x1 - slack, y0 + slack), (x1 - slack, y1 - slack), (x0 + slack, y1 - slack)]
        .into_iter()
        // Boxes thinner than the slack turn inside out.
        .map(|(x, y)| (x.clamp(x0.min(x1), x1.max(x0)), y.clamp(y0.min(y1), y1.max(y0))))
        .all(|(x, y)| {
            let (x, y) = rotate_point(x, y, cx, cy, -shape.rotation);
            let (dx, dy) = ((x - cx).abs(), (y - cy).abs());
            let (hw, hh) = (shape.w / 2.0, shape.h / 2.0);
            if shape.kind == NodeKind::Ellipse {
                return (dx / hw).powi(2) + (dy / hh).powi(2) <= 1.0;
            }
            let (ix, iy) = (dx - (hw - round_x), dy - (hh - round_x));
            dx <= hw + 1e-6 && dy <= hh + 1e-6 && (ix <= 0.0 || iy <= 0.0 || ix.hypot(iy) <= round_x)
        })
}

/// Whether a filled box paints everywhere inside a shape.
fn covers(n: &Node, shape: &Node) -> bool {
    matches!(n.kind, NodeKind::Rect | NodeKind::Frame)
        && n.children.is_empty()
        && n.strokes.is_empty()
        && {
            let mut n = n.clone();
            n.kind = NodeKind::Rect;
            contains(&n, shape.world_aabb())
        }
}

/// Cuts a filled shape down to the part inside a clip, both staying editable.
/// Returns what it covers then, if anything, or `None` when only a mask
/// could do it.
fn cut(l: &mut Layer, clip: &Node) -> Option<Option<Box4>> {
    let n = &l.node;
    let shape = matches!(n.kind, NodeKind::Rect | NodeKind::Ellipse | NodeKind::Path) && n.strokes.is_empty();
    let points = |n: &Node| match n.kind {
        NodeKind::Path => n.contours().map(|(c, _)| c.len()).sum::<usize>() * 12,
        _ => 48,
    };
    if !shape || l.line.is_some() || points(n) * points(clip) > MAX_CUT {
        return None;
    }
    let mut both = Node::new(0, n.name.clone(), NodeKind::Bool);
    both.bool_op = "intersect".to_string();
    let mut clip = clip.clone();
    clip.fills = vec![Paint::solid("#d4d4d8", 1.0)];
    both.children = vec![n.clone(), clip];
    (both.children[0].opacity, both.children[0].blend_mode) = (1.0, default_blend_mode());
    recompute_group_bounds(std::slice::from_mut(&mut both));
    if both.w <= 0.0 || both.h <= 0.0 {
        return Some(None);
    }
    // Often one is inside the other, or both are the same.
    let area = |n: &Node| -> f64 { node_region(n).iter().map(|r| signed_area(r)).sum::<f64>().abs() };
    let left = area(&both);
    let same = |n: &Node| n.kind != NodeKind::Path || n.inner.is_empty();
    if same(n) && area(n) - left <= 2e-3 * left {
        return Some(Some(l.ink));
    }
    if same(&both.children[1]) && area(&both.children[1]) - left <= 2e-3 * left {
        if let Some(clip) = both.children.pop() {
            both = clip;
            both.name = n.name.clone();
        }
    }
    repaint(n, &mut both);
    (both.opacity, both.blend_mode) = (n.opacity, n.blend_mode.clone());
    l.node = both;
    Some(ink_bounds(&l.node))
}

/// A path as an unpainted node. Filling closes every line.
fn outline(path: &BezPath, rule: hayro_interpret::FillRule, close: bool) -> Option<Node> {
    let mut contours: Vec<Contour> = Vec::new();
    let mut start = (0.0, 0.0);
    // Where a curve leaves from, opening a new line after a closed one.
    fn last<'c>(contours: &'c mut Vec<Contour>, start: (f64, f64)) -> Option<&'c mut Contour> {
        if contours.last().is_none_or(|c| c.closed) {
            contours.push(Contour { points: vec![corner_anchor(start.0, start.1)], closed: false });
        }
        contours.last_mut()
    }
    let curve = |c: &mut Contour, a: (f64, f64), b: (f64, f64), p: kurbo::Point| {
        if let Some(from) = c.points.last_mut() {
            (from.hx_out, from.hy_out) = a;
        }
        c.points.push(Anchor { x: p.x, y: p.y, hx_in: b.0, hy_in: b.1, hx_out: p.x, hy_out: p.y });
    };
    for el in path.elements() {
        match *el {
            kurbo::PathEl::MoveTo(p) => {
                start = (p.x, p.y);
                contours.push(Contour { points: vec![corner_anchor(p.x, p.y)], closed: false });
            }
            kurbo::PathEl::LineTo(p) => last(&mut contours, start)?.points.push(corner_anchor(p.x, p.y)),
            kurbo::PathEl::QuadTo(q, p) => {
                let c = last(&mut contours, start)?;
                let from = c.points.last().map_or(start, |a| (a.x, a.y));
                let toward = |a: (f64, f64)| (a.0 + (q.x - a.0) * 2.0 / 3.0, a.1 + (q.y - a.1) * 2.0 / 3.0);
                curve(c, toward(from), toward((p.x, p.y)), p);
            }
            kurbo::PathEl::CurveTo(a, b, p) => {
                curve(last(&mut contours, start)?, (a.x, a.y), (b.x, b.y), p);
            }
            kurbo::PathEl::ClosePath => {
                let Some(c) = contours.last_mut().filter(|c| !c.closed) else { continue };
                c.closed = true;
                // Returning to the start before closing adds a point twice.
                let (first, end) = (c.points.first()?.clone(), c.points.last()?.clone());
                let extent = c.points.iter().map(|p| (p.x - first.x).abs() + (p.y - first.y).abs()).fold(0.0, f64::max);
                if c.points.len() > 2 && (first.x - end.x).abs() + (first.y - end.y).abs() <= 1e-4 * extent {
                    c.points.pop();
                    (c.points[0].hx_in, c.points[0].hy_in) =
                        (first.x + end.hx_in - end.x, first.y + end.hy_in - end.y);
                }
            }
        }
    }
    contours.retain(|c| c.points.len() >= 2);
    if let [c] = contours.as_slice() {
        if let Some(n) = recognize(&c.points).filter(|_| c.closed || close) {
            return Some(n);
        }
    }
    path_node(contours, match rule {
        hayro_interpret::FillRule::NonZero => FillRule::NonZero,
        hayro_interpret::FillRule::EvenOdd => FillRule::EvenOdd,
    })
}

fn as_layer(node: Node) -> Option<Layer> {
    ink_bounds(&node).map(|ink| Layer { node, line: None, ink })
}

fn group_of(nodes: Vec<Node>, name: String) -> Option<Layer> {
    let mut group = Node::new(0, name, NodeKind::Group);
    group.children = nodes;
    recompute_group_bounds(std::slice::from_mut(&mut group));
    as_layer(group)
}

/// Text outside of page content is UTF-16 with a mark, or close to Latin-1.
fn pdf_text(bytes: &[u8]) -> String {
    let text = match bytes {
        [0xfe, 0xff, rest @ ..] => {
            let units = rest.chunks_exact(2).map(|p| u16::from_be_bytes([p[0], p[1]]));
            char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect()
        }
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes.iter().map(|b| char::from(*b)).collect::<String>(),
    };
    text.chars().filter(|c| !c.is_control()).take(120).collect()
}
