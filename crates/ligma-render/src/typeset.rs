//! Text shaping: turns a run of characters into positioned glyph outlines,
//! using a Rust port of HarfBuzz. Ligatures, kerning, mark placement and
//! joining scripts come from the font itself.
//!
//! The platform supplies font files through [`FontSource`]; everything after
//! that is the same everywhere. Results are in ems, so one shaped run serves
//! every size and zoom level.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use harfrust::font::glyph::outline::{DrawMemory, DrawOptions, PathSink};
use harfrust::{Buffer, Direction, Feature, Font as ShapeFont, GlyphId, ShapeOptions, ShaperFont};
use unicode_bidi::BidiInfo;
use unicode_script::{Script, UnicodeScript};

use crate::painter::{Baseline, Font, PathEl, TextRun};

/// Ligma's default family, bundled so documents look the same everywhere.
pub const DEFAULT_FAMILY: &str = "Hanken Grotesk";
static DEFAULT_UPRIGHT: &[u8] = include_bytes!("../fonts/HankenGrotesk.ttf");
static DEFAULT_ITALIC: &[u8] = include_bytes!("../fonts/HankenGrotesk-Italic.ttf");

/// How far a slanted substitute leans when a family has no italic.
const SYNTHETIC_SLANT: f64 = 0.2126; // tan 12°

/// Shaped runs kept per generation; two generations are alive at once.
const RUN_CACHE: usize = 4096;

pub type FontBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// A font file, and the face to use inside it.
#[derive(Clone)]
pub struct FontData {
    pub bytes: FontBytes,
    pub index: u32,
    /// Whether the face is already slanted.
    pub italic: bool,
}

/// Finds font files. Answers are cached by the [`Typesetter`].
pub trait FontSource {
    fn load(&mut self, family: &str, weight: u16, italic: bool) -> Option<FontData>;
    /// A font that has a glyph for `c`, when the requested one doesn't.
    fn fallback(&mut self, c: char, weight: u16, italic: bool) -> Option<FontData>;
}

/// Only the bundled family.
pub struct BundledFonts;

impl FontSource for BundledFonts {
    fn load(&mut self, family: &str, _weight: u16, italic: bool) -> Option<FontData> {
        family.eq_ignore_ascii_case(DEFAULT_FAMILY).then(|| bundled(italic))
    }

    fn fallback(&mut self, _c: char, _weight: u16, _italic: bool) -> Option<FontData> {
        None
    }
}

fn bundled(italic: bool) -> FontData {
    let bytes = if italic { DEFAULT_ITALIC } else { DEFAULT_UPRIGHT };
    FontData { bytes: Arc::new(bytes), index: 0, italic }
}

/// Whether a font file has a glyph for a character.
pub fn covers(data: &FontData, c: char) -> bool {
    ShapeFont::new(data.bytes.clone(), data.index).is_some_and(|f| f.charmap().map_unicode(c).is_some())
}

/// A loaded face at one weight and slant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FaceId(u32);

/// A glyph placed relative to the start of its run's baseline, in ems, y down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub face: FaceId,
    pub id: u32,
    pub x: f64,
    pub y: f64,
    /// Byte offset of the character this glyph came from.
    pub cluster: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShapedRun {
    /// In visual order, left to right.
    pub glyphs: Vec<Glyph>,
    pub width: f64,
    /// Distance from the top of the em box to the baseline.
    pub ascent: f64,
}

/// Where a face comes from, for writing it into another file.
pub struct FaceFile {
    pub bytes: FontBytes,
    pub index: u32,
    /// The `wght` a variable font is set to.
    pub weight: f64,
    /// How far upright glyphs lean to stand in for a missing italic.
    pub slant: f64,
}

struct Face {
    font: ShapeFont,
    bytes: FontBytes,
    index: u32,
    weight: f64,
    slant: f64,
    outlines: HashMap<u32, Rc<[PathEl]>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Style {
    family: u32,
    weight: u16,
    italic: bool,
    /// Letters set apart don't join into ligatures.
    ligatures: bool,
}

type RunCache = HashMap<Style, HashMap<Box<str>, Rc<ShapedRun>>>;

pub struct Typesetter {
    source: Box<dyn FontSource>,
    families: HashMap<Box<str>, u32>,
    faces: Vec<Face>,
    by_style: HashMap<Style, FaceId>,
    by_file: HashMap<(usize, u32, u16, bool), FaceId>,
    fallbacks: HashMap<(char, u16, bool), Option<FaceId>>,
    recent: RunCache,
    older: RunCache,
    recent_len: usize,
}

impl Typesetter {
    pub fn new(source: Box<dyn FontSource>) -> Self {
        Typesetter {
            source,
            families: HashMap::new(),
            faces: Vec::new(),
            by_style: HashMap::new(),
            by_file: HashMap::new(),
            fallbacks: HashMap::new(),
            recent: HashMap::new(),
            older: HashMap::new(),
            recent_len: 0,
        }
    }

    /// Swaps the font source, forgetting everything found through the old one.
    /// [`FaceId`]s handed out earlier stay valid.
    pub fn set_source(&mut self, source: Box<dyn FontSource>) {
        self.source = source;
        self.by_style.clear();
        self.fallbacks.clear();
        self.recent.clear();
        self.older.clear();
        self.recent_len = 0;
    }

    /// Advance width in the font's own size units.
    pub fn width(&mut self, text: &str, font: &Font) -> f64 {
        self.shape(text, font).width * font.size
    }

    /// Shapes a single-style run. Independent of `font.size`.
    pub fn shape(&mut self, text: &str, font: &Font) -> Rc<ShapedRun> {
        let run = self.shape_tight(text, font);
        if font.spacing == 0.0 || run.glyphs.is_empty() {
            return run;
        }
        let mut run = (*run).clone();
        let mut room = 0.0;
        let mut last = run.glyphs[0].cluster;
        for g in &mut run.glyphs {
            // Accents stay with their letter.
            if g.cluster != last {
                room += font.spacing;
                last = g.cluster;
            }
            g.x += room;
        }
        run.width += room + font.spacing;
        Rc::new(run)
    }

    fn shape_tight(&mut self, text: &str, font: &Font) -> Rc<ShapedRun> {
        let style = self.style(font);
        if let Some(run) = self.recent.get(&style).and_then(|m| m.get(text)) {
            return run.clone();
        }
        let old = self.older.get_mut(&style).and_then(|m| m.remove(text));
        let run = old.unwrap_or_else(|| Rc::new(self.shape_uncached(text, font.family, style)));
        if self.recent_len >= RUN_CACHE {
            self.older = std::mem::take(&mut self.recent);
            self.recent_len = 0;
        }
        self.recent.entry(style).or_default().insert(text.into(), run.clone());
        self.recent_len += 1;
        run
    }

    /// Where a run's baseline starts, in the run's own space.
    pub fn origin(&mut self, run: &TextRun) -> (f64, f64) {
        match run.baseline {
            Baseline::Alphabetic => (run.x, run.y),
            Baseline::EmTop => (run.x, run.y + self.shape(run.text, &run.font).ascent * run.font.size),
        }
    }

    /// A glyph's outline in ems, y down, relative to its origin.
    pub fn outline(&mut self, face: FaceId, glyph: u32) -> Rc<[PathEl]> {
        let Some(f) = self.faces.get_mut(face.0 as usize) else { return Rc::new([]) };
        if let Some(o) = f.outlines.get(&glyph) {
            return o.clone();
        }
        let mut sink = Sink { scale: 1.0 / f64::from(f.font.units_per_em()), slant: f.slant, out: Vec::new() };
        if let Some(g) = f.font.outline_glyphs().get(GlyphId::new(glyph)) {
            // A damaged glyph draws as nothing rather than as half a shape.
            if g.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut sink).is_err() {
                sink.out.clear();
            }
        }
        let outline: Rc<[PathEl]> = sink.out.into();
        f.outlines.insert(glyph, outline.clone());
        outline
    }

    /// A whole run as one path in the run's own space, for outlined text and
    /// for turning text into shapes. Glyphs overlap, so fill it non-zero.
    pub fn run_path(&mut self, run: &TextRun) -> Vec<PathEl> {
        let shaped = self.shape(run.text, &run.font);
        let (ox, oy) = self.origin(run);
        let size = run.font.size;
        let mut out = Vec::new();
        for g in &shaped.glyphs {
            let (gx, gy) = (ox + g.x * size, oy + g.y * size);
            let at = |x: f64, y: f64| (gx + x * size, gy + y * size);
            out.extend(self.outline(g.face, g.id).iter().map(|el| map_el(*el, at)));
        }
        out
    }

    fn style(&mut self, font: &Font) -> Style {
        let family = match self.families.get(font.family) {
            Some(&id) => id,
            None => {
                let id = self.families.len() as u32;
                self.families.insert(font.family.into(), id);
                id
            }
        };
        Style { family, weight: font.weight, italic: font.italic, ligatures: font.spacing == 0.0 }
    }

    fn face_for(&mut self, family: &str, style: Style) -> FaceId {
        if let Some(&id) = self.by_style.get(&style) {
            return id;
        }
        let found = self.source.load(family, style.weight, style.italic);
        let id = found
            .and_then(|d| self.add_face(d, style.weight, style.italic))
            .or_else(|| self.add_face(bundled(style.italic), style.weight, style.italic))
            .expect("the bundled font is valid");
        self.by_style.insert(style, id);
        id
    }

    fn add_face(&mut self, data: FontData, weight: u16, italic: bool) -> Option<FaceId> {
        let key = ((*data.bytes).as_ref().as_ptr() as usize, data.index, weight, italic);
        if let Some(&id) = self.by_file.get(&key) {
            return Some(id);
        }
        let font = ShapeFont::new(data.bytes.clone(), data.index)?;
        // Static faces ignore this; variable ones move to the right weight.
        let font = font.instance_builder().variations([("wght", f32::from(weight))]).build();
        let slant = if italic && !data.italic { SYNTHETIC_SLANT } else { 0.0 };
        let id = FaceId(self.faces.len() as u32);
        // The face keeps the bytes alive, so the address stays unique.
        let (bytes, index) = (data.bytes, data.index);
        self.faces.push(Face { font, bytes, index, weight: f64::from(weight), slant, outlines: HashMap::new() });
        self.by_file.insert(key, id);
        Some(id)
    }

    pub fn face_file(&self, id: FaceId) -> FaceFile {
        let f = &self.faces[id.0 as usize];
        FaceFile { bytes: f.bytes.clone(), index: f.index, weight: f.weight, slant: f.slant }
    }

    fn has_glyph(&self, face: FaceId, c: char) -> bool {
        self.faces[face.0 as usize].font.charmap().map_unicode(c).is_some()
    }

    fn face_for_char(&mut self, c: char, primary: FaceId, style: Style) -> FaceId {
        if self.has_glyph(primary, c) {
            return primary;
        }
        let key = (c, style.weight, style.italic);
        if let Some(&found) = self.fallbacks.get(&key) {
            return found.unwrap_or(primary);
        }
        let found = self
            .source
            .fallback(c, style.weight, style.italic)
            .and_then(|d| self.add_face(d, style.weight, style.italic))
            .filter(|&id| self.has_glyph(id, c));
        self.fallbacks.insert(key, found);
        found.unwrap_or(primary)
    }

    fn shape_uncached(&mut self, text: &str, family: &str, style: Style) -> ShapedRun {
        let primary = self.face_for(family, style);
        let mut run = ShapedRun { ascent: em_ascent(&self.faces[primary.0 as usize].font), ..Default::default() };
        if text.is_empty() {
            return run;
        }
        let pieces = self.itemize(text, primary, style);
        for p in pieces {
            self.shape_piece(text, &p, style.ligatures, &mut run);
        }
        run
    }

    /// Splits text into pieces with one face, script and direction each, in
    /// visual order.
    fn itemize(&mut self, text: &str, primary: FaceId, style: Style) -> Vec<Piece> {
        let mut levels = vec![(0..text.len(), false)];
        if text.chars().any(may_be_rtl) {
            let bidi = BidiInfo::new(text, None);
            levels = bidi
                .paragraphs
                .iter()
                .flat_map(|para| {
                    let (levels, runs) = bidi.visual_runs(para, para.range.clone());
                    runs.into_iter().map(|r| (r.clone(), levels[r.start].is_rtl())).collect::<Vec<_>>()
                })
                .collect();
        }
        let mut out: Vec<Piece> = Vec::new();
        for (range, rtl) in levels {
            let first = out.len();
            for (i, c) in text[range.clone()].char_indices() {
                let at = range.start + i;
                let end = at + c.len_utf8();
                let script = c.script();
                let shared = matches!(script, Script::Common | Script::Inherited);
                if let Some(last) = out[first..].last_mut() {
                    // Marks, joiners and spaces stay with the text before
                    // them whenever that face can draw them.
                    let keep_script = shared || last.script == Script::Common || last.script == script;
                    // A substitute's space can be far wider, as emoji fonts' are.
                    let own_space = c == ' ' && last.face != primary && self.has_glyph(primary, c);
                    let sticks = is_joiner(c)
                        || (keep_script
                            && !own_space
                            && if shared {
                                self.has_glyph(last.face, c)
                            } else {
                                self.face_for_char(c, primary, style) == last.face
                            });
                    if sticks {
                        last.range.end = end;
                        if !shared {
                            last.script = script;
                        }
                        continue;
                    }
                }
                let face = self.face_for_char(c, primary, style);
                let script = if shared { Script::Common } else { script };
                out.push(Piece { range: at..end, face, script, rtl });
            }
            if rtl {
                out[first..].reverse();
            }
        }
        out
    }

    fn shape_piece(&mut self, text: &str, p: &Piece, ligatures: bool, run: &mut ShapedRun) {
        let font = &self.faces[p.face.0 as usize].font;
        let mut buf = Buffer::new();
        buf.set_pre_context(&text[..p.range.start]);
        buf.push_str(&text[p.range.clone()]);
        buf.set_post_context(&text[p.range.end..]);
        buf.guess_segment_properties();
        buf.set_direction(if p.rtl { Direction::RightToLeft } else { Direction::LeftToRight });
        let apart: Vec<Feature> = ["-liga", "-clig"].iter().filter_map(|f| f.parse().ok()).collect();
        let options = ShapeOptions::new().features(if ligatures { &[] } else { &apart });
        if harfrust::shape(&ShaperFont::new(font), &mut buf, options).is_err() {
            return;
        }
        let em = f64::from(font.units_per_em());
        for (info, pos) in buf.glyph_infos().iter().zip(buf.glyph_positions()) {
            run.glyphs.push(Glyph {
                face: p.face,
                id: info.glyph_id,
                x: run.width + f64::from(pos.x_offset) / em,
                y: -f64::from(pos.y_offset) / em,
                cluster: p.range.start + info.cluster as usize,
            });
            run.width += f64::from(pos.x_advance) / em;
        }
    }
}

struct Piece {
    range: std::ops::Range<usize>,
    face: FaceId,
    script: Script,
    rtl: bool,
}

/// Cheap test that lets plain left-to-right text skip the bidi pass.
fn may_be_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0x200F | 0x202B | 0x202E | 0x2067 | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

fn is_joiner(c: char) -> bool {
    matches!(c as u32, 0x200C | 0x200D | 0xFE00..=0xFE0F)
}

/// The em-box top to baseline distance the browser uses for its "top" text
/// baseline: the ascender's share of one em.
fn em_ascent(font: &ShapeFont) -> f64 {
    let m = font.metrics();
    let line = m.typo_line.or(m.hhea_line);
    let Some(line) = line else { return 0.8 };
    let (a, d) = (f64::from(line.ascender.to_f32()), -f64::from(line.descender.to_f32()));
    if a + d > 0.0 { a / (a + d) } else { 0.8 }
}

/// Applies a point map to every point of a path element.
pub fn map_el(el: PathEl, at: impl Fn(f64, f64) -> (f64, f64)) -> PathEl {
    match el {
        PathEl::Move(x, y) => {
            let p = at(x, y);
            PathEl::Move(p.0, p.1)
        }
        PathEl::Line(x, y) => {
            let p = at(x, y);
            PathEl::Line(p.0, p.1)
        }
        PathEl::Quad(cx, cy, x, y) => {
            let (c, p) = (at(cx, cy), at(x, y));
            PathEl::Quad(c.0, c.1, p.0, p.1)
        }
        PathEl::Cubic(x1, y1, x2, y2, x, y) => {
            let (a, b, p) = (at(x1, y1), at(x2, y2), at(x, y));
            PathEl::Cubic(a.0, a.1, b.0, b.1, p.0, p.1)
        }
        PathEl::Close => PathEl::Close,
    }
}

/// Collects an outline in ems, flipping to y-down.
struct Sink {
    scale: f64,
    slant: f64,
    out: Vec<PathEl>,
}

impl Sink {
    fn at(&self, x: f32, y: f32) -> (f64, f64) {
        let (x, y) = (f64::from(x) * self.scale, f64::from(y) * self.scale);
        (x + y * self.slant, -y)
    }
}

impl PathSink for Sink {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.at(x, y);
        self.out.push(PathEl::Move(p.0, p.1));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.at(x, y);
        self.out.push(PathEl::Line(p.0, p.1));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (c, p) = (self.at(cx, cy), self.at(x, y));
        self.out.push(PathEl::Quad(c.0, c.1, p.0, p.1));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, p) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.out.push(PathEl::Cubic(a.0, a.1, b.0, b.1, p.0, p.1));
    }

    fn close(&mut self) {
        self.out.push(PathEl::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font(size: f64) -> Font<'static> {
        Font { family: DEFAULT_FAMILY, size, weight: 400, italic: false, spacing: 0.0 }
    }

    fn setter() -> Typesetter {
        Typesetter::new(Box::new(BundledFonts))
    }

    #[test]
    fn kerning_pulls_pairs_together() {
        let mut t = setter();
        let pair = t.width("AV", &font(100.0));
        let apart = t.width("A", &font(100.0)) + t.width("V", &font(100.0));
        assert!(pair < apart - 1.0, "AV {pair} vs {apart}");
    }

    #[test]
    fn bold_is_wider_and_width_scales_with_size() {
        let mut t = setter();
        let regular = t.width("Hamburg", &font(10.0));
        let bold = t.width("Hamburg", &Font { weight: 700, ..font(10.0) });
        assert!(bold > regular);
        assert!((t.width("Hamburg", &font(20.0)) - 2.0 * regular).abs() < 1e-9);
    }

    #[test]
    fn letter_spacing_adds_room_after_every_letter() {
        let mut t = setter();
        let wide = |spacing| Font { spacing, ..font(10.0) };
        // The accent is no letter of its own.
        let added = t.width("ne\u{301}t", &wide(0.1)) - t.width("ne\u{301}t", &wide(0.0));
        assert!((added - 3.0).abs() < 1e-9, "{added}");
        let x = |t: &mut Typesetter, s| t.shape("ab", &wide(s)).glyphs[1].x;
        assert!((x(&mut t, 0.5) - x(&mut t, 0.0) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn unknown_family_uses_the_bundled_font() {
        let mut t = setter();
        let known = t.width("Ligma", &font(16.0));
        assert_eq!(known, t.width("Ligma", &Font { family: "No Such Font", ..font(16.0) }));
    }

    #[test]
    fn outlines_sit_on_the_baseline() {
        let mut t = setter();
        let run = TextRun { text: "H", font: font(100.0), x: 10.0, y: 200.0, baseline: Baseline::Alphabetic };
        let path = t.run_path(&run);
        let ys: Vec<f64> = path
            .iter()
            .filter_map(|e| match e {
                PathEl::Move(_, y) | PathEl::Line(_, y) => Some(*y),
                _ => None,
            })
            .collect();
        let (top, bottom) = (ys.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MIN, f64::max));
        assert!((bottom - 200.0).abs() < 0.01, "bottom {bottom}");
        assert!((60.0..80.0).contains(&(bottom - top)), "cap height {}", bottom - top);
    }

    #[test]
    fn combining_marks_and_missing_glyphs_do_not_break_the_run() {
        let mut t = setter();
        let plain = t.width("e", &font(10.0));
        assert!((t.width("e\u{301}", &font(10.0)) - plain).abs() < 0.01);
        assert!(t.width("a漢b", &font(10.0)) > t.width("ab", &font(10.0)));
        assert_eq!(t.width("", &font(10.0)), 0.0);
    }

    #[test]
    fn right_to_left_text_runs_right_to_left() {
        let mut t = setter();
        let run = t.shape("a אב", &font(10.0));
        let clusters: Vec<usize> = run.glyphs.iter().map(|g| g.cluster).collect();
        assert_eq!(clusters, [0, 1, 4, 2]);
        assert!(run.glyphs.windows(2).all(|w| w[0].x <= w[1].x));
    }

    #[test]
    fn cache_survives_more_runs_than_it_holds() {
        let mut t = setter();
        for i in 0..RUN_CACHE * 3 {
            t.width(&i.to_string(), &font(10.0));
        }
        let live: usize = t.recent.values().chain(t.older.values()).map(|m| m.len()).sum();
        assert!(live <= RUN_CACHE * 2);
    }
}
