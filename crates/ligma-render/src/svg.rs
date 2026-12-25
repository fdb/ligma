//! SVG serialization of node subtrees (export and clipboard).

use std::fmt::Write;

use crate::geometry::*;
use crate::model::*;
use crate::painter::*;
use crate::text::*;
use crate::tree::*;

pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // XML has no way to write other control characters.
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// A coordinate, rounded to what a renderer can still tell apart.
fn num(v: f64) -> f64 {
    let r = (v * 1e5).round() / 1e5;
    if r == 0.0 { 0.0 } else { r } // no "-0"
}

/// Measures nothing: text breaks only at its own newlines.
pub struct NoWrap;

impl TextMeasure for NoWrap {
    fn text_width(&mut self, _: &str, _: &Font) -> f64 {
        0.0
    }
}

/// Serializes one node's subtree as a standalone SVG document, sized to
/// include strokes that reach past its box. `measure` decides where text
/// wraps.
pub fn export_svg(root: &[Node], id: u32, measure: &mut dyn TextMeasure) -> Option<String> {
    let n = find_node(root, id)?;
    let (x0, y0, x1, y1) = export_box(n);
    let (w, h) = (num(x1 - x0), num(y1 - y0));
    let mut writer = Writer { out: String::new(), measure, root, next_uid: 0 };
    writer.node(n, -x0, -y0, 0);
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">{}</svg>"#,
        writer.out
    ))
}

/// Instances can reference their own ancestor; nesting stops here.
const MAX_INSTANCE_DEPTH: u32 = 8;

struct Writer<'a> {
    out: String,
    measure: &'a mut dyn TextMeasure,
    root: &'a [Node],
    /// Paint server and clip ids. A component drawn by several instances
    /// is written once per instance, so node ids would repeat.
    next_uid: u32,
}

impl Writer<'_> {
    fn uid(&mut self) -> String {
        self.next_uid += 1;
        format!("l{}", self.next_uid)
    }

    /// Writes a node offset by (ox, oy). The layer name travels as
    /// `data-name`, where import finds it again.
    fn node(&mut self, n: &Node, ox: f64, oy: f64, depth: u32) {
        if !n.visible {
            return;
        }
        let filter = self.effects(n, ox, oy);
        self.out.push_str("<g");
        if let Some(id) = filter {
            let _ = write!(self.out, r#" filter="url(#{id})""#);
        }
        if !n.name.is_empty() {
            let _ = write!(self.out, r#" data-name="{}""#, xml_escape(&n.name));
        }
        if n.opacity < 1.0 {
            let _ = write!(self.out, r#" opacity="{}""#, num(n.opacity));
        }
        if n.blend_mode != "normal" {
            let _ = write!(self.out, r#" style="mix-blend-mode:{}""#, xml_escape(&n.blend_mode));
        }
        self.out.push('>');
        match n.kind {
            NodeKind::Group => self.children(n, ox, oy, depth),
            NodeKind::Instance => self.instance(n, ox, oy, depth),
            NodeKind::Component | NodeKind::Frame | NodeKind::Rect => {
                let shape = box_shape(n, ox, oy);
                self.paint(n, &shape, ox, oy);
                if n.kind != NodeKind::Rect && !n.children.is_empty() {
                    self.open_clip(&shape);
                    self.children(n, ox, oy, depth);
                    self.out.push_str("</g>");
                } else {
                    self.children(n, ox, oy, depth);
                }
            }
            NodeKind::Ellipse => {
                let (cx, cy) = n.center();
                let shape = format!(
                    r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}"{}"#,
                    num(cx + ox),
                    num(cy + oy),
                    num(n.w / 2.0),
                    num(n.h / 2.0),
                    rotate_attr(n, ox, oy)
                );
                self.paint(n, &shape, ox, oy);
            }
            NodeKind::Text => self.text(n, ox, oy),
            NodeKind::Path => {
                let mut d = String::new();
                for (points, closed) in n.contours() {
                    if !d.is_empty() {
                        d.push(' ');
                    }
                    d.push_str(&path_d(points, closed, ox, oy));
                }
                self.path(n, &d, n.fill_rule, ox, oy);
            }
            NodeKind::Bool => {
                let mut d = String::new();
                for ring in bool_rings(n) {
                    for (i, (x, y)) in ring.iter().enumerate() {
                        let cmd = if i == 0 { 'M' } else { 'L' };
                        let _ = write!(d, "{cmd} {} {} ", num(x + ox), num(y + oy));
                    }
                    d.push_str("Z ");
                }
                self.path(n, d.trim_end(), FillRule::EvenOdd, ox, oy);
            }
            NodeKind::Image => {
                let shape = box_shape(n, ox, oy);
                let clipped = n.radii() != [0.0; 4];
                if clipped {
                    self.open_clip(&shape);
                }
                let _ = write!(
                    self.out,
                    r#"<image x="{}" y="{}" width="{}" height="{}"{} href="/api/assets/{}" preserveAspectRatio="xMidYMid slice"/>"#,
                    num(n.x + ox),
                    num(n.y + oy),
                    num(n.w),
                    num(n.h),
                    rotate_attr(n, ox, oy),
                    xml_escape(&n.image)
                );
                if clipped {
                    self.out.push_str("</g>");
                }
                self.strokes(n, &shape, ox, oy);
            }
        }
        self.out.push_str("</g>");
    }

    /// Writes a node's shadows and blur as a filter, and returns its id.
    fn effects(&mut self, n: &Node, ox: f64, oy: f64) -> Option<String> {
        if n.shadows.is_empty() && n.blur <= 0.0 {
            return None;
        }
        let (x0, y0, x1, y1) = ink_bounds(n)?;
        let id = self.uid();
        let mut f = String::new();
        let mut layers: Vec<String> = Vec::new();
        for (i, s) in n.shadows.iter().enumerate() {
            let (dx, dy, soft) = (num(s.x), num(s.y), num(s.blur.max(0.0) / 2.0));
            let (color, opacity) = (xml_escape(&s.color), num(s.opacity));
            let grow = if s.inner { -s.spread } else { s.spread };
            let mut from = "SourceAlpha".to_string();
            if grow != 0.0 {
                let op = if grow > 0.0 { "dilate" } else { "erode" };
                let _ = write!(f, r#"<feMorphology in="{from}" operator="{op}" radius="{}" result="m{i}"/>"#, num(grow.abs()));
                from = format!("m{i}");
            }
            let _ = write!(
                f,
                r#"<feOffset in="{from}" dx="{dx}" dy="{dy}"/><feGaussianBlur stdDeviation="{soft}" result="b{i}"/><feFlood flood-color="{color}" flood-opacity="{opacity}"/>"#
            );
            if s.inner {
                let _ = write!(f, r#"<feComposite in2="b{i}" operator="out"/><feComposite in2="SourceAlpha" operator="in" result="s{i}"/>"#);
            } else {
                let _ = write!(f, r#"<feComposite in2="b{i}" operator="in" result="s{i}"/>"#);
                layers.push(format!("s{i}"));
            }
        }
        if n.blur > 0.0 {
            let _ = write!(f, r#"<feGaussianBlur in="SourceGraphic" stdDeviation="{}" result="layer"/>"#, num(n.blur / 2.0));
            layers.push("layer".to_string());
        } else {
            layers.push("SourceGraphic".to_string());
        }
        layers.extend(n.shadows.iter().enumerate().filter(|(_, s)| s.inner).map(|(i, _)| format!("s{i}")));
        let merged: String = layers.iter().map(|l| format!(r#"<feMergeNode in="{l}"/>"#)).collect();
        let _ = write!(
            self.out,
            r#"<filter id="{id}" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB" x="{}" y="{}" width="{}" height="{}">{f}<feMerge>{merged}</feMerge></filter>"#,
            num(x0 + ox),
            num(y0 + oy),
            num(x1 - x0),
            num(y1 - y0)
        );
        Some(id)
    }

    fn children(&mut self, n: &Node, ox: f64, oy: f64, depth: u32) {
        for c in &n.children {
            self.node(c, ox, oy, depth);
        }
    }

    fn instance(&mut self, n: &Node, ox: f64, oy: f64, depth: u32) {
        let root = self.root;
        let Some(m) = find_node(root, n.component)
            .filter(|m| m.kind == NodeKind::Component && depth < MAX_INSTANCE_DEPTH)
        else {
            return;
        };
        let fx = if m.w > 0.0 { n.w / m.w } else { 1.0 };
        let fy = if m.h > 0.0 { n.h / m.h } else { 1.0 };
        let rot = if n.rotation != 0.0 { format!("{} ", rotate(n, ox, oy)) } else { String::new() };
        let _ = write!(
            self.out,
            r#"<g transform="{rot}translate({} {}) scale({} {})">"#,
            num(n.x + ox - m.x * fx),
            num(n.y + oy - m.y * fy),
            num(fx),
            num(fy)
        );
        self.node(m, 0.0, 0.0, depth + 1);
        self.out.push_str("</g>");
    }

    /// Opens a group clipped to a shape; the caller closes it.
    fn open_clip(&mut self, shape: &str) {
        let id = self.uid();
        let _ = write!(
            self.out,
            r#"<clipPath id="{id}">{shape}/></clipPath><g clip-path="url(#{id})">"#
        );
    }

    fn path(&mut self, n: &Node, d: &str, rule: FillRule, ox: f64, oy: f64) {
        if d.is_empty() {
            return;
        }
        let rule = if rule == FillRule::EvenOdd { r#" fill-rule="evenodd""# } else { "" };
        self.paint(n, &format!(r#"<path d="{d}"{rule}"#), ox, oy);
    }

    /// Writes a shape once per fill and stroke. `shape` is an element
    /// without its closing bracket.
    fn paint(&mut self, n: &Node, shape: &str, ox: f64, oy: f64) {
        for p in &n.fills {
            let fill = self.paint_value(p, n, ox, oy);
            let opacity = opacity_attr("fill-opacity", p.opacity);
            let _ = write!(self.out, r#"{shape} fill="{fill}"{opacity}/>"#);
        }
        self.strokes(n, shape, ox, oy);
    }

    fn strokes(&mut self, n: &Node, shape: &str, ox: f64, oy: f64) {
        if n.stroke_weight <= 0.0 {
            return;
        }
        for p in &n.strokes {
            let stroke = self.paint_value(p, n, ox, oy);
            let style = stroke_attrs(n, p, &stroke);
            let _ = write!(self.out, r#"{shape} fill="none"{style}/>"#);
        }
    }

    /// The value of a fill or stroke attribute, writing the gradient it
    /// refers to first when there is one.
    fn paint_value(&mut self, p: &Paint, n: &Node, ox: f64, oy: f64) -> String {
        let b = Bounds { x: n.x + ox, y: n.y + oy, w: n.w, h: n.h };
        let Some(axis) = gradient_axis(p, b) else {
            return xml_escape(&p.color);
        };
        let id = self.uid();
        let tag = match axis {
            GradientAxis::Linear { x0, y0, x1, y1 } => {
                let _ = write!(
                    self.out,
                    r#"<linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}">"#,
                    num(x0),
                    num(y0),
                    num(x1),
                    num(y1)
                );
                "linearGradient"
            }
            GradientAxis::Radial(m) => {
                let _ = write!(self.out, r#"<radialGradient id="{id}" gradientUnits="userSpaceOnUse" "#);
                if m.b == 0.0 && m.c == 0.0 && m.a == m.d {
                    let _ = write!(self.out, r#"cx="{}" cy="{}" r="{}">"#, num(m.e), num(m.f), num(m.a));
                } else {
                    let _ = write!(
                        self.out,
                        r#"cx="0" cy="0" r="1" gradientTransform="matrix({} {} {} {} {} {})">"#,
                        num(m.a),
                        num(m.b),
                        num(m.c),
                        num(m.d),
                        num(m.e),
                        num(m.f)
                    );
                }
                "radialGradient"
            }
        };
        for s in &p.stops {
            let _ = write!(
                self.out,
                r#"<stop offset="{}" stop-color="{}"{}/>"#,
                num(s.position.clamp(0.0, 1.0)),
                xml_escape(&s.color),
                opacity_attr("stop-opacity", s.opacity)
            );
        }
        let _ = write!(self.out, "</{tag}>");
        format!("url(#{id})")
    }

    fn text(&mut self, n: &Node, ox: f64, oy: f64) {
        let lines = layout_text(n, &mut *self.measure);
        let styles = char_styles(n);
        let (anchor, x) = match n.text_align.as_str() {
            "center" => ("middle", n.x + n.w / 2.0),
            "right" => ("end", n.x + n.w),
            _ => ("start", n.x),
        };
        for line in &lines {
            let y = line.baseline;
            // Viewers collapse runs of spaces unless told otherwise.
            let spaced = line.text.starts_with(' ') || line.text.ends_with(' ') || line.text.contains("  ");
            let open = format!(
                r#"<text x="{}" y="{}"{} text-anchor="{anchor}" font-family="{}, sans-serif" font-size="{}"{}{}"#,
                num(x + ox),
                num(y + oy),
                rotate_attr(n, ox, oy),
                xml_escape(&n.font_family),
                num(n.font_size),
                text_attrs(n),
                if spaced { r#" xml:space="preserve""# } else { "" },
            );
            let segments = line_segments(&styles, &line.text, line.start);
            for p in &n.fills {
                let body = text_body(&segments, true);
                let _ = write!(
                    self.out,
                    r#"{open} fill="{}"{}>{body}</text>"#,
                    xml_escape(&p.color),
                    opacity_attr("fill-opacity", p.opacity)
                );
            }
            if n.stroke_weight > 0.0 {
                for p in &n.strokes {
                    let body = text_body(&segments, false);
                    let style = stroke_attrs(n, p, &xml_escape(&p.color));
                    let _ = write!(self.out, r#"{open} fill="none"{style}>{body}</text>"#);
                }
            }
        }
    }
}

/// The weight and letter spacing of a whole text.
fn text_attrs(n: &Node) -> String {
    let mut a = String::new();
    if n.font_weight != REGULAR {
        let _ = write!(a, r#" font-weight="{}""#, n.font_weight);
    }
    if n.letter_spacing != 0.0 {
        let _ = write!(a, r#" letter-spacing="{}""#, num(n.letter_spacing * n.font_size));
    }
    a
}

/// A line's runs as text and tspans. Stroke-only copies leave run colors
/// out, which would fill them.
fn text_body(segments: &[(String, CharStyle)], colors: bool) -> String {
    let mut body = String::new();
    for (text, st) in segments {
        let mut attrs = String::new();
        if st.weight > 0 || st.bold {
            let _ = write!(attrs, r#" font-weight="{}""#, if st.weight > 0 { st.weight } else { BOLD });
        }
        if st.italic {
            attrs.push_str(r#" font-style="italic""#);
        }
        if colors && !st.color.is_empty() {
            let _ = write!(attrs, r#" fill="{}""#, xml_escape(&st.color));
        }
        if st.size > 0.0 {
            let _ = write!(attrs, r#" font-size="{}""#, num(st.size));
        }
        if !st.family.is_empty() {
            let _ = write!(attrs, r#" font-family="{}, sans-serif""#, xml_escape(&st.family));
        }
        if attrs.is_empty() {
            body.push_str(&xml_escape(text));
        } else {
            let _ = write!(body, "<tspan{attrs}>{}</tspan>", xml_escape(text));
        }
    }
    body
}

fn opacity_attr(name: &str, v: f64) -> String {
    if v >= 1.0 { String::new() } else { format!(r#" {name}="{}""#, num(v)) }
}

/// Stroke attributes, leaving out what matches SVG's defaults.
fn stroke_attrs(n: &Node, p: &Paint, value: &str) -> String {
    let mut a = format!(
        r#" stroke="{value}"{} stroke-width="{}""#,
        opacity_attr("stroke-opacity", p.opacity),
        num(n.stroke_weight)
    );
    match n.stroke_cap {
        StrokeCap::Butt => {}
        StrokeCap::Round => a.push_str(r#" stroke-linecap="round""#),
        StrokeCap::Square => a.push_str(r#" stroke-linecap="square""#),
    }
    match n.stroke_join {
        // A box's right angles never reach either limit.
        StrokeJoin::Miter if matches!(n.kind, NodeKind::Path | NodeKind::Bool | NodeKind::Text) => {
            if n.miter_limit != 4.0 {
                let _ = write!(a, r#" stroke-miterlimit="{}""#, num(n.miter_limit));
            }
        }
        StrokeJoin::Miter => {}
        StrokeJoin::Round => a.push_str(r#" stroke-linejoin="round""#),
        StrokeJoin::Bevel => a.push_str(r#" stroke-linejoin="bevel""#),
    }
    if !n.dashes.is_empty() {
        let list: Vec<String> = n.dashes.iter().map(|d| num(*d).to_string()).collect();
        let _ = write!(a, r#" stroke-dasharray="{}""#, list.join(" "));
        if n.dash_offset != 0.0 {
            let _ = write!(a, r#" stroke-dashoffset="{}""#, num(n.dash_offset));
        }
    }
    a
}

fn box_shape(n: &Node, ox: f64, oy: f64) -> String {
    let radii = n.radii();
    if radii.iter().any(|r| *r != radii[0]) {
        let d = path_d(&rect_contour(n.x, n.y, n.w, n.h, radii), true, ox, oy);
        return format!(r#"<path d="{d}"{}"#, rotate_attr(n, ox, oy));
    }
    let rx = radii[0];
    let rx = if rx > 0.0 { format!(r#" rx="{}""#, num(rx)) } else { String::new() };
    format!(
        r#"<rect x="{}" y="{}" width="{}" height="{}"{rx}{}"#,
        num(n.x + ox),
        num(n.y + oy),
        num(n.w),
        num(n.h),
        rotate_attr(n, ox, oy)
    )
}

fn rotate(n: &Node, ox: f64, oy: f64) -> String {
    let (cx, cy) = n.center();
    format!("rotate({} {} {})", num(n.rotation), num(cx + ox), num(cy + oy))
}

/// ` transform="rotate(…)"` for a rotated node's own elements. Children
/// are emitted without it — stored geometry is world-true, rotation never
/// cascades.
fn rotate_attr(n: &Node, ox: f64, oy: f64) -> String {
    if n.rotation == 0.0 {
        return String::new();
    }
    format!(r#" transform="{}""#, rotate(n, ox, oy))
}

pub fn path_d(points: &[Anchor], closed: bool, ox: f64, oy: f64) -> String {
    let Some(first) = points.first() else { return String::new() };
    let mut d = format!("M {} {}", num(first.x + ox), num(first.y + oy));
    for i in 0..segment_count(points, closed) {
        let a = &points[i];
        let b = &points[(i + 1) % points.len()];
        let straight = a.hx_out == a.x && a.hy_out == a.y && b.hx_in == b.x && b.hy_in == b.y;
        if straight {
            // The closing Z draws the last side itself.
            if i + 1 < points.len() {
                let _ = write!(d, " L {} {}", num(b.x + ox), num(b.y + oy));
            }
            continue;
        }
        let _ = write!(
            d,
            " C {} {} {} {} {} {}",
            num(a.hx_out + ox),
            num(a.hy_out + oy),
            num(b.hx_in + ox),
            num(b.hy_in + oy),
            num(b.x + ox),
            num(b.y + oy)
        );
    }
    if closed {
        d.push_str(" Z");
    }
    d
}
