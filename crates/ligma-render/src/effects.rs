//! Shadows and blur, worked out on pixels.
//!
//! Every platform draws a layer into a small picture, hands its pixels to
//! [`Effect::apply`] and places the result, so effects look the same
//! everywhere. Soft pictures need few pixels, which keeps large ones cheap.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::model::Shadow;
use crate::painter::Bounds;

#[derive(Clone, Copy, Debug)]
pub enum Effect<'a> {
    /// Only the shadow, without what casts it.
    Shadow(&'a Shadow),
    /// The layer itself out of focus; twice the standard deviation.
    Blur(f64),
}

/// Where an effect's picture goes, and how many pixels it has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The picture's box, in the space the layer is drawn in.
    pub at: Bounds,
    /// Pixels per unit.
    pub k: f64,
    pub w: u32,
    pub h: u32,
    /// How far the finished picture moves.
    pub shift: (f64, f64),
}

/// The most pixels one picture gets.
const MAX_PIXELS: f64 = 8_000_000.0;
const MAX_SIDE: f64 = 4096.0;
/// The standard deviation, in pixels, past which more detail can't be seen.
const FINE: f64 = 4.0;

impl Effect<'_> {
    fn sigma(&self) -> f64 {
        match self {
            Effect::Shadow(s) => s.blur.max(0.0) / 2.0,
            Effect::Blur(b) => b.max(0.0) / 2.0,
        }
    }

    /// The picture for a layer whose ink fills `ink`, seen at `scale` pixels
    /// per unit.
    pub fn frame(&self, ink: Bounds, scale: f64) -> Frame {
        let sigma = self.sigma();
        let (pad, sharp, shift) = match self {
            Effect::Shadow(s) if s.inner => (sigma * 3.0, true, (0.0, 0.0)),
            Effect::Shadow(s) => (sigma * 3.0 + s.spread.max(0.0), sigma == 0.0, (s.x, s.y)),
            Effect::Blur(_) => (sigma * 3.0, sigma == 0.0, (0.0, 0.0)),
        };
        let (w, h) = (ink.w + pad * 2.0, ink.h + pad * 2.0);
        let mut k = if sharp { scale } else { scale.min(FINE / sigma) };
        k = k.min(MAX_SIDE / w.max(h).max(1e-6)).min((MAX_PIXELS / (w * h).max(1e-6)).sqrt());
        // A pixel to spare on each side, for soft edges.
        let edge = 1.0 / k;
        let (pw, ph) = ((w * k).ceil() + 2.0, (h * k).ceil() + 2.0);
        let at = Bounds { x: ink.x - pad - edge, y: ink.y - pad - edge, w: pw / k, h: ph / k };
        Frame { at, k, w: pw as u32, h: ph as u32, shift }
    }

    /// Tells pictures apart: the same `look` with the same effect at the same
    /// size is the same picture.
    pub fn key(&self, look: u64, f: &Frame) -> u64 {
        let mut h = DefaultHasher::new();
        (look, f.k.to_bits(), f.w, f.h).hash(&mut h);
        match self {
            Effect::Shadow(s) => {
                (s.inner, &s.color).hash(&mut h);
                [s.blur, s.spread].iter().for_each(|v| v.to_bits().hash(&mut h));
                if s.inner {
                    [s.x, s.y].iter().for_each(|v| v.to_bits().hash(&mut h));
                }
            }
            Effect::Blur(b) => b.to_bits().hash(&mut h),
        }
        h.finish()
    }

    /// Turns a picture of the layer into the effect. Pixels are RGBA with
    /// the colors multiplied by alpha.
    pub fn apply(&self, rgba: &mut [u8], f: &Frame) {
        let (w, h) = (f.w as usize, f.h as usize);
        let sigma = self.sigma() * f.k;
        let channel = |rgba: &[u8], c: usize| -> Vec<f32> { rgba.iter().skip(c).step_by(4).map(|v| f32::from(*v)).collect() };
        match self {
            Effect::Blur(_) => {
                for c in 0..4 {
                    let mut plane = channel(rgba, c);
                    blur(&mut plane, w, h, sigma);
                    rgba.iter_mut().skip(c).step_by(4).zip(&plane).for_each(|(to, v)| *to = v.round() as u8);
                }
            }
            Effect::Shadow(s) => {
                let shape = channel(rgba, 3);
                let mut soft = shape.clone();
                spread(&mut soft, w, h, if s.inner { -s.spread } else { s.spread } * f.k);
                blur(&mut soft, w, h, sigma);
                let ink = u32::from_str_radix(s.color.trim_start_matches('#'), 16).unwrap_or(0);
                let ink = [16, 8, 0].map(|shift| ((ink >> shift) & 255) as f32 / 255.0);
                for (i, px) in rgba.chunks_exact_mut(4).enumerate() {
                    let a = if s.inner {
                        let hole = sample(&soft, w, h, (i % w) as f64 - s.x * f.k, (i / w) as f64 - s.y * f.k);
                        shape[i] * (1.0 - hole / 255.0)
                    } else {
                        soft[i]
                    };
                    px[3] = a.round().clamp(0.0, 255.0) as u8;
                    for c in 0..3 {
                        px[c] = (ink[c] * a).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }
}

/// The value between pixels; nothing lies past the edge.
fn sample(v: &[f32], w: usize, h: usize, x: f64, y: f64) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = ((x - x0) as f32, (y - y0) as f32);
    let at = |x: f64, y: f64| {
        let inside = x >= 0.0 && y >= 0.0 && x < w as f64 && y < h as f64;
        if inside { v[y as usize * w + x as usize] } else { 0.0 }
    };
    let row = |y: f64| at(x0, y) * (1.0 - fx) + at(x0 + 1.0, y) * fx;
    row(y0) * (1.0 - fy) + row(y0 + 1.0) * fy
}

/// Runs `f` over every row and then every column.
fn lines(v: &mut [f32], w: usize, h: usize, mut f: impl FnMut(&[f32], &mut [f32])) {
    let mut out = vec![0.0; w.max(h)];
    for row in v.chunks_exact_mut(w) {
        f(row, &mut out[..w]);
        row.copy_from_slice(&out[..w]);
    }
    let mut column = vec![0.0; h];
    for x in 0..w {
        for y in 0..h {
            column[y] = v[y * w + x];
        }
        f(&column, &mut out[..h]);
        for y in 0..h {
            v[y * w + x] = out[y];
        }
    }
}

/// Close to a Gaussian blur: three passes of a box whose ends count for less,
/// so that any width is possible.
fn blur(v: &mut [f32], w: usize, h: usize, sigma: f64) {
    if sigma <= 0.05 {
        return;
    }
    let each = sigma * sigma / 3.0;
    let r = (((12.0 * each + 1.0).sqrt() - 1.0) / 2.0).floor();
    let end = (2.0 * r + 1.0) * (r * (r + 1.0) - 3.0 * each) / (6.0 * (each - (r + 1.0) * (r + 1.0)));
    let total = 2.0 * r + 1.0 + 2.0 * end;
    let (r, end, total) = (r as usize, end as f32, total as f32);
    let mut again = Vec::new();
    lines(v, w, h, |from, to| {
        again.clear();
        again.extend_from_slice(from);
        for _ in 0..3 {
            let n = again.len();
            let at = |i: isize| if i >= 0 && (i as usize) < n { again[i as usize] } else { 0.0 };
            let mut sum: f64 = (0..=r as isize).map(|i| f64::from(at(i))).sum();
            for (i, to) in to.iter_mut().enumerate() {
                let (first, last) = (i as isize - r as isize, i as isize + r as isize);
                *to = ((sum as f32 + end * (at(first - 1) + at(last + 1))) / total).max(0.0);
                sum += f64::from(at(last + 1)) - f64::from(at(first));
            }
            again.copy_from_slice(to);
        }
    });
}

/// Grows a shape by `by` pixels to every side, or shrinks it.
fn spread(v: &mut [f32], w: usize, h: usize, by: f64) {
    if by.abs() < 0.01 {
        return;
    }
    let (whole, part) = (by.abs().floor() as usize, by.abs().fract() as f32);
    let grow = by > 0.0;
    lines(v, w, h, |from, to| {
        let n = from.len();
        for (i, to) in to.iter_mut().enumerate() {
            let reach = |r: usize| {
                let inside = &from[i.saturating_sub(r)..(i + r + 1).min(n)];
                if grow {
                    inside.iter().copied().fold(0.0, f32::max)
                } else if i < r || i + r >= n {
                    0.0
                } else {
                    inside.iter().copied().fold(255.0, f32::min)
                }
            };
            let near = reach(whole);
            *to = if part > 0.0 { near + (reach(whole + 1) - near) * part } else { near };
        }
    });
}

/// Finished pictures, kept until too many newer ones took their place.
pub struct Pictures<T> {
    new: HashMap<u64, T>,
    old: HashMap<u64, T>,
    pixels: u64,
}

impl<T> Default for Pictures<T> {
    fn default() -> Self {
        Pictures { new: HashMap::new(), old: HashMap::new(), pixels: 0 }
    }
}

impl<T: Clone> Pictures<T> {
    /// Half of what may be kept: 128 MB of pixels.
    const ROOM: u64 = 32_000_000;

    pub fn get(&mut self, key: u64, f: &Frame) -> Option<T> {
        if let Some(p) = self.new.get(&key) {
            return Some(p.clone());
        }
        let p = self.old.remove(&key)?;
        self.put(key, f, p.clone());
        Some(p)
    }

    pub fn put(&mut self, key: u64, f: &Frame, picture: T) {
        self.pixels += u64::from(f.w) * u64::from(f.h);
        if self.pixels > Self::ROOM {
            self.old = std::mem::take(&mut self.new);
            self.pixels = u64::from(f.w) * u64::from(f.h);
        }
        self.new.insert(key, picture);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A solid square of 20 units in the middle of 40.
    fn picture(effect: Effect, scale: f64) -> (Frame, Vec<u8>) {
        let f = effect.frame(Bounds { x: 0.0, y: 0.0, w: 20.0, h: 20.0 }, scale);
        let mut rgba = vec![0; (f.w * f.h * 4) as usize];
        for (i, px) in rgba.chunks_exact_mut(4).enumerate() {
            let x = f.at.x + ((i as u32 % f.w) as f64 + 0.5) / f.k;
            let y = f.at.y + ((i as u32 / f.w) as f64 + 0.5) / f.k;
            if (0.0..20.0).contains(&x) && (0.0..20.0).contains(&y) {
                px.copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        effect.apply(&mut rgba, &f);
        (f, rgba)
    }

    fn alpha(f: &Frame, rgba: &[u8], x: f64, y: f64) -> f64 {
        let (px, py) = (((x - f.at.x) * f.k) as usize, ((y - f.at.y) * f.k) as usize);
        f64::from(rgba[(py * f.w as usize + px) * 4 + 3]) / 255.0
    }

    fn shadow(inner: bool, blur: f64, spread: f64) -> Shadow {
        Shadow { inner, x: 0.0, y: 0.0, blur, spread, color: "#336699".into(), opacity: 1.0 }
    }

    #[test]
    fn a_shadow_fades_like_a_gaussian() {
        let s = shadow(false, 8.0, 0.0);
        let (f, px) = picture(Effect::Shadow(&s), 4.0);
        // Half as strong at the edge, and 16% one standard deviation out.
        assert!((alpha(&f, &px, 0.0, 10.0) - 0.5).abs() < 0.08, "{}", alpha(&f, &px, 0.0, 10.0));
        assert!((alpha(&f, &px, -4.0, 10.0) - 0.16).abs() < 0.05, "{}", alpha(&f, &px, -4.0, 10.0));
        assert_eq!(alpha(&f, &px, f.at.x, f.at.y), 0.0);
        // Large soft shadows take few pixels at any zoom.
        let wide = shadow(false, 100.0, 0.0);
        let f = Effect::Shadow(&wide).frame(Bounds { x: 0.0, y: 0.0, w: 2000.0, h: 2000.0 }, 16.0);
        assert!(f.w < 200, "{f:?}");
    }

    #[test]
    fn spread_moves_the_edge() {
        for (spread, inside, outside) in [(5.0, -4.0, -6.0), (-5.0, 6.0, 4.0), (2.5, -2.0, -3.0)] {
            let s = shadow(false, 0.0, spread);
            let (f, px) = picture(Effect::Shadow(&s), 2.0);
            assert_eq!((alpha(&f, &px, inside, 10.0), alpha(&f, &px, outside, 10.0)), (1.0, 0.0), "{spread}");
        }
    }

    #[test]
    fn an_inner_shadow_stays_inside() {
        let s = Shadow { y: 5.0, ..shadow(true, 0.0, 0.0) };
        let (f, px) = picture(Effect::Shadow(&s), 2.0);
        assert_eq!([-0.4, 2.0, 7.0].map(|y| alpha(&f, &px, 10.0, y)), [0.0, 1.0, 0.0]);
        let s = shadow(true, 0.0, 3.0);
        let (f, px) = picture(Effect::Shadow(&s), 2.0);
        assert_eq!([1.0, 5.0].map(|y| alpha(&f, &px, 10.0, y)), [1.0, 0.0]);
        // It fades from the edge on, also where it was moved to.
        let s = Shadow { y: 4.0, ..shadow(true, 8.0, 0.0) };
        let (f, px) = picture(Effect::Shadow(&s), 4.0);
        let fade: Vec<f64> = (0..8).map(|y| alpha(&f, &px, 10.0, f64::from(y) + 0.1)).collect();
        assert!(fade.windows(2).all(|w| w[0] > w[1] && w[0] - w[1] < 0.15), "{fade:?}");
    }

    #[test]
    fn blur_keeps_colors() {
        let (f, px) = picture(Effect::Blur(4.0), 2.0);
        assert!(px.chunks_exact(4).all(|p| p[0] == p[3] && p[1] == 0));
        assert!(alpha(&f, &px, 10.0, 10.0) > 0.98);
    }
}
