//! The SVG cascade: presentation attributes, style sheets and inline
//! styles, resolved to the properties the document model can hold.

use std::collections::HashMap;

use super::XmlNode;
use crate::model::*;
use svgtypes::Color;

/// Specified values by property name.
pub type Props = HashMap<String, String>;

/// Everything read from presentation attributes. Other attributes, like
/// `width` or `x`, are geometry and never come from a style sheet here.
const PRESENTATION: [&str; 44] = [
    "alignment-baseline",
    "baseline-shift",
    "clip-path",
    "clip-rule",
    "color",
    "display",
    "dominant-baseline",
    "fill",
    "fill-opacity",
    "fill-rule",
    "filter",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-variant",
    "font-weight",
    "letter-spacing",
    "marker",
    "marker-end",
    "marker-mid",
    "marker-start",
    "mask",
    "opacity",
    "overflow",
    "paint-order",
    "stop-color",
    "stop-opacity",
    "stroke",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-width",
    "text-anchor",
    "text-decoration",
    "transform",
    "transform-origin",
    "vector-effect",
    "visibility",
    "word-spacing",
    "writing-mode",
];

/// A fill or stroke before gradients are resolved.
#[derive(Clone, PartialEq)]
pub enum Ink {
    None,
    Color(Color),
    /// `url(#id)`, with the color to use when that can't be painted.
    Server(String, Option<Color>),
}

/// Inherited properties, computed.
#[derive(Clone)]
pub struct Style {
    pub color: Color,
    pub fill: Ink,
    pub fill_opacity: f64,
    pub fill_rule: FillRule,
    pub clip_rule: FillRule,
    pub stroke: Ink,
    pub stroke_opacity: f64,
    pub stroke_width: f64,
    pub cap: StrokeCap,
    pub join: StrokeJoin,
    pub miter_limit: f64,
    pub dashes: Vec<f64>,
    pub dash_offset: f64,
    pub hidden: bool,
    pub markers: bool,
    pub stroke_first: bool,
    pub family: String,
    pub size: f64,
    /// CSS weight, 100 to 900.
    pub weight: u32,
    /// Letter spacing in user units.
    pub tracking: f64,
    pub italic: bool,
    pub anchor: Anchoring,
    /// Baseline shift as a fraction of the font size.
    pub baseline: f64,
    pub spacing: bool,
    pub decoration: bool,
    pub vertical: bool,
    pub small_caps: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Anchoring {
    Start,
    Middle,
    End,
}

impl Default for Style {
    fn default() -> Style {
        Style {
            color: Color::black(),
            fill: Ink::Color(Color::black()),
            fill_opacity: 1.0,
            fill_rule: FillRule::NonZero,
            clip_rule: FillRule::NonZero,
            stroke: Ink::None,
            stroke_opacity: 1.0,
            stroke_width: 1.0,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: 4.0,
            dashes: Vec::new(),
            dash_offset: 0.0,
            hidden: false,
            markers: false,
            stroke_first: false,
            family: String::new(),
            size: 16.0,
            weight: 400,
            tracking: 0.0,
            italic: false,
            anchor: Anchoring::Start,
            baseline: 0.0,
            spacing: false,
            decoration: false,
            vertical: false,
            small_caps: false,
        }
    }
}

struct Matcher<'a, 'i>(XmlNode<'a, 'i>);

impl simplecss::Element for Matcher<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.0.parent_element().map(Matcher)
    }
    fn prev_sibling_element(&self) -> Option<Self> {
        self.0.prev_sibling_element().map(Matcher)
    }
    fn has_local_name(&self, name: &str) -> bool {
        self.0.tag_name().name() == name
    }
    fn attribute_matches(&self, name: &str, op: simplecss::AttributeOperator<'_>) -> bool {
        self.0.attribute(name).is_some_and(|v| op.matches(v))
    }
    fn pseudo_class_matches(&self, class: simplecss::PseudoClass<'_>) -> bool {
        matches!(class, simplecss::PseudoClass::FirstChild) && self.0.prev_sibling_element().is_none()
    }
}

/// An element's own specified properties, in cascade order.
pub fn specified(el: XmlNode, sheet: &simplecss::StyleSheet) -> Props {
    let mut props = Props::new();
    for a in el.attributes() {
        if a.namespace().is_none() && PRESENTATION.contains(&a.name()) {
            set(&mut props, a.name(), a.value());
        }
    }
    let mut important = Vec::new();
    let inline = simplecss::DeclarationTokenizer::from(el.attribute("style").unwrap_or(""));
    let matching = sheet.rules.iter().filter(|r| r.selector.matches(&Matcher(el)));
    for d in matching.flat_map(|r| r.declarations.iter().copied()).chain(inline) {
        if d.important {
            important.push(d);
        } else {
            set(&mut props, d.name, d.value);
        }
    }
    for d in important {
        set(&mut props, d.name, d.value);
    }
    props
}

fn set(props: &mut Props, name: &str, value: &str) {
    let value = value.trim();
    match name {
        "font" => {
            let Ok(f) = svgtypes::FontShorthand::from_str(value) else { return };
            set(props, "font-size", f.font_size);
            set(props, "font-family", f.font_family);
            set(props, "font-style", f.font_style.unwrap_or("normal"));
            set(props, "font-weight", f.font_weight.unwrap_or("normal"));
        }
        "marker" => {
            for side in ["marker-start", "marker-mid", "marker-end"] {
                set(props, side, value);
            }
        }
        _ => {
            props.insert(name.to_string(), value.to_string());
        }
    }
}

/// A length in user units. `percent_of` is what 100% stands for.
pub fn length(value: &str, font_size: f64, percent_of: f64) -> Option<f64> {
    use std::str::FromStr;
    let l = svgtypes::Length::from_str(value.trim()).ok()?;
    let v = l.number * unit_scale(l.unit, font_size, percent_of);
    v.is_finite().then_some(v)
}

pub fn unit_scale(unit: svgtypes::LengthUnit, font_size: f64, percent_of: f64) -> f64 {
    use svgtypes::LengthUnit::*;
    match unit {
        None | Px => 1.0,
        Em => font_size,
        Ex => font_size / 2.0,
        In => 96.0,
        Cm => 96.0 / 2.54,
        Mm => 96.0 / 25.4,
        Pt => 96.0 / 72.0,
        Pc => 16.0,
        Percent => percent_of / 100.0,
    }
}

/// A number or percentage, clamped to 0..1.
pub fn unit_interval(value: &str) -> Option<f64> {
    use std::str::FromStr;
    let l = svgtypes::Length::from_str(value.trim()).ok()?;
    let v = match l.unit {
        svgtypes::LengthUnit::None => l.number,
        svgtypes::LengthUnit::Percent => l.number / 100.0,
        _ => return None,
    };
    Some(v.clamp(0.0, 1.0))
}

pub fn hex(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.red, c.green, c.blue)
}

pub fn alpha(c: Color) -> f64 {
    // Two decimals recover the opacity that 8 bits were rounded from.
    (f64::from(c.alpha) / 255.0 * 100.0).round() / 100.0
}

/// A color, or `None` when the value isn't one.
pub fn color(value: &str, current: Color) -> Option<Color> {
    use std::str::FromStr;
    if value.eq_ignore_ascii_case("currentcolor") {
        return Some(current);
    }
    Color::from_str(value).ok()
}

/// Computes an element's inherited style. `diagonal` is the viewport's
/// normalized diagonal, which percentages of stroke lengths refer to.
/// Values that can't be read are reported through `unknown`.
pub fn compute(parent: &Style, props: &Props, diagonal: f64, unknown: &mut dyn FnMut(&str)) -> Style {
    let mut s = parent.clone();
    // `inherit` is what a missing value already does here.
    let get = |name: &str| props.get(name).map(String::as_str).filter(|v| *v != "inherit");

    if let Some(v) = get("font-size") {
        s.size = match v {
            "xx-small" => 9.6,
            "x-small" => 12.0,
            "small" => 13.0,
            "medium" => 16.0,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            "smaller" => parent.size / 1.2,
            "larger" => parent.size * 1.2,
            _ => length(v, parent.size, parent.size).filter(|v| *v >= 0.0).unwrap_or(parent.size),
        };
    }
    if let Some(c) = get("color").and_then(|v| color(v, parent.color)) {
        s.color = c;
    }
    if let Some(v) = get("fill") {
        s.fill = ink(v, s.color, &parent.fill, unknown);
    }
    if let Some(v) = get("stroke") {
        s.stroke = ink(v, s.color, &parent.stroke, unknown);
    }
    let fraction = |name, old| get(name).and_then(unit_interval).unwrap_or(old);
    s.fill_opacity = fraction("fill-opacity", s.fill_opacity);
    s.stroke_opacity = fraction("stroke-opacity", s.stroke_opacity);
    let rule = |name, old| match get(name) {
        Some("evenodd") => FillRule::EvenOdd,
        Some("nonzero") => FillRule::NonZero,
        _ => old,
    };
    s.fill_rule = rule("fill-rule", s.fill_rule);
    s.clip_rule = rule("clip-rule", s.clip_rule);
    let size = s.size;
    let len = |name| get(name).and_then(|v| length(v, size, diagonal));
    if let Some(v) = len("stroke-width").filter(|v| *v >= 0.0) {
        s.stroke_width = v;
    }
    match get("stroke-linecap") {
        Some("butt") => s.cap = StrokeCap::Butt,
        Some("round") => s.cap = StrokeCap::Round,
        Some("square") => s.cap = StrokeCap::Square,
        _ => {}
    }
    match get("stroke-linejoin") {
        Some("round") => s.join = StrokeJoin::Round,
        Some("bevel") => s.join = StrokeJoin::Bevel,
        Some("miter" | "miter-clip" | "arcs") => s.join = StrokeJoin::Miter,
        _ => {}
    }
    if let Some(v) = get("stroke-miterlimit").and_then(|v| v.parse::<f64>().ok()).filter(|v| *v >= 1.0 && v.is_finite())
    {
        s.miter_limit = v;
    }
    if let Some(v) = get("stroke-dasharray") {
        let list: Result<Vec<f64>, _> = svgtypes::LengthListParser::from(v)
            .map(|l| l.map(|l| l.number * unit_scale(l.unit, size, diagonal)))
            .collect();
        s.dashes = list
            .ok()
            .filter(|l| l.iter().all(|d| *d >= 0.0 && d.is_finite()) && l.iter().sum::<f64>() > 0.0)
            .unwrap_or_default();
    }
    if let Some(v) = len("stroke-dashoffset") {
        s.dash_offset = v;
    }
    if let Some(v) = get("visibility") {
        s.hidden = matches!(v, "hidden" | "collapse");
    }
    for side in ["marker-start", "marker-mid", "marker-end"] {
        if let Some(v) = get(side) {
            s.markers = v != "none";
        }
    }
    if let Some(v) = get("paint-order") {
        s.stroke_first = v.starts_with("stroke") || v.starts_with("markers stroke");
    }
    if let Some(v) = get("font-family") {
        s.family = v.to_string();
    }
    if let Some(v) = get("font-weight") {
        s.weight = match v {
            "normal" => 400,
            "bold" => 700,
            "bolder" => if parent.weight < 600 { 700 } else { 900 },
            "lighter" => if parent.weight < 600 { 300 } else { 400 },
            _ => v.parse().unwrap_or(s.weight),
        };
    }
    if let Some(v) = get("font-style") {
        s.italic = v.starts_with("italic") || v.starts_with("oblique");
    }
    match get("text-anchor") {
        Some("start") => s.anchor = Anchoring::Start,
        Some("middle") => s.anchor = Anchoring::Middle,
        Some("end") => s.anchor = Anchoring::End,
        _ => {}
    }
    // How far below the anchor point the baseline sits for a typical font.
    if let Some(v) = get("dominant-baseline").or_else(|| get("alignment-baseline")) {
        s.baseline = match v {
            "middle" => 0.25,
            "central" => 0.35,
            "hanging" | "text-before-edge" | "text-top" => 0.8,
            "ideographic" | "text-after-edge" | "text-bottom" => -0.2,
            _ => 0.0,
        };
    }
    if let Some(v) = get("letter-spacing") {
        s.tracking = length(v, s.size, s.size).unwrap_or(0.0);
    }
    if let Some(v) = get("word-spacing") {
        s.spacing = v != "normal" && length(v, 16.0, 16.0) != Some(0.0);
    }
    if let Some(v) = get("text-decoration") {
        s.decoration = !v.starts_with("none");
    }
    if let Some(v) = get("font-variant").or_else(|| get("font-variant-caps")) {
        s.small_caps = v.contains("caps");
    }
    if let Some(v) = get("writing-mode") {
        s.vertical = v.starts_with("tb") || v.starts_with("vertical") || v.starts_with("sideways");
    }
    s
}

fn ink(v: &str, current: Color, inherited: &Ink, unknown: &mut dyn FnMut(&str)) -> Ink {
    use svgtypes::{Paint as P, PaintFallback as F};
    if v.eq_ignore_ascii_case("currentcolor") {
        return Ink::Color(current);
    }
    match P::from_str(v) {
        Ok(P::None) => Ink::None,
        Ok(P::Inherit) => inherited.clone(),
        Ok(P::CurrentColor) => Ink::Color(current),
        Ok(P::Color(c)) => Ink::Color(c),
        Ok(P::FuncIRI(id, fallback)) => Ink::Server(
            id.to_string(),
            match fallback {
                Some(F::Color(c)) => Some(c),
                Some(F::CurrentColor) => Some(current),
                Some(F::None) | None => None,
            },
        ),
        Ok(P::ContextFill | P::ContextStroke) | Err(_) => {
            unknown("colors in a notation Ligma can't read");
            inherited.clone()
        }
    }
}
