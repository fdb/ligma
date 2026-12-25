//! [`Painter`] on a browser 2D canvas.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use ligma_render::effects::{Effect, Frame, Pictures};
use ligma_render::*;
use wasm_bindgen::{Clamped, JsCast};
use web_sys::{CanvasGradient, CanvasRenderingContext2d, CanvasWindingRule, HtmlCanvasElement, ImageData};

/// What is kept between frames.
#[derive(Default)]
pub struct Cache {
    /// Pictures of shadows and blurred layers.
    effects: RefCell<Pictures<HtmlCanvasElement>>,
    pub widths: Widths,
}

/// Widths of texts by what they say and their font, because asking the
/// browser is slow. They are wrong once a font arrives that wasn't there.
#[derive(Clone, Default)]
pub struct Widths(Rc<RefCell<HashMap<u64, f64>>>);

impl Widths {
    const MOST: usize = 100_000;

    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    fn of(&self, text: &str, font: &Font, measure: impl FnOnce() -> f64) -> f64 {
        let mut h = DefaultHasher::new();
        (font_key(font), text).hash(&mut h);
        let mut widths = self.0.borrow_mut();
        if widths.len() > Self::MOST {
            widths.clear();
        }
        *widths.entry(h.finish()).or_insert_with(measure)
    }
}

fn font_key(f: &Font) -> u64 {
    let mut h = DefaultHasher::new();
    (f.family, f.size.to_bits(), f.weight, f.italic, f.spacing.to_bits()).hash(&mut h);
    h.finish()
}

pub struct CanvasPainter<'a> {
    ctx: CanvasRenderingContext2d,
    cache: &'a Cache,
    /// The font that the context is set to, if that is known.
    font: Option<u64>,
    /// The effects being drawn, outermost first.
    open: Vec<Open>,
    /// Pushes since the last effect began.
    depth: usize,
    /// Whether a picture in the drawing is still loading.
    incomplete: bool,
}

/// An effect whose layer is being drawn.
struct Open {
    ctx: CanvasRenderingContext2d,
    depth: usize,
    incomplete: bool,
    alpha: f64,
    frame: Frame,
    key: u64,
    /// The finished picture, if there was one. What is drawn meanwhile goes
    /// nowhere.
    known: Option<HtmlCanvasElement>,
    apply: Box<dyn Fn(&mut [u8])>,
}

fn offscreen(w: u32, h: u32) -> Option<(HtmlCanvasElement, CanvasRenderingContext2d)> {
    let canvas: HtmlCanvasElement = web_sys::window()?.document()?.create_element("canvas").ok()?.dyn_into().ok()?;
    canvas.set_width(w);
    canvas.set_height(h);
    let ctx = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    Some((canvas, ctx))
}

/// Applies an effect to a canvas. Its pixels don't have their colors
/// multiplied by alpha, unlike what effects work on.
fn develop(ctx: &CanvasRenderingContext2d, f: &Frame, apply: &dyn Fn(&mut [u8])) -> Option<()> {
    let mut px = ctx.get_image_data(0.0, 0.0, f.w.into(), f.h.into()).ok()?.data().0;
    for p in px.chunks_exact_mut(4) {
        let a = u16::from(p[3]);
        p[..3].iter_mut().for_each(|c| *c = ((u16::from(*c) * a + 127) / 255) as u8);
    }
    apply(&mut px);
    for p in px.chunks_exact_mut(4).filter(|p| p[3] > 0) {
        let a = u16::from(p[3]);
        p[..3].iter_mut().for_each(|c| *c = ((u16::from(*c) * 255 + a / 2) / a).min(255) as u8);
    }
    let data = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&px), f.w, f.h).ok()?;
    ctx.put_image_data(&data, 0.0, 0.0).ok()
}

fn css_font(f: &Font) -> String {
    format!(
        "{}{}{}px '{}', sans-serif",
        if f.italic { "italic " } else { "" },
        if f.weight == 400 { String::new() } else { format!("{} ", f.weight) },
        f.size,
        f.family
    )
}

/// The font, and the room between letters where the browser knows how.
fn set_font(ctx: &CanvasRenderingContext2d, f: &Font) {
    ctx.set_font(&css_font(f));
    let _ = js_sys::Reflect::set(ctx, &"letterSpacing".into(), &format!("{}px", f.spacing * f.size).into());
}

fn width(ctx: &CanvasRenderingContext2d, text: &str, font: &Font) -> f64 {
    set_font(ctx, font);
    ctx.measure_text(text).map_or(0.0, |m| m.width())
}

fn add_stops(g: &CanvasGradient, p: &Paint) {
    for s in &p.stops {
        let _ = g.add_color_stop(s.position.clamp(0.0, 1.0) as f32, &s.rgba());
    }
}

impl<'a> CanvasPainter<'a> {
    pub fn new(ctx: &CanvasRenderingContext2d, cache: &'a Cache) -> Self {
        CanvasPainter { ctx: ctx.clone(), cache, font: None, open: Vec::new(), depth: 0, incomplete: false }
    }

    fn close_effect(&mut self) {
        let Some(open) = self.open.pop() else { return };
        let drawn = std::mem::replace(&mut self.ctx, open.ctx);
        self.font = None;
        self.depth = open.depth;
        let complete = !self.incomplete;
        self.incomplete |= open.incomplete;
        let f = open.frame;
        let picture = open.known.or_else(|| {
            develop(&drawn, &f, &*open.apply)?;
            let canvas = drawn.canvas()?;
            if complete {
                self.cache.effects.borrow_mut().put(open.key, &f, canvas.clone());
            }
            Some(canvas)
        });
        let Some(picture) = picture else { return };
        self.ctx.set_global_alpha(open.alpha);
        let (x, y) = (f.at.x + f.shift.0, f.at.y + f.shift.1);
        let _ = self.ctx.draw_image_with_html_canvas_element_and_dw_and_dh(&picture, x, y, f.at.w, f.at.h);
    }

    fn save(&mut self) {
        self.ctx.save();
        self.depth += 1;
    }

    fn trace(&self, o: Outline) -> CanvasWindingRule {
        let ctx = &self.ctx;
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

    fn trace_rect(&self, r: RoundedRect) {
        let ctx = &self.ctx;
        let RoundedRect { x, y, w, h, radii: [a, b, c, d] } = r;
        if r.is_square() {
            ctx.rect(x, y, w, h);
            return;
        }
        ctx.move_to(x + a, y);
        let _ = ctx.arc_to(x + w, y, x + w, y + h, b);
        let _ = ctx.arc_to(x + w, y + h, x, y + h, c);
        let _ = ctx.arc_to(x, y + h, x, y, d);
        let _ = ctx.arc_to(x, y, x + w, y, a);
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

    fn set_font(&mut self, font: &Font) {
        let key = Some(font_key(font));
        if self.font != key {
            set_font(&self.ctx, font);
            self.font = key;
        }
    }

    fn set_text(&mut self, run: &TextRun) {
        self.set_font(&run.font);
        self.ctx.set_text_baseline(match run.baseline {
            Baseline::EmTop => "top",
            Baseline::Alphabetic => "alphabetic",
        });
    }
}

impl TextMeasure for CanvasPainter<'_> {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        let widths = &self.cache.widths;
        widths.of(text, font, || {
            self.font = None;
            width(&self.ctx, text, font)
        })
    }
}

/// Measures text for the engine, on a canvas of its own.
pub struct CanvasMeasure(CanvasRenderingContext2d, Widths);

impl CanvasMeasure {
    /// `None` outside a browser.
    pub fn new(widths: &Widths) -> Option<Self> {
        offscreen(1, 1).map(|(_, ctx)| CanvasMeasure(ctx, widths.clone()))
    }
}

impl TextMeasure for CanvasMeasure {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        self.1.of(text, font, || width(&self.0, text, font))
    }
}

impl Painter for CanvasPainter<'_> {
    fn push_transform(&mut self, m: Affine) {
        self.save();
        let _ = self.ctx.transform(m.a, m.b, m.c, m.d, m.e, m.f);
    }

    fn push_clip(&mut self, r: RoundedRect) {
        self.save();
        self.trace(Outline::Rect(r));
        self.ctx.clip();
    }

    fn push_blend(&mut self, mode: &str) {
        self.save();
        let _ = self.ctx.set_global_composite_operation(mode);
    }

    fn push_effect(&mut self, look: u64, effect: Effect, ink: Bounds, alpha: f64) {
        // Pictures are made for the next power of two, so that zooming
        // reuses them.
        let scale = self.ctx.get_transform().map_or(1.0, |t| (t.a() * t.d() - t.b() * t.c()).abs().sqrt());
        let frame = effect.frame(ink, scale.max(1e-3).log2().ceil().exp2());
        let key = effect.key(look, &frame);
        let known = self.cache.effects.borrow_mut().get(key, &frame);
        let (w, h) = if known.is_some() { (1, 1) } else { (frame.w, frame.h) };
        let ctx = offscreen(w, h).map_or_else(|| self.ctx.clone(), |(_, ctx)| ctx);
        let _ = ctx.set_transform(frame.k, 0.0, 0.0, frame.k, -frame.at.x * frame.k, -frame.at.y * frame.k);
        let apply: Box<dyn Fn(&mut [u8])> = match effect {
            Effect::Shadow(s) => {
                let s = s.clone();
                Box::new(move |px| Effect::Shadow(&s).apply(px, &frame))
            }
            Effect::Blur(b) => Box::new(move |px| Effect::Blur(b).apply(px, &frame)),
        };
        self.font = None;
        self.open.push(Open {
            ctx: std::mem::replace(&mut self.ctx, ctx),
            depth: std::mem::take(&mut self.depth),
            incomplete: std::mem::take(&mut self.incomplete),
            alpha,
            frame,
            key,
            known,
            apply,
        });
    }

    fn pop(&mut self) {
        if self.depth == 0 {
            return self.close_effect();
        }
        self.depth -= 1;
        self.font = None;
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
            self.incomplete = true;
            return false;
        };
        let (iw, ih) = (img.natural_width() as f64, img.natural_height() as f64);
        if iw > 0.0 && ih > 0.0 && r.w > 0.0 && r.h > 0.0 {
            let scale = (r.w / iw).max(r.h / ih);
            let (sw, sh) = (r.w / scale, r.h / scale);
            let (sx, sy) = ((iw - sw) / 2.0, (ih - sh) / 2.0);
            let clipped = !r.is_square();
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
