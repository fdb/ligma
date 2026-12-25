//! SVG import, export, and the round trip between them.

use ligma_render::svg::export_svg;
use ligma_render::svg_import::{import_svg, SvgImport};
use ligma_render::*;

/// Every character is half its font size wide.
struct Mono;

impl TextMeasure for Mono {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        text.chars().count() as f64 * font.size * 0.5
    }
}

fn import(body: &str) -> SvgImport {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 100 100">{body}</svg>"#
    );
    import_svg(&svg, &mut Mono).unwrap()
}

/// Imports artwork that Ligma can hold completely.
fn one(body: &str) -> Node {
    let art = import(body);
    assert!(art.skipped.is_empty(), "{body}");
    art.node.unwrap()
}

fn skipped(body: &str) -> Vec<String> {
    import(body).skipped.iter().map(|s| s.what.to_string()).collect()
}

fn box_of(n: &Node) -> [f64; 4] {
    [n.x, n.y, n.w, n.h].map(|v| (v * 1e4).round() / 1e4)
}

/// Exports a layer and reads the result back.
fn round_trip(n: &Node) -> Node {
    let mut root = [n.clone()];
    root[0].id = 1000;
    let svg = export_svg(&root, 1000, &mut Mono).unwrap();
    let art = import_svg(&svg, &mut Mono).unwrap();
    assert!(art.skipped.is_empty(), "{svg}");
    art.node.unwrap()
}

/// Compares everything but ids, to a thousandth.
fn assert_same(a: &Node, b: &Node) {
    fn clean(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Number(n) => *v = ((n.as_f64().unwrap() * 1e3).round() as i64).into(),
            serde_json::Value::Array(a) => a.iter_mut().for_each(clean),
            serde_json::Value::Object(o) => {
                o.remove("id");
                o.remove("uid");
                o.values_mut().for_each(clean);
            }
            _ => {}
        }
    }
    let json = |n: &Node| {
        let mut v = serde_json::to_value(n).unwrap();
        clean(&mut v);
        serde_json::to_string_pretty(&v).unwrap()
    };
    let (a, b) = (json(a), json(b));
    for (i, (a, b)) in a.lines().zip(b.lines()).enumerate() {
        assert_eq!(a, b, "line {i}");
    }
    assert_eq!(a.lines().count(), b.lines().count());
}

fn node(id: u32, kind: NodeKind, name: &str, [x, y, w, h]: [f64; 4]) -> Node {
    Node { x, y, w, h, ..Node::new(id, name.to_string(), kind) }
}

fn gradient(kind: &str, transform: Option<[f64; 6]>) -> Paint {
    let stop = |position, color: &str, opacity| GradientStop { position, color: color.into(), opacity };
    Paint {
        color: "#ff0000".into(),
        opacity: 0.5,
        kind: kind.into(),
        stops: vec![stop(0.0, "#ff0000", 1.0), stop(0.4, "#00ff00", 0.25), stop(1.0, "#0000ff", 1.0)],
        angle: 0.0,
        transform,
    }
}

// ----- round trips of our own export -----

#[test]
fn an_artboard_survives_the_round_trip() {
    let mut card = node(1, NodeKind::Rect, "Card & <shadow>", [10.0, 10.0, 40.0, 30.0]);
    card.corner_radius = 4.0;
    card.fills = vec![Paint::solid("#ffffff", 1.0), Paint::solid("#0ea5e9", 0.25)];
    card.strokes = vec![Paint::solid("#18181b", 0.8)];
    card.stroke_weight = 2.0;
    card.stroke_join = StrokeJoin::Bevel;
    card.dashes = vec![4.0, 2.0];
    card.dash_offset = 1.0;
    card.miter_limit = 4.0;
    card.opacity = 0.9;

    let mut dot = node(2, NodeKind::Ellipse, "Dot", [60.0, 20.0, 30.0, 10.0]);
    dot.rotation = 30.0;
    dot.fills = vec![gradient("linear", None)];
    dot.blend_mode = "multiply".into();

    let mut pair = node(3, NodeKind::Group, "Pair", [0.0; 4]);
    pair.children = vec![card, dot];
    let mut frame = node(4, NodeKind::Frame, "Artboard 1", [0.0, 0.0, 120.0, 80.0]);
    frame.fills = vec![Paint::solid("#fafafa", 1.0)];
    frame.children = vec![pair];
    tree::recompute_group_bounds(std::slice::from_mut(&mut frame));
    assert_same(&frame, &round_trip(&frame));
}

#[test]
fn open_and_closed_contours_survive_the_round_trip() {
    let mut p = one(
        r##"<path id="Mark" d="M10 10 H40 V40 Z M50 10 C60 0 70 20 80 10 M50 50 Q60 60 70 50 A5 5 0 0 0 60 40Z"
        fill="#ff0000" fill-rule="evenodd" stroke="#000000" stroke-linecap="round" stroke-linejoin="round"/>"##,
    );
    assert_eq!((p.closed, p.inner.len(), p.open_inner.clone()), (true, 2, vec![0]));
    // An export starts where the ink does.
    let (x, y, ..) = geometry::ink_bounds(&p).unwrap();
    tree::shift_subtree(&mut p, -x, -y);
    assert_same(&p, &round_trip(&p));
}

#[test]
fn placed_gradients_survive_the_round_trip() {
    for (kind, t) in [("linear", [0.5, 0.3, -0.2, 0.6, 0.1, 0.2]), ("radial", [0.6, 0.2, -0.1, 0.3, 0.5, 0.4])] {
        let mut r = node(1, NodeKind::Rect, "Sky", [0.0, 0.0, 80.0, 40.0]);
        r.fills = vec![gradient(kind, Some(t))];
        let back = round_trip(&r);
        let axis = |n: &Node| match gradient_axis(&n.fills[0], Bounds::of(n)).unwrap() {
            GradientAxis::Linear { x0, y0, x1, y1 } => vec![x0, y0, x1, y1],
            GradientAxis::Radial(m) => m.to_array().to_vec(),
        };
        let (a, b) = (axis(&r), axis(&back));
        assert!(a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-3), "{a:?} {b:?}");
        assert_eq!((back.fills[0].opacity, back.fills[0].stops[1].opacity), (0.5, 0.25));
    }
}

#[test]
fn styled_text_survives_the_round_trip() {
    let mut t = one(
        r##"<text x="50" y="40" font-family="Inter" font-size="10" fill="#111111" text-anchor="middle"
            >Hello <tspan font-weight="bold" fill="#ff0000">big</tspan> world</text>"##,
    );
    assert_eq!((t.text.as_str(), t.font_family.as_str()), ("Hello big world", "Inter"));
    assert_eq!((t.spans.len(), t.spans[0].start, t.spans[0].bold), (1, 6, true));
    let (x, y) = (t.x, t.y);
    tree::shift_subtree(&mut t, -x, -y);
    t.name = "Greeting".into();
    let back = round_trip(&t);
    assert_eq!((&back.name, &back.text, back.font_size), (&t.name, &t.text, t.font_size));
    assert_eq!(serde_json::to_value(&back.spans).unwrap(), serde_json::to_value(&t.spans).unwrap());
}

#[test]
fn text_settings_survive_the_round_trip() {
    let mut t = one(r##"<text y="40" font-size="10" font-weight="300" letter-spacing="0.1em"
        >Light <tspan font-weight="900">heavy</tspan></text>"##);
    assert_eq!((t.font_weight, t.letter_spacing, t.spans[0].weight), (300, 0.1, 900));
    let (x, y) = (t.x, t.y);
    tree::shift_subtree(&mut t, -x, -y);
    let back = round_trip(&t);
    assert_eq!((back.font_weight, back.letter_spacing, back.spans[0].weight), (300, 0.1, 900));
}

#[test]
fn effects_are_written_as_a_filter_with_room_around_it() {
    let mut r = node(1, NodeKind::Rect, "Card", [0.0, 0.0, 100.0, 60.0]);
    r.fills = vec![Paint::solid("#ffffff", 1.0)];
    r.corner_radii = Some([20.0, 0.0, 5.0, 0.0]);
    let shadow = Shadow { inner: false, x: 0.0, y: 10.0, blur: 20.0, spread: 0.0, color: "#102030".into(), opacity: 0.5 };
    r.shadows = vec![shadow.clone(), Shadow { inner: true, ..shadow }];
    let svg = export_svg(std::slice::from_ref(&r), 1, &mut Mono).unwrap();
    assert!(svg.contains(r#"viewBox="0 0 160 120""#), "{svg}");
    assert!(svg.contains(r#"filter="url(#"#) && svg.contains("<path"), "{svg}");
    assert_eq!(svg.matches("stdDeviation=\"10\"").count(), 2);
}

#[test]
fn exports_leave_room_for_strokes() {
    let line = one(r#"<path d="M10 50 H90" stroke="black" stroke-width="4" fill="none"/>"#);
    let svg = export_svg(&[Node { id: 1, ..line }], 1, &mut Mono).unwrap();
    assert!(svg.contains(r#"viewBox="0 0 84 4""#), "{svg}");
    // A sharp corner reaches further than half the stroke's width.
    let spike = one(r#"<path d="M20 90 L50 30 L80 90" stroke="black" stroke-width="10" fill="none"/>"#);
    let (_, top, _, _) = geometry::ink_bounds(&spike).unwrap();
    assert!((top - (30.0 - 5.0 * 5f64.sqrt())).abs() < 1e-6, "{top}");
}

// ----- other people's files -----

#[test]
fn moved_scaled_and_turned_shapes_stay_shapes() {
    let r = one(r#"<rect x="1" y="2" width="10" height="5" rx="1" transform="translate(10 20) scale(2)"/>"#);
    assert!(r.kind == NodeKind::Rect);
    assert_eq!((box_of(&r), r.corner_radius), ([12.0, 24.0, 20.0, 10.0], 2.0));
    let e = one(r#"<ellipse cx="50" cy="50" rx="20" ry="10" transform="rotate(30 50 50)"/>"#);
    assert!(e.kind == NodeKind::Ellipse);
    assert_eq!((box_of(&e), e.rotation.round()), ([30.0, 40.0, 40.0, 20.0], 30.0));
    let skewed = one(r#"<rect x="20" y="20" width="10" height="10" transform="skewX(30)"/>"#);
    assert!(skewed.kind == NodeKind::Path && skewed.closed);
}

#[test]
fn styles_cascade() {
    let n = one(
        r##"<style>/* c */ .a { fill: #00ff00; stroke: red !important } g > rect { fill-opacity: .5 }</style>
        <g fill="#0000ff" stroke-width="3" color="#123456">
          <rect class="a" x="20" y="20" width="10" height="10" fill="#999999" style="stroke: blue; stroke-linecap: round"/>
          <circle cx="50" cy="50" r="5" fill="currentColor"/>
        </g>"##,
    );
    let (rect, circle) = (&n.children[0], &n.children[1]);
    assert_eq!((rect.fills[0].color.as_str(), rect.fills[0].opacity), ("#00ff00", 0.5));
    assert_eq!((rect.strokes[0].color.as_str(), rect.stroke_weight), ("#ff0000", 3.0));
    assert!(rect.stroke_cap == StrokeCap::Round);
    assert_eq!(circle.fills[0].color, "#123456");
}

#[test]
fn a_rectangular_clip_becomes_a_frame() {
    let art = |clip: &str| {
        format!(
            r##"<defs><rect id="r" x="10" y="10" width="50" height="50"/><clipPath id="c">{clip}</clipPath></defs>
            <g clip-path="url(#c)"><circle cx="20" cy="20" r="30"/><circle cx="50" cy="50" r="30"/></g>"##
        )
    };
    for clip in [
        r##"<use xlink:href="#r"/>"##,
        r#"<path d="M10 10h50v50H10z"/>"#,
        r#"<rect width="25" height="25" transform="translate(10 10) scale(2)"/>"#,
    ] {
        let n = one(&art(clip));
        assert!(n.kind == NodeKind::Frame, "{clip}");
        assert_eq!((box_of(&n), n.children.len()), ([10.0, 10.0, 50.0, 50.0], 2));
    }
    // Frames have round corners, so a circle works too.
    let round = one(&art(r#"<circle cx="30" cy="30" r="9"/>"#));
    assert_eq!((box_of(&round), round.corner_radius), ([21.0, 21.0, 18.0, 18.0], 9.0));
    assert_eq!(skipped(&art(r#"<path d="M10 10L60 10L30 60Z"/>"#)).len(), 1);
}

#[test]
fn gradients_keep_their_place() {
    let n = one(
        r##"<linearGradient id="a"><stop offset="10%" stop-color="red"/><stop offset="1" stop-color="blue" stop-opacity=".5"/></linearGradient>
        <linearGradient id="b" xlink:href="#a" gradientUnits="userSpaceOnUse" x1="20" y1="0" x2="60" y2="0"/>
        <rect x="20" y="20" width="40" height="40" fill="url(#a)"/>
        <rect x="0" y="0" width="80" height="10" fill="url(#b)"/>"##,
    );
    let simple = &n.children[0].fills[0];
    assert!((simple.stops[0].position - 0.1).abs() < 1e-6 && simple.stops[1].opacity == 0.5);
    let placed = &n.children[1];
    let Some(GradientAxis::Linear { x0, x1, .. }) = gradient_axis(&placed.fills[0], Bounds::of(placed)) else {
        panic!("not linear")
    };
    assert!((x0 - 20.0).abs() < 1e-6 && (x1 - 60.0).abs() < 1e-6, "{x0} {x1}");
}

#[test]
fn a_placed_gradient_turns_with_its_path() {
    let mut n = one(
        r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x1="10" y1="0" x2="50" y2="0"><stop stop-color="red"/><stop offset="1"/></linearGradient>
        <path d="M0 0H80L80 20H0Z M5 5L9 5L9 9Z" fill="url(#g)"/>"##,
    );
    tree::rotate_subtree(&mut n, 0.0, 0.0, 90.0);
    let Some(GradientAxis::Linear { x0, y0, x1, y1 }) = gradient_axis(&n.fills[0], Bounds::of(&n)) else {
        panic!("not linear")
    };
    // The direction turned, and each end kept its place along it.
    assert!((x1 - x0).abs() < 1e-6 && (y0 - 10.0).abs() < 1e-6 && (y1 - 50.0).abs() < 1e-6, "{x0} {y0} {x1} {y1}");
}

#[test]
fn artwork_past_the_page_is_cut_off() {
    assert!(one(r#"<circle cx="100" cy="50" r="20"/>"#).kind == NodeKind::Frame);
    assert!(one(r#"<circle cx="50" cy="50" r="20"/>"#).kind == NodeKind::Ellipse);
}

#[test]
fn symbols_are_placed_where_they_are_used() {
    let n = one(
        r##"<symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10"/></symbol>
        <use href="#s" x="20" y="30" width="40" height="20"/>"##,
    );
    assert_eq!(box_of(&n), [30.0, 30.0, 20.0, 20.0]);
}

#[test]
fn embedded_images_are_named_by_content() {
    // A 2x1 GIF, shown whole inside a square.
    let gif = "R0lGODlhAgABAIAAAP8AAP///yH5BAAAAAAALAAAAAACAAEAAAICBAoAOw==";
    let art = import(&format!(r#"<image x="10" y="10" width="40" height="40" href="data:image/gif;base64,{gif}"/>"#));
    let n = art.node.unwrap();
    assert!(n.kind == NodeKind::Image);
    assert_eq!(box_of(&n), [10.0, 20.0, 40.0, 20.0]);
    assert_eq!((art.images.len(), art.images[0].mime.to_string()), (1, "image/gif".to_string()));
    assert_eq!(art.images[0].hash, n.image);
    assert_eq!(skipped(r#"<image width="9" height="9" href="https://example.com/a.png"/>"#).len(), 1);
}

#[test]
fn markup_copied_from_a_page_may_lack_namespaces() {
    let svg = r##"<svg viewBox="0 0 9 9"><defs><path id="p" d="M0 0L9 0L9 9z"/></defs><use xlink:href="#p"/></svg>"##;
    assert!(import_svg(svg, &mut Mono).unwrap().node.unwrap().kind == NodeKind::Path);
}

#[test]
fn hostile_files_are_survived() {
    // Each level doubles, for a billion layers in all.
    let mut bomb = String::from(r#"<rect id="n0" width="1" height="1"/>"#);
    for i in 1..31 {
        bomb += &format!(r##"<g id="n{i}"><use href="#n{p}"/><use href="#n{p}"/></g>"##, p = i - 1);
    }
    import(&bomb);
    import(r##"<g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g><use id="c" href="#c"/>"##);

    let huge = import(r#"<rect width="1e300" height="1"/><path d="M0 0 L1e999 5 L-1e200 3" stroke="red" stroke-width="1e300"/><path d="M0 0h9v9" stroke="red" stroke-miterlimit="1e999" stroke-dasharray="1e999"/>"#);
    let json = serde_json::to_string(&huge.node).unwrap();
    assert!(serde_json::from_str::<Option<Node>>(&json).is_ok(), "{json}");

    for bad in ["", "not svg", "<html/>", "<svg"] {
        assert!(import_svg(bad, &mut Mono).is_err(), "{bad}");
    }
    // Too deep to walk is an error or a partial result, never a crash.
    for depth in [500, 50_000] {
        let deep = format!("<svg>{}<rect width='1' height='1'/>{}</svg>", "<g>".repeat(depth), "</g>".repeat(depth));
        let _ = import_svg(&deep, &mut Mono);
    }
}

#[test]
fn deep_nesting_stays_within_what_a_document_can_hold() {
    let mut body = String::from(r#"<rect width="9" height="9"/>"#);
    for _ in 0..150 {
        body = format!(r#"<g opacity=".99">{body}<circle cx="50" cy="50" r="5"/></g>"#);
    }
    fn measure(n: &Node) -> (usize, usize) {
        let below = n.children.iter().map(measure).fold((0, 0), |a, b| (a.0.max(b.0), a.1 + b.1));
        (below.0 + 1, below.1 + n.children.is_empty() as usize)
    }
    let art = import(&body);
    let (depth, shapes) = measure(&art.node.unwrap());
    assert!(depth <= 42, "{depth}");
    assert_eq!(shapes, 151);
    assert_eq!(art.skipped[0].what, "groups nested too deeply");
}

#[test]
fn losses_are_reported() {
    for body in [
        r##"<filter id="x"><feGaussianBlur stdDeviation="2"/></filter><rect width="9" height="9" filter="url(#x)"/>"##,
        r##"<mask id="x"><rect width="5" height="5"/></mask><rect width="9" height="9" mask="url(#x)"/>"##,
        r##"<pattern id="x" width="2" height="2"><rect width="1" height="1"/></pattern><rect width="9" height="9" fill="url(#x)"/>"##,
        r##"<marker id="x"><path d="M0 0h1v1z"/></marker><path d="M0 0h9" stroke="red" marker-end="url(#x)"/>"##,
        r##"<path id="x" d="M0 0h9"/><text><textPath href="#x">a</textPath></text>"##,
    ] {
        assert!(!skipped(body).is_empty(), "{body}");
    }
}

// ----- the model -----

#[test]
fn non_zero_paths_hit_and_combine_as_they_look() {
    // Two contours winding the same way, so solid throughout.
    let d = "M0 0H40V40H0Z M10 10H30V30H10Z";
    let solid = one(&format!(r#"<path d="{d}"/>"#));
    let holed = one(&format!(r#"<path d="{d}" fill-rule="evenodd"/>"#));
    assert!(geometry::path_hit(&solid, 20.0, 20.0, 0.1));
    assert!(!geometry::path_hit(&holed, 20.0, 20.0, 0.1));
    // Winding the other way cuts a hole under either rule.
    let ring = one(r#"<path d="M0 0H40V40H0Z M10 10V30H30V10Z"/>"#);
    assert!(!geometry::path_hit(&ring, 20.0, 20.0, 0.1));
}
