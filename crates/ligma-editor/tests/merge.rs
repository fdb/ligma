//! Two people change copies of one document, and the copies are combined.

use ligma_editor::{Engine, Node, NodeKind, Update};
use serde_json::Value;
use std::collections::HashSet;

fn draw(e: &mut Engine, tool: &str, x: f64, y: f64, w: f64, h: f64) -> u32 {
    e.set_tool(tool);
    e.pointer_down(x, y, false, false, true);
    e.pointer_move(x + w, y + h, false, true);
    e.pointer_up();
    e.set_tool("select");
    e.selection()[0]
}

fn open(json: &str) -> Engine {
    let mut e = Engine::new();
    assert!(e.load_json(json));
    e
}

fn select(e: &mut Engine, names: &[&str]) {
    let ids: Vec<u32> = names.iter().map(|n| layer(e, n).id).collect();
    e.set_selection(&ids);
}

fn all(nodes: &[Node]) -> Vec<&Node> {
    nodes.iter().flat_map(|n| std::iter::once(n).chain(all(&n.children))).collect()
}

fn layer<'a>(e: &'a Engine, name: &str) -> &'a Node {
    find(e, name).unwrap_or_else(|| panic!("no layer called {name}"))
}

fn find<'a>(e: &'a Engine, name: &str) -> Option<&'a Node> {
    all(e.nodes()).into_iter().find(|n| n.name == name)
}

fn names(nodes: &[Node]) -> Vec<&str> {
    nodes.iter().map(|n| n.name.as_str()).collect()
}

fn set(e: &mut Engine, name: &str, field: &str, value: f64) {
    let id = layer(e, name).id;
    e.set_field(id, field, value);
}

fn nudge(e: &mut Engine, name: &str, dx: f64, dy: f64) {
    select(e, &[name]);
    e.nudge(dx, dy);
}

fn paint(e: &mut Engine, name: &str, color: &str) {
    let id = layer(e, name).id;
    e.update_paint(id, "fills", 0, color, 1.0);
}

fn delete(e: &mut Engine, name: &str) {
    select(e, &[name]);
    e.delete_selection();
}

fn at(e: &Engine, name: &str) -> (f64, f64) {
    let n = layer(e, name);
    (n.x, n.y)
}

fn conflicts(e: &Engine) -> Vec<(String, String)> {
    let list: Value = serde_json::from_str(&e.conflicts()).unwrap();
    list.as_array()
        .unwrap()
        .iter()
        .map(|c| (c["name"].as_str().unwrap().into(), c["what"].as_str().unwrap().into()))
        .collect()
}

fn clash(name: &str, what: &str) -> Vec<(String, String)> {
    vec![(name.into(), what.into())]
}

/// A frame with two rectangles, next to a third one and some text.
fn sample() -> String {
    let mut e = Engine::new();
    let named = [
        ("Card", draw(&mut e, "frame", 0.0, 0.0, 400.0, 400.0)),
        ("One", draw(&mut e, "rect", 50.0, 50.0, 40.0, 40.0)),
        ("Two", draw(&mut e, "rect", 150.0, 50.0, 40.0, 40.0)),
        ("Three", draw(&mut e, "rect", 600.0, 50.0, 40.0, 40.0)),
        ("Copy", draw(&mut e, "text", 600.0, 200.0, 200.0, 40.0)),
    ];
    for (name, id) in named {
        e.set_name(id, name);
    }
    let copy = layer(&e, "Copy").id;
    e.set_text(copy, "The quick brown fox jumps over the lazy dog");
    assert_eq!(names(&layer(&e, "Card").children), ["One", "Two"]);
    e.to_json()
}

/// Two copies of `base`, each with its own changes.
fn split(base: &str, ours: impl FnOnce(&mut Engine), theirs: impl FnOnce(&mut Engine)) -> (Engine, String) {
    let (mut a, mut b) = (open(base), open(base));
    ours(&mut a);
    theirs(&mut b);
    (a, b.to_json())
}

fn merged(ours: impl FnOnce(&mut Engine), theirs: impl FnOnce(&mut Engine)) -> Engine {
    let base = sample();
    let (mut a, b) = split(&base, ours, theirs);
    assert!(matches!(a.update(&base, &b), Update::Ahead | Update::Same));
    a
}

#[test]
fn different_properties_of_one_layer_blend() {
    let e = merged(|e| nudge(e, "One", 10.0, 0.0), |e| paint(e, "One", "#ff0000"));
    assert_eq!(at(&e, "One"), (60.0, 50.0));
    assert_eq!(layer(&e, "One").fills[0].color, "#ff0000");
    assert_eq!(e.conflict_count(), 0);

    let e = merged(|e| set(e, "One", "opacity", 0.5), |e| paint(e, "One", "#ff0000"));
    assert_eq!((layer(&e, "One").opacity, &*layer(&e, "One").fills[0].color), (0.5, "#ff0000"));
    let e = merged(|e| nudge(e, "One", 10.0, 0.0), |e| nudge(e, "One", 0.0, 7.0));
    assert_eq!((at(&e, "One"), e.conflict_count()), ((60.0, 57.0), 0));
}

#[test]
fn moving_a_frame_takes_along_what_changed_inside() {
    for swapped in [false, true] {
        let frame = |e: &mut Engine| nudge(e, "Card", 1000.0, 500.0);
        let inside = |e: &mut Engine| {
            nudge(e, "One", 5.0, 0.0);
            draw(e, "ellipse", 300.0, 300.0, 20.0, 20.0);
            let id = e.selection()[0];
            e.set_name(id, "New");
        };
        let e = if swapped { merged(inside, frame) } else { merged(frame, inside) };
        assert_eq!(at(&e, "Card"), (1000.0, 500.0));
        assert_eq!(at(&e, "One"), (1055.0, 550.0));
        assert_eq!(at(&e, "Two"), (1150.0, 550.0));
        assert_eq!(at(&e, "New"), (1300.0, 800.0));
        assert_eq!(names(&layer(&e, "Card").children), ["One", "Two", "New"]);
        assert_eq!(e.conflict_count(), 0);
    }
}

#[test]
fn moving_a_group_takes_along_what_changed_inside() {
    let mut start = open(&sample());
    select(&mut start, &["One", "Two"]);
    start.group_selection();
    let id = start.selection()[0];
    start.set_name(id, "Pair");
    let base = start.to_json();
    let (mut a, b) = split(
        &base,
        |e| nudge(e, "Pair", 100.0, 0.0),
        |e| nudge(e, "One", 0.0, 9.0),
    );
    a.update(&base, &b);
    assert_eq!((at(&a, "One"), at(&a, "Two")), ((150.0, 59.0), (250.0, 50.0)));
    assert_eq!((at(&a, "Pair"), a.conflict_count()), ((150.0, 50.0), 0));

    // Both moved the group: theirs stays, and ours is still there to take.
    let (mut a, b) = split(
        &base,
        |e| nudge(e, "Pair", 100.0, 0.0),
        |e| nudge(e, "Pair", -20.0, 0.0),
    );
    a.update(&base, &b);
    assert_eq!((at(&a, "One"), at(&a, "Two")), ((30.0, 50.0), (130.0, 50.0)));
    assert_eq!(conflicts(&a), clash("Pair", "Position and size"));
    a.settle_conflict(0, true);
    assert_eq!((at(&a, "One"), at(&a, "Two")), ((150.0, 50.0), (250.0, 50.0)));

    // One ungroups while the other moves the group.
    let (mut a, b) = split(
        &base,
        |e| {
            select(e, &["Pair"]);
            e.ungroup_selection();
        },
        |e| nudge(e, "Pair", 100.0, 0.0),
    );
    a.update(&base, &b);
    assert!(find(&a, "Pair").is_none());
    assert_eq!((at(&a, "One"), at(&a, "Two")), ((150.0, 50.0), (250.0, 50.0)));
    assert_eq!(names(&layer(&a, "Card").children), ["One", "Two"]);
}

#[test]
fn the_same_property_changed_twice_keeps_theirs_until_told_otherwise() {
    let mut e = merged(|e| paint(e, "One", "#ff0000"), |e| paint(e, "One", "#00ff00"));
    assert_eq!(layer(&e, "One").fills[0].color, "#00ff00");
    let list: Value = serde_json::from_str(&e.conflicts()).unwrap();
    assert_eq!(list[0]["what"], "Fill");
    assert_eq!((&list[0]["mine"], &list[0]["theirs"]), (&"#ff0000".into(), &"#00ff00".into()));
    e.settle_conflict(0, true);
    assert_eq!(layer(&e, "One").fills[0].color, "#ff0000");
    assert_eq!(e.conflict_count(), 0);
    e.undo();
    assert_eq!(layer(&e, "One").fills[0].color, "#00ff00");

    // Making the same change twice is no conflict.
    let base = sample();
    let same = |e: &mut Engine| paint(e, "One", "#123456");
    let (mut a, b) = split(&base, same, same);
    assert_eq!((a.update(&base, &b), a.conflict_count()), (Update::Same, 0));
}

#[test]
fn a_position_conflict_follows_its_frame() {
    let base = sample();
    let (mut a, b) = split(
        &base,
        |e| nudge(e, "One", 30.0, 0.0),
        |e| {
            nudge(e, "One", -30.0, 0.0);
            nudge(e, "Card", 0.0, 100.0);
        },
    );
    a.update(&base, &b);
    assert_eq!(at(&a, "One"), (20.0, 150.0));
    assert_eq!(conflicts(&a), clash("One", "Position and size"));
    nudge(&mut a, "Card", 0.0, 1000.0);
    a.settle_conflict(0, true);
    assert_eq!(at(&a, "One"), (80.0, 1150.0));
}

#[test]
fn a_layer_deleted_on_one_side_and_changed_on_the_other_stays() {
    // They deleted it.
    let mut e = merged(|e| paint(e, "One", "#ff0000"), |e| delete(e, "Card"));
    assert_eq!(names(&layer(&e, "Card").children), ["One", "Two"]);
    assert_eq!(conflicts(&e), clash("Card", "Deleted layer"));
    e.settle_conflict(0, false);
    assert!(find(&e, "Card").is_none());

    // We did, and still want that.
    let mut e = merged(|e| delete(e, "Three"), |e| nudge(e, "Three", 5.0, 5.0));
    assert_eq!(at(&e, "Three"), (605.0, 55.0));
    e.settle_conflict(0, true);
    assert!(find(&e, "Three").is_none());

    // Nobody changed it.
    let e = merged(|e| delete(e, "Three"), |e| paint(e, "One", "#ff0000"));
    assert!(find(&e, "Three").is_none());
    let e = merged(|e| paint(e, "One", "#ff0000"), |e| delete(e, "Three"));
    assert_eq!((find(&e, "Three").is_none(), e.conflict_count()), (true, 0));
}

#[test]
fn text_edits_in_different_places_blend() {
    let write = |e: &mut Engine, text: &str| {
        let id = layer(e, "Copy").id;
        e.set_text(id, text);
    };
    let e = merged(
        |e| {
            write(e, "The slow brown fox jumps over the lazy dog");
            let id = layer(e, "Copy").id;
            e.set_span_style(id, 9, 5, "bold", true); // "brown"
        },
        |e| write(e, "The quick brown fox jumps over the lazy old dog!"),
    );
    let copy = layer(&e, "Copy");
    assert_eq!(copy.text, "The slow brown fox jumps over the lazy old dog!");
    assert_eq!(copy.spans.iter().map(|s| (s.start, s.len)).collect::<Vec<_>>(), [(9, 5)]);
    assert_eq!(e.conflict_count(), 0);

    let mut e = merged(
        |e| write(e, "The slow brown fox jumps over the lazy dog"),
        |e| write(e, "The fast brown fox jumps over the lazy dog"),
    );
    assert!(layer(&e, "Copy").text.starts_with("The fast"));
    assert_eq!(conflicts(&e), clash("Copy", "Text"));
    e.settle_conflict(0, true);
    assert!(layer(&e, "Copy").text.starts_with("The slow"));
}

#[test]
fn layer_order_and_containers_merge() {
    let front = |e: &mut Engine| {
        select(e, &["Card"]);
        e.bring_to_front();
    };
    let e = merged(front, |e| {
        let id = draw(e, "rect", 900.0, 900.0, 10.0, 10.0);
        e.set_name(id, "New");
    });
    assert_eq!(names(e.nodes()), ["Three", "Copy", "Card", "New"]);

    // One moves a layer into the frame while the other recolors it.
    let into = |e: &mut Engine| {
        let (id, card) = (layer(e, "Three").id, layer(e, "Card").id);
        e.reparent(id, card, 0);
    };
    let e = merged(into, |e| paint(e, "Three", "#ff0000"));
    assert!(names(&layer(&e, "Card").children).contains(&"Three"));
    assert_eq!(layer(&e, "Three").fills[0].color, "#ff0000");

    // Each puts one of two frames inside the other.
    let mut start = open(&sample());
    let id = draw(&mut start, "frame", 2000.0, 0.0, 400.0, 400.0);
    start.set_name(id, "Other");
    let base = start.to_json();
    let put = |inner: &'static str, outer: &'static str| {
        move |e: &mut Engine| {
            let (i, o) = (layer(e, inner).id, layer(e, outer).id);
            e.reparent(i, o, 0);
        }
    };
    let (mut a, b) = split(&base, put("Card", "Other"), put("Other", "Card"));
    a.update(&base, &b);
    assert_eq!(names(&layer(&a, "Card").children), ["One", "Two", "Other"]);
    assert_eq!(all(a.nodes()).len(), 6);
    assert_eq!(conflicts(&a), clash("Card", "Place in the layers"));
    a.settle_conflict(0, true); // impossible now, and harmless
    assert_eq!(all(a.nodes()).len(), 6);
}

#[test]
fn a_shape_edit_blends_with_a_move() {
    let mut start = open(&sample());
    let id = layer(&start, "Three").id;
    start.enter_path_edit(id); // turns it into a path
    start.exit_path_edit();
    let base = start.to_json();
    assert!(layer(&start, "Three").kind == NodeKind::Path);
    let drag_corner = |e: &mut Engine| {
        let id = layer(e, "Three").id;
        e.enter_path_edit(id);
        e.pointer_down(600.0, 50.0, false, false, true);
        e.pointer_move(560.0, 20.0, false, true);
        e.pointer_up();
        e.exit_path_edit();
    };
    let (mut a, b) = split(&base, drag_corner, |e| nudge(e, "Three", 100.0, 0.0));
    a.update(&base, &b);
    let n = layer(&a, "Three");
    assert_eq!((n.x, n.y, n.w, n.h), (660.0, 20.0, 80.0, 70.0));
    assert_eq!(a.conflict_count(), 0);
}

#[test]
fn new_layers_from_both_sides_never_mix_and_instances_keep_their_master() {
    let instance = |e: &mut Engine| {
        select(e, &["Two"]);
        e.create_component();
        e.create_instance();
        let id = e.selection()[0];
        e.set_name(id, "Copy of two");
    };
    let e = merged(instance, |e| {
        for i in 0..5 {
            let id = draw(e, "rect", 900.0, 100.0 * i as f64, 10.0, 10.0);
            e.set_name(id, &format!("New {i}"));
        }
    });
    let master = e.node(layer(&e, "Copy of two").component).expect("the master exists");
    assert!(master.kind == NodeKind::Component && master.children[0].name == "Two");
    let ids: HashSet<u32> = all(e.nodes()).iter().map(|n| n.id).collect();
    assert_eq!(ids.len(), all(e.nodes()).len());
}

#[test]
fn undo_after_a_merge_only_undoes_our_own_work() {
    let mut e = merged(
        |e| {
            paint(e, "One", "#ff0000");
            nudge(e, "Two", 11.0, 0.0);
            select(e, &["Three"]);
        },
        |e| {
            nudge(e, "Card", 0.0, 40.0);
            let id = draw(e, "rect", 900.0, 900.0, 10.0, 10.0);
            e.set_name(id, "New");
        },
    );
    assert_eq!(e.selection(), [layer(&e, "Three").id]);
    while e.can_undo() {
        e.undo();
    }
    assert_eq!(layer(&e, "One").fills[0].color, "#d4d4d8");
    assert_eq!((at(&e, "Two"), at(&e, "Card")), ((150.0, 90.0), (0.0, 40.0)));
    let new = layer(&e, "New").id;
    while e.can_redo() {
        e.redo();
    }
    assert_eq!((at(&e, "Two"), layer(&e, "New").id), ((161.0, 90.0), new));
}

#[test]
fn undo_reaches_back_over_several_merges() {
    let v1 = sample();
    let (mut a, mut b) = (open(&v1), open(&v1));
    let mut base = v1;
    for round in 1..=4 {
        nudge(&mut a, "One", 1.0, 0.0);
        nudge(&mut b, "One", 0.0, 10.0);
        nudge(&mut b, "Card", 100.0, 0.0);
        let theirs = b.to_json();
        assert_eq!(a.update(&base, &theirs), Update::Ahead);
        base = a.to_json();
        assert_eq!(b.update(&theirs, &base), Update::Same);
        let r = round as f64;
        assert_eq!(at(&a, "One"), (50.0 + 101.0 * r, 50.0 + 10.0 * r));
    }
    while a.can_undo() {
        a.undo();
    }
    assert_eq!((at(&a, "One"), at(&a, "Card")), ((450.0, 90.0), (400.0, 0.0)));
    while a.can_redo() {
        a.redo();
    }
    assert_eq!(at(&a, "One"), (454.0, 90.0));
    // The other side can undo its own part as well.
    while b.can_undo() {
        b.undo();
    }
    assert_eq!((at(&b, "One"), at(&b, "Card")), ((54.0, 50.0), (0.0, 0.0)));
}

#[test]
fn unchanged_documents_take_theirs_and_unreadable_ones_are_left_alone() {
    let base = sample();
    let (mut a, b) = split(&base, |_| {}, |e| nudge(e, "One", 1.0, 1.0));
    let mut c = open(&base);
    nudge(&mut c, "Two", 5.0, 0.0);
    assert_eq!(a.update(&base, &b), Update::Same);
    assert_eq!(a.update(&b, &b), Update::Same);
    assert_eq!(c.update(&base, &base), Update::Ahead);
    assert_eq!(c.update(&base, "{"), Update::Unreadable);
    let newer = base.replacen(r#""version":6"#, r#""version":99"#, 1);
    assert_eq!(c.update(&base, &newer), Update::Unreadable);
    assert!(!Engine::new().load_json(&newer));
    assert_eq!(at(&c, "Two"), (155.0, 50.0));

    // Not in the middle of a drag.
    c.pointer_down(610.0, 60.0, false, false, true);
    assert_eq!(c.update(&base, &b), Update::Busy);
    c.pointer_up();
    assert_eq!(c.update(&base, &b), Update::Ahead);
}

#[test]
fn files_from_before_identities_merge_too() {
    let strip = |json: &str, version: u32| {
        let mut v: Value = serde_json::from_str(json).unwrap();
        fn walk(v: &mut Value) {
            for n in v.as_array_mut().unwrap() {
                n.as_object_mut().unwrap().remove("uid");
                walk(&mut n["children"]);
            }
        }
        walk(&mut v["nodes"]);
        v["version"] = version.into();
        v.to_string()
    };
    // Both sides open the same old file.
    let base = strip(&sample(), 3);
    let (mut a, b) = split(&base, |e| nudge(e, "One", 5.0, 0.0), |e| paint(e, "One", "#ff0000"));
    a.update(&base, &b);
    assert_eq!((at(&a, "One").0, all(a.nodes()).len()), (55.0, 5));
    // Theirs was saved by an app that drops the identities.
    let base = sample();
    let (mut a, b) = split(&base, |e| nudge(e, "One", 5.0, 0.0), |e| paint(e, "One", "#ff0000"));
    a.update(&base, &strip(&b, 4));
    assert_eq!((at(&a, "One").0, all(a.nodes()).len()), (55.0, 5));
    assert_eq!(layer(&a, "One").fills[0].color, "#ff0000");
}

#[test]
fn restoring_a_version_is_one_undo_step() {
    let base = sample();
    let mut e = open(&base);
    delete(&mut e, "Card");
    assert!(e.replace_document(&base));
    assert!(find(&e, "One").is_some());
    e.undo();
    assert!(find(&e, "One").is_none());
}

const SEEDS: u64 = 400;

/// A small repeatable random number generator.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
}

fn random_edit(e: &mut Engine, d: &mut Dice) {
    let ids: Vec<u32> = all(e.nodes()).iter().map(|n| n.id).collect();
    if ids.is_empty() || d.roll(6) == 0 {
        let tool = ["rect", "frame", "ellipse", "text"][d.roll(4)];
        let (x, y) = (d.roll(900) as f64, d.roll(900) as f64);
        draw(e, tool, x, y, 20.0 + d.roll(200) as f64, 20.0 + d.roll(200) as f64);
        return;
    }
    let pick = ids[d.roll(ids.len())];
    e.set_selection(&[pick]);
    match d.roll(12) {
        0..=2 => e.nudge(d.roll(80) as f64 - 40.0, d.roll(80) as f64 - 40.0),
        3 => e.update_paint(pick, "fills", 0, ["#ff0000", "#00ff00", "#0000ff"][d.roll(3)], 1.0),
        4 => e.set_field(pick, "w", 10.0 + d.roll(300) as f64),
        5 => e.set_text(pick, ["one two three", "one two", "zero one two three"][d.roll(3)]),
        6 => e.delete_selection(),
        7 => e.reparent(pick, ids[d.roll(ids.len())], 0),
        8 => {
            // Neighbours, so that they can be grouped.
            let near: Vec<u32> = match e.parent(pick) {
                Some(p) => p.children.iter().map(|n| n.id).take(3).collect(),
                None => e.nodes().iter().map(|n| n.id).take(3).collect(),
            };
            e.set_selection(&near);
            if d.roll(3) == 0 { e.ungroup_selection() } else { e.group_selection() }
        }
        9 => if d.roll(2) == 0 { e.bring_to_front() } else { e.send_to_back() },
        10 => e.duplicate_selection(),
        _ => e.set_field(pick, "rotation", d.roll(180) as f64),
    }
}

/// Containers sized by their contents settle after a reload, and layers can
/// be a rounding error off, so documents are compared loosely.
fn outline(nodes: &[Node]) -> Vec<String> {
    all(nodes)
        .iter()
        .map(|n| {
            let r = |v: f64| (v * 100.0).round() / 100.0 + 0.0;
            format!(
                "{:?} {} {:?} {:?} {:?} {} {}",
                n.uid,
                n.name,
                [n.x, n.y, n.w, n.h, n.rotation].map(r),
                n.fills.iter().map(|f| &f.color).collect::<Vec<_>>(),
                n.children.iter().map(|c| c.uid).collect::<Vec<_>>(),
                n.text,
                n.points.len(),
            )
        })
        .collect()
}

#[test]
fn random_edits_always_merge_into_one_sound_document() {
    let mut clashes = 0;
    for seed in 1..=SEEDS {
        let mut d = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut start = Engine::new();
        for _ in 0..14 {
            random_edit(&mut start, &mut d);
        }
        let base = start.to_json();
        let (mut a, mut b) = (open(&base), open(&base));
        for _ in 0..d.roll(8) {
            random_edit(&mut a, &mut d);
        }
        for _ in 0..d.roll(8) {
            random_edit(&mut b, &mut d);
        }
        let (ours, theirs) = (a.to_json(), b.to_json());
        let before = open(&ours);

        // Without changes on one side, the other comes out as it is.
        let mut plain = open(&base);
        assert_eq!(plain.update(&base, &theirs), Update::Same, "seed {seed}");
        assert_eq!(outline(plain.nodes()), outline(b.nodes()), "seed {seed}");
        let mut own = open(&ours);
        own.update(&base, &base);
        assert_eq!(outline(own.nodes()), outline(before.nodes()), "seed {seed}");

        assert_ne!(a.update(&base, &theirs), Update::Unreadable, "seed {seed}");
        let nodes = all(a.nodes());
        let uids: HashSet<_> = nodes.iter().map(|n| n.uid).collect();
        let ids: HashSet<_> = nodes.iter().map(|n| n.id).collect();
        assert_eq!((uids.len(), ids.len()), (nodes.len(), nodes.len()), "seed {seed}");
        assert!(nodes.iter().all(|n| [n.x, n.y, n.w, n.h].iter().all(|v| v.is_finite())));

        // A layer both sides still have is never lost. Groups can empty out.
        let old = open(&base);
        for n in all(old.nodes()) {
            let has = |list: &[Node]| all(list).iter().any(|m| m.uid == n.uid);
            if has(before.nodes()) && has(b.nodes()) && n.kind != NodeKind::Group {
                assert!(uids.contains(&n.uid), "seed {seed} lost {}", n.name);
            }
        }
        // Nor is anything new.
        for n in all(before.nodes()).into_iter().chain(all(b.nodes())) {
            if n.kind != NodeKind::Group && !all(old.nodes()).iter().any(|m| m.uid == n.uid) {
                assert!(uids.contains(&n.uid), "seed {seed} lost new {}", n.name);
            }
        }

        // Once saved, both sides have the same document.
        let result = a.to_json();
        let shape = outline(a.nodes());
        assert_eq!(outline(open(&result).nodes()), shape, "seed {seed}");
        assert_eq!(b.update(&theirs, &result), Update::Same, "seed {seed}");
        assert_eq!(outline(b.nodes()), shape, "seed {seed}");

        // Settling every conflict either way, and undoing it all, is safe.
        clashes += a.conflict_count();
        while a.conflict_count() > 0 {
            a.settle_conflict(0, d.roll(2) == 0);
        }
        let nodes = all(a.nodes());
        assert_eq!(nodes.iter().map(|n| n.uid).collect::<HashSet<_>>().len(), nodes.len());
        while a.can_undo() {
            a.undo();
        }
        while a.can_redo() {
            a.redo();
        }
    }
    assert!(clashes as u64 > SEEDS / 3, "the edits hardly ever clash: {clashes}");
}
