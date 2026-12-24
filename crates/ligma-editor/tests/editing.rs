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
