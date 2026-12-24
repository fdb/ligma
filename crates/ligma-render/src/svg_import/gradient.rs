//! Resolving gradient elements to paints.

use super::style::{self, Ink, Style};
use super::{Importer, XmlNode, MAX_COORD};
use crate::model::*;
use crate::painter::*;

/// Where a painted node sits: in the file, and in the document.
pub struct Placement {
    /// The shape's own box before its transform.
    pub user_box: Bounds,
    /// From the shape's coordinates to the document's.
    pub to_world: Affine,
    /// What viewport percentages refer to.
    pub viewport: (f64, f64),
}

impl<'a, 'i> Importer<'a, 'i> {
    pub fn paint(&mut self, ink: &Ink, opacity: f64, n: &Node, at: &Placement) -> Option<Paint> {
        let solid = |c| Paint::solid(&style::hex(c), opacity * style::alpha(c));
        match ink {
            Ink::None => None,
            Ink::Color(c) => Some(solid(*c)),
            Ink::Server(id, fallback) => {
                let found = self.ids.get(id.as_str()).copied();
                let paint = match found.map(|el| el.tag_name().name()) {
                    Some("linearGradient" | "radialGradient") => self.gradient(found?, opacity, n, at),
                    Some("pattern") => {
                        self.skip("pattern fills");
                        None
                    }
                    _ => None,
                };
                paint.or_else(|| fallback.map(solid))
            }
        }
    }

    fn gradient(&mut self, el: XmlNode<'a, 'i>, opacity: f64, n: &Node, at: &Placement) -> Option<Paint> {
        // Gradients take what they don't specify from the one they refer to.
        let mut chain = vec![el];
        while let Some(next) = chain.last().and_then(|e| self.href(*e)) {
            if chain.len() > 16 || !matches!(next.tag_name().name(), "linearGradient" | "radialGradient") {
                break;
            }
            chain.push(next);
        }
        let attr = |name: &str| chain.iter().find_map(|e| e.attribute(name));

        let mut stops: Vec<GradientStop> = Vec::new();
        let source = chain
            .iter()
            .find(|e| e.children().any(|c| c.tag_name().name() == "stop"))?;
        for s in source.children().filter(|c| c.tag_name().name() == "stop") {
            let props = style::specified(s, &self.sheet);
            // `color` can come from any ancestor of the stop.
            let current = s
                .ancestors()
                .filter(|a| a.is_element())
                .find_map(|a| style::color(style::specified(a, &self.sheet).get("color")?, Style::default().color))
                .unwrap_or(Style::default().color);
            let color = match props.get("stop-color") {
                None => svgtypes::Color::black(),
                Some(v) => style::color(v, current).unwrap_or_else(|| {
                    self.skip("colors in a notation Ligma can't read");
                    svgtypes::Color::black()
                }),
            };
            let own = props.get("stop-opacity").and_then(|v| style::unit_interval(v)).unwrap_or(1.0);
            let offset = s.attribute("offset").and_then(style::unit_interval).unwrap_or(0.0);
            stops.push(GradientStop {
                position: offset.max(stops.last().map_or(0.0, |p| p.position)),
                color: style::hex(color),
                opacity: own * style::alpha(color),
            });
        }
        let last = stops.last()?.clone();
        let flat = Paint::solid(&last.color, opacity * last.opacity);
        if stops.len() == 1 {
            return Some(flat);
        }

        let in_user_space = attr("gradientUnits") == Some("userSpaceOnUse");
        let units = if in_user_space {
            Affine::IDENTITY
        } else {
            // Nothing to stretch across: SVG leaves these unpainted.
            let Bounds { x, y, w, h } = at.user_box;
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            Affine { a: w, b: 0.0, c: 0.0, d: h, e: x, f: y }
        };
        let (vw, vh) = at.viewport;
        let diagonal = vw.hypot(vh) / 2f64.sqrt();
        let coord = |name: &str, default: &str, whole: f64| {
            let whole = if in_user_space { whole } else { 1.0 };
            let read = |v| style::length(v, 16.0, whole);
            attr(name).and_then(read).or_else(|| read(default)).unwrap_or(0.0)
        };
        let radial = el.tag_name().name() == "radialGradient";
        let shape = if radial {
            let (cx, cy, r) =
                (coord("cx", "50%", vw), coord("cy", "50%", vh), coord("r", "50%", diagonal));
            if r <= 0.0 {
                return Some(flat);
            }
            let off = |name, whole, center: f64| {
                attr(name).is_some() && (coord(name, "0", whole) - center).abs() > r * 0.01
            };
            if off("fx", vw, cx) || off("fy", vh, cy) || coord("fr", "0", diagonal) > 0.0 {
                self.skip("off-center highlights in radial gradients");
            }
            Affine { a: r, b: 0.0, c: 0.0, d: r, e: cx, f: cy }
        } else {
            let (x1, y1) = (coord("x1", "0%", vw), coord("y1", "0%", vh));
            let (dx, dy) = (coord("x2", "100%", vw) - x1, coord("y2", "0%", vh) - y1);
            if dx == 0.0 && dy == 0.0 {
                return Some(flat);
            }
            Affine { a: dx, b: dy, c: -dy, d: dx, e: x1, f: y1 }
        };
        if matches!(attr("spreadMethod"), Some("reflect" | "repeat")) {
            self.skip("repeating gradients");
        }
        let own = attr("gradientTransform").and_then(super::transform).unwrap_or(Affine::IDENTITY);
        let world = at.to_world.then_inner(units).then_inner(own).then_inner(shape);
        if world.inverse().is_none() {
            return Some(flat);
        }

        // Paints live in the node's box, which its rotation turns.
        let (cx, cy) = n.center();
        let boxed = Bounds::of(n);
        let node_space = Affine::rotate_about(-n.rotation, cx, cy).then_inner(world);
        let mut paint = Paint {
            color: stops[0].color.clone(),
            opacity,
            kind: if radial { "radial" } else { "linear" }.to_string(),
            stops,
            angle: if radial { 0.0 } else { node_space.b.atan2(node_space.a).to_degrees() },
            transform: None,
        };
        // Gradients Ligma would place the same way itself stay simple.
        let placed = boxed.unit_map().inverse()?.then_inner(node_space).to_array();
        let simple = gradient_axis(&paint, boxed);
        paint.transform = Some(placed);
        let exact = gradient_axis(&paint, boxed);
        // Too far away to draw, or to store.
        let drawable = |a| match a {
            GradientAxis::Linear { x0, y0, x1, y1 } => [x0, y0, x1, y1].iter().all(|v| v.abs() < MAX_COORD),
            GradientAxis::Radial(m) => m.to_array().iter().all(|v| v.abs() < MAX_COORD),
        };
        if !placed.iter().all(|v| v.abs() < MAX_COORD) || !exact.is_some_and(drawable) {
            return Some(flat);
        }
        if simple.zip(exact).is_some_and(|(a, b)| same_axis(a, b, 1e-3 * boxed.w.max(boxed.h))) {
            paint.transform = None;
            paint.angle = (paint.angle * 1e3).round() / 1e3;
        }
        Some(paint)
    }
}

/// Whether an exact gradient lands where the simple one would.
fn same_axis(simple: GradientAxis, exact: GradientAxis, tolerance: f64) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() <= tolerance;
    match (simple, exact) {
        (
            GradientAxis::Linear { x0, y0, x1, y1 },
            GradientAxis::Linear { x0: ex0, y0: ey0, x1: ex1, y1: ey1 },
        ) => near(x0, ex0) && near(y0, ey0) && near(x1, ex1) && near(y1, ey1),
        // The simple one is a circle, which looks the same at any turn.
        (GradientAxis::Radial(c), GradientAxis::Radial(m)) => {
            near(c.e, m.e)
                && near(c.f, m.f)
                && near(c.a, m.a.hypot(m.b))
                && near(c.a, m.c.hypot(m.d))
                && near(0.0, (m.a * m.c + m.b * m.d) / c.a)
        }
        _ => false,
    }
}
