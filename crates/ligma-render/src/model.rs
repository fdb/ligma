//! The document model: node kinds, paints, spans, anchors, and
//! their serde defaults. All geometry is absolute world space.

use serde::{Deserialize, Serialize};

pub const EMPTY_DOC: &str = r#"{"version":2,"nodes":[],"next_id":1}"#;

/// A layer's identity across copies of a file: random, so that two people
/// who add layers while offline never pick the same one. `Node::id` is only
/// a short handle inside one open document.
///
/// Stored as hexadecimal text, because JavaScript numbers can't hold 64 bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Uid(pub u64);

impl Uid {
    pub fn random() -> Uid {
        let mut bytes = [0; 8];
        getrandom::getrandom(&mut bytes).expect("the system has a source of randomness");
        Uid(u64::from_le_bytes(bytes))
    }

    /// Whether the document came from before v5, or from an older app.
    pub fn is_missing(self) -> bool {
        self.0 == 0
    }
}

impl Serialize for Uid {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&format_args!("{:x}", self.0))
    }
}

impl<'de> Deserialize<'de> for Uid {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Uid, D::Error> {
        let text = String::deserialize(d)?;
        u64::from_str_radix(&text, 16).map(Uid).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    Frame,
    Group,
    Rect,
    Ellipse,
    Text,
    Image,
    Path,
    Component,
    Instance,
    /// Non-destructive boolean group: renders the clip of its children
    /// (per `bool_op`) while the source shapes stay editable inside.
    Bool,
}

/// A path anchor point with its bezier control handles. Everything is in
/// absolute world coordinates (like all node geometry); a corner anchor's
/// handles coincide with the point, degenerating its curves to lines.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Anchor {
    pub x: f64,
    pub y: f64,
    pub hx_in: f64,
    pub hy_in: f64,
    pub hx_out: f64,
    pub hy_out: f64,
}

/// A styled run inside a text node, addressed by char offsets into
/// `text`. Characters outside every span render with the base style.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start: usize,
    pub len: usize,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    /// Fill override for the run; empty = the node's own fill color.
    #[serde(default)]
    pub color: String,
    /// Font size override; 0 = the node's own font size.
    #[serde(default)]
    pub size: f64,
    /// Font family override; empty = the node's own family.
    #[serde(default)]
    pub family: String,
    /// Font weight override from 1 to 1000; 0 = bold if `bold`, or else the
    /// node's own weight.
    #[serde(default, skip_serializing_if = "is_default")]
    pub weight: u16,
}

/// A gradient color stop at a 0..1 position along the gradient axis.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradientStop {
    pub position: f64,
    pub color: String,
    #[serde(default = "default_stop_opacity", skip_serializing_if = "is_one")]
    pub opacity: f64,
}

impl GradientStop {
    /// The stop's color with its opacity folded in, as `#rrggbbaa` when the
    /// stop is translucent.
    pub fn rgba(&self) -> String {
        if self.opacity >= 1.0 || self.color.len() != 7 || !self.color.starts_with('#') {
            return self.color.clone();
        }
        format!("{}{:02x}", self.color, (self.opacity.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}

fn default_stop_opacity() -> f64 {
    1.0
}
fn is_one(v: &f64) -> bool {
    *v == 1.0
}

pub fn default_paint_kind() -> String {
    "solid".to_string()
}

impl Paint {
    pub fn solid(color: &str, opacity: f64) -> Paint {
        Paint {
            color: color.to_string(),
            opacity,
            kind: default_paint_kind(),
            stops: Vec::new(),
            angle: 0.0,
            transform: None,
        }
    }
}

/// A single fill or stroke: a solid color, or a gradient across the
/// node's bounding box. `color` doubles as the solid value and the
/// swatch fallback.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Paint {
    pub color: String,
    pub opacity: f64,
    #[serde(default = "default_paint_kind")]
    pub kind: String,
    #[serde(default)]
    pub stops: Vec<GradientStop>,
    /// Gradient direction in degrees; 0 points right, 90 points down.
    #[serde(default)]
    pub angle: f64,
    /// Exact gradient placement as an `[a, b, c, d, e, f]` matrix, taking
    /// precedence over `angle`. It maps gradient space to the node's box,
    /// where (0,0) is the top-left corner and (1,1) the bottom-right. In
    /// gradient space a linear gradient runs from (0,0) to (1,0), and a
    /// radial one fills the unit circle around the origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<[f64; 6]>,
}

/// Which regions of overlapping contours are inside a path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FillRule {
    NonZero,
    #[default]
    EvenOdd,
}

/// The shape of a stroke's open ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StrokeCap {
    #[default]
    Butt,
    Round,
    Square,
}

/// The shape of a stroke's corners.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StrokeJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Png,
    Jpg,
    Svg,
    Pdf,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 4] = [ExportFormat::Png, ExportFormat::Jpg, ExportFormat::Svg, ExportFormat::Pdf];

    /// The name in documents, which is also the file extension.
    pub fn name(self) -> &'static str {
        match self {
            ExportFormat::Png => "png",
            ExportFormat::Jpg => "jpg",
            ExportFormat::Svg => "svg",
            ExportFormat::Pdf => "pdf",
        }
    }

    pub fn from_name(name: &str) -> Option<ExportFormat> {
        Self::ALL.into_iter().find(|f| f.name() == name)
    }
}

/// An export setting saved with the node, Figma-style (2x PNG, 1x SVG, …).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPreset {
    pub scale: f64,
    pub format: ExportFormat,
}

pub fn default_true() -> bool {
    true
}
pub fn default_stroke_weight() -> f64 {
    1.0
}
/// The 2D canvas default, which every document before v4 was drawn with.
pub fn default_miter_limit() -> f64 {
    10.0
}
pub fn default_blend_mode() -> String {
    "normal".to_string()
}
pub fn default_font_family() -> String {
    "Hanken Grotesk".to_string()
}
pub fn default_text_align() -> String {
    "left".to_string()
}
pub fn default_text_valign() -> String {
    // Existing documents rendered text vertically centered; "middle"
    // keeps them pixel-identical.
    "middle".to_string()
}

/// Line height as a multiple of font size, where a text sets none.
pub const LINE_HEIGHT: f64 = 1.4;
fn default_line_height() -> f64 {
    LINE_HEIGHT
}
fn is_default_line_height(v: &f64) -> bool {
    *v == LINE_HEIGHT
}
pub const REGULAR: u16 = 400;
pub const BOLD: u16 = 700;
fn default_weight() -> u16 {
    REGULAR
}
fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}
fn is_regular(v: &u16) -> bool {
    *v == REGULAR
}

/// How a text's box follows what is in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextFit {
    /// The box stays as it was drawn; longer text runs over its edge.
    #[default]
    Fixed,
    /// Lines wrap at the width, and the box is as tall as the lines.
    Height,
    /// Lines never wrap, and the box is as large as the text.
    Width,
}

/// A soft copy of a layer's outline: under it, or inside its edge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shadow {
    #[serde(default)]
    pub inner: bool,
    pub x: f64,
    pub y: f64,
    /// As in CSS: twice the standard deviation of the blur.
    pub blur: f64,
    #[serde(default)]
    pub spread: f64,
    pub color: String,
    pub opacity: f64,
}

/// CSS blend modes shared by canvas (globalCompositeOperation) and SVG
/// (mix-blend-mode). "normal" maps to canvas "source-over".
pub const BLEND_MODES: [&str; 16] = [
    "normal",
    "multiply",
    "screen",
    "overlay",
    "darken",
    "lighten",
    "color-dodge",
    "color-burn",
    "hard-light",
    "soft-light",
    "difference",
    "exclusion",
    "hue",
    "saturation",
    "color",
    "luminosity",
];

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub id: u32,
    #[serde(default)]
    pub uid: Uid,
    pub name: String,
    pub kind: NodeKind,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Rotation in degrees, clockwise, about the node's center; x/y/w/h
    /// stay the unrotated local box. Containers (groups, bools) and paths
    /// never store one — rotating them cascades to children or bakes into
    /// anchors, so all stored geometry remains world-true.
    #[serde(default)]
    pub rotation: f64,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
    pub fills: Vec<Paint>,
    #[serde(default)]
    pub strokes: Vec<Paint>,
    #[serde(default = "default_stroke_weight")]
    pub stroke_weight: f64,
    #[serde(default)]
    pub stroke_cap: StrokeCap,
    #[serde(default)]
    pub stroke_join: StrokeJoin,
    #[serde(default = "default_miter_limit")]
    pub miter_limit: f64,
    /// Alternating dash and gap lengths; empty draws a solid stroke.
    #[serde(default)]
    pub dashes: Vec<f64>,
    #[serde(default)]
    pub dash_offset: f64,
    pub opacity: f64,
    #[serde(default = "default_blend_mode")]
    pub blend_mode: String,
    pub corner_radius: f64,
    /// A radius for each corner, clockwise from the top left, instead of
    /// `corner_radius`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_radii: Option<[f64; 4]>,
    /// Drawn in order: the first one is furthest from the layer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shadows: Vec<Shadow>,
    /// Blurs the layer itself. As in shadows, twice the standard deviation.
    #[serde(default, skip_serializing_if = "is_default")]
    pub blur: f64,
    pub text: String,
    pub font_size: f64,
    #[serde(default = "default_font_family")]
    pub font_family: String,
    #[serde(default = "default_weight", skip_serializing_if = "is_regular")]
    pub font_weight: u16,
    /// As a multiple of the font size.
    #[serde(default = "default_line_height", skip_serializing_if = "is_default_line_height")]
    pub line_height: f64,
    /// Extra room after every character, as a multiple of the font size.
    #[serde(default, skip_serializing_if = "is_default")]
    pub letter_spacing: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub text_fit: TextFit,
    #[serde(default = "default_text_align")]
    pub text_align: String,
    #[serde(default = "default_text_valign")]
    pub text_valign: String,
    /// Content hash of an uploaded asset (image nodes only); the bytes
    /// live in R2 and the browser keeps decoded elements in a JS cache.
    #[serde(default)]
    pub image: String,
    /// Bezier anchors (path nodes only). x/y/w/h is the derived bounding
    /// box of the flattened curve.
    #[serde(default)]
    pub points: Vec<Anchor>,
    #[serde(default)]
    pub closed: bool,
    /// Additional contours, filled together with `points` under
    /// `fill_rule`. They are closed unless listed in `open_inner`.
    #[serde(default)]
    pub inner: Vec<Vec<Anchor>>,
    /// Indices into `inner` of the contours that are open.
    #[serde(default)]
    pub open_inner: Vec<usize>,
    #[serde(default)]
    pub fill_rule: FillRule,
    /// Styled runs in `text` (text nodes only).
    #[serde(default)]
    pub spans: Vec<Span>,
    /// Master component id (instance nodes only).
    #[serde(default)]
    pub component: u32,
    /// Boolean operation (bool nodes only): "union", "subtract",
    /// "intersect".
    #[serde(default)]
    pub bool_op: String,
    #[serde(default)]
    pub export_presets: Vec<ExportPreset>,
    #[serde(default)]
    pub children: Vec<Node>,
}

/// Rotates a point around a pivot by `deg` degrees (clockwise, matching
/// canvas y-down coordinates).
pub fn rotate_point(x: f64, y: f64, cx: f64, cy: f64, deg: f64) -> (f64, f64) {
    let (sin, cos) = deg.to_radians().sin_cos();
    (cx + (x - cx) * cos - (y - cy) * sin, cy + (x - cx) * sin + (y - cy) * cos)
}

/// Scales radii down together until neighbours fit along every side.
pub fn fit_radii(r: [f64; 4], w: f64, h: f64) -> [f64; 4] {
    let r = r.map(|v| v.max(0.0));
    let sides = [(r[0] + r[1], w), (r[2] + r[3], w), (r[1] + r[2], h), (r[3] + r[0], h)];
    let k = sides.iter().filter(|(sum, _)| *sum > 0.0).map(|(sum, side)| side.max(0.0) / sum).fold(1.0, f64::min);
    r.map(|v| v * k)
}

impl Node {
    /// An empty, unpainted node with every property at its default.
    pub fn new(id: u32, name: String, kind: NodeKind) -> Node {
        Node {
            id,
            uid: Uid::random(),
            name,
            kind,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            rotation: 0.0,
            visible: true,
            locked: false,
            fills: Vec::new(),
            strokes: Vec::new(),
            stroke_weight: default_stroke_weight(),
            stroke_cap: StrokeCap::default(),
            stroke_join: StrokeJoin::default(),
            miter_limit: default_miter_limit(),
            dashes: Vec::new(),
            dash_offset: 0.0,
            opacity: 1.0,
            blend_mode: default_blend_mode(),
            corner_radius: 0.0,
            corner_radii: None,
            shadows: Vec::new(),
            blur: 0.0,
            text: String::new(),
            font_size: 16.0,
            font_family: default_font_family(),
            font_weight: REGULAR,
            line_height: LINE_HEIGHT,
            letter_spacing: 0.0,
            text_fit: TextFit::default(),
            text_align: default_text_align(),
            text_valign: default_text_valign(),
            image: String::new(),
            points: Vec::new(),
            closed: false,
            inner: Vec::new(),
            open_inner: Vec::new(),
            fill_rule: FillRule::default(),
            spans: Vec::new(),
            component: 0,
            bool_op: String::new(),
            export_presets: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Every contour of a path node, with whether it is closed.
    pub fn contours(&self) -> impl Iterator<Item = (&Vec<Anchor>, bool)> {
        let inner = self.inner.iter().enumerate();
        std::iter::once((&self.points, self.closed))
            .chain(inner.map(|(i, c)| (c, !self.open_inner.contains(&i))))
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// Corner radii clockwise from the top left, made to fit the box.
    pub fn radii(&self) -> [f64; 4] {
        fit_radii(self.corner_radii.unwrap_or([self.corner_radius; 4]), self.w, self.h)
    }

    /// The node's corners in world space (rotation applied), clockwise
    /// from the local top-left.
    pub fn world_corners(&self) -> [(f64, f64); 4] {
        let (cx, cy) = self.center();
        [
            (self.x, self.y),
            (self.x + self.w, self.y),
            (self.x + self.w, self.y + self.h),
            (self.x, self.y + self.h),
        ]
        .map(|(px, py)| rotate_point(px, py, cx, cy, self.rotation))
    }

    /// World axis-aligned bounding box (x, y, x2, y2) of the rotated box.
    pub fn world_aabb(&self) -> (f64, f64, f64, f64) {
        if self.rotation == 0.0 {
            return (self.x, self.y, self.x + self.w, self.y + self.h);
        }
        let c = self.world_corners();
        (
            c.iter().map(|p| p.0).fold(f64::MAX, f64::min),
            c.iter().map(|p| p.1).fold(f64::MAX, f64::min),
            c.iter().map(|p| p.0).fold(f64::MIN, f64::max),
            c.iter().map(|p| p.1).fold(f64::MIN, f64::max),
        )
    }

    /// Whether a world point falls inside the (rotated) box.
    pub fn contains(&self, px: f64, py: f64) -> bool {
        let (px, py) = if self.rotation != 0.0 {
            let (cx, cy) = self.center();
            rotate_point(px, py, cx, cy, -self.rotation)
        } else {
            (px, py)
        };
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    /// AABB overlap against the node's world bounding box (a rotated
    /// node tests by its visual extents, not its local box).
    pub fn intersects(&self, x: f64, y: f64, w: f64, h: f64) -> bool {
        let (bx, by, bx2, by2) = self.world_aabb();
        bx < x + w && bx2 > x && by < y + h && by2 > y
    }
}

