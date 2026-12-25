//! Bitmaps: photos are taken over as they are, anything else becomes a PNG.

use std::collections::HashMap;

use hayro_interpret::hayro_syntax::object::dict::keys::*;
use hayro_interpret::hayro_syntax::object::{Name, Object, Stream};
use hayro_interpret::{CacheKey, Image, ImageData, LumaData, Paint, RasterImage};
use ligma_render::artwork::EmbeddedImage;
use ligma_render::painter::Affine;

use super::paint::affine;
use crate::orientation::exif_orientation;

/// What assets may weigh. The server refuses larger ones.
const MAX_BYTES: usize = 8 << 20;
/// More pixels than this are not decoded: a few bytes can ask for any amount
/// of memory.
const MAX_PIXELS: u64 = 100_000_000;
/// The longest side a picture gets when it has to grow.
const MAX_ENLARGED: f64 = 4096.0;

pub struct Pixels {
    pub width: usize,
    pub height: usize,
    /// Red, green, blue and opacity.
    pub rgba: Vec<u8>,
}

/// A bitmap ready to be placed, and what is left of its transform: a matrix
/// from the unit square, without mirroring.
pub struct Picture {
    pub hash: String,
    pub to_world: Affine,
}

#[derive(Default)]
pub struct Pictures {
    pub images: Vec<EmbeddedImage>,
    /// Pictures used before, with whether they were flipped and stretched.
    seen: HashMap<(u128, bool, u32), String>,
}

impl Pictures {
    pub fn add(&mut self, image: &Image, transform: hayro_interpret::kurbo::Affine, note: &mut dyn FnMut(&'static str)) -> Option<Picture> {
        let (w, h) = (image.width(), image.height());
        let mask = match image {
            Image::Raster(r) => mask_pixels(r),
            Image::Stencil(_) => 0,
        };
        if (u64::from(w) * u64::from(h)).max(mask) > MAX_PIXELS {
            note("images with too many pixels");
            return None;
        }
        let m = affine(transform).then_inner(Affine::scale(f64::from(w), f64::from(h)));
        let (sx, sy) = (m.a.hypot(m.b), m.c.hypot(m.d));
        if !(sx > 0.0 && sy > 0.0) {
            return None;
        }
        if (m.a * m.c + m.b * m.d).abs() > 0.01 * sx * sy {
            note("slanted images");
        }
        // Layers can turn a picture, but not mirror it or change its proportions.
        let flip = m.a * m.d - m.b * m.c < 0.0;
        let stretch = (sx / f64::from(w)) / (sy / f64::from(h));
        let stretched = (stretch - 1.0).abs() > 0.02;
        let to_world = if flip { m.then_inner(Affine { d: -1.0, f: 1.0, ..Affine::IDENTITY }) } else { m };

        let key = (image.cache_key(), flip, if stretched { (stretch as f32).to_bits() } else { 0 });
        // A stencil's color isn't part of its key.
        let reusable = matches!(image, Image::Raster(_));
        if let Some(hash) = self.seen.get(&key).filter(|_| reusable) {
            return Some(Picture { hash: hash.clone(), to_world });
        }
        let photo = match image {
            Image::Raster(r) if !flip && !stretched => jpeg(r),
            _ => None,
        };
        let bytes = photo.or_else(|| {
            let mut p = pixels(image, note)?;
            if flip {
                p.flip();
            }
            if stretched {
                p = p.stretched(stretch);
            }
            p.encode()
        });
        let Some((image, _)) = bytes.and_then(EmbeddedImage::new) else {
            note("damaged images");
            return None;
        };
        let hash = image.hash.clone();
        self.push(image);
        self.seen.insert(key, hash.clone());
        Some(Picture { hash, to_world })
    }

    pub fn push(&mut self, image: EmbeddedImage) {
        if self.images.iter().all(|i| i.hash != image.hash) {
            self.images.push(image);
        }
    }
}

/// How many pixels the opacity channel of a picture says it has.
fn mask_pixels(image: &RasterImage) -> u64 {
    let stream = image.stream();
    let mask = [SMASK, MASK].iter().find_map(|key| stream.dict().get::<Stream>(*key));
    let side = |key| mask.as_ref().and_then(|m| m.dict().get::<u32>(key)).map_or(0, u64::from);
    side(WIDTH) * side(HEIGHT)
}

/// The bytes of a photo that a viewer would show the same way by itself.
fn jpeg(image: &RasterImage) -> Option<Vec<u8>> {
    let stream = image.stream();
    let dict = stream.dict();
    if stream.filters().len() != 1
        || [SMASK, MASK, DECODE, D].iter().any(|k| dict.contains_key(k))
    {
        return None;
    }
    // Other color spaces give the numbers in the file another meaning.
    let plain = match dict.get::<Object>(COLORSPACE).or_else(|| dict.get::<Object>(CS))? {
        Object::Name(n) => is_plain(&n),
        Object::Array(a) => a.iter::<Name>().next().is_some_and(|n| n.as_ref() == ICC_BASED),
        _ => false,
    };
    let bytes = stream.raw_data().into_owned();
    let usable = plain
        && bytes.starts_with(&[0xff, 0xd8])
        && bytes.len() <= MAX_BYTES
        && matches!(components(&bytes), Some(1 | 3))
        && exif_orientation(&bytes) <= 1;
    usable.then_some(bytes)
}

fn is_plain(name: &Name) -> bool {
    [DEVICE_RGB, DEVICE_GRAY, RGB, G].contains(&name.as_ref())
}

/// How many channels a JPEG has. Four mean ink colors.
fn components(jpeg: &[u8]) -> Option<u8> {
    let mut at = 2;
    loop {
        let [0xff, marker, hi, lo] = *jpeg.get(at..at + 4)? else { return None };
        if matches!(marker, 0xc0..=0xc3) {
            return jpeg.get(at + 9).copied();
        }
        at += 2 + usize::from(u16::from_be_bytes([hi, lo]));
    }
}

fn pixels(image: &Image, note: &mut dyn FnMut(&'static str)) -> Option<Pixels> {
    let mut out = None;
    match image {
        Image::Raster(r) => r.with_rgba(
            |data, alpha| {
                let (width, height) = (data.width() as usize, data.height() as usize);
                // Scans put sharp text in the opacity of a coarse picture.
                let finer = |a: &LumaData| a.width as usize > width || a.height as usize > height;
                let (detailed, alpha) = match alpha {
                    Some(a) if finer(&a) => (Some(a), None),
                    a => (None, a.map(|a| resample(&a, width, height))),
                };
                let at = |i: usize| alpha.as_ref().map_or(255, |a| a.get(i).copied().unwrap_or(255));
                let mut rgba = Vec::with_capacity(width * height * 4);
                match &data {
                    ImageData::Rgb(d) => {
                        for (i, p) in d.data.chunks_exact(3).enumerate() {
                            rgba.extend([p[0], p[1], p[2], at(i)]);
                        }
                    }
                    ImageData::Luma(d) => {
                        for (i, v) in d.data.iter().enumerate() {
                            rgba.extend([*v, *v, *v, at(i)]);
                        }
                    }
                }
                rgba.resize(width * height * 4, 0);
                let mut pixels = Pixels { width, height, rgba };
                if let Some(mask) = detailed {
                    pixels = pixels.with_mask(&mask);
                }
                out = Some(pixels);
            },
            None,
        ),
        Image::Stencil(s) => s.with_stencil(
            |mask, paint| {
                let color = match paint {
                    Paint::Color(c) => c.to_rgba().to_rgba8(),
                    Paint::Pattern(_) => {
                        note("pattern fills");
                        [0, 0, 0, 255]
                    }
                };
                let (width, height) = (mask.width as usize, mask.height as usize);
                let mut rgba: Vec<u8> = mask
                    .data
                    .iter()
                    .flat_map(|v| [color[0], color[1], color[2], (u16::from(*v) * u16::from(color[3]) / 255) as u8])
                    .collect();
                rgba.resize(width * height * 4, 0);
                out = Some(Pixels { width, height, rgba });
            },
            None,
        ),
    }
    out.filter(|p| p.width > 0 && p.height > 0)
}

/// An opacity channel at the size of its picture.
fn resample(mask: &LumaData, width: usize, height: usize) -> Vec<u8> {
    let (mw, mh) = (mask.width as usize, mask.height as usize);
    if (mw, mh) == (width, height) || mw == 0 || mh == 0 {
        return mask.data.clone();
    }
    let mut out = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            out.push(mask.data.get(y * mh / height * mw + x * mw / width).copied().unwrap_or(255));
        }
    }
    out
}

impl Pixels {
    /// Enlarges the picture to do justice to an opacity channel with more
    /// detail than it has itself.
    fn with_mask(self, mask: &LumaData) -> Pixels {
        let ratio = |mask: u32, own: usize| f64::from(mask) / own.max(1) as f64;
        let k = ratio(mask.width, self.width).max(ratio(mask.height, self.height));
        let k = k.min(MAX_ENLARGED / self.width.max(self.height) as f64).max(1.0);
        let to = |v: usize| (v as f64 * k).round() as usize;
        let mut out = self.resized(to(self.width), to(self.height));
        let alpha = resample(mask, out.width, out.height);
        for (p, a) in out.rgba.chunks_exact_mut(4).zip(alpha) {
            p[3] = a;
        }
        out
    }

    fn flip(&mut self) {
        let row = self.width * 4;
        let mut rows: Vec<&[u8]> = self.rgba.chunks_exact(row).collect();
        rows.reverse();
        self.rgba = rows.concat();
    }

    /// Redraws the picture so that square pixels give it the proportions it
    /// is shown in. `stretch` is how much wider its pixels are than tall.
    fn stretched(&self, stretch: f64) -> Pixels {
        let longest = self.width.max(self.height).clamp(64, 4096) as f64;
        let (w, h) = (self.width as f64 * stretch, self.height as f64);
        let k = longest / w.max(h);
        self.resized(((w * k).round() as usize).max(1), ((h * k).round() as usize).max(1))
    }

    fn resized(&self, width: usize, height: usize) -> Pixels {
        // Averages when shrinking, blends neighbors when growing.
        let axis = |to: usize, from: usize| -> Vec<Vec<(usize, f32)>> {
            let scale = from as f64 / to as f64;
            let reach = scale.max(1.0);
            (0..to)
                .map(|i| {
                    let center = (i as f64 + 0.5) * scale - 0.5;
                    let first = (center - reach).ceil().max(0.0) as usize;
                    let last = ((center + reach).floor() as usize).min(from - 1);
                    let mut w: Vec<(usize, f32)> = (first..=last)
                        .map(|j| (j, (1.0 - (j as f64 - center).abs() / reach).max(0.0) as f32))
                        .collect();
                    let sum: f32 = w.iter().map(|w| w.1).sum();
                    if sum <= 0.0 {
                        return vec![(first.min(from - 1), 1.0)];
                    }
                    w.iter_mut().for_each(|w| w.1 /= sum);
                    w
                })
                .collect()
        };
        let (cols, rows) = (axis(width, self.width), axis(height, self.height));
        // Transparent pixels must not bleed their color into the edges.
        let mut wide = vec![0f32; width * self.height * 4];
        for (y, out) in wide.chunks_exact_mut(width * 4).enumerate() {
            let row = &self.rgba[y * self.width * 4..][..self.width * 4];
            for (o, col) in out.chunks_exact_mut(4).zip(&cols) {
                for (x, k) in col {
                    let p = &row[x * 4..][..4];
                    let a = f32::from(p[3]) * k;
                    for c in 0..3 {
                        o[c] += f32::from(p[c]) * a;
                    }
                    o[3] += a;
                }
            }
        }
        let mut rgba = Vec::with_capacity(width * height * 4);
        for row in &rows {
            for x in 0..width {
                let mut sum = [0f32; 4];
                for (y, k) in row {
                    let p = &wide[(y * width + x) * 4..][..4];
                    for c in 0..4 {
                        sum[c] += p[c] * k;
                    }
                }
                let a = sum[3];
                for c in &sum[..3] {
                    rgba.push(if a > 0.0 { (c / a).round() as u8 } else { 0 });
                }
                rgba.push(a.round() as u8);
            }
        }
        Pixels { width, height, rgba }
    }

    /// Writes a PNG, smaller where it would be too large to store.
    pub fn encode(&self) -> Option<Vec<u8>> {
        let png = self.png()?;
        if png.len() <= MAX_BYTES {
            return Some(png);
        }
        let k = (MAX_BYTES as f64 / png.len() as f64).sqrt() * 0.9;
        let to = |v: usize| ((v as f64 * k) as usize).max(1);
        self.resized(to(self.width), to(self.height)).encode()
    }

    fn png(&self) -> Option<Vec<u8>> {
        let opaque = self.rgba.chunks_exact(4).all(|p| p[3] == 255);
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_color(if opaque { png::ColorType::Rgb } else { png::ColorType::Rgba });
        let mut writer = encoder.write_header().ok()?;
        if opaque {
            let rgb: Vec<u8> = self.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            writer.write_image_data(&rgb).ok()?;
        } else {
            writer.write_image_data(&self.rgba).ok()?;
        }
        writer.finish().ok()?;
        Some(out)
    }
}
