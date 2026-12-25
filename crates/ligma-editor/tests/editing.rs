//! Behavior the front ends rely on: undo limits, text edits, dirty tracking.

use ligma_editor::Engine;

fn text_doc() -> (Engine, u32) {
    let mut e = Engine::new();
    e.set_tool("text");
    e.pointer_down(10.0, 10.0, false, false, false);
    e.pointer_move(210.0, 60.0, false, false);
    e.pointer_up();
    let id = e.selection()[0];
    e.set_text(id, "hello world");
    (e, id)
}

fn bold(e: &Engine, id: u32) -> Vec<(usize, usize)> {
    e.node(id).unwrap().spans.iter().filter(|s| s.bold).map(|s| (s.start, s.len)).collect()
}

#[test]
fn styles_follow_their_characters_through_edits() {
    let (mut e, id) = text_doc();
    e.set_span_style(id, 6, 5, "bold", true); // "world"
    e.set_text(id, "oh hello world");
    assert_eq!(bold(&e, id), [(9, 5)]);
    e.set_text(id, "oh hello wonderful world");
    assert_eq!(bold(&e, id), [(9, 15)]);
    e.set_text(id, "oh hello");
    assert_eq!(bold(&e, id), []);
}

#[test]
fn emptying_styled_text_and_typing_again_works() {
    let (mut e, id) = text_doc();
    e.set_span_style(id, 0, 11, "bold", true);
    e.set_text(id, "");
    assert!(e.node(id).unwrap().spans.is_empty());
    e.set_text(id, "é漢");
    assert_eq!(e.node(id).unwrap().text, "é漢");
}

#[test]
fn a_live_paint_drag_marks_the_document_changed() {
    let (mut e, id) = text_doc();
    let before = e.doc_generation();
    e.begin_edit();
    e.update_paint_live(id, "fills", 0, "#ff0000", 1.0);
    e.commit_edit();
    assert_ne!(e.doc_generation(), before);
    e.undo();
    assert_ne!(e.node(id).unwrap().fills[0].color, "#ff0000");
}

#[test]
fn undo_history_is_bounded_but_keeps_recent_steps() {
    let (mut e, id) = text_doc();
    let long = "x".repeat(4 << 20);
    for i in 0..100 {
        e.set_text(id, &format!("{long}{i}"));
    }
    let mut steps = 0;
    while e.can_undo() {
        e.undo();
        steps += 1;
    }
    assert!((20..=70).contains(&steps), "{steps} steps");
}

#[test]
fn rotated_layers_align_by_what_is_seen() {
    let mut e = Engine::new();
    let draw = |e: &mut Engine, x: f64, y: f64, w: f64, h: f64| {
        e.set_tool("rect");
        e.pointer_down(x, y, false, false, false);
        e.pointer_move(x + w, y + h, false, false);
        e.pointer_up();
        e.selection()[0]
    };
    let a = draw(&mut e, 0.0, 0.0, 50.0, 50.0);
    let b = draw(&mut e, 300.0, 300.0, 200.0, 20.0);
    e.set_field(b, "rotation", 90.0);
    e.select(a, false);
    e.select(b, true);
    e.align_selection("left");
    let left = e.node(b).unwrap().world_aabb().0;
    assert!(left.abs() < 1e-9, "{left}");
}

#[test]
fn deeply_grouped_layers_open_again() {
    let mut e = Engine::new();
    e.set_tool("rect");
    e.pointer_down(0.0, 0.0, false, false, false);
    e.pointer_move(50.0, 50.0, false, false);
    e.pointer_up();
    for _ in 0..100 {
        e.frame_selection();
    }
    let saved = e.to_json();
    assert!(Engine::new().load_json(&saved));
    assert!(!Engine::new().load_json(&"[".repeat(1_000_000)));
}

fn rect(e: &mut Engine, x: f64, y: f64, w: f64, h: f64) -> u32 {
    shape(e, "rect", x, y, w, h)
}

fn shape(e: &mut Engine, tool: &str, x: f64, y: f64, w: f64, h: f64) -> u32 {
    e.set_tool(tool);
    e.pointer_down(x, y, false, false, false);
    e.pointer_move(x + w, y + h, false, true);
    e.pointer_up();
    e.selection()[0]
}

fn click(e: &mut Engine, x: f64, y: f64) {
    e.pointer_down(x, y, false, false, false);
    e.pointer_up();
}

/// Drags with snapping, or without when `free`.
fn drag(e: &mut Engine, from: (f64, f64), to: (f64, f64), free: bool) {
    e.pointer_down(from.0, from.1, false, false, free);
    e.pointer_move(to.0, to.1, false, free);
    e.pointer_up();
}

#[test]
fn undo_after_a_misclick_brings_the_selection_back() {
    let mut e = Engine::new();
    let a = rect(&mut e, 0.0, 0.0, 100.0, 100.0);
    e.set_field(a, "x", 40.0);
    let saved = e.doc_generation();
    click(&mut e, 500.0, 500.0);
    assert!(e.selection().is_empty());
    e.undo();
    assert_eq!(e.selection(), [a]);
    assert_eq!(e.node(a).unwrap().x, 40.0);
    assert_eq!(e.doc_generation(), saved, "a selection is not a change to save");
    e.undo();
    assert_eq!(e.node(a).unwrap().x, 0.0);
    e.redo();
    e.redo();
    assert_eq!(e.node(a).unwrap().x, 40.0);
    assert!(e.selection().is_empty());
    assert!(!e.can_redo());
}

#[test]
fn a_click_after_undo_keeps_redo() {
    let mut e = Engine::new();
    let a = rect(&mut e, 0.0, 0.0, 100.0, 100.0);
    e.set_field(a, "x", 40.0);
    e.undo();
    click(&mut e, 500.0, 500.0);
    e.redo();
    assert_eq!(e.node(a).unwrap().x, 40.0);
}

#[test]
fn pressing_and_dragging_an_unselected_layer_is_one_step() {
    let mut e = Engine::new();
    let a = rect(&mut e, 0.0, 0.0, 100.0, 100.0);
    let b = rect(&mut e, 300.0, 0.0, 100.0, 100.0);
    drag(&mut e, (50.0, 50.0), (50.0, 250.0), true);
    assert_eq!(e.node(a).unwrap().y, 200.0);
    e.undo();
    assert_eq!(e.node(a).unwrap().y, 0.0);
    assert_eq!(e.selection(), [b]);
}

#[test]
fn selecting_a_lot_does_not_push_edits_out_of_the_history() {
    let (mut e, id) = text_doc();
    let long = "x".repeat(16 << 20);
    for i in 0..20 {
        e.set_text(id, &format!("{long}{i}"));
        e.clear_selection();
        e.select(id, false);
    }
    while e.can_undo() {
        e.undo();
    }
    assert!(e.node(id).map_or(true, |n| n.text.len() < 100), "all 20 edits can be undone");
}

#[test]
fn a_covered_layer_that_is_selected_can_be_dragged() {
    let mut e = Engine::new();
    let below = rect(&mut e, 0.0, 0.0, 200.0, 200.0);
    let above = rect(&mut e, 50.0, 50.0, 100.0, 100.0);
    e.select(below, false);
    drag(&mut e, (100.0, 100.0), (400.0, 100.0), true);
    assert_eq!(e.node(below).unwrap().x, 300.0);
    assert_eq!(e.node(above).unwrap().x, 50.0);
    e.undo();
    e.select(below, false);
    click(&mut e, 100.0, 100.0);
    assert_eq!(e.selection(), [above], "a click selects the one on top");
}

#[test]
fn a_child_of_a_selected_frame_is_still_dragged_by_itself() {
    let mut e = Engine::new();
    let frame = shape(&mut e, "frame", 0.0, 0.0, 400.0, 400.0);
    let child = rect(&mut e, 50.0, 50.0, 100.0, 100.0);
    e.select(frame, false);
    drag(&mut e, (100.0, 100.0), (150.0, 100.0), true);
    assert_eq!(e.node(frame).unwrap().x, 0.0);
    assert_eq!(e.node(child).unwrap().x, 100.0);
}

#[test]
fn layers_snap_to_their_neighbours_inside_a_frame() {
    let mut e = Engine::new();
    shape(&mut e, "frame", 0.0, 0.0, 1000.0, 1000.0);
    rect(&mut e, 130.0, 100.0, 100.0, 100.0);
    let b = rect(&mut e, 600.0, 400.0, 70.0, 70.0);
    drag(&mut e, (610.0, 410.0), (143.0, 610.0), false);
    assert_eq!(e.node(b).unwrap().x, 130.0);
}

#[test]
fn layers_snap_to_equal_spacing() {
    let mut e = Engine::new();
    shape(&mut e, "frame", 0.0, 0.0, 1000.0, 1000.0);
    rect(&mut e, 57.0, 32.0, 164.0, 203.0);
    rect(&mut e, 248.0, 32.0, 115.0, 203.0);
    let c = rect(&mut e, 700.0, 500.0, 118.0, 203.0);
    // A gap of 30 next to one of 27.
    drag(&mut e, (710.0, 510.0), (403.0, 44.0), false);
    assert_eq!((e.node(c).unwrap().x, e.node(c).unwrap().y), (390.0, 32.0));
    drag(&mut e, (400.0, 44.0), (403.0, 44.0), true);
    assert_eq!(e.node(c).unwrap().x, 393.0);

    // The same down a column, halfway between two layers.
    rect(&mut e, 600.0, 100.0, 100.0, 100.0);
    rect(&mut e, 600.0, 500.0, 100.0, 100.0);
    let mid = rect(&mut e, 800.0, 800.0, 80.0, 80.0);
    drag(&mut e, (810.0, 810.0), (613.0, 323.0), false);
    assert_eq!(e.node(mid).unwrap().y, 310.0);
}

#[test]
fn a_single_layer_aligns_to_its_frame() {
    let mut e = Engine::new();
    shape(&mut e, "frame", 100.0, 100.0, 400.0, 400.0);
    let a = rect(&mut e, 150.0, 150.0, 100.0, 100.0);
    assert!(e.can_align());
    e.align_selection("hcenter");
    e.align_selection("bottom");
    let n = e.node(a).unwrap();
    assert_eq!((n.x, n.y), (250.0, 400.0));
    let alone = rect(&mut e, 900.0, 900.0, 10.0, 10.0);
    e.select(alone, false);
    assert!(!e.can_align());
}

#[test]
fn pasting_goes_into_the_selected_frame_or_into_view() {
    let mut e = Engine::new();
    let a = rect(&mut e, 0.0, 0.0, 100.0, 100.0);
    let frame = shape(&mut e, "frame", 1000.0, 1000.0, 400.0, 400.0);
    e.select(a, false);
    e.copy_selection();
    e.select(frame, false);
    e.paste_in_view(800.0, 600.0);
    let first = e.selection()[0];
    assert_eq!((e.node(first).unwrap().x, e.node(first).unwrap().y), (1150.0, 1150.0));
    e.paste_in_view(800.0, 600.0);
    let second = e.selection()[0];
    assert_eq!(e.node(second).unwrap().x, 1166.0);
    assert_eq!(e.node(frame).unwrap().children.len(), 2);
    e.undo();
    assert_eq!(e.node(frame).unwrap().children.len(), 1, "a paste is one step");

    // Nothing selected, and what was copied is out of view.
    e.clear_selection();
    e.paste_in_view(800.0, 600.0);
    let n = e.node(e.selection()[0]).unwrap();
    assert_eq!((n.x, n.y), (350.0, 250.0));
}
