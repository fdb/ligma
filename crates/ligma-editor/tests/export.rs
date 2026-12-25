use ligma_editor::Engine;
use ligma_render::{Font, TextMeasure};

/// Every character is half its font size wide.
struct Mono;

impl TextMeasure for Mono {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        text.chars().count() as f64 * font.size * 0.5
    }
}

fn draw(e: &mut Engine, tool: &str, from: (f64, f64), to: (f64, f64)) -> u32 {
    e.set_tool(tool);
    e.pointer_down(from.0, from.1, false, false, false);
    e.pointer_move(to.0, to.1, false, false);
    e.pointer_up();
    let scene: serde_json::Value = serde_json::from_str(&e.scene()).unwrap();
    scene["selection"][0].as_u64().unwrap() as u32
}

#[test]
fn boolean_exports_at_the_svg_origin() {
    let mut e = Engine::new();
    let a = draw(&mut e, "rect", (300.0, 200.0), (400.0, 300.0));
    let b = draw(&mut e, "rect", (350.0, 200.0), (500.0, 300.0));
    e.select(a, false);
    e.select(b, true);
    e.boolean_selection("union");
    let scene: serde_json::Value = serde_json::from_str(&e.scene()).unwrap();
    let id = scene["selection"][0].as_u64().unwrap() as u32;
    let svg = e.export_svg(id, &mut Mono);
    let d = svg.split(r#"d=""#).nth(1).unwrap().split('"').next().unwrap();
    let nums: Vec<f64> = d.split_whitespace().filter_map(|t| t.parse().ok()).collect();
    assert!(nums.iter().all(|v| (-0.01..=200.01).contains(v)), "{d}");
}

#[test]
fn text_wraps_in_svg_without_being_drawn_first() {
    let mut e = Engine::new();
    let id = draw(&mut e, "text", (0.0, 0.0), (50.0, 100.0)); // six 16px chars wide
    e.set_text(id, "one two  three");
    let svg = e.export_svg(id, &mut Mono);
    let lines: Vec<&str> = svg
        .split("<text ")
        .skip(1)
        .map(|t| t.split('>').nth(1).unwrap().split("</text").next().unwrap())
        .collect();
    assert_eq!(lines, ["one", "two ", "three"]);
}
