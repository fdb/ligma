//! Typography, text boxes that fit, shadows and corners.

use ligma_editor::{Engine, Mods};
use ligma_render::{Font, Node, Shadow, TextFit, TextMeasure};

/// Every character is half as wide as the font is large, and heavier fonts
/// are wider.
struct Mono;

impl TextMeasure for Mono {
    fn text_width(&mut self, text: &str, font: &Font) -> f64 {
        let each = if font.weight >= 700 { 0.6 } else { 0.5 };
        text.chars().count() as f64 * font.size * (each + font.spacing)
    }
}

fn engine() -> Engine {
    let mut e = Engine::new();
    e.set_measure(Box::new(Mono));
    e
}

fn drag(e: &mut Engine, from: (f64, f64), to: (f64, f64)) {
    e.pointer_down(from.0, from.1, false, false, false);
    e.pointer_move_with(to.0, to.1, Mods { ctrl: true, ..Mods::default() });
    e.pointer_up();
}

fn first(e: &Engine) -> &Node {
    &e.nodes()[0]
}

fn size(e: &Engine) -> (f64, f64) {
    let n = first(e);
    (round(n.w), round(n.h))
}

fn round(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

/// A text of size 16 made by clicking at (100, 100).
fn clicked(text: &str) -> (Engine, u32) {
    let mut e = engine();
    e.set_tool("text");
    e.pointer_down(100.0, 100.0, false, false, false);
    e.pointer_up();
    let id = first(&e).id;
    e.set_text(id, text);
    (e, id)
}

#[test]
fn clicked_text_is_as_large_as_what_is_typed() {
    let (mut e, id) = clicked("Hello");
    assert_eq!(first(&e).text_fit, TextFit::Width);
    assert_eq!(size(&e), (40.0, 22.4));
    e.set_text(id, "Hello there\nyou");
    assert_eq!(size(&e), (88.0, 44.8));
    e.set_field(id, "fontSize", 32.0);
    e.set_field(id, "lineHeight", 1.0);
    e.set_field(id, "letterSpacing", 0.5);
    assert_eq!(size(&e), (352.0, 64.0));
    assert_eq!((first(&e).x, first(&e).y), (100.0, 100.0));
    e.undo();
    assert_eq!(size(&e), (176.0, 64.0));
}

#[test]
fn centered_text_grows_to_both_sides() {
    let (mut e, id) = clicked("ab");
    e.set_text_align(id, "center");
    e.set_text(id, "abcdef");
    assert_eq!((first(&e).x, first(&e).w), (84.0, 48.0));
    e.set_text_align(id, "right");
    e.set_text(id, "abcd");
    assert_eq!((first(&e).x, first(&e).w), (100.0, 32.0));
}

#[test]
fn turned_text_grows_along_its_own_direction() {
    let (mut e, id) = clicked("ab");
    e.set_field(id, "rotation", 90.0);
    let start = first(&e).world_corners()[0];
    e.set_text(id, "abcdef");
    let now = first(&e).world_corners()[0];
    assert!((start.0 - now.0).hypot(start.1 - now.1) < 1e-9, "{start:?} {now:?}");
}

#[test]
fn drawn_text_wraps_at_its_width() {
    let mut e = engine();
    e.set_tool("text");
    drag(&mut e, (100.0, 100.0), (180.0, 300.0));
    let id = first(&e).id;
    e.set_text(id, "one two three");
    // Ten characters fit on a line.
    assert_eq!((first(&e).text_fit, size(&e)), (TextFit::Height, (80.0, 44.8)));
}

#[test]
fn dragging_a_side_wraps_and_dragging_the_bottom_fixes() {
    let (mut e, _) = clicked("one two three");
    let n = first(&e);
    let (right, mid) = (n.x + n.w, n.y + n.h / 2.0);
    drag(&mut e, (right, mid), (180.0, mid));
    assert_eq!((first(&e).text_fit, size(&e)), (TextFit::Height, (80.0, 44.8)));
    drag(&mut e, (140.0, 144.8), (140.0, 200.0));
    assert_eq!((first(&e).text_fit, size(&e)), (TextFit::Fixed, (80.0, 100.0)));
    e.undo();
    e.undo();
    assert_eq!((first(&e).text_fit, size(&e)), (TextFit::Width, (104.0, 22.4)));
}

#[test]
fn a_typed_width_wraps_the_text() {
    let (mut e, id) = clicked("one two three");
    e.set_field(id, "w", 80.0);
    assert_eq!(size(&e), (80.0, 44.8));
    e.set_text_fit(id, "width");
    assert_eq!(size(&e), (104.0, 22.4));
}

#[test]
fn weights_mix_with_bold() {
    let (mut e, id) = clicked("one two");
    e.set_span_weight(id, 0, 3, 900);
    assert_eq!(round(first(&e).w), 7.0 * 8.0 + 3.0 * 1.6);
    e.set_span_style(id, 0, 3, "bold", false);
    assert!(first(&e).spans.is_empty());
    // Taking bold off words in a bold text makes them regular.
    e.set_field(id, "fontWeight", 700.0);
    e.set_span_style(id, 0, 3, "bold", false);
    assert_eq!(first(&e).spans[0].weight, 400);
    e.set_span_style(id, 0, 3, "bold", true);
    assert_eq!((first(&e).spans[0].bold, first(&e).spans[0].weight), (true, 0));
}

#[test]
fn corners_can_differ_and_join_again() {
    let mut e = engine();
    e.set_tool("rect");
    drag(&mut e, (0.0, 0.0), (100.0, 40.0));
    let id = first(&e).id;
    e.set_field(id, "cornerRadius", 10.0);
    e.set_field(id, "radiusTopRight", 90.0);
    // Neighbours shrink together where they don't fit.
    assert_eq!(first(&e).radii(), [4.0, 36.0, 4.0, 4.0]);
    e.set_field(id, "radiusTopRight", 10.0);
    assert_eq!((first(&e).corner_radius, first(&e).corner_radii), (10.0, None));
}

#[test]
fn shadows_are_edited_in_undo_steps() {
    let mut e = engine();
    e.set_tool("rect");
    drag(&mut e, (0.0, 0.0), (100.0, 40.0));
    let id = first(&e).id;
    e.add_shadow(id, false);
    e.begin_edit();
    for blur in [20.0, 30.0, 9999.0] {
        let s = first(&e).shadows[0].clone();
        e.set_shadow_live(id, 0, Shadow { blur, ..s });
    }
    e.commit_edit();
    assert_eq!(first(&e).shadows[0].blur, 500.0);
    let saved = e.to_json();
    let mut again = Engine::new();
    assert!(again.load_json(&saved));
    assert_eq!(first(&again).shadows, first(&e).shadows);
    e.undo();
    assert_eq!(first(&e).shadows[0].blur, 12.0);
    e.undo();
    assert!(first(&e).shadows.is_empty());
}

#[test]
fn a_look_field_reaches_into_shadows() {
    let mut e = engine();
    e.set_tool("rect");
    drag(&mut e, (0.0, 0.0), (100.0, 40.0));
    let id = first(&e).id;
    e.add_shadow(id, true);
    e.set_field(id, "shadow.0.y", 9.0);
    e.set_field(id, "shadow.0.opacity", 3.0);
    e.set_field(id, "shadow.7.y", 1.0);
    let s = &first(&e).shadows[0];
    assert_eq!((s.inner, s.y, s.opacity), (true, 9.0, 1.0));
}

#[test]
fn frames_of_a_known_size_line_up() {
    let mut e = engine();
    let a = e.add_frame("Phone", 400.0, 800.0, 1000.0, 1000.0);
    assert_eq!((first(&e).x, first(&e).y), (300.0, 100.0));
    let b = e.add_frame("Phone", 400.0, 800.0, 1000.0, 1000.0);
    let n = e.node(b).unwrap();
    assert_eq!((n.x, n.y), (740.0, 100.0));
    assert_eq!(e.selection(), [b]);
    // The view follows to where the new frame is.
    let ((px, _), z) = (e.pan(), e.zoom());
    assert!(740.0 * z + px >= 0.0 && 1140.0 * z + px <= 1000.0);
    e.undo();
    assert_eq!(e.nodes().len(), 1);
    e.set_frame_size(a, 100.0, 200.0);
    assert_eq!(size(&e), (100.0, 200.0));
    e.undo();
    assert_eq!(size(&e), (400.0, 800.0));
}

#[test]
fn a_font_that_arrives_is_only_an_edit_when_a_text_changes_size() {
    /// Letters are wider once the real font is there.
    struct Late(std::rc::Rc<std::cell::Cell<f64>>);
    impl TextMeasure for Late {
        fn text_width(&mut self, text: &str, _: &Font) -> f64 {
            text.chars().count() as f64 * self.0.get()
        }
    }
    let each = std::rc::Rc::new(std::cell::Cell::new(8.0));
    let (mut e, _) = clicked("Hello");
    e.set_measure(Box::new(Late(each.clone())));
    let before = e.doc_generation();
    e.fonts_changed();
    assert_eq!(e.doc_generation(), before);
    each.set(10.0);
    e.fonts_changed();
    assert_ne!(e.doc_generation(), before);
    assert_eq!(size(&e).0, 50.0);
}
