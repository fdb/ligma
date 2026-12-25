use ligma_editor::Engine;
use ligma_render::svg::NoWrap;
use serde_json::{json, Value};

const ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20">
    <rect x="2" y="2" width="16" height="16"/><path d="M5 10h10" stroke="red" stroke-dasharray="2 1"/></svg>"#;

fn scene(e: &Engine) -> Value {
    serde_json::from_str(&e.scene()).unwrap()
}

#[test]
fn import_is_one_undo_step_and_centers_the_page() {
    let mut e = Engine::new();
    let done = e.import_svg(ICON, "icon", 100.0, 50.0, &mut NoWrap).unwrap();
    let s = scene(&e);
    let n = &s["nodes"][0];
    assert_eq!((&n["name"], &n["kind"], &s["selection"]), (&json!("icon"), &json!("group"), &json!([done.id])));
    assert_eq!((&n["x"], &n["y"]), (&json!(92.0), &json!(42.0)));
    assert_eq!(n["children"][0]["name"], "Rectangle 1");
    assert_eq!(n["children"][1]["dashes"], json!([2.0, 1.0]));
    e.undo();
    assert_eq!(scene(&e)["nodes"], json!([]));
    e.redo();
    assert_eq!(scene(&e)["nodes"].as_array().unwrap().len(), 1);
}

#[test]
fn import_lands_in_the_frame_under_it() {
    let mut e = Engine::new();
    e.set_tool("frame");
    e.pointer_down(0.0, 0.0, false, false, false);
    e.pointer_move(200.0, 200.0, false, false);
    e.pointer_up();
    e.import_svg(ICON, "icon", 100.0, 100.0, &mut NoWrap).unwrap();
    let s = scene(&e);
    assert_eq!(s["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(s["nodes"][0]["children"][0]["name"], "icon");
}

#[test]
fn a_failed_import_changes_nothing() {
    let mut e = Engine::new();
    let before = (e.doc_generation(), e.to_json());
    assert!(e.import_svg("nope", "x", 0.0, 0.0, &mut NoWrap).is_err());
    assert!(e.import_svg("<svg xmlns='http://www.w3.org/2000/svg'/>", "x", 0.0, 0.0, &mut NoWrap).is_err());
    assert_eq!(before, (e.doc_generation(), e.to_json()));
}

fn corners(points: [[i32; 2]; 3]) -> Value {
    points.map(|[x, y]| json!({"x": x, "y": y, "hxIn": x, "hyIn": y, "hxOut": x, "hyOut": y})).to_vec().into()
}

#[test]
fn version_3_documents_open_looking_the_same() {
    // A document as v3 saved it: none of the v4 fields exist.
    let node = json!({
        "id": 1, "name": "Path 1", "kind": "path", "x": 0.0, "y": 0.0, "w": 40.0, "h": 40.0,
        "rotation": 0.0, "visible": true, "locked": false,
        "fills": [{"color": "#ff0000", "opacity": 1.0, "kind": "linear", "angle": 90.0,
                   "stops": [{"position": 0.0, "color": "#ff0000"}, {"position": 1.0, "color": "#ffffff"}]}],
        "strokes": [{"color": "#000000", "opacity": 1.0, "kind": "solid", "stops": [], "angle": 0.0}],
        "strokeWeight": 2.0, "opacity": 1.0, "blendMode": "normal", "cornerRadius": 0.0, "text": "",
        "fontSize": 16.0, "fontFamily": "Hanken Grotesk", "textAlign": "left", "textValign": "middle",
        "image": "", "closed": true, "component": 0, "boolOp": "", "exportPresets": [], "children": [], "spans": [],
        "points": (corners([[0, 0], [40, 0], [40, 40]])),
        "inner": [corners([[10, 10], [20, 10], [20, 20]])],
    });
    let mut e = Engine::new();
    assert!(e.load_json(&json!({"version": 3, "nodes": [node], "next_id": 2}).to_string()));
    let n = &scene(&e)["nodes"][0];
    // What the canvas did before these could be chosen.
    assert_eq!(n["fillRule"], "evenodd");
    assert_eq!((&n["strokeCap"], &n["strokeJoin"], &n["miterLimit"]), (&json!("butt"), &json!("miter"), &json!(10.0)));
    assert_eq!((&n["dashes"], &n["openInner"]), (&json!([]), &json!([])));
    let saved: Value = serde_json::from_str(&e.to_json()).unwrap();
    assert_eq!(saved["version"], 7);
    let mut again = Engine::new();
    assert!(again.load_json(&saved.to_string()));
    assert_eq!(scene(&again)["nodes"], scene(&e)["nodes"]);
}

#[test]
fn stroke_styles_are_validated() {
    let mut e = Engine::new();
    let id = e.import_svg(ICON, "icon", 0.0, 0.0, &mut NoWrap).unwrap().id + 2;
    e.set_stroke_style(id, "cap", "round");
    e.set_stroke_style(id, "join", "bevel");
    e.set_stroke_style(id, "dashes", "3, 1.5");
    for (field, bad) in [("cap", "pointy"), ("dashes", "0 0"), ("dashes", "-1"), ("dashes", "a"), ("nope", "round")] {
        e.set_stroke_style(id, field, bad);
    }
    let s = scene(&e);
    let n = &s["nodes"][0]["children"][1];
    assert_eq!((&n["strokeCap"], &n["strokeJoin"], &n["dashes"]), (&json!("round"), &json!("bevel"), &json!([3.0, 1.5])));
    e.set_stroke_style(id, "dashes", "");
    assert_eq!(scene(&e)["nodes"][0]["children"][1]["dashes"], json!([]));
}

#[test]
fn outlining_a_stroke_keeps_every_line() {
    let mut e = Engine::new();
    let svg = r#"<svg viewBox="0 0 20 20"><path d="M2 5H18M2 15H18" stroke="black" stroke-width="2"/></svg>"#;
    e.import_svg(svg, "lines", 10.0, 10.0, &mut NoWrap).unwrap();
    e.outline_stroke();
    let s = scene(&e);
    let filled = s["nodes"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(filled["inner"].as_array().unwrap().len(), 1);
}

#[test]
fn pages_land_together_in_free_space_and_in_view() {
    use ligma_render::{Node, NodeKind};
    let page = |x: f64, name: &str| {
        let text = Node { x: x + 10.0, text: "Hi".into(), ..Node::new(0, String::new(), NodeKind::Text) };
        Node { x, w: 100.0, h: 50.0, children: vec![text], ..Node::new(0, name.into(), NodeKind::Frame) }
    };
    let mut e = Engine::new();
    let ids = e.import_pages(vec![page(0.0, "")], "Poster", (0.0, 0.0), (800.0, 600.0)).unwrap();
    let s = scene(&e);
    assert_eq!((&s["nodes"][0]["name"], &s["nodes"][0]["children"][0]["name"]), (&json!("Poster"), &json!("Hi")));
    assert_eq!((&s["nodes"][0]["x"], &s["selection"]), (&json!(-50.0), &json!(ids)));

    // The same spot is taken now, so the next pages stand beside it.
    let ids = e.import_pages(vec![page(0.0, "Page 1"), page(180.0, "Page 2")], "Deck", (0.0, 0.0), (800.0, 600.0)).unwrap();
    assert_eq!(ids.len(), 2);
    let xs: Vec<f64> = e.nodes().iter().map(|n| n.x).collect();
    assert_eq!(xs, [-50.0, 90.0, 270.0]);
    let left = 90.0 * e.zoom() + e.pan().0;
    let right = 370.0 * e.zoom() + e.pan().0;
    assert!(left >= 0.0 && right <= 800.0, "{left} {right}");
    e.undo();
    assert_eq!(e.nodes().len(), 1);

    assert!(e.import_pages(vec![], "Empty", (0.0, 0.0), (800.0, 600.0)).is_err());
    let broken = Node { w: f64::NAN, ..page(0.0, "") };
    assert!(e.import_pages(vec![broken], "Broken", (0.0, 0.0), (800.0, 600.0)).is_err());
    assert_eq!(e.nodes().len(), 1);
}

#[test]
fn pages_are_chosen_by_typing_them() {
    use ligma_editor::{pages_text, parse_pages};
    for (typed, pages, short) in [
        ("1-3", vec![0, 1, 2], "1-3"),
        ("7, 1 – 2;2", vec![0, 1, 6], "1-2, 7"),
        ("9-", vec![8, 9], "9-10"),
        ("-2, 4-3,", vec![0, 1, 2, 3], "1-4"),
    ] {
        assert_eq!(parse_pages(typed, 10).unwrap(), pages, "{typed}");
        assert_eq!(pages_text(&pages), short);
    }
    for (typed, why) in [("", "at least one"), ("0", "1 to 10"), ("8-11", "1 to 10"), ("two", "“two”"), ("1-2-3", "“1-2-3”"), ("-", "such as")] {
        let e = parse_pages(typed, 10).unwrap_err();
        assert!(e.contains(why), "{typed}: {e}");
    }
    assert!(parse_pages("1-201", 5000).unwrap_err().contains("up to 200"));
    assert!(parse_pages("99999999999999999999999", 10).is_err());
}
