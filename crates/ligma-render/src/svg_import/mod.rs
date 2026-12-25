//! Reading SVG files into document nodes.
//!
//! Shapes stay what they are where the model allows it: a rectangle that is
//! only moved, scaled or turned is imported as a rectangle, and anything
//! else becomes a path with the same outline. What the model can't hold is
//! left out or approximated, and listed in [`SvgImport::skipped`].

mod gradient;
mod path;
mod style;
mod text;

use std::collections::HashMap;

use sha2::{Digest, Sha256};

use crate::geometry::*;
use crate::model::*;
use crate::painter::*;
use crate::tree::*;
use gradient::Placement;
use path::{parse_path, Contour};
use style::{Ink, Props, Style};

type XmlNode<'a, 'i> = roxmltree::Node<'a, 'i>;

const XLINK: &str = "http://www.w3.org/1999/xlink";
const INKSCAPE: &str = "http://www.inkscape.org/namespaces/inkscape";
const SVG: &str = "http://www.w3.org/2000/svg";

/// Elements nest and `use` each other this deep before import gives up on
/// a branch; the rest of the engine walks the tree recursively.
const MAX_DEPTH: u32 = 200;
/// `use` elements can expand a small file without bound.
const MAX_NODES: usize = 100_000;
/// Coordinates beyond this are garbage, and could overflow to infinity
/// once edited, which a saved document can't hold.
const MAX_COORD: f64 = 1e9;
/// Layers inside layers in the result: more than any real artwork has, and
/// well within what a document can hold wherever it lands.
const MAX_NESTING: usize = 40;

pub struct SvgImport {
    /// The artwork as one layer, with the top-left of the SVG's page at
    /// the origin, or `None` when it shows nothing. Every id is 0, and
    /// unnamed layers have an empty name.
    pub node: Option<Node>,
    pub width: f64,
    pub height: f64,
    /// Embedded bitmaps, to store under their hash.
    pub images: Vec<EmbeddedImage>,
    /// What was left out or approximated, and how often.
    pub skipped: Vec<Skipped>,
}

pub struct EmbeddedImage {
    /// The first 16 bytes of the SHA-256 of `bytes`, in hex: the name
    /// assets are stored under, and what image nodes refer to.
    pub hash: String,
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Skipped {
    /// A plural noun phrase, such as "pattern fills".
    pub what: &'static str,
    pub count: usize,
}

/// Reads an SVG document. `measure` sizes text boxes. Fails with a message
/// for the user when the file isn't an SVG at all.
pub fn import_svg(svg: &str, measure: &mut dyn TextMeasure) -> Result<SvgImport, String> {
    let mut source = svg.trim_start_matches('\u{feff}').trim_start().to_string();
    // Markup copied out of a web page often lacks its namespace
    // declarations, which HTML doesn't need.
    for _ in 0..8 {
        let prefix = match parse_xml(&source) {
            Err(roxmltree::Error::UnknownNamespace(prefix, _)) => prefix,
            _ => break,
        };
        let Some(at) = source.find("<svg") else { break };
        let uri = if prefix == "xlink" { XLINK } else { "urn:unknown" };
        source.insert_str(at + 4, &format!(r#" xmlns:{prefix}="{uri}""#));
    }
    let doc = parse_xml(&source)
        .map_err(|e| format!("This file isn't valid SVG: {e}."))?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err("This file isn't an SVG.".to_string());
    }

    let css: String = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "style")
        .flat_map(|n| n.children().filter_map(|t| t.text()))
        .collect::<Vec<_>>()
        .join("\n");
    let mut ids = HashMap::new();
    for el in doc.descendants().filter(|n| n.is_element()) {
        if let Some(id) = el.attribute("id") {
            ids.entry(id).or_insert(el);
        }
    }
    let mut importer = Importer {
        ids,
        sheet: simplecss::StyleSheet::parse(&css),
        measure,
        images: Vec::new(),
        skipped: Vec::new(),
        using: Vec::new(),
        budget: MAX_NODES,
    };
    let (node, width, height) = importer.document(root);
    Ok(SvgImport { node, width, height, images: importer.images, skipped: importer.skipped })
}

/// Illustrator declares a document type with entities, so those are read.
fn parse_xml(source: &str) -> Result<roxmltree::Document<'_>, roxmltree::Error> {
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    roxmltree::Document::parse_with_options(source, options)
}

struct Importer<'a, 'i> {
    ids: HashMap<&'a str, XmlNode<'a, 'i>>,
    sheet: simplecss::StyleSheet<'a>,
    measure: &'a mut dyn TextMeasure,
    images: Vec<EmbeddedImage>,
    skipped: Vec<Skipped>,
    /// Targets of the `use` elements being expanded, to stop at cycles.
    using: Vec<roxmltree::NodeId>,
    budget: usize,
}

/// What an element inherits from where it is drawn.
#[derive(Clone)]
struct Context {
    to_world: Affine,
    style: Style,
    viewport: (f64, f64),
    depth: u32,
}

impl Context {
    fn length(&self, el: XmlNode, name: &str, percent_of: f64) -> Option<f64> {
        style::length(el.attribute(name)?, self.style.size, percent_of)
    }

    fn diagonal(&self) -> f64 {
        self.viewport.0.hypot(self.viewport.1) / 2f64.sqrt()
    }
}

/// Basic shapes in their own coordinates.
enum Shape {
    Rect { x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64 },
    Ellipse { cx: f64, cy: f64, rx: f64, ry: f64 },
    Path(Vec<Contour>),
}

impl<'a, 'i> Importer<'a, 'i> {
    fn skip(&mut self, what: &'static str) {
        match self.skipped.iter_mut().find(|s| s.what == what) {
            Some(s) => s.count += 1,
            None => self.skipped.push(Skipped { what, count: 1 }),
        }
    }

    /// The element an `href` points to inside this document.
    fn href(&self, el: XmlNode) -> Option<XmlNode<'a, 'i>> {
        let target = el.attribute("href").or_else(|| el.attribute((XLINK, "href")))?;
        self.ids.get(target.trim().strip_prefix('#')?).copied()
    }

    fn document(&mut self, root: XmlNode<'a, 'i>) -> (Option<Node>, f64, f64) {
        let view = view_box(root);
        let size = |name| {
            let v = root.attribute(name).filter(|v| !v.contains('%'))?;
            style::length(v, 16.0, 0.0).filter(|v| *v > 0.0)
        };
        let (width, height) = match (size("width"), size("height"), view) {
            (Some(w), Some(h), _) => (w, h),
            (Some(w), None, Some(v)) => (w, w * v.h / v.w),
            (None, Some(h), Some(v)) => (h * v.w / v.h, h),
            (None, None, Some(v)) => (v.w, v.h),
            // The size browsers fall back to.
            (w, h, None) => (w.unwrap_or(300.0), h.unwrap_or(150.0)),
        };
        let page = Bounds { x: 0.0, y: 0.0, w: width, h: height };
        let ctx = Context {
            to_world: view.map_or(Affine::IDENTITY, |v| fit_view(root, v, page)),
            style: Style::default(),
            viewport: view.map_or((width, height), |v| (v.w, v.h)),
            depth: 0,
        };
        let props = style::specified(root, &self.sheet);
        let style = self.compute(&ctx, &props);
        let mut nodes = Vec::new();
        self.children(root, &Context { style, ..ctx }, &mut nodes);
        let mut nodes = tidy(nodes);
        let (mut width, mut height) = (width, height);
        if view.is_some() || size("width").is_some() || size("height").is_some() {
            // Artwork spilling over the page is cut off there. The group a
            // fitting file gets instead scales with its contents.
            nodes = clip_to_viewport(nodes, page, Affine::IDENTITY);
        } else if let Some((_, _, x, y)) = nodes.iter().filter_map(ink_bounds).reduce(|a, b| {
            (0.0, 0.0, a.2.max(b.2), a.3.max(b.3))
        }) {
            // Without a page size, the artwork decides.
            (width, height) = (x.max(1.0), y.max(1.0));
        }
        if props.get("background").or_else(|| props.get("background-color")).is_some() {
            self.skip("page background colors");
        }
        // The page itself takes the root's opacity and name.
        let mut art = self.finish(nodes, root, &props, &ctx, false);
        if let Some(art) = &mut art {
            for _ in 0..flatten_below(art, MAX_NESTING) {
                self.skip("groups nested too deeply");
            }
        }
        (art, width, height)
    }

    fn compute(&mut self, ctx: &Context, props: &Props) -> Style {
        let mut unknown = Vec::new();
        let style =
            style::compute(&ctx.style, props, ctx.diagonal(), &mut |v| unknown.push(v.to_string()));
        for _ in unknown {
            self.skip("colors in a notation Ligma can't read");
        }
        style
    }

    fn children(&mut self, el: XmlNode<'a, 'i>, ctx: &Context, out: &mut Vec<Node>) {
        for c in el.children().filter(|c| c.is_element()) {
            self.element(c, ctx, out);
        }
    }

    fn element(&mut self, el: XmlNode<'a, 'i>, parent: &Context, out: &mut Vec<Node>) {
        let ns = el.tag_name().namespace();
        if ns.is_some_and(|ns| ns != SVG) {
            return; // editors' private data
        }
        let tag = el.tag_name().name();
        match tag {
            "g" | "a" | "svg" | "switch" | "use" | "rect" | "circle" | "ellipse" | "line"
            | "polyline" | "polygon" | "path" | "image" | "text" => {}
            "foreignObject" => return self.skip("embedded web content"),
            "animate" | "animateTransform" | "animateMotion" | "animateColor" | "set" => {
                return self.skip("animations")
            }
            _ => return, // definitions, metadata, scripts
        }
        if !speaks_english(el) {
            return;
        }
        if self.budget == 0 || parent.depth >= MAX_DEPTH {
            return self.skip("layers beyond the size limit");
        }
        self.budget -= 1;

        let props = style::specified(el, &self.sheet);
        let mut ctx = Context {
            style: self.compute(parent, &props),
            depth: parent.depth + 1,
            ..parent.clone()
        };
        if let Some(t) = props.get("transform").filter(|t| *t != "none") {
            match transform(t) {
                Some(m) => ctx.to_world = ctx.to_world.then_inner(m),
                None => self.skip("transforms in a notation Ligma can't read"),
            }
            if props.contains_key("transform-origin") {
                self.skip("transform origins");
            }
        }

        let mut nodes = Vec::new();
        match tag {
            "g" | "a" => self.children(el, &ctx, &mut nodes),
            "switch" => {
                // The first alternative that asks for nothing special.
                let pick = el.children().find(|c| {
                    c.is_element()
                        && c.tag_name().name() != "foreignObject"
                        && !c.has_attribute("requiredExtensions")
                        && speaks_english(*c)
                });
                if let Some(c) = pick {
                    self.element(c, &ctx, &mut nodes);
                }
            }
            "svg" => {
                let size = (ctx.length(el, "width", ctx.viewport.0), ctx.length(el, "height", ctx.viewport.1));
                self.viewport(el, &ctx, &props, size, &mut nodes);
            }
            "use" => self.use_element(el, &ctx, &mut nodes),
            "image" => nodes.extend(self.image(el, &ctx)),
            "text" => {
                self.text(el, &ctx, &mut nodes);
                if nodes.len() > 1 && nodes.iter().all(|n| n.name.is_empty()) {
                    // Lines and runs of one text stay together.
                    let mut group = Node::new(0, String::new(), NodeKind::Group);
                    group.children = std::mem::take(&mut nodes);
                    nodes.push(group);
                }
            }
            _ => nodes.extend(self.shape_node(el, &ctx, &props)),
        }
        // A text group is built above; everything else tidies here.
        let nodes = tidy(nodes);
        out.extend(self.finish(nodes, el, &props, &ctx, true));
    }

    /// Wraps what an element produced and applies the properties that act
    /// on it as a whole.
    fn finish(
        &mut self,
        mut nodes: Vec<Node>,
        el: XmlNode<'a, 'i>,
        props: &Props,
        ctx: &Context,
        hideable: bool,
    ) -> Option<Node> {
        if nodes.is_empty() {
            return None;
        }
        let get = |name: &str| props.get(name).map(String::as_str);
        let reference = |name: &str| {
            let v = get(name).filter(|v| *v != "none" && *v != "inherit")?;
            Some(svgtypes::FuncIRI::from_str(v).ok().map(|iri| iri.0.to_string()))
        };
        if reference("filter").is_some() {
            self.skip("shadows, blurs and other filters");
        }
        if reference("mask").is_some() {
            self.skip("masks");
        }
        if let Some(id) = reference("clip-path") {
            nodes = self.clip(nodes, id, ctx);
        }

        let name = layer_name(el);
        let blend = get("mix-blend-mode").filter(|m| BLEND_MODES.contains(m)).unwrap_or("normal");
        // A wrapper around one layer adds nothing but these properties, so
        // they move onto the layer.
        let mergeable = |n: &Node| {
            (name.is_empty() || n.name.is_empty()) && (blend == "normal" || n.blend_mode == "normal")
        };
        let mut n = if nodes.len() == 1 && mergeable(&nodes[0]) {
            nodes.pop()?
        } else {
            let mut group = Node::new(0, String::new(), NodeKind::Group);
            group.children = nodes;
            group
        };
        if !name.is_empty() {
            n.name = name;
        }
        if blend != "normal" {
            n.blend_mode = blend.to_string();
        }
        n.opacity *= get("opacity").and_then(style::unit_interval).unwrap_or(1.0);
        if hideable && get("display") == Some("none") {
            n.visible = false;
        }
        recompute_group_bounds(std::slice::from_mut(&mut n));
        Some(n)
    }

    // ----- clipping -----

    fn clip(&mut self, nodes: Vec<Node>, id: Option<String>, ctx: &Context) -> Vec<Node> {
        let Some(clip) = id.and_then(|id| self.ids.get(id.as_str()).copied()) else {
            self.skip("clipping shapes other than rectangles");
            return nodes;
        };
        match self.clip_box(clip, ctx) {
            Some(frame) => vec![into_frame(frame, nodes)],
            None => {
                self.skip("clipping shapes other than rectangles");
                nodes
            }
        }
    }

    /// A clip path as a frame, when it is a single rectangle.
    fn clip_box(&mut self, clip: XmlNode<'a, 'i>, ctx: &Context) -> Option<Node> {
        if clip.tag_name().name() != "clipPath"
            || clip.attribute("clipPathUnits") == Some("objectBoundingBox")
            || clip.has_attribute("clip-path")
        {
            return None;
        }
        let mut to_world = ctx.to_world;
        if let Some(t) = clip.attribute("transform") {
            to_world = to_world.then_inner(transform(t)?);
        }
        let mut shapes = clip.children().filter(|c| c.is_element() && c.tag_name().name() != "title");
        let mut shape = shapes.next()?;
        if shapes.next().is_some() || shape.has_attribute("clip-path") {
            return None;
        }
        if let Some(t) = shape.attribute("transform") {
            to_world = to_world.then_inner(transform(t)?);
        }
        if shape.tag_name().name() == "use" {
            let x = ctx.length(shape, "x", ctx.viewport.0).unwrap_or(0.0);
            let y = ctx.length(shape, "y", ctx.viewport.1).unwrap_or(0.0);
            to_world = to_world.then_inner(Affine::translate(x, y));
            shape = self.href(shape)?;
            if let Some(t) = shape.attribute("transform") {
                to_world = to_world.then_inner(transform(t)?);
            }
        }
        let geometry = self.shape(shape, ctx)?;
        let mut n = place(&geometry, to_world, FillRule::NonZero)?;
        match n.kind {
            NodeKind::Rect => {}
            NodeKind::Ellipse if (n.w - n.h).abs() < 1e-6 * n.w => n.corner_radius = n.w / 2.0,
            NodeKind::Path if is_upright_box(&n) => {}
            _ => return None,
        }
        n.kind = NodeKind::Frame;
        n.points.clear();
        n.closed = false;
        Some(n)
    }

    // ----- viewports & references -----

    /// A nested `svg` or `symbol`: its own coordinate system, cut off at
    /// its edges.
    fn viewport(
        &mut self,
        el: XmlNode<'a, 'i>,
        ctx: &Context,
        props: &Props,
        (w, h): (Option<f64>, Option<f64>),
        out: &mut Vec<Node>,
    ) {
        let page = Bounds {
            x: ctx.length(el, "x", ctx.viewport.0).unwrap_or(0.0),
            y: ctx.length(el, "y", ctx.viewport.1).unwrap_or(0.0),
            w: w.unwrap_or(ctx.viewport.0),
            h: h.unwrap_or(ctx.viewport.1),
        };
        if page.w <= 0.0 || page.h <= 0.0 {
            return;
        }
        let view = view_box(el);
        let inner = match view {
            Some(v) => fit_view(el, v, page),
            None => Affine::translate(page.x, page.y),
        };
        let ctx = Context {
            to_world: ctx.to_world.then_inner(inner),
            viewport: view.map_or((page.w, page.h), |v| (v.w, v.h)),
            ..ctx.clone()
        };
        let mut nodes = Vec::new();
        self.children(el, &ctx, &mut nodes);
        let nodes = tidy(nodes);
        let outer = ctx.to_world.then_inner(inner.inverse().unwrap_or(Affine::IDENTITY));
        let visible = matches!(props.get("overflow").map(String::as_str), Some("visible" | "auto"));
        out.extend(if visible { nodes } else { clip_to_viewport(nodes, page, outer) });
    }

    fn use_element(&mut self, el: XmlNode<'a, 'i>, ctx: &Context, out: &mut Vec<Node>) {
        let Some(target) = self.href(el) else {
            return self.skip("references to missing or external artwork");
        };
        if self.using.contains(&target.id()) || el.ancestors().any(|a| a == target) {
            return;
        }
        let x = ctx.length(el, "x", ctx.viewport.0).unwrap_or(0.0);
        let y = ctx.length(el, "y", ctx.viewport.1).unwrap_or(0.0);
        let mut ctx = ctx.clone();
        ctx.to_world = ctx.to_world.then_inner(Affine::translate(x, y));
        self.using.push(target.id());
        let size = |ctx: &Context, name, whole| {
            ctx.length(el, name, whole).or_else(|| ctx.length(target, name, whole))
        };
        match target.tag_name().name() {
            tag @ ("symbol" | "svg") => {
                let props = style::specified(target, &self.sheet);
                ctx.style = self.compute(&ctx, &props);
                if tag == "svg" {
                    if let Some(m) = props.get("transform").and_then(|t| transform(t)) {
                        ctx.to_world = ctx.to_world.then_inner(m);
                    }
                }
                let size = (size(&ctx, "width", ctx.viewport.0), size(&ctx, "height", ctx.viewport.1));
                let mut nodes = Vec::new();
                self.viewport(target, &ctx, &props, size, &mut nodes);
                out.extend(self.finish(nodes, target, &props, &ctx, false));
            }
            _ => self.element(target, &ctx, out),
        }
        self.using.pop();
    }

    // ----- shapes -----

    fn shape_node(&mut self, el: XmlNode<'a, 'i>, ctx: &Context, props: &Props) -> Option<Node> {
        let geometry = self.shape(el, ctx)?;
        let user_box = geometry.bounds()?;
        let mut n = place(&geometry, ctx.to_world, ctx.style.fill_rule)?;
        let at = Placement { user_box, to_world: ctx.to_world, viewport: ctx.viewport };
        if el.tag_name().name() != "line" {
            n.fills.extend(self.paint(&ctx.style.fill, ctx.style.fill_opacity, &n, &at));
        }
        let fixed_width = props.get("vector-effect").is_some_and(|v| v == "non-scaling-stroke");
        self.stroke(&mut n, ctx, &at, fixed_width);
        n.visible = !ctx.style.hidden;
        let outlined = matches!(el.tag_name().name(), "path" | "line" | "polyline" | "polygon");
        if ctx.style.markers && outlined {
            self.skip("arrowheads and other line markers");
        }
        // Editors leave unpainted boxes behind to mark a margin.
        (!n.fills.is_empty() || !n.strokes.is_empty()).then_some(n)
    }

    fn stroke(&mut self, n: &mut Node, ctx: &Context, at: &Placement, fixed_width: bool) {
        let s = &ctx.style;
        if s.stroke == Ink::None || s.stroke_width <= 0.0 {
            return;
        }
        let paint = self.paint(&s.stroke, s.stroke_opacity, n, at);
        if paint.is_none() {
            return;
        }
        let m = ctx.to_world;
        let scale = if fixed_width { 1.0 } else { m.mean_scale() };
        let ok = |v: f64| v.abs() * scale < MAX_COORD;
        if !ok(s.stroke_width) || !ok(s.dash_offset) || !s.dashes.iter().all(|d| ok(*d)) {
            return;
        }
        let (sx, sy) = (m.a.hypot(m.b), m.c.hypot(m.d));
        let uneven = (sx - sy).abs() > 0.01 * sx.max(sy) || (m.a * m.c + m.b * m.d).abs() > 0.01 * sx * sy;
        if uneven && !fixed_width {
            self.skip("strokes of uneven width");
        }
        if s.stroke_first && !n.fills.is_empty() {
            self.skip("strokes drawn behind their fill");
        }
        n.strokes.extend(paint);
        n.stroke_weight = s.stroke_width * scale;
        n.stroke_cap = s.cap;
        n.stroke_join = s.join;
        n.miter_limit = s.miter_limit;
        n.dashes = s.dashes.iter().map(|d| d * scale).collect();
        n.dash_offset = if n.dashes.is_empty() { 0.0 } else { s.dash_offset * scale };
    }

    fn shape(&mut self, el: XmlNode, ctx: &Context) -> Option<Shape> {
        let (vw, vh) = ctx.viewport;
        let len = |name, whole| ctx.length(el, name, whole);
        let at = |name, whole| len(name, whole).unwrap_or(0.0);
        match el.tag_name().name() {
            "rect" => {
                let (w, h) = (at("width", vw), at("height", vh));
                let (rx, ry) = (
                    len("rx", vw).filter(|v| *v >= 0.0),
                    len("ry", vh).filter(|v| *v >= 0.0),
                );
                let (rx, ry) = (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0));
                (w > 0.0 && h > 0.0).then(|| Shape::Rect {
                    x: at("x", vw),
                    y: at("y", vh),
                    w,
                    h,
                    rx: rx.min(w / 2.0),
                    ry: ry.min(h / 2.0),
                })
            }
            tag @ ("circle" | "ellipse") => {
                let (rx, ry) = if tag == "circle" {
                    (at("r", ctx.diagonal()), at("r", ctx.diagonal()))
                } else {
                    let (rx, ry) = (len("rx", vw), len("ry", vh));
                    (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0))
                };
                (rx > 0.0 && ry > 0.0)
                    .then(|| Shape::Ellipse { cx: at("cx", vw), cy: at("cy", vh), rx, ry })
            }
            "line" => Some(Shape::Path(vec![Contour {
                points: vec![
                    corner_anchor(at("x1", vw), at("y1", vh)),
                    corner_anchor(at("x2", vw), at("y2", vh)),
                ],
                closed: false,
            }])),
            tag @ ("polyline" | "polygon") => {
                let points: Vec<Anchor> = svgtypes::PointsParser::from(el.attribute("points")?)
                    .map(|(x, y)| corner_anchor(x, y))
                    .collect();
                Some(Shape::Path(vec![Contour { points, closed: tag == "polygon" }]))
            }
            "path" => {
                let (contours, complete) = parse_path(el.attribute("d")?);
                if !complete {
                    self.skip("paths with an error in them, kept up to that point");
                }
                Some(Shape::Path(contours))
            }
            _ => None,
        }
    }

    // ----- images -----

    fn image(&mut self, el: XmlNode, ctx: &Context) -> Option<Node> {
        let href = el.attribute("href").or_else(|| el.attribute((XLINK, "href")))?.trim();
        let (hash, natural) = if let Some(data) = href.strip_prefix("data:") {
            let decoded = decode_data_uri(data).and_then(|bytes| {
                let mime = match imagesize::image_type(&bytes).ok()? {
                    imagesize::ImageType::Png => "image/png",
                    imagesize::ImageType::Jpeg => "image/jpeg",
                    imagesize::ImageType::Gif => "image/gif",
                    imagesize::ImageType::Webp => "image/webp",
                    #[allow(unreachable_patterns)]
                    _ => return None,
                };
                let size = imagesize::blob_size(&bytes).ok()?;
                Some((bytes, mime, (size.width as f64, size.height as f64)))
            });
            let Some((bytes, mime, size)) = decoded else {
                self.skip("images in a format Ligma can't show");
                return None;
            };
            let digest = Sha256::digest(&bytes);
            let hash: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
            if self.images.iter().all(|i| i.hash != hash) {
                self.images.push(EmbeddedImage { hash: hash.clone(), mime, bytes });
            }
            (hash, Some(size))
        } else if let Some(hash) = href
            .strip_prefix("/api/assets/")
            .filter(|h| h.len() == 32 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            (hash.to_string(), None)
        } else {
            self.skip("images stored outside the file");
            return None;
        };

        let (w, h) = (ctx.length(el, "width", ctx.viewport.0), ctx.length(el, "height", ctx.viewport.1));
        let (w, h) = match (w, h, natural) {
            (Some(w), Some(h), _) => (w, h),
            (Some(w), None, Some((nw, nh))) => (w, w * nh / nw),
            (None, Some(h), Some((nw, nh))) => (h * nw / nh, h),
            (None, None, Some(size)) => size,
            _ => return None,
        };
        let mut b = Bounds {
            x: ctx.length(el, "x", ctx.viewport.0).unwrap_or(0.0),
            y: ctx.length(el, "y", ctx.viewport.1).unwrap_or(0.0),
            w,
            h,
        };
        if b.w <= 0.0 || b.h <= 0.0 {
            return None;
        }
        // Image layers crop to fill their box, so a picture that fits
        // inside its box gets a box of its own proportions.
        let ratio = aspect_ratio(el);
        if let Some((nw, nh)) = natural.filter(|(w, h)| *w > 0.0 && *h > 0.0) {
            let stretch = (b.w / nw) / (b.h / nh);
            if ratio.align == svgtypes::Align::None {
                if (stretch - 1.0).abs() > 0.01 {
                    self.skip("stretched images");
                }
            } else if !ratio.slice {
                let s = (b.w / nw).min(b.h / nh);
                let (ax, ay) = align_factors(ratio.align);
                let (fw, fh) = (nw * s, nh * s);
                b = Bounds { x: b.x + (b.w - fw) * ax, y: b.y + (b.h - fh) * ay, w: fw, h: fh };
            } else if align_factors(ratio.align) != (0.5, 0.5) && (stretch - 1.0).abs() > 0.01 {
                self.skip("images cropped off-center");
            }
        }

        let m = ctx.to_world;
        let (sx, sy) = (m.a.hypot(m.b), m.c.hypot(m.d));
        let det = m.a * m.d - m.b * m.c;
        if det < 0.0 || (m.a * m.c + m.b * m.d).abs() > 1e-3 * sx * sy || (sx - sy).abs() > 0.01 * sx {
            self.skip("mirrored or stretched images");
        }
        let (cx, cy) = m.apply(b.x + b.w / 2.0, b.y + b.h / 2.0);
        let mut n = Node::new(0, String::new(), NodeKind::Image);
        (n.w, n.h) = (b.w * sx, b.h * sy);
        (n.x, n.y) = (cx - n.w / 2.0, cy - n.h / 2.0);
        n.rotation = snap_angle(m.b.atan2(m.a).to_degrees());
        n.image = hash;
        n.visible = !ctx.style.hidden;
        is_sane(&n).then_some(n)
    }
}

// ----- geometry -----

impl Shape {
    fn contours(&self) -> Vec<Contour> {
        let closed = |points| vec![Contour { points, closed: true }];
        match *self {
            Shape::Rect { x, y, w, h, rx, ry } if rx > 0.0 && ry > 0.0 => {
                // Round the corners evenly in a stretched space.
                let k = rx / ry;
                let mut points = rect_contour(x, y * k, w, h * k, [rx; 4]);
                transform_points(&mut points, Affine::scale(1.0, 1.0 / k));
                closed(points)
            }
            Shape::Rect { x, y, w, h, .. } => closed(rect_contour(x, y, w, h, [0.0; 4])),
            Shape::Ellipse { cx, cy, rx, ry } => {
                closed(ellipse_contour(cx - rx, cy - ry, rx * 2.0, ry * 2.0))
            }
            Shape::Path(ref contours) => contours
                .iter()
                .map(|c| Contour { points: c.points.clone(), closed: c.closed })
                .collect(),
        }
    }

    fn bounds(&self) -> Option<Bounds> {
        match *self {
            Shape::Rect { x, y, w, h, .. } => Some(Bounds { x, y, w, h }),
            Shape::Ellipse { cx, cy, rx, ry } => {
                Some(Bounds { x: cx - rx, y: cy - ry, w: rx * 2.0, h: ry * 2.0 })
            }
            Shape::Path(_) => {
                let n = path_node(self.contours(), FillRule::NonZero)?;
                Some(Bounds::of(&n))
            }
        }
    }
}

fn transform_points(points: &mut [Anchor], m: Affine) {
    for a in points {
        (a.x, a.y) = m.apply(a.x, a.y);
        (a.hx_in, a.hy_in) = m.apply(a.hx_in, a.hy_in);
        (a.hx_out, a.hy_out) = m.apply(a.hx_out, a.hy_out);
    }
}

/// An unpainted node for a shape under a transform.
fn place(shape: &Shape, m: Affine, rule: FillRule) -> Option<Node> {
    let boxed = match *shape {
        Shape::Rect { x, y, w, h, rx, ry } => {
            let round = rx > 0.0 && ry > 0.0;
            let even = !round || (rx - ry).abs() < 1e-6 * rx;
            even.then(|| place_box(NodeKind::Rect, Bounds { x, y, w, h }, if round { rx } else { 0.0 }, m))
        }
        Shape::Ellipse { cx, cy, rx, ry } => {
            let b = Bounds { x: cx - rx, y: cy - ry, w: rx * 2.0, h: ry * 2.0 };
            Some(place_box(NodeKind::Ellipse, b, 0.0, m))
        }
        Shape::Path(_) => None,
    };
    let n = boxed.flatten().or_else(|| {
        let mut contours = shape.contours();
        for c in &mut contours {
            transform_points(&mut c.points, m);
        }
        path_node(contours, rule)
    })?;
    is_sane(&n).then_some(n)
}

/// A box under a transform that keeps its corners square, or `None` when
/// the transform doesn't.
fn place_box(kind: NodeKind, b: Bounds, radius: f64, m: Affine) -> Option<Node> {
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
fn snap_angle(deg: f64) -> f64 {
    let r = (deg * 1e6).round() / 1e6;
    if r == 0.0 { 0.0 } else { r }
}

fn path_node(contours: Vec<Contour>, rule: FillRule) -> Option<Node> {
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

fn is_sane(n: &Node) -> bool {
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

/// A transform list as one matrix.
fn transform(value: &str) -> Option<Affine> {
    use std::str::FromStr;
    // CSS writes units, and commas between functions; attributes don't.
    let plain = value.replace("px", "").replace("deg", "");
    let t = svgtypes::Transform::from_str(&plain).ok()?;
    let m = Affine { a: t.a, b: t.b, c: t.c, d: t.d, e: t.e, f: t.f };
    m.to_array().iter().all(|v| v.is_finite()).then_some(m)
}

/// Whether an element is meant for English readers, or for everyone.
fn speaks_english(el: XmlNode) -> bool {
    el.attribute("systemLanguage")
        .is_none_or(|l| l.split(',').any(|l| l.trim().to_ascii_lowercase().starts_with("en")))
}

// ----- viewports -----

fn view_box(el: XmlNode) -> Option<Bounds> {
    use std::str::FromStr;
    let v = svgtypes::ViewBox::from_str(el.attribute("viewBox")?).ok()?;
    (v.w > 0.0 && v.h > 0.0).then_some(Bounds { x: v.x, y: v.y, w: v.w, h: v.h })
}

fn aspect_ratio(el: XmlNode) -> svgtypes::AspectRatio {
    use std::str::FromStr;
    el.attribute("preserveAspectRatio")
        .and_then(|v| svgtypes::AspectRatio::from_str(v).ok())
        .unwrap_or_default()
}

/// Where the leftover space goes, as fractions before the content.
fn align_factors(align: svgtypes::Align) -> (f64, f64) {
    use svgtypes::Align::*;
    let x = match align {
        XMinYMin | XMinYMid | XMinYMax => 0.0,
        XMaxYMin | XMaxYMid | XMaxYMax => 1.0,
        _ => 0.5,
    };
    let y = match align {
        XMinYMin | XMidYMin | XMaxYMin => 0.0,
        XMinYMax | XMidYMax | XMaxYMax => 1.0,
        _ => 0.5,
    };
    (x, y)
}

/// Maps a view box into the page that shows it.
fn fit_view(el: XmlNode, view: Bounds, page: Bounds) -> Affine {
    let ratio = aspect_ratio(el);
    let (mut sx, mut sy) = (page.w / view.w, page.h / view.h);
    if ratio.align != svgtypes::Align::None {
        let s = if ratio.slice { sx.max(sy) } else { sx.min(sy) };
        (sx, sy) = (s, s);
    }
    let (ax, ay) = align_factors(ratio.align);
    Affine {
        a: sx,
        b: 0.0,
        c: 0.0,
        d: sy,
        e: page.x + (page.w - view.w * sx) * ax - view.x * sx,
        f: page.y + (page.h - view.h * sy) * ay - view.y * sy,
    }
}

/// Dissolves the containers more than `levels` below a node, keeping what is
/// in them. Returns how many there were.
fn flatten_below(node: &mut Node, levels: usize) -> usize {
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

/// Frames the nodes when any of them paints outside the viewport.
fn clip_to_viewport(nodes: Vec<Node>, page: Bounds, to_world: Affine) -> Vec<Node> {
    if nodes.is_empty() {
        return nodes;
    }
    let shape = Shape::Rect { x: page.x, y: page.y, w: page.w, h: page.h, rx: 0.0, ry: 0.0 };
    let Some(mut frame) = place(&shape, to_world, FillRule::NonZero).filter(|n| n.kind == NodeKind::Rect)
    else {
        return nodes;
    };
    frame.kind = NodeKind::Frame;
    if fits(&frame, &nodes) {
        return nodes;
    }
    vec![into_frame(frame, nodes)]
}

/// Whether everything the nodes paint lies inside the frame, give or take
/// a sliver that isn't worth a clip.
fn fits(frame: &Node, nodes: &[Node]) -> bool {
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

// ----- tidying -----

fn same_box(a: &Node, b: &Node) -> bool {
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
fn into_frame(mut frame: Node, mut nodes: Vec<Node>) -> Node {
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
fn is_bare(n: &Node) -> bool {
    n.name.is_empty() && n.opacity == 1.0 && n.blend_mode == "normal" && n.visible
}

/// Undoes what SVG needs several elements for: a shape with more than one
/// paint, a frame with a background, a clip with nothing to cut off.
fn tidy(nodes: Vec<Node>) -> Vec<Node> {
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
fn absorb(prev: &mut Node, n: &mut Node) -> bool {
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

// ----- names & data -----

/// The name a person gave a layer, or nothing for generated ids.
fn layer_name(el: XmlNode) -> String {
    let title = || {
        let t = el.children().find(|c| c.tag_name().name() == "title")?;
        t.text().map(str::trim).filter(|t| !t.is_empty())
    };
    let name = el
        .attribute("data-name")
        .or_else(|| el.attribute((INKSCAPE, "label")))
        .or_else(title)
        .map(str::to_string)
        .or_else(|| el.attribute("id").and_then(readable_id))
        .unwrap_or_default();
    name.trim().chars().filter(|c| !c.is_control()).take(120).collect()
}

fn readable_id(id: &str) -> Option<String> {
    const GENERATED: [&str; 18] = [
        "path", "rect", "circle", "ellipse", "line", "polyline", "polygon", "text", "tspan", "g", "svg",
        "use", "image", "layer", "svgid", "group", "vector", "clippath",
    ];
    let stem = id.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '-' | '_'));
    if stem.is_empty() || GENERATED.contains(&stem.to_ascii_lowercase().as_str()) {
        return None;
    }
    // Illustrator writes characters ids can't hold as `_x20_`.
    let mut out = String::new();
    let mut rest = id;
    while let Some(at) = rest.find("_x") {
        let code = rest[at + 2..].split_once('_');
        let char = code.and_then(|(hex, _)| char::from_u32(u32::from_str_radix(hex, 16).ok()?));
        out.push_str(&rest[..at]);
        match (char, code) {
            (Some(c), Some((_, after))) => {
                out.push(c);
                rest = after;
            }
            _ => {
                out.push_str("_x");
                rest = &rest[at + 2..];
            }
        }
    }
    out.push_str(rest);
    Some(out)
}

/// The bytes of a data URI, given what follows `data:`.
fn decode_data_uri(data: &str) -> Option<Vec<u8>> {
    let (head, body) = data.split_once(',')?;
    if !head.trim_end().ends_with(";base64") {
        return None; // percent-encoded data is text, never a bitmap
    }
    let mut out = Vec::with_capacity(body.len() / 4 * 3);
    let (mut bits, mut have) = (0u32, 0);
    let body = body.replace("%2B", "+").replace("%2F", "/").replace("%3D", "=");
    for b in body.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b if b.is_ascii_whitespace() => continue,
            _ => return None,
        };
        bits = bits << 6 | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    Some(out)
}
