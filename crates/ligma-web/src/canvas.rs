//! [`Painter`] on a browser 2D canvas.

use ligma_render::*;
use wasm_bindgen::JsCast;
use web_sys::{CanvasGradient, CanvasRenderingContext2d, CanvasWindingRule};

pub struct CanvasPainter<'a> {
    pub ctx: &'a CanvasRenderingContext2d,
}

fn css_font(f: &Font) -> String {
    format!(
        "{}{}{}px '{}', sans-serif",
        if f.italic { "italic " } else { "" },
        if f.bold { "700 " } else { "" },
        f.size,
        f.family
    )
}

fn add_stops(g: &CanvasGradient, p: &Paint) {
    for s in &p.stops {
        let _ = g.add_color_stop(s.position.clamp(0.0, 1.0) as f32, &s.rgba());
    }
}

impl CanvasPainter<'_> {
    fn trace(&self, o: Outline) -> CanvasWindingRule {
        let ctx = self.ctx;
        ctx.begin_path();
        match o {
            Outline::Rect(r) => {
                self.trace_rect(r);
                CanvasWindingRule::Nonzero
            }
            Outline::Path(els, rule) => {
                for el in els {
                    match *el {
                        PathEl::Move(x, y) => ctx.move_to(x, y),
                        PathEl::Line(x, y) => ctx.line_to(x, y),
                        PathEl::Quad(x1, y1, x, y) => ctx.quadratic_curve_to(x1, y1, x, y),
                        PathEl::Cubic(x1, y1, x2, y2, x, y) => ctx.bezier_curve_to(x1, y1, x2, y2, x, y),
                        PathEl::Close => ctx.close_path(),
                    }
                }
                match rule {
                    FillRule::NonZero => CanvasWindingRule::Nonzero,
                    FillRule::EvenOdd => CanvasWindingRule::Evenodd,
                }
            }
        }
    }

    fn trace_rect(&self, RoundedRect { x, y, w, h, radius: r }: RoundedRect) {
        let ctx = self.ctx;
        if r <= 0.0 {
            ctx.rect(x, y, w, h);
            return;
        }
        ctx.move_to(x + r, y);
        let _ = ctx.arc_to(x + w, y, x + w, y + h, r);
        let _ = ctx.arc_to(x + w, y + h, x, y + h, r);
        let _ = ctx.arc_to(x, y + h, x, y, r);
        let _ = ctx.arc_to(x, y, x + w, y, r);
        ctx.close_path();
    }

    /// A paint's gradient, or `None` for a flat color. Canvas gradients
    /// are round, so an ellipse comes back as a circle of the same area.
    fn gradient(&self, p: &Paint, b: Bounds) -> Option<CanvasGradient> {
        let gradient = match gradient_axis(p, b) {
            Some(GradientAxis::Linear { x0, y0, x1, y1 }) => {
                Some(self.ctx.create_linear_gradient(x0, y0, x1, y1))
            }
            Some(GradientAxis::Radial(m)) => {
                self.ctx.create_radial_gradient(m.e, m.f, 0.0, m.e, m.f, m.mean_scale()).ok()
            }
            None => None,
        };
        if let Some(g) = &gradient {
            add_stops(g, p);
        }
        gradient
    }

    fn set_stroke_style(&self, s: &StrokeStyle) {
        self.ctx.set_line_width(s.width);
        self.ctx.set_line_cap(match s.cap {
            StrokeCap::Butt => "butt",
            StrokeCap::Round => "round",
            StrokeCap::Square => "square",
        });
        self.ctx.set_line_join(match s.join {
            StrokeJoin::Miter => "miter",
            StrokeJoin::Round => "round",
            StrokeJoin::Bevel => "bevel",
        });
        self.ctx.set_miter_limit(s.miter_limit);
        let dashes = js_sys::Array::new();
        for d in s.dashes {
            dashes.push(&(*d).into());
        }
        let _ = self.ctx.set_line_dash(&dashes);
        self.ctx.set_line_dash_offset(s.dash_offset);
    }

    fn set_text(&self, run: &TextRun) {
        self.ctx.set_font(&css_font(&run.font));
        self.ctx.set_text_baseline(match run.baseline {
            Baseline::EmTop => "top",
            Baseline::Alphabetic => "alphabetic",
        });
    }
}

impl TextMeasure for CanvasPainter<'_> {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        self.ctx.set_font(&css_font(font));
        self.ctx.measure_text(text).map(|m| m.width()).unwrap_or(0.0)
    }
}

impl Painter for CanvasPainter<'_> {
    fn push_transform(&mut self, m: Affine) {
        self.ctx.save();
        let _ = self.ctx.transform(m.a, m.b, m.c, m.d, m.e, m.f);
    }

    fn push_clip(&mut self, r: RoundedRect) {
        self.ctx.save();
        self.trace(Outline::Rect(r));
        self.ctx.clip();
    }

    fn push_blend(&mut self, mode: &str) {
        self.ctx.save();
        let _ = self.ctx.set_global_composite_operation(mode);
    }

    fn pop(&mut self) {
        self.ctx.restore();
    }

    fn fill(&mut self, o: Outline, paint: &Paint, bounds: Bounds, alpha: f64) {
        self.ctx.set_global_alpha(alpha);
        let rule = self.trace(o);
        if let Some(GradientAxis::Radial(m)) = gradient_axis(paint, bounds) {
            // The outline is already traced, so this only bends the
            // gradient into its ellipse.
            if let Ok(g) = self.ctx.create_radial_gradient(0.0, 0.0, 0.0, 0.0, 0.0, 1.0) {
                add_stops(&g, paint);
                self.push_transform(m);
                self.ctx.set_fill_style_canvas_gradient(&g);
                self.ctx.fill_with_canvas_winding_rule(rule);
                self.pop();
                return;
            }
        }
        match self.gradient(paint, bounds) {
            Some(g) => self.ctx.set_fill_style_canvas_gradient(&g),
            None => self.ctx.set_fill_style_str(&paint.color),
        }
        self.ctx.fill_with_canvas_winding_rule(rule);
    }

    fn stroke(&mut self, o: Outline, color: &str, width: f64, alpha: f64) {
        self.ctx.set_global_alpha(alpha);
        self.ctx.set_stroke_style_str(color);
        self.ctx.set_line_width(width);
        self.trace(o);
        self.ctx.stroke();
    }

    fn stroke_styled(&mut self, o: Outline, paint: &Paint, bounds: Bounds, style: &StrokeStyle, alpha: f64) {
        self.ctx.save();
        self.ctx.set_global_alpha(alpha);
        match self.gradient(paint, bounds) {
            Some(g) => self.ctx.set_stroke_style_canvas_gradient(&g),
            None => self.ctx.set_stroke_style_str(&paint.color),
        }
        self.set_stroke_style(style);
        self.trace(o);
        self.ctx.stroke();
        self.ctx.restore();
    }

    fn fill_shadowed(&mut self, r: RoundedRect, paint: &Paint, bounds: Bounds, alpha: f64) {
        self.ctx.set_shadow_color("rgba(24, 24, 27, 0.10)");
        self.ctx.set_shadow_blur(3.0);
        self.ctx.set_shadow_offset_y(1.0);
        self.fill(Outline::Rect(r), paint, bounds, alpha);
        self.ctx.set_shadow_color("transparent");
        self.ctx.set_shadow_blur(0.0);
        self.ctx.set_shadow_offset_y(0.0);
    }

    fn fill_text(&mut self, run: &TextRun, color: &str, alpha: f64) {
        self.set_text(run);
        self.ctx.set_global_alpha(alpha);
        self.ctx.set_fill_style_str(color);
        let _ = self.ctx.fill_text(run.text, run.x, run.y);
    }

    fn stroke_text(&mut self, run: &TextRun, color: &str, width: f64, alpha: f64) {
        self.set_text(run);
        self.ctx.set_global_alpha(alpha);
        self.ctx.set_stroke_style_str(color);
        self.ctx.set_line_width(width);
        let _ = self.ctx.stroke_text(run.text, run.x, run.y);
    }

    /// Decoded bitmaps live in a JS-side cache the app fills as assets
    /// stream in.
    fn image(&mut self, key: &str, r: RoundedRect, alpha: f64) -> bool {
        let Some(img) = web_sys::window()
            .and_then(|w| js_sys::Reflect::get(&w, &"__ligmaImages".into()).ok())
            .and_then(|m| js_sys::Reflect::get(&m, &key.into()).ok())
            .and_then(|v| v.dyn_into::<web_sys::HtmlImageElement>().ok())
        else {
            return false;
        };
        let (iw, ih) = (img.natural_width() as f64, img.natural_height() as f64);
        if iw > 0.0 && ih > 0.0 && r.w > 0.0 && r.h > 0.0 {
            let scale = (r.w / iw).max(r.h / ih);
            let (sw, sh) = (r.w / scale, r.h / scale);
            let (sx, sy) = ((iw - sw) / 2.0, (ih - sh) / 2.0);
            let clipped = r.radius > 0.0;
            if clipped {
                self.push_clip(r);
            }
            self.ctx.set_global_alpha(alpha);
            let _ = self.ctx.draw_image_with_html_image_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
                &img, sx, sy, sw, sh, r.x, r.y, r.w, r.h,
            );
            if clipped {
                self.pop();
            }
        }
        true
    }
}
