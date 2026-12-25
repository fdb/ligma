//! Things a designer does all day, and what they count on while doing them.

use ligma_editor::{Engine, Mods};
use ligma_render::Node;

fn drag(e: &mut Engine, from: (f64, f64), to: (f64, f64)) {
    e.pointer_down(from.0, from.1, false, false, false);
    e.pointer_move((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0, false, true);
    e.pointer_move(to.0, to.1, false, true);
    e.pointer_up();
}

/// Draws a shape and returns its id.
fn draw(e: &mut Engine, tool: &str, from: (f64, f64), to: (f64, f64)) -> u32 {
    e.set_tool(tool);
    drag(e, from, to);
    e.selection()[0]
}

/// Three rectangles side by side, bottom to top.
fn three() -> (Engine, [u32; 3]) {
    let mut e = Engine::new();
    let ids = [0.0, 100.0, 200.0].map(|x| draw(&mut e, "rect", (x, 0.0), (x + 50.0, 50.0)));
    (e, ids)
}

fn order(nodes: &[Node]) -> Vec<u32> {
    nodes.iter().map(|n| n.id).collect()
}

struct Letters;
impl ligma_render::TextMeasure for Letters {
    fn text_width(&mut self, text: &str, font: &ligma_render::Font) -> f64 {
        text.chars().count() as f64 * font.size / 2.0
    }
}

#[test]
fn renaming_hiding_and_locking_can_be_undone() {
    let (mut e, [a, ..]) = three();
    let name = e.node(a).unwrap().name.clone();
    e.set_name(a, "Sun");
    e.set_visible(a, false);
    e.set_locked(a, true);
    e.add_export_preset(a);
    e.undo();
    assert!(e.node(a).unwrap().export_presets.is_empty());
    e.undo();
    assert!(!e.node(a).unwrap().locked);
    e.undo();
    assert!(e.node(a).unwrap().visible);
    e.undo();
    assert_eq!(e.node(a).unwrap().name, name);
    assert_eq!(e.nodes().len(), 3, "and nothing else goes with it");
}

#[test]
fn layers_keep_their_stacking_whatever_order_they_were_selected_in() {
    let (mut e, [a, b, c]) = three();
    e.set_selection(&[b, a]);
    e.bring_to_front();
    assert_eq!(order(e.nodes()), [c, a, b]);
    e.set_selection(&[b, c]);
    e.send_to_back();
    assert_eq!(order(e.nodes()), [c, b, a]);
    e.set_selection(&[a, c]);
    e.copy_selection();
    e.paste_clipboard();
    let xs: Vec<f64> = e.nodes()[3..].iter().map(|n| n.x).collect();
    assert_eq!(xs, [216.0, 16.0], "c is still below a");
}

#[test]
fn a_layer_selected_with_its_group_moves_once() {
    let (mut e, [a, b, _]) = three();
    e.set_selection(&[a, b]);
    e.group_selection();
    let g = e.selection()[0];
    e.set_selection(&[g, a]);
    e.nudge(10.0, 0.0);
    assert_eq!((e.node(a).unwrap().x, e.node(b).unwrap().x), (10.0, 110.0));
    e.copy_selection();
    e.paste_clipboard();
    assert_eq!(e.nodes().len(), 3, "one more group, and no loose copy");
}

const ICON: &str = r##"<svg viewBox="0 0 24 24"><rect x="3.5" y="3.25" width="1.5" height="17.5"/>
    <circle cx="12" cy="12" r="2.25"/></svg>"##;

#[test]
fn moving_an_icon_keeps_its_shape() {
    let mut e = Engine::new();
    e.import_svg(ICON, "icon", 100.0, 100.0, &mut Letters).unwrap();
    let before = e.nodes()[0].clone();
    let (x, y) = before.center();
    drag(&mut e, (x, y), (x + 40.3, y));
    let after = &e.nodes()[0];
    for (b, a) in before.children.iter().zip(&after.children) {
        assert_eq!((b.w, b.h), (a.w, a.h));
        assert!((a.x - b.x - (after.x - before.x)).abs() < 1e-9);
    }
    assert_eq!(after.x.fract(), 0.0, "it lands on whole pixels");
}

#[test]
fn escape_puts_a_drag_back() {
    let (mut e, [a, ..]) = three();
    let steps = e.doc_generation();
    e.pointer_down(25.0, 25.0, false, false, false);
    e.pointer_move(400.0, 300.0, false, true);
    e.cancel_drag();
    assert!(!e.dragging());
    assert_eq!((e.node(a).unwrap().x, e.selection()), (0.0, &[a][..]));
    e.pointer_move(500.0, 300.0, false, true);
    e.pointer_up();
    assert_eq!(e.node(a).unwrap().x, 0.0);
    assert_eq!(e.doc_generation(), steps, "nothing to save");
    // A shape being drawn goes away, and the tool stays.
    e.set_tool("rect");
    e.pointer_down(300.0, 300.0, false, false, false);
    e.pointer_move(400.0, 400.0, false, true);
    e.cancel_drag();
    assert_eq!((e.nodes().len(), e.tool()), (3, "rect"));
}

#[test]
fn a_turned_layer_resizes_along_its_own_sides() {
    let mut e = Engine::new();
    let id = draw(&mut e, "rect", (100.0, 100.0), (200.0, 140.0));
    e.set_field(id, "rotation", 90.0);
    // Now 40 wide and 100 tall around (150, 120): from (130, 70) to (170, 170).
    drag(&mut e, (150.0, 170.0), (150.0, 190.0));
    let n = e.node(id).unwrap();
    assert_eq!((n.w.round(), n.h.round(), n.rotation), (120.0, 40.0, 90.0));
    let (x, y, x2, y2) = n.world_aabb();
    assert_eq!([x, y, x2, y2].map(f64::round), [130.0, 70.0, 170.0, 190.0], "the other end stays put");
}

#[test]
fn a_click_that_slips_a_little_moves_nothing() {
    let (mut e, [a, ..]) = three();
    e.pointer_down(25.0, 25.0, false, false, false);
    e.pointer_move(26.0, 27.0, false, false);
    e.pointer_up();
    assert_eq!((e.node(a).unwrap().x, e.node(a).unwrap().y), (0.0, 0.0));
}

#[test]
fn alt_draws_and_resizes_from_the_center() {
    let alt = Mods { alt: true, ..Mods::default() };
    let mut e = Engine::new();
    e.set_tool("ellipse");
    e.pointer_down(100.0, 100.0, false, false, false);
    e.pointer_move_with(130.0, 120.0, alt);
    e.pointer_up();
    let boxed = |e: &Engine| e.selected().map(|n| (n.x, n.y, n.w, n.h)).unwrap();
    assert_eq!(boxed(&e), (70.0, 80.0, 60.0, 40.0));
    e.pointer_down(130.0, 100.0, false, false, false);
    e.pointer_move_with(140.0, 100.0, alt);
    e.pointer_up();
    assert_eq!(boxed(&e), (60.0, 80.0, 80.0, 40.0));
}

#[test]
fn drawing_lines_up_with_the_neighbours() {
    let mut e = Engine::new();
    draw(&mut e, "rect", (100.0, 100.0), (200.0, 180.0));
    e.set_tool("rect");
    e.pointer_down(303.0, 97.0, false, false, false);
    e.pointer_move(400.0, 183.0, false, false);
    e.pointer_up();
    let n = e.selected().unwrap();
    assert_eq!((n.y, n.h), (100.0, 80.0));
}

#[test]
fn the_keyboard_and_ctrl_reach_into_groups() {
    let (mut e, [a, b, c]) = three();
    e.set_selection(&[a, b]);
    e.group_selection();
    let g = e.selection()[0];
    assert!(e.select_children());
    assert_eq!(e.selection(), [a, b]);
    assert!(!e.select_children(), "nothing further in");
    assert!(e.select_parent());
    assert_eq!(e.selection(), [g]);
    assert!(e.select_sibling(true));
    assert_eq!(e.selection(), [c], "down from the bottom goes around");
    assert!(e.select_sibling(true));
    assert_eq!(e.selection(), [g]);
    let click = |e: &mut Engine, x: f64, ctrl: bool| {
        e.pointer_down(x, 25.0, false, false, ctrl);
        e.pointer_up();
        e.selection().to_vec()
    };
    assert_eq!(click(&mut e, 25.0, false), [g]);
    assert_eq!(click(&mut e, 25.0, true), [a]);
    assert_eq!(click(&mut e, 125.0, false), [b], "its neighbour is now one click away");
    assert_eq!(click(&mut e, 225.0, false), [c]);
    assert_eq!(click(&mut e, 125.0, false), [g]);
}

#[test]
fn layers_step_past_one_neighbour_at_a_time() {
    let (mut e, [a, b, c]) = three();
    e.set_selection(&[b, a]);
    e.bring_forward();
    assert_eq!(order(e.nodes()), [c, a, b]);
    e.bring_forward();
    assert_eq!(order(e.nodes()), [c, a, b], "already on top");
    e.send_backward();
    assert_eq!(order(e.nodes()), [a, b, c]);
}

#[test]
fn duplicating_a_placed_copy_repeats_the_distance() {
    let mut e = Engine::new();
    draw(&mut e, "rect", (0.0, 0.0), (50.0, 50.0));
    e.pointer_down(25.0, 25.0, false, true, false);
    e.pointer_move(95.0, 25.0, false, true);
    e.pointer_up();
    e.duplicate_selection();
    e.duplicate_selection();
    let xs: Vec<f64> = e.nodes().iter().map(|n| n.x).collect();
    assert_eq!(xs, [0.0, 70.0, 140.0, 210.0]);
}

#[test]
fn a_duplicated_frame_lands_beside_the_others() {
    let mut e = Engine::new();
    let a = draw(&mut e, "frame", (0.0, 0.0), (300.0, 500.0));
    draw(&mut e, "frame", (340.0, 0.0), (640.0, 500.0));
    e.select(a, false);
    e.duplicate_selection();
    let n = e.selected().unwrap();
    assert_eq!((n.x, n.y), (680.0, 0.0));
}

#[test]
fn paste_in_place_puts_layers_back_where_they_were() {
    let mut e = Engine::new();
    let frame = draw(&mut e, "frame", (0.0, 0.0), (300.0, 300.0));
    draw(&mut e, "rect", (20.0, 30.0), (80.0, 90.0));
    e.cut_selection();
    e.paste_in_place();
    let n = e.selected().unwrap();
    assert_eq!((n.x, n.y), (20.0, 30.0));
    assert_eq!(e.parent(n.id).unwrap().id, frame);
}

#[test]
fn a_look_is_carried_to_other_layers_in_one_step() {
    let (mut e, [a, b, c]) = three();
    e.update_paint(a, "fills", 0, "#ff0000", 0.5);
    e.set_field(a, "cornerRadius", 8.0);
    e.select(a, false);
    e.copy_style();
    e.set_selection(&[b, c]);
    e.paste_style();
    for id in [b, c] {
        let n = e.node(id).unwrap();
        assert_eq!((n.fills[0].color.as_str(), n.corner_radius, n.w), ("#ff0000", 8.0, 50.0));
    }
    e.undo();
    assert_eq!(e.node(c).unwrap().corner_radius, 0.0);
    e.together(|e| [b, c].iter().for_each(|&id| e.set_field(id, "opacity", 0.5)));
    e.undo();
    assert_eq!((e.node(b).unwrap().opacity, e.node(c).unwrap().opacity), (1.0, 1.0));
}

#[test]
fn alt_shows_how_far_apart_layers_are() {
    let (mut e, [a, ..]) = three();
    e.select(a, false);
    e.pointer_move_with(125.0, 25.0, Mods { alt: true, ..Mods::default() });
    assert_eq!(e.measured(), [50.0]);
    e.pointer_move(125.0, 25.0, false, false);
    assert!(e.measured().is_empty());
    let mut e = Engine::new();
    draw(&mut e, "frame", (0.0, 0.0), (300.0, 300.0));
    draw(&mut e, "rect", (20.0, 30.0), (100.0, 100.0));
    e.pointer_move_with(250.0, 250.0, Mods { alt: true, ..Mods::default() });
    assert_eq!(e.measured(), [20.0, 200.0, 30.0, 200.0], "left, right, top and bottom of its frame");
}

#[test]
fn flipping_mirrors_shapes_and_twice_changes_nothing() {
    let (mut e, [a, b, c]) = three();
    e.set_field(a, "radiusTopLeft", 10.0);
    e.set_field(b, "rotation", 30.0);
    e.select_all();
    let before = e.nodes().to_vec();
    e.flip_selection(true);
    let n = |e: &Engine, id| e.node(id).unwrap().clone();
    assert_eq!((n(&e, a).x, n(&e, c).x), (200.0, 0.0));
    assert_eq!(n(&e, a).corner_radii, Some([0.0, 10.0, 0.0, 0.0]));
    assert_eq!(n(&e, b).rotation, -30.0);
    e.flip_selection(true);
    let close = |x: &Node, y: &Node| (x.x - y.x).abs() < 1e-9 && x.rotation == y.rotation;
    assert!(e.nodes().iter().zip(&before).all(|(x, y)| close(x, y) && x.corner_radii == y.corner_radii));
    e.flip_selection(false);
    assert_eq!(n(&e, a).corner_radii, Some([0.0, 0.0, 0.0, 10.0]));
    e.undo();
    assert_eq!(n(&e, a).corner_radii, Some([10.0, 0.0, 0.0, 0.0]));
}

#[test]
fn texts_are_called_after_what_they_say_until_renamed() {
    let mut e = Engine::new();
    let id = draw(&mut e, "text", (0.0, 0.0), (90.0, 30.0));
    let name = |e: &Engine| e.node(id).unwrap().name.clone();
    assert_eq!(name(&e), "Text 1");
    e.set_text(id, "\n Hello there \nand more");
    assert_eq!(name(&e), "Hello there");
    e.set_text_styled(id, "Goodbye", "[]");
    assert_eq!(name(&e), "Goodbye");
    e.set_text(id, "");
    e.set_name(id, "Heading");
    e.set_text(id, "Welcome");
    assert_eq!(name(&e), "Heading");
}
