//! Drives the whole app without a window: real pointer and key events go in,
//! and the document is what gets checked.

use std::path::Path;

use rune::{CloseResponse, Env, Key, KeyEvent, Mods, QuitReason, QuitResponse, Runtime, WheelEvent};

use crate::app::{State, Zone};
use crate::*;

const SHIFT: Mods = Mods { shift: true, ..Mods::NONE };

pub struct Rig(pub Runtime<State>);

thread_local! {
    /// Shared by the windows of one test, like the system's.
    static CLIPBOARD: rune::clipboard::MemoryClipboard = rune::clipboard::memory();
}

impl Rig {
    pub fn new() -> Rig {
        let app = build();
        let handle = app.handle();
        let mut rt = app.headless_runtime((1280.0, 820.0), Env::default());
        windows::join(&mut rt.state, handle, true);
        CLIPBOARD.with(|c| rt.use_clipboard(c));
        rt.frame(0.0);
        rt.frame(0.1);
        let mut rig = Rig(rt);
        // One point on the canvas is one unit of the document, from (0, 0).
        rig.s().engine.set_zoom(1.0, 0.0, 0.0);
        let (px, py) = rig.s().engine.pan();
        rig.s().engine.wheel(px, py, false, 0.0, 0.0);
        rig.settle();
        rig
    }

    pub fn s(&mut self) -> &mut State {
        &mut self.0.state
    }

    pub fn settle(&mut self) {
        self.0.frame(0.016);
        self.0.frame(1.0);
    }

    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.press(from);
        self.move_to(((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0));
        self.move_to(to);
        self.release(to);
    }

    fn at(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let c = self.0.state.canvas;
        (c[0] + x, c[1] + y)
    }

    fn press(&mut self, p: (f32, f32)) {
        let (x, y) = self.at(p);
        self.0.pointer_move(x, y);
        self.0.pointer_down(x, y);
        self.settle();
    }

    fn move_to(&mut self, p: (f32, f32)) {
        let (x, y) = self.at(p);
        self.0.pointer_move(x, y);
        self.settle();
    }

    fn release(&mut self, p: (f32, f32)) {
        let (x, y) = self.at(p);
        self.0.pointer_up(x, y);
        self.settle();
    }

    fn double(&mut self, p: (f32, f32)) {
        let (x, y) = self.at(p);
        self.0.pointer_move(x, y);
        for _ in 0..2 {
            self.0.pointer_down(x, y);
            self.0.pointer_up(x, y);
            self.0.frame(0.016);
        }
        self.settle();
    }

    pub fn key(&mut self, key: Key, mods: Mods) {
        self.0.key(KeyEvent { key, mods });
        self.settle();
    }

    pub fn cmd(&mut self, c: char) {
        self.key(Key::Command(c), Mods { cmd: true, ctrl: !cfg!(target_os = "macos"), ..Mods::NONE });
    }

    pub fn text(&mut self, t: &str) {
        for c in t.chars() {
            self.key(Key::Text(c.to_string()), Mods::NONE);
        }
    }

    /// Changes the state the way the system's events do.
    fn update(&mut self, f: impl FnOnce(&mut State) + Send + 'static) {
        self.s().window.as_ref().unwrap().handle.update(move |s, _| f(s));
        self.settle();
    }

    pub fn click(&mut self, key: &str) {
        self.0.click(key);
        self.settle();
    }

    pub fn only(&self) -> &ligma_render::Node {
        self.0.state.engine.selected().expect("one layer is selected")
    }

    pub fn rect(&mut self, from: (f32, f32), to: (f32, f32)) -> u32 {
        self.text("r");
        self.drag(from, to);
        self.only().id
    }
}

#[test]
fn shapes_are_drawn_moved_nudged_and_undone() {
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 180.0));
    let n = r.only();
    assert_eq!((n.x, n.y, n.w, n.h), (100.0, 100.0, 100.0, 80.0));
    assert_eq!(r.s().engine.tool(), "select");
    r.drag((150.0, 140.0), (350.0, 240.0));
    assert_eq!((r.only().x, r.only().y), (300.0, 200.0));
    r.key(Key::Right, SHIFT);
    r.key(Key::Up, Mods::NONE);
    assert_eq!((r.only().x, r.only().y), (310.0, 199.0));
    for _ in 0..3 {
        r.cmd('z');
    }
    assert_eq!(r.s().engine.nodes()[0].x, 100.0);
    r.cmd('z');
    assert!(r.s().engine.nodes().is_empty());
    assert!(!r.s().engine.can_undo());
}

#[test]
fn undo_after_a_misclick_brings_the_selection_back() {
    let mut r = Rig::new();
    let id = r.rect((100.0, 100.0), (200.0, 180.0));
    r.key(Key::Right, SHIFT);
    r.drag((500.0, 400.0), (500.0, 400.0));
    assert!(r.s().engine.selection().is_empty());
    r.cmd('z');
    assert_eq!(r.only().id, id);
    assert_eq!(r.only().x, 110.0);
}

#[test]
fn a_new_text_is_typed_into_right_away() {
    let mut r = Rig::new();
    r.text("t");
    r.drag((100.0, 100.0), (400.0, 200.0));
    assert!(r.s().typing.is_some());
    // Letters that are tool shortcuts are text here.
    r.text("vector");
    r.key(Key::Enter, Mods::NONE);
    r.text("two");
    assert_eq!(r.only().text, "vector\ntwo");
    r.key(Key::Escape, Mods::NONE);
    assert!(r.s().typing.is_none());
    assert_eq!(r.only().text, "vector\ntwo");
    let id = r.only().id;
    r.cmd('z');
    assert_ne!(r.s().engine.node(id).map(|n| n.text.as_str()), Some("vector\ntwo"));
}

#[test]
fn the_caret_follows_clicks_and_arrows_through_wrapped_lines() {
    let mut r = Rig::new();
    r.text("t");
    r.drag((100.0, 100.0), (220.0, 300.0));
    r.text("one two three four five six");
    r.key(Key::Up, Mods { cmd: true, ..Mods::NONE });
    r.text("A");
    assert!(r.only().text.starts_with("Aone"));
    r.key(Key::Down, Mods::NONE);
    r.text("B");
    let at = r.only().text.find('B').unwrap();
    assert!(at > 5, "down moved to the next line, not the end: {}", r.only().text);
    assert!(at < r.only().text.len() - 1);
    r.key(Key::Home, Mods::NONE);
    let caret = r.s().typing.as_ref().unwrap().edit.focus;
    assert!(caret > 3 && caret < at, "{caret}");
    // A press past the last line's end puts the caret at the end.
    let end = (218.0, r.only().y as f32 + r.only().h as f32 - 3.0);
    r.press(end);
    r.release(end);
    r.text("!");
    assert!(r.only().text.ends_with("six!"), "{}", r.only().text);
    // Select the first letter by dragging, and replace it.
    r.key(Key::Up, Mods { cmd: true, ..Mods::NONE });
    r.key(Key::Right, SHIFT);
    r.text("Z");
    assert!(r.only().text.starts_with("Zone"), "{}", r.only().text);
}

#[test]
fn bold_applies_to_the_selected_characters() {
    let mut r = Rig::new();
    r.text("t");
    r.drag((100.0, 100.0), (400.0, 200.0));
    r.text("ab");
    r.key(Key::Left, SHIFT);
    r.cmd('b');
    r.key(Key::Right, Mods::NONE);
    r.text("c");
    let n = r.only();
    assert_eq!(n.text, "abc");
    let bold: Vec<bool> = ligma_render::text::char_styles(n).iter().map(|c| c.bold).collect();
    assert_eq!(bold, [false, true, true]);
}

#[test]
fn an_emptied_text_leaves_nothing_behind() {
    let mut r = Rig::new();
    r.text("t");
    r.drag((100.0, 100.0), (400.0, 200.0));
    r.key(Key::Backspace, Mods::NONE);
    assert_eq!(r.only().text, "");
    r.press((600.0, 600.0));
    r.release((600.0, 600.0));
    assert!(r.s().engine.nodes().is_empty());
}

#[test]
fn number_fields_commit_on_enter_blur_and_canvas_press() {
    let mut r = Rig::new();
    let id = r.rect((100.0, 100.0), (200.0, 200.0));
    r.click(&format!("x-{id}"));
    r.text("40*2");
    r.key(Key::Enter, Mods::NONE);
    assert_eq!(r.only().x, 80.0);
    assert!(r.s().field.is_none());

    r.click(&format!("w-{id}"));
    r.text("50");
    r.key(Key::Tab, Mods::NONE);
    assert_eq!(r.only().w, 50.0);
    r.text("60");
    // Pressing the canvas deselects, which removes the field. What was typed
    // still counts.
    r.press((600.0, 600.0));
    r.release((600.0, 600.0));
    let n = r.s().engine.node(id).unwrap();
    assert_eq!((n.w, n.h), (50.0, 60.0));

    r.s().engine.select(id, false);
    r.settle();
    r.click(&format!("x-{id}"));
    r.text("7");
    r.key(Key::Escape, Mods::NONE);
    assert_eq!(r.only().x, 80.0, "Escape drops what was typed");
    r.click(&format!("x-{id}"));
    r.key(Key::Up, SHIFT);
    assert_eq!(r.only().x, 90.0);
    r.click(&format!("x-{id}"));
    r.text("abc");
    r.key(Key::Enter, Mods::NONE);
    assert_eq!(r.only().x, 90.0);
}

#[test]
fn dragging_a_label_scrubs_in_one_undo_step() {
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 200.0));
    let (x, y) = r.0.find("scrub-w").unwrap();
    r.0.pointer_down(x, y);
    for i in 1..=5 {
        r.0.pointer_move(x + 10.0 * i as f32, y);
        r.settle();
    }
    r.0.pointer_up(x + 50.0, y);
    r.settle();
    assert_eq!(r.only().w, 150.0);
    r.cmd('z');
    assert_eq!(r.s().engine.nodes()[0].w, 100.0);
}

#[test]
fn space_pans_and_returns_to_the_tool() {
    let mut r = Rig::new();
    r.text("r");
    r.key(Key::Text(" ".into()), Mods::NONE);
    assert_eq!(r.s().engine.tool(), "hand");
    r.drag((300.0, 300.0), (340.0, 320.0));
    assert_eq!(r.s().engine.pan(), (40.0, 20.0));
    r.0.key_up(KeyEvent { key: Key::Text(" ".into()), mods: Mods::NONE });
    r.settle();
    assert_eq!(r.s().engine.tool(), "rect");
}

#[test]
fn the_wheel_pans_and_zooms_at_the_pointer() {
    let mut r = Rig::new();
    let (x, y) = r.at((300.0, 200.0));
    r.0.wheel_event(WheelEvent::new(5.0, -30.0).at(x, y).precise(true));
    r.settle();
    assert_eq!(r.s().engine.pan(), (5.0, -30.0), "the canvas follows the fingers");
    let under = r.s().to_world(300.0, 200.0);
    let cmd = Mods { cmd: true, ..Mods::NONE };
    r.0.wheel_event(WheelEvent::new(0.0, 20.0).at(x, y).precise(true).mods(cmd));
    r.settle();
    assert!(r.s().engine.zoom() > 1.0);
    let now = r.s().to_world(300.0, 200.0);
    assert!((under.0 - now.0).abs() < 1e-6 && (under.1 - now.1).abs() < 1e-6);
}

#[test]
fn double_press_goes_into_a_group_then_edits_the_shape() {
    let mut r = Rig::new();
    let a = r.rect((100.0, 100.0), (200.0, 200.0));
    r.rect((300.0, 100.0), (400.0, 200.0));
    r.cmd('a');
    r.cmd('g');
    let group = r.only().id;
    assert_eq!(r.s().engine.parent(a).unwrap().id, group);
    r.double((150.0, 150.0));
    assert_eq!(r.only().id, a);
    assert!(r.s().expanded.contains(&group), "its row in the layer list is on show");
    r.double((150.0, 150.0));
    assert!(r.s().engine.path_edit_active());
    r.key(Key::Escape, Mods::NONE);
    assert!(!r.s().engine.path_edit_active());
    assert_eq!(r.only().id, a);
}

#[test]
fn layers_reorder_and_nest() {
    let mut r = Rig::new();
    r.text("f");
    r.drag((500.0, 100.0), (700.0, 400.0));
    let frame = r.only().id;
    let a = r.rect((100.0, 100.0), (200.0, 200.0));
    let b = r.rect((100.0, 300.0), (200.0, 400.0));
    let order = |r: &mut Rig| r.s().engine.nodes().iter().map(|n| n.id).collect::<Vec<_>>();
    assert_eq!(order(&mut r), [frame, a, b]);
    // The list shows b, a, frame. Drag b below a.
    let (bx, by) = r.0.find(&format!("layer-{b}")).unwrap();
    let (_, ay) = r.0.find(&format!("layer-{a}")).unwrap();
    r.0.pointer_down(bx, by);
    r.0.pointer_move(bx, ay + 4.0);
    r.settle();
    r.0.pointer_move(bx, ay + 9.0);
    r.settle();
    assert_eq!(r.s().layer_drag.as_ref().unwrap().over, Some((a, Zone::Below)));
    r.0.pointer_up(bx, ay + 9.0);
    r.settle();
    assert_eq!(order(&mut r), [frame, b, a]);
    crate::layers::drop_on(r.s(), &[a], frame, Zone::Into);
    assert_eq!(r.s().engine.parent(a).unwrap().id, frame);
    crate::layers::drop_on(r.s(), &[a], b, Zone::Above);
    assert_eq!(order(&mut r), [frame, b, a]);
}

#[test]
fn layers_are_renamed_in_place() {
    let mut r = Rig::new();
    let a = r.rect((100.0, 100.0), (200.0, 200.0));
    let (x, y) = r.0.find(&format!("layer-{a}")).unwrap();
    for _ in 0..2 {
        r.0.pointer_down(x, y);
        r.0.pointer_up(x, y);
        r.0.frame(0.016);
    }
    r.settle();
    r.text("Logo");
    r.key(Key::Enter, Mods::NONE);
    assert_eq!(r.only().name, "Logo");
    assert_eq!(r.s().renaming, None);
}

#[test]
fn copy_paste_and_delete_work_from_the_keyboard() {
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 200.0));
    r.cmd('c');
    r.cmd('v');
    assert_eq!(r.s().engine.nodes().len(), 2);
    r.key(Key::Delete, Mods::NONE);
    assert_eq!(r.s().engine.nodes().len(), 1);
}

#[test]
fn layers_pictures_and_text_paste_from_the_clipboard() {
    let mut a = Rig::new();
    a.rect((100.0, 100.0), (200.0, 200.0));
    a.cmd('c');
    let mut b = Rig::new();
    b.cmd('v');
    b.cmd('v');
    let at: Vec<f64> = b.s().engine.nodes().iter().map(|n| n.x).collect();
    assert_eq!(at, [116.0, 132.0], "in another window, each a step further");

    let red = rune::clipboard::ClipboardImage::from_rgba(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
    CLIPBOARD.with(|c| c.set_content(rune::ClipboardContent::new("").with_image(red)));
    b.cmd('v');
    b.settle();
    assert!(b.only().kind == ligma_render::NodeKind::Image);
    CLIPBOARD.with(|c| c.set_text("two\nlines"));
    b.cmd('v');
    b.settle();
    assert_eq!((b.only().text.as_str(), b.only().h), ("two\nlines", 44.8));
}

const POSTER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 40">
    <filter id="f"/><rect id="Sky" width="100" height="40" fill="#0000ff" filter="url(#f)"/>
    <image width="10" height="10" href="data:image/gif;base64,R0lGODlhAgABAIAAAP8AAP///yH5BAAAAAAALAAAAAACAAEAAAICBAoAOw=="/></svg>"##;

#[test]
fn svg_files_and_markup_become_layers() {
    let d = temp("svg");
    std::fs::write(d.join("Poster.svg"), POSTER).unwrap();
    std::fs::write(d.join("broken.svg"), "<svg").unwrap();
    let mut r = Rig::new();
    app::place_files(r.s(), &[d.join("Poster.svg")], Some((300.0, 200.0)));
    r.settle();
    let n = r.only().clone();
    assert_eq!((n.name.as_str(), n.x, n.y, n.w, n.h), ("Poster", 250.0, 180.0, 100.0, 40.0));
    assert_eq!(n.children[0].name, "Sky");
    assert!(r.s().cache.borrow().images.used(&[n.children[1].image.clone()].into()).len() == 1, "the picture came along");
    assert!(r.s().notice.take().unwrap().contains("filters"));
    app::place_files(r.s(), &[d.join("broken.svg")], None);
    assert!(r.s().notice.take().unwrap().contains("“broken” can't be imported"));

    for (text, kind) in [(POSTER, ligma_render::NodeKind::Group), ("<svg> tips", ligma_render::NodeKind::Text)] {
        CLIPBOARD.with(|c| c.set_text(text));
        r.cmd('v');
        r.settle();
        assert!(r.s().engine.nodes().last().unwrap().kind == kind, "{text}");
    }
    r.cmd('z');
    r.cmd('z');
    r.cmd('z');
    assert!(r.s().engine.nodes().is_empty(), "each import is one step");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn pdf_pages_become_frames() {
    let d = temp("pdf");
    let mut r = Rig::new();
    let first = r.s().engine.add_frame("First", 200.0, 100.0, 800.0, 600.0);
    let second = r.s().engine.add_frame("Second", 100.0, 100.0, 800.0, 600.0);
    let pdf = r.s().pdf(&[first, second]).unwrap();
    std::fs::write(d.join("Deck.PDF"), &pdf).unwrap();
    // Illustrator files are PDFs by another name.
    std::fs::write(d.join("Deck.ai"), &pdf).unwrap();
    std::fs::write(d.join("broken.pdf"), &pdf[..40]).unwrap();
    // Two files at once are two questions.
    let files = [d.join("Deck.PDF"), d.join("Deck.ai")];
    r.update(move |s| app::place_files(s, &files, Some((300.0, 200.0))));
    for frames in [4, 6] {
        assert!(r.s().modal());
        r.key(Key::Enter, Mods::NONE);
        assert_eq!(r.s().notice.take(), None);
        let nodes = r.s().engine.nodes();
        assert_eq!(nodes.len(), frames);
        let [.., a, b] = nodes else { panic!() };
        assert_eq!(((a.w, a.h), (b.w, b.h)), ((200.0, 100.0), (100.0, 100.0)));
    }
    app::place_files(r.s(), &[d.join("broken.pdf")], None);
    assert!(r.s().notice.take().unwrap().contains("“broken” can't be imported"));
    assert_eq!(r.s().engine.nodes().len(), 6);
    std::fs::remove_dir_all(&d).unwrap();
}

/// A PDF of pages 200 by 100, each in the next color.
fn deck(path: &std::path::Path, colors: &[&str]) {
    let mut s = State::new();
    let mut page = |color: &&str| {
        let id = s.engine.add_frame("Page", 200.0, 100.0, 800.0, 600.0);
        s.engine.update_paint(id, "fills", 0, color, 1.0);
        id
    };
    let frames: Vec<u32> = colors.iter().map(&mut page).collect();
    std::fs::write(path, s.pdf(&frames).unwrap()).unwrap();
}

#[test]
fn the_pages_of_a_pdf_are_chosen_from_previews() {
    let d = temp("pages");
    let file = d.join("Deck.pdf");
    deck(&file, &["#ff0000", "#00ff00", "#0000ff", "#ffff00", "#00ffff"]);
    let (path, again) = (file.clone(), file);
    let open = move |s: &mut State| windows::open(s, std::slice::from_ref(&path));
    let mut r = Rig::new();
    r.update(open.clone());
    assert_eq!(r.s().pages[0].edit.text, "1-5", "all of them, unless the user chooses");
    let preview = (0..200).find_map(|_| {
        std::thread::sleep(Duration::from_millis(20));
        r.s().pages[0].preview(2)
    });
    let (w, h, rgba) = preview.expect("a preview is drawn").to_rgba().unwrap();
    assert_eq!((w, h, &rgba[..4]), (256, 128, &[0, 0, 255, 255][..]));

    r.click("page-1");
    assert_eq!(r.s().pages[0].edit.text, "2");
    let press = |r: &mut Rig, key: &str, mods| {
        let (x, y) = r.0.find(key).unwrap();
        r.0.physical_input(rune::PhysicalInput::Modifiers(mods));
        r.0.pointer_down(x, y);
        r.0.pointer_up(x, y);
        r.0.physical_input(rune::PhysicalInput::Modifiers(Mods::NONE));
        r.settle();
    };
    press(&mut r, "page-3", SHIFT);
    assert_eq!(r.s().pages[0].edit.text, "2-4");
    press(&mut r, "page-2", Mods { cmd: true, ctrl: !cfg!(target_os = "macos"), ..Mods::NONE });
    assert_eq!(r.s().pages[0].edit.text, "2, 4");
    r.update(|s| s.pages[0].edit = rune::TextEdit::new("9"));
    r.click("pages-open");
    assert!(r.s().modal(), "there is no page 9");
    r.update(|s| s.pages[0].edit = rune::TextEdit::new("2, 4-5"));
    r.click("pages-open");
    let names = |r: &mut Rig| r.s().engine.nodes().iter().map(|n| n.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&mut r), ["Page 2", "Page 4", "Page 5"]);
    assert!(!r.s().dirty() && r.s().path.is_none(), "it is a new document");

    // Giving up changes nothing.
    r.update(move |s| app::place_files(s, &[again], None));
    r.key(Key::Escape, Mods::NONE);
    assert!(!r.s().modal());
    assert_eq!(names(&mut r).len(), 3);

    // Next to another document, the question has a window of its own.
    r.update(open.clone());
    assert!(!r.s().modal());
    assert_eq!(windows::all().len(), 2);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn exported_pictures_show_whole_styled_strokes() {
    let mut r = Rig::new();
    let line = r##"<svg viewBox="0 0 60 20"><path d="M10 10H50" stroke="#ff0000" stroke-width="10" stroke-dasharray="10 20" stroke-linecap="CAP"/></svg>"##;
    // Square ends reach further, into the gap after a dash too.
    let cases = [("butt", (50, 10), 1, [7, 17, 25, 37], 0), ("square", (55, 15), 7, [10, 20, 27, 40], 255)];
    for (cap, size, y, at, after_dash) in cases {
        r.s().import_svg(&line.replace("CAP", cap), "line", None).unwrap();
        let id = r.s().engine.selection()[0];
        let out = r.s().exported(id, 1.0, ligma_render::ExportFormat::Png).unwrap();
        let out = image::load_from_memory(&out).unwrap().to_rgba8();
        assert_eq!(out.dimensions(), size, "room for the stroke");
        let row: Vec<u8> = at.map(|x| out.get_pixel(x, y).0[3]).to_vec();
        assert_eq!(row, [255, after_dash, 0, 255], "{cap}");
    }
    r.settle();
}

#[test]
fn recent_documents_open_from_the_title() {
    let d = temp("recent");
    for name in ["one", "two"] {
        let mut r = Rig::new();
        r.s().data = Some(d.clone());
        r.rect((100.0, 100.0), (200.0, 200.0));
        r.s().save_to(d.join(format!("{name}.ligma"))).unwrap();
    }
    let mut r = Rig::new();
    r.s().data = Some(d.clone());
    menus::recent_changed(None);
    r.click("title");
    r.0.resolve_popup(Some("recent-1")).unwrap();
    r.settle();
    assert_eq!(r.s().title(), "one");
    std::fs::remove_dir_all(&d).unwrap();
}

pub fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ligma-app-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn closing_asks_about_unsaved_changes() {
    let d = temp("close");
    let mut r = Rig::new();
    assert_eq!(r.0.request_quit(QuitReason::User), QuitResponse::Quit, "nothing to lose");
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 200.0));
    assert_eq!(r.0.request_close(), CloseResponse::Defer);
    r.settle();
    assert!(r.s().prompt.is_some());
    r.click("cancel");
    assert!(r.s().prompt.is_none() && r.0.take_shell_request().is_none());

    r.0.request_close();
    r.settle();
    r.key(Key::Escape, Mods::NONE);
    assert!(r.s().prompt.is_none(), "Escape cancels");

    r.0.request_close();
    r.settle();
    r.click("save");
    let path = d.join("Poster");
    r.0.resolve_file_dialog(Some(path.clone())).unwrap();
    r.settle();
    assert_eq!(r.0.take_shell_request(), Some(rune::Shell::Close));
    assert!(path.with_extension("ligma").exists());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn quitting_goes_on_from_window_to_window() {
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 200.0));
    assert_eq!(r.0.request_quit(QuitReason::User), QuitResponse::Defer);
    r.settle();
    r.click("discard");
    assert!(r.s().dirty() && r.s().settled(), "asked once");
    // Another window's Cancel keeps the app, and this document in it.
    windows::stay(r.s());
    assert!(!r.s().settled());
    assert_eq!(r.0.request_quit(QuitReason::User), QuitResponse::Defer);
    r.settle();
    r.click("discard");
    r.rect((300.0, 100.0), (400.0, 200.0));
    assert!(!r.s().settled(), "this is new since");
    assert_eq!(r.0.request_quit(QuitReason::User), QuitResponse::Defer);
}

#[test]
fn every_document_gets_its_own_window() {
    use windows::Showing::{Blank, File, Untitled};
    let d = temp("windows").canonicalize().unwrap();
    let file = |n: &str| d.join(format!("{n}.ligma"));
    for n in ["a", "b", "c"] {
        let mut r = Rig::new();
        r.rect((100.0, 100.0), (200.0, 200.0));
        r.s().save_to(file(n)).unwrap();
        windows::leave_all();
    }
    let mut r = Rig::new();
    assert_eq!(windows::all(), [Blank]);
    windows::open(r.s(), &[file("a"), file("b")]);
    assert_eq!(windows::all(), [File(file("a")), File(file("b"))]);
    assert_eq!(r.s().title(), "a", "the empty window is used first");
    windows::open(r.s(), &[d.join("../").join(d.file_name().unwrap()).join("b.ligma")]);
    assert_eq!(windows::all().len(), 2, "it is open already");

    std::fs::write(file("bad"), "{").unwrap();
    windows::open(r.s(), &[file("bad")]);
    assert!(r.s().notice.take().unwrap().contains("“bad”"));
    assert_eq!(windows::all().len(), 2, "no window for a file that can't be shown");

    windows::leave_all();
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 200.0));
    assert_eq!(windows::all(), [Untitled]);
    windows::open(r.s(), &[file("c")]);
    assert_eq!(windows::all(), [Untitled, File(file("c"))]);
    assert!(r.s().dirty() && r.s().prompt.is_none(), "nobody has to choose");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_saved_file_carries_its_picture() {
    let d = temp("preview");
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (300.0, 200.0));
    r.s().save_to(d.join("a.ligma")).unwrap();
    let file = std::fs::read_to_string(d.join("a.ligma")).unwrap();
    let (_, picture) = file.rsplit_once(r#","preview":""#).unwrap();
    use base64::Engine as _;
    let picture = base64::engine::general_purpose::STANDARD.decode(picture.trim_end_matches("\"}")).unwrap();
    let picture = image::load_from_memory(&picture).unwrap();
    assert_eq!((picture.width(), picture.height()), (400, 200), "twice its size at most");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_cancelled_save_keeps_the_document_open() {
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 200.0));
    r.0.request_close();
    r.settle();
    r.key(Key::Enter, Mods::NONE); // Save is the default button
    r.0.resolve_file_dialog(None).unwrap();
    r.settle();
    assert!(r.0.take_shell_request().is_none() && r.s().dirty());
}

#[test]
fn documents_save_and_open_with_their_pictures() {
    let d = temp("open");
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(800, 400, image::Rgba([255, 0, 0, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(d.join("red.png"), png.into_inner()).unwrap();

    let mut r = Rig::new();
    app::place_files(r.s(), &[d.join("red.png")], Some((300.0, 200.0)));
    r.settle();
    let n = r.only();
    assert_eq!((n.x, n.y, n.w, n.h), (100.0, 100.0, 400.0, 200.0));
    let key = n.image.clone();
    r.cmd('s');
    r.0.resolve_file_dialog(Some(d.join("a.ligma"))).unwrap();
    r.settle();
    assert!(!r.s().dirty(), "{:?}", r.s().notice);

    let mut r = Rig::new();
    r.s().open(&d.join("a.ligma")).unwrap();
    r.settle();
    assert!(!r.s().dirty());
    assert_eq!(r.s().engine.nodes()[0].image, key);
    let id = r.s().engine.nodes()[0].id;
    let out = r.s().exported(id, 0.5, ligma_render::ExportFormat::Png).unwrap();
    let out = image::load_from_memory(&out).unwrap().to_rgba8();
    assert_eq!((out.dimensions(), out.get_pixel(100, 50).0), ((200, 100), [255, 0, 0, 255]));

    std::fs::write(d.join("bad.ligma"), "{").unwrap();
    app::place_files(r.s(), &[d.join("bad.ligma")], None);
    assert!(r.s().notice.is_some());
    assert!(r.s().open(&d.join("bad.ligma")).is_err());
    assert_eq!(r.s().engine.nodes().len(), 1, "a failed open keeps the document");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn pictures_and_artwork_open_as_new_documents() {
    let d = temp("artwork");
    image::RgbImage::from_pixel(900, 300, image::Rgb([0, 0, 255])).save(d.join("sky.JPG")).unwrap();
    std::fs::write(d.join("Poster.svg"), POSTER).unwrap();
    std::fs::write(d.join("broken.jpg"), "no").unwrap();
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 200.0));
    r.s().path = Some(d.join("old.ligma"));

    assert!(r.s().open(&d.join("broken.jpg")).unwrap_err().contains("“broken” can't be imported"));
    assert_eq!((r.s().engine.nodes().len(), r.s().path.is_some()), (1, true), "a failed open keeps the document");

    r.s().open(&d.join("sky.JPG")).unwrap();
    r.settle();
    let n = r.s().engine.nodes()[0].clone();
    assert_eq!((n.w, n.h), (900.0, 300.0), "at its real size");
    assert!(r.s().cache.borrow().images.bytes(&n.image).is_some());
    assert!(r.s().path.is_none(), "saving doesn't write over the picture");
    assert!(!r.s().dirty() && !r.s().engine.can_undo());

    r.s().open(&d.join("Poster.svg")).unwrap();
    assert_eq!(r.s().engine.nodes()[0].name, "Poster");
    assert!(r.s().notice.take().unwrap().contains("filters"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn several_files_are_placed_at_once() {
    let d = temp("several");
    for name in ["a.jpg", "b.png"] {
        image::RgbImage::from_pixel(100, 100, image::Rgb([0, 0, 255])).save(d.join(name)).unwrap();
    }
    std::fs::write(d.join("bad.png"), "no").unwrap();
    let mut r = Rig::new();
    app::place_files(r.s(), &["a.jpg", "bad.png", "b.png"].map(|n| d.join(n)), Some((300.0, 200.0)));
    let at: Vec<_> = r.s().engine.nodes().iter().map(|n| (n.x, n.y)).collect();
    assert_eq!(at, [(250.0, 150.0), (298.0, 198.0)]);
    assert!(r.s().notice.take().unwrap().contains("“bad”"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn layers_export_as_jpeg_and_copy_as_png() {
    let mut r = Rig::new();
    let dot = r##"<svg viewBox="0 0 40 40"><circle cx="20" cy="20" r="20" fill="#ff0000"/></svg>"##;
    r.s().import_svg(dot, "Dot", None).unwrap();
    let id = r.s().engine.selection()[0];
    let jpg = r.s().exported(id, 2.0, ligma_render::ExportFormat::Jpg).unwrap();
    assert!(image::guess_format(&jpg).unwrap() == image::ImageFormat::Jpeg);
    let jpg = image::load_from_memory(&jpg).unwrap().to_rgb8();
    let near = |x, y, want: [u8; 3]| jpg.get_pixel(x, y).0.iter().zip(want).all(|(a, b)| a.abs_diff(b) < 8);
    assert_eq!(jpg.dimensions(), (80, 80));
    assert!(near(40, 40, [255, 0, 0]) && near(1, 1, [255, 255, 255]), "white where nothing is");

    r.settle();
    r.key(Key::Command('c'), Mods { cmd: true, shift: true, ctrl: !cfg!(target_os = "macos"), ..Mods::NONE });
    r.cmd('v');
    r.settle();
    let n = r.s().engine.nodes().last().unwrap().clone();
    assert!(n.kind == ligma_render::NodeKind::Image, "the clipboard holds a picture");
    let png = r.s().cache.borrow().images.rgba(&n.image).unwrap();
    assert_eq!((png.dimensions(), png.get_pixel(0, 0).0[3]), ((80, 80), 0));
}

#[test]
fn a_crash_loses_nothing() {
    let d = temp("crash");
    let mut r = Rig::new();
    r.s().backup = Some(file::Backup::new(&d).unwrap());
    r.s().path = Some(PathBuf::from("/tmp/Poster.ligma"));
    assert!(r.s().backup_due().is_none(), "nothing changed yet");
    r.rect((100.0, 100.0), (200.0, 200.0));
    r.s().backup_due().unwrap().write();
    assert!(r.s().backup_due().is_none(), "one backup per change");
    let left = d.join("copy.ligma");
    std::fs::copy(r.s().backup.as_ref().unwrap().path(), &left).unwrap();

    let mut next = Rig::new();
    next.s().backup = Some(file::Backup::new(&d).unwrap());
    let lost = file::orphans(&d).remove(0);
    assert_eq!(lost, left);
    next.s().recover(lost).unwrap();
    assert_eq!(next.s().engine.nodes().len(), 1);
    assert_eq!(next.s().title(), "Poster");
    assert!(next.s().dirty());
    assert!(left.exists(), "kept until the new session has its own copy");
    next.s().backup_due().unwrap().write();
    assert!(!left.exists());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_color_drag_is_one_undo_step() {
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 200.0));
    let before = r.only().fills[0].color.clone();
    r.click("swatch-fills-0-flat");
    let (x, y) = r.0.find("color-picker").unwrap();
    r.0.pointer_down(x - 60.0, y - 60.0);
    r.settle();
    r.0.pointer_move(x + 60.0, y - 40.0);
    r.settle();
    r.0.pointer_up(x + 60.0, y - 40.0);
    r.settle();
    assert_ne!(r.only().fills[0].color, before);
    r.key(Key::Escape, Mods::NONE);
    assert!(r.s().picker.is_none());
    r.cmd('z');
    assert_eq!(r.s().engine.nodes()[0].fills[0].color, before);
}

#[test]
fn every_shortcut_belongs_to_one_command() {
    let mut keys: Vec<&str> = COMMANDS.iter().map(|c| c.keys).filter(|k| !k.is_empty()).collect();
    for k in &keys {
        assert!(k.parse::<rune::Shortcut>().is_ok(), "{k}");
    }
    let count = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), count);
}

/// Run with `CARGO_PROFILE_DEV_OPT_LEVEL=2 cargo test -- --ignored --nocapture` to see how long
/// the app takes to prepare a frame of a large document.
#[test]
#[ignore = "prints timings"]
fn time_a_large_document() {
    let mut r = Rig::new();
    let kinds = ["rect", "ellipse", "text"];
    let nodes: Vec<serde_json::Value> = (0..5000_u32)
        .map(|i| {
            serde_json::json!({
                "id": i + 1, "name": format!("Layer {i}"), "kind": kinds[i as usize % 3],
                "x": f64::from(i % 100) * 110.0, "y": f64::from(i / 100) * 110.0, "w": 100.0, "h": 100.0,
                "fills": [{"color": "#0ea5e9", "opacity": 1.0}], "opacity": 1.0, "cornerRadius": 0.0,
                "text": "Hello from this layer", "fontSize": 16.0,
            })
        })
        .collect();
    let doc = serde_json::json!({"version": 2, "nodes": nodes, "next_id": 5001}).to_string();
    assert!(r.s().engine.load_json(&doc));
    r.s().engine.clear_selection();
    for (name, fit) in [("all 5000 layers on screen", true), ("zoomed in to about 40", false)] {
        if fit {
            let (w, h) = r.s().view();
            r.s().engine.zoom_to_fit(w, h);
        } else {
            r.s().engine.set_zoom(1.0, 0.0, 0.0);
        }
        r.settle();
        let (x, y) = r.at((300.0, 300.0));
        let start = r.s().engine.pan();
        let mut times: Vec<f64> = (0..9)
            .map(|i| {
                let t = std::time::Instant::now();
                r.0.wheel_event(WheelEvent::new(0.0, if i % 4 < 2 { 10.0 } else { -10.0 }).at(x, y).precise(true));
                r.0.frame(0.016);
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let t = std::time::Instant::now();
        for _ in 0..4 {
            let (w, h) = r.s().view();
            let s = r.s();
            let mut cache = s.cache.borrow_mut();
            let mut p = crate::painter::RunePainter::new(&mut cache, w as f32, h as f32);
            s.engine.render(&mut p, w, h);
            p.finish();
        }
        println!("drawing alone: {:.1} ms", t.elapsed().as_secs_f64() * 250.0);
        assert_ne!(r.s().engine.pan(), start);
        println!("{name}: median {:.1} ms, slowest {:.1} ms", times[4], times[8]);
    }
}

const ALT: Mods = Mods { alt: true, ..Mods::NONE };

#[test]
fn escape_puts_a_drag_back() {
    let mut r = Rig::new();
    let id = r.rect((100.0, 100.0), (200.0, 200.0));
    r.press((150.0, 150.0));
    r.move_to((250.0, 250.0));
    r.key(Key::Right, Mods::NONE);
    assert_eq!(r.only().x, 200.0, "arrows wait until the drag is over");
    r.key(Key::Escape, Mods::NONE);
    assert_eq!((r.only().id, r.only().x), (id, 100.0));
    r.move_to((300.0, 300.0));
    r.release((300.0, 300.0));
    assert_eq!(r.only().x, 100.0);
}

#[test]
fn return_and_tab_walk_the_layers() {
    let mut r = Rig::new();
    let a = r.rect((100.0, 100.0), (200.0, 200.0));
    let b = r.rect((300.0, 100.0), (400.0, 200.0));
    r.cmd('a');
    r.cmd('g');
    let group = r.only().id;
    r.key(Key::Enter, Mods::NONE);
    assert_eq!(r.s().engine.selection(), [a, b]);
    r.key(Key::Tab, Mods::NONE);
    let first = r.only().id;
    r.key(Key::Tab, Mods::NONE);
    assert!(first != r.only().id && [a, b].contains(&r.only().id));
    r.key(Key::Enter, SHIFT);
    assert_eq!(r.only().id, group);
}

#[test]
fn digits_set_the_opacity_in_one_step() {
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 200.0));
    r.text("4");
    assert_eq!(r.only().opacity, 0.4);
    r.text("5");
    assert_eq!(r.only().opacity, 0.45);
    r.cmd('z');
    assert_eq!(r.only().opacity, 1.0);
    r.s().digit = None;
    r.text("0");
    assert_eq!(r.only().opacity, 1.0);
}

#[test]
fn several_layers_are_edited_together() {
    let mut r = Rig::new();
    let a = r.rect((100.0, 100.0), (200.0, 200.0));
    let b = r.rect((300.0, 100.0), (400.0, 260.0));
    r.cmd('a');
    r.click(&format!("h-{a}"));
    r.text("50");
    r.key(Key::Enter, Mods::NONE);
    r.click("add-shadow");
    let look = |r: &mut Rig, id| r.s().engine.node(id).map(|n| (n.h, n.shadows.len())).unwrap();
    assert_eq!((look(&mut r, a), look(&mut r, b)), ((50.0, 1), (50.0, 1)));
    // Dragging a label moves both by as much.
    let (x, y) = r.0.find("scrub-x").unwrap();
    r.0.pointer_down(x, y);
    r.0.pointer_move(x + 10.0, y);
    r.settle();
    r.0.pointer_up(x + 10.0, y);
    r.settle();
    let at: Vec<f64> = r.s().engine.nodes().iter().map(|n| n.x).collect();
    assert_eq!(at, [110.0, 310.0]);
    r.cmd('z');
    r.cmd('z');
    r.cmd('z');
    assert_eq!((look(&mut r, a), look(&mut r, b)), ((100.0, 0), (160.0, 0)));
}

#[test]
fn a_frame_of_a_known_size_is_one_press() {
    let mut r = Rig::new();
    r.text("f");
    r.click("frame-A4");
    assert_eq!((r.only().name.as_str(), r.only().w, r.only().h), ("A4", 595.0, 842.0));
    assert_eq!(r.s().engine.tool(), "select");
}

#[test]
fn every_artboard_is_exported_under_its_own_name() {
    let d = temp("export-all");
    let mut r = Rig::new();
    for _ in 0..2 {
        r.text("f");
        r.click("frame-iPhone 17");
    }
    let id = r.only().id;
    r.s().engine.add_export_preset(id);
    r.s().engine.set_export_preset(id, 0, 2.0, "png");
    r.s().engine.add_export_preset(id);
    r.s().engine.set_export_preset(id, 1, 1.0, "svg");
    r.click("title");
    r.0.resolve_popup(Some("Export All Frames…")).unwrap();
    r.0.resolve_file_dialog(Some(d.clone())).unwrap();
    r.settle();
    let mut names: Vec<String> =
        std::fs::read_dir(&d).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["iPhone 17.png", "iPhone 17.svg", "iPhone 17@2x.png"]);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn frames_export_as_the_pages_of_a_pdf() {
    let d = temp("pdf-export");
    let mut r = Rig::new();
    assert!(!app::available(r.s(), Cmd::ExportPages), "there are no frames yet");
    for x in [100.0, 300.0] {
        r.s().engine.set_tool("frame");
        r.drag((x, 100.0), (x + 150.0, 200.0));
    }
    let pages = |r: &mut Rig, name: &str| {
        r.key(Key::Command('e'), Mods { cmd: true, alt: true, ctrl: !cfg!(target_os = "macos"), ..Mods::NONE });
        r.0.resolve_file_dialog(Some(d.join(name))).unwrap();
        r.settle();
        assert!(r.s().notice.is_none(), "{:?}", r.s().notice);
        let pdf = std::fs::read(d.join(name)).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        String::from_utf8_lossy(&pdf).matches("/MediaBox").count()
    };
    r.s().engine.clear_selection();
    assert_eq!(pages(&mut r, "all.pdf"), 2);
    let first = r.s().engine.nodes()[0].id;
    r.s().engine.select(first, false);
    assert_eq!(pages(&mut r, "one.pdf"), 1, "a selection picks the frames");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn clicked_text_grows_and_its_words_get_their_own_look() {
    let mut r = Rig::new();
    r.text("t");
    r.press((100.0, 100.0));
    r.release((100.0, 100.0));
    r.text("Hi");
    let short = r.only().w;
    r.text(" there");
    assert!(r.only().w > short * 2.0 && r.only().h < 30.0);
    let id = r.only().id;
    r.key(Key::Left, Mods { alt: true, shift: true, ..Mods::NONE });
    r.key(Key::Home, SHIFT);
    r.click(&format!("span-hex-{id}"));
    r.text("ff0000");
    r.key(Key::Enter, Mods::NONE);
    assert_eq!(r.only().spans[0].color, "#ff0000");
}

#[test]
fn alt_shows_distances_without_moving_the_pointer() {
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 200.0));
    r.rect((300.0, 100.0), (400.0, 200.0));
    r.move_to((150.0, 150.0));
    assert!(r.s().engine.measured().is_empty());
    r.0.physical_input(rune::PhysicalInput::Modifiers(ALT));
    r.settle();
    assert_eq!(r.s().engine.measured(), [100.0]);
}

#[test]
fn a_photo_shows_the_way_the_camera_was_held() {
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(40, 20).write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    let turned = ligma_formats::orientation::with_orientation(&jpeg.into_inner(), 6);
    let mut images = crate::images::Images::default();
    let picture = images.import(turned).unwrap();
    assert_eq!((picture.width, picture.height), (20, 40));
    assert_eq!(images.rgba(&picture.key).unwrap().dimensions(), (20, 40));
}

#[test]
fn signing_in_starts_from_the_keyboard() {
    let mut r = Rig::new();
    r.rect((100.0, 100.0), (200.0, 200.0));
    r.key(Key::Command('o'), Mods { cmd: true, shift: true, ..Mods::NONE });
    r.settle();
    assert!(r.s().modal());
    r.key(Key::Enter, Mods::NONE);
    r.settle();
    assert!(r.0.take_url_requests()[0].contains("/api/auth/google/start?native_port="));
    r.key(Key::Escape, Mods::NONE);
    r.settle();
    r.key(Key::Escape, Mods::NONE);
    r.settle();
    assert!(!r.s().modal(), "Escape gives up, then closes");
}

/// The names of the layers in a file.
fn layers_in(path: &Path) -> Vec<String> {
    let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    doc["nodes"].as_array().unwrap().iter().map(|n| n["name"].as_str().unwrap().to_string()).collect()
}

/// A saved document with one layer, "Mine", and the same file in another app.
fn shared(d: &Path) -> (Rig, Rig, PathBuf) {
    let file = d.join("Poster.ligma");
    let mut here = Rig::new();
    here.rect((100.0, 100.0), (200.0, 200.0));
    let id = here.only().id;
    here.s().engine.set_name(id, "Mine");
    here.s().save_to(file.clone()).unwrap();
    let mut there = Rig::new();
    there.s().open(&file).unwrap();
    (here, there, file)
}

#[test]
fn a_file_that_moves_is_followed() {
    let d = temp("moves");
    let (mut r, _, file) = shared(&d);
    let to = d.join("Flyer.ligma");
    std::fs::rename(&file, &to).unwrap();
    disk::check_now(r.s());
    assert_eq!(r.s().title(), "Flyer");
    assert!(!r.s().dirty());
    // Also when there was no time to notice.
    std::fs::rename(&to, d.join("Card.ligma")).unwrap();
    r.rect((300.0, 100.0), (400.0, 200.0));
    // The same place, reached in another way.
    r.s().save_to(d.join(".").join("..").join(d.file_name().unwrap()).join("Flyer.ligma")).unwrap();
    assert_eq!(layers_in(&d.join("Card.ligma")).len(), 2);
    assert!(!to.exists() && !file.exists(), "saving made no second file");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_change_on_disk_comes_in() {
    let d = temp("changes");
    let (mut here, mut there, file) = shared(&d);
    there.rect((300.0, 100.0), (400.0, 200.0));
    there.s().save_to(file.clone()).unwrap();
    disk::check_now(here.s());
    assert_eq!(here.s().engine.nodes().len(), 2);
    assert!(!here.s().dirty() && here.s().notice.is_some());

    // With changes on both sides, saving right away keeps both.
    let (a, b) = (here.s().engine.nodes()[0].id, there.s().engine.nodes()[1].id);
    there.s().engine.set_name(b, "Theirs");
    there.s().save_to(file.clone()).unwrap();
    here.s().engine.set_name(a, "Mine too");
    here.s().save_to(file.clone()).unwrap();
    assert_eq!(layers_in(&file), ["Mine too", "Theirs"]);
    assert!(!here.s().dirty());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_clash_on_disk_is_shown_before_the_window_closes() {
    let d = temp("clash");
    let (mut here, mut there, file) = shared(&d);
    for (r, name) in [(&mut there, "Theirs"), (&mut here, "Ours")] {
        let id = r.s().engine.nodes()[0].id;
        r.s().engine.set_name(id, name);
    }
    there.s().save_to(file.clone()).unwrap();
    here.0.request_close();
    here.settle();
    here.key(Key::Enter, Mods::NONE); // Save
    here.settle();
    assert_eq!(here.s().engine.conflict_count(), 1);
    assert!(here.0.take_shell_request().is_none(), "there is something to choose first");
    assert_eq!(layers_in(&file), ["Theirs"]);
    here.s().engine.settle_conflict(0, true);
    here.s().save_to(file.clone()).unwrap();
    assert_eq!(layers_in(&file), ["Ours"]);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_deleted_file_is_not_the_end_of_the_document() {
    let d = temp("deleted");
    let (mut r, _, file) = shared(&d);
    let kept = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    disk::check_now(r.s());
    assert!(!r.s().dirty(), "it may be back in a moment");
    disk::check_now(r.s());
    assert!(r.s().dirty() && r.s().notice.is_some());
    std::fs::write(&file, &kept).unwrap();
    disk::check_now(r.s());
    assert!(!r.s().dirty() && r.s().notice.is_none(), "it is back");
    std::fs::remove_file(&file).unwrap();
    r.s().save_to(file.clone()).unwrap();
    assert_eq!(layers_in(&file), ["Mine"]);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn saving_keeps_a_version_that_cannot_be_read() {
    let d = temp("foreign");
    let (mut r, _, file) = shared(&d);
    std::fs::write(&file, r#"{"version":999,"nodes":[]}"#).unwrap();
    disk::check_now(r.s());
    assert_eq!(r.only().name, "Mine");
    assert!(r.s().notice.take().is_some());
    disk::check_now(r.s());
    assert!(r.s().notice.is_none(), "said once");
    r.s().save_to(file.clone()).unwrap();
    assert_eq!(layers_in(&file), ["Mine"]);
    assert!(std::fs::read_to_string(d.join("Poster (other version).ligma")).unwrap().contains("999"));
    std::fs::remove_dir_all(&d).unwrap();
}
