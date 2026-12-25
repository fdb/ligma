//! Path data as bezier contours.

use svgtypes::PathSegment as Seg;

use crate::geometry::corner_anchor;
use crate::model::Anchor;

pub struct Contour {
    pub points: Vec<Anchor>,
    pub closed: bool,
}

type Point = (f64, f64);

/// What a smooth curve command mirrors.
#[derive(Clone, Copy)]
enum Control {
    None,
    Cubic(Point),
    Quadratic(Point),
}

struct Builder {
    contours: Vec<Contour>,
    at: Point,
    /// Where the current contour began, and the next one does after a `Z`.
    start: Point,
    open: bool,
}

/// Parses path data. Like browsers, an error keeps everything before it;
/// the flag says whether there was none.
pub fn parse_path(d: &str) -> (Vec<Contour>, bool) {
    let mut b = Builder { contours: Vec::new(), at: (0.0, 0.0), start: (0.0, 0.0), open: false };
    let mut control = Control::None;
    let mut complete = true;
    for seg in svgtypes::PathParser::from(d) {
        let Ok(seg) = seg else {
            complete = false;
            break;
        };
        let (px, py) = b.at;
        let abs = seg.is_abs();
        let to = |x: f64, y: f64| if abs { (x, y) } else { (px + x, py + y) };
        let mut next = Control::None;
        match seg {
            Seg::MoveTo { x, y, .. } => b.move_to(to(x, y)),
            Seg::LineTo { x, y, .. } => b.line_to(to(x, y)),
            Seg::HorizontalLineTo { x, .. } => b.line_to((to(x, 0.0).0, py)),
            Seg::VerticalLineTo { y, .. } => b.line_to((px, to(0.0, y).1)),
            Seg::CurveTo { x1, y1, x2, y2, x, y, .. } => {
                b.cubic_to(to(x1, y1), to(x2, y2), to(x, y));
                next = Control::Cubic(to(x2, y2));
            }
            Seg::SmoothCurveTo { x2, y2, x, y, .. } => {
                let c1 = match control {
                    Control::Cubic((cx, cy)) => (2.0 * px - cx, 2.0 * py - cy),
                    _ => b.at,
                };
                b.cubic_to(c1, to(x2, y2), to(x, y));
                next = Control::Cubic(to(x2, y2));
            }
            Seg::Quadratic { x1, y1, x, y, .. } => {
                b.quad_to(to(x1, y1), to(x, y));
                next = Control::Quadratic(to(x1, y1));
            }
            Seg::SmoothQuadratic { x, y, .. } => {
                let c = match control {
                    Control::Quadratic((cx, cy)) => (2.0 * px - cx, 2.0 * py - cy),
                    _ => b.at,
                };
                b.quad_to(c, to(x, y));
                next = Control::Quadratic(c);
            }
            Seg::EllipticalArc { rx, ry, x_axis_rotation, large_arc, sweep, x, y, .. } => {
                b.arc_to(rx, ry, x_axis_rotation, large_arc, sweep, to(x, y));
            }
            Seg::ClosePath { .. } => b.close(),
        }
        control = next;
    }
    for c in &mut b.contours {
        // `M x y Z` is a dot under round or square caps.
        if c.points.len() == 1 {
            let a = c.points[0].clone();
            c.points.push(corner_anchor(a.x + 1e-3, a.y));
            c.closed = false;
        }
    }
    (b.contours, complete)
}

impl Builder {
    fn move_to(&mut self, p: Point) {
        self.at = p;
        self.start = p;
        self.open = false;
    }

    /// The current contour's anchors, starting one when none is open. It
    /// always holds at least the anchor the next segment leaves from.
    fn points(&mut self) -> &mut Vec<Anchor> {
        if !self.open || self.contours.is_empty() {
            let points = vec![corner_anchor(self.at.0, self.at.1)];
            self.contours.push(Contour { points, closed: false });
            self.open = true;
        }
        let last = self.contours.len() - 1;
        &mut self.contours[last].points
    }

    fn line_to(&mut self, p: Point) {
        self.points().push(corner_anchor(p.0, p.1));
        self.at = p;
    }

    fn cubic_to(&mut self, c1: Point, c2: Point, p: Point) {
        let points = self.points();
        if let Some(from) = points.last_mut() {
            (from.hx_out, from.hy_out) = c1;
        }
        points.push(Anchor { x: p.0, y: p.1, hx_in: c2.0, hy_in: c2.1, hx_out: p.0, hy_out: p.1 });
        self.at = p;
    }

    fn quad_to(&mut self, c: Point, p: Point) {
        let third = |a: Point| (a.0 + (c.0 - a.0) * 2.0 / 3.0, a.1 + (c.1 - a.1) * 2.0 / 3.0);
        self.cubic_to(third(self.at), third(p), p);
    }

    fn close(&mut self) {
        let start = self.start;
        self.points();
        if let Some(contour) = self.contours.last_mut() {
            contour.closed = true;
            let points = &mut contour.points;
            let size = points
                .iter()
                .fold(0.0, |m: f64, a| m.max((a.x - start.0).abs()).max((a.y - start.1).abs()));
            // A last anchor back at the start is the first one again.
            if points.len() > 2 {
                let (first, end) = (points[0].clone(), points[points.len() - 1].clone());
                let (dx, dy) = (first.x - end.x, first.y - end.y);
                if dx.hypot(dy) <= 1e-6 * size {
                    points.pop();
                    points[0].hx_in = end.hx_in + dx;
                    points[0].hy_in = end.hy_in + dy;
                }
            }
        }
        self.at = start;
        self.open = false;
    }

    /// Splits an elliptical arc into at most four quarter-turn curves,
    /// following the SVG specification's conversion to center form.
    fn arc_to(&mut self, rx: f64, ry: f64, turn: f64, large: bool, sweep: bool, p: Point) {
        let from = self.at;
        let (mut rx, mut ry) = (rx.abs(), ry.abs());
        if from == p {
            return;
        }
        let (sin, cos) = turn.to_radians().sin_cos();
        let (hx, hy) = ((from.0 - p.0) / 2.0, (from.1 - p.1) / 2.0);
        let (x1, y1) = (cos * hx + sin * hy, cos * hy - sin * hx);
        // Radii too short to span the ends grow until they do.
        let reach = (x1 / rx).hypot(y1 / ry);
        if !reach.is_finite() {
            return self.line_to(p);
        }
        if reach > 1.0 {
            rx *= reach;
            ry *= reach;
        }
        let (u, v) = (x1 / rx, y1 / ry);
        let d2 = u * u + v * v;
        let k = ((1.0 - d2).max(0.0) / d2).sqrt() * if large == sweep { -1.0 } else { 1.0 };
        // The center and end points on a unit circle.
        let (cu, cv) = (k * v, -k * u);
        let a0 = (v - cv).atan2(u - cu);
        let mut sweep_angle = (-v - cv).atan2(-u - cu) - a0;
        let full = 2.0 * std::f64::consts::PI;
        if sweep && sweep_angle < 0.0 {
            sweep_angle += full;
        } else if !sweep && sweep_angle > 0.0 {
            sweep_angle -= full;
        }
        let (mx, my) = ((from.0 + p.0) / 2.0, (from.1 + p.1) / 2.0);
        let to_user = |u: f64, v: f64| {
            let (x, y) = ((u + cu) * rx, (v + cv) * ry);
            (cos * x - sin * y + mx, sin * x + cos * y + my)
        };
        let ends = to_user(a0.cos(), a0.sin());
        // Radii far beyond the distance spanned lose the arc to rounding.
        if !(sweep_angle.is_finite() && (ends.0 - from.0).hypot(ends.1 - from.1) <= hx.hypot(hy) * 1e-3) {
            return self.line_to(p);
        }
        let steps = (sweep_angle.abs() / (full / 4.0) - 1e-9).ceil().clamp(1.0, 4.0);
        let step = sweep_angle / steps;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        for i in 0..steps as u32 {
            let (s0, c0) = (a0 + step * f64::from(i)).sin_cos();
            let (s1, c1) = (a0 + step * f64::from(i + 1)).sin_cos();
            let end = if f64::from(i + 1) == steps { p } else { to_user(c1, s1) };
            self.cubic_to(to_user(c0 - k * s0, s0 + k * c0), to_user(c1 + k * s1, s1 - k * c1), end);
        }
    }
}
