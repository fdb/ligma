//! Ligma for the desktop: the shared Rust core in a Rune window.

// A release build on Windows shouldn't open a console next to the window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod clipboard;
mod cloud;
mod disk;
mod file;
mod fonts;
mod icons;
mod images;
mod inspector;
mod layers;
mod menus;
mod pages;
mod painter;
mod stage;
#[cfg(test)]
mod tests;
mod typing;
mod ui;
mod windows;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ligma_editor::Engine;
use ligma_render::NodeKind;
use rune::{
    App, AppSpec, Cx, El, Key, KeyEvent, PopupItem, PopupMenu, Titlebar, Tx, col, el, icon,
    row, text,
};
use rune_kit::{Kit, Menu, PaletteSeed};

use app::{Answer, COMMANDS, Cmd, Needs, Next, State, run};
use ui::BODY;

static FONTS: &[&[u8]] = &[
    include_bytes!("../../../crates/ligma-render/fonts/HankenGrotesk.ttf"),
    include_bytes!("../../../crates/ligma-render/fonts/HankenGrotesk-Italic.ttf"),
];

const BAR: f32 = 44.0;

const TOOLS: [(&str, &rune::Icon, &str, &str); 7] = [
    ("select", &icons::SELECT, "Move", "v"),
    ("frame", &icons::FRAME, "Frame", "f"),
    ("rect", &icons::RECT, "Rectangle", "r"),
    ("ellipse", &icons::ELLIPSE, "Ellipse", "o"),
    ("pen", &icons::PEN, "Pen", "p"),
    ("text", &icons::TEXT, "Text", "t"),
    ("hand", &icons::HAND, "Hand", "h"),
];

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    menus::sync(s);
    let dark = cx.system_dark();
    ui::set_dark(dark);
    s.engine.set_dark(dark);
    let viewing = s.cloud.read_only();
    let kit = Kit::from_palette(PaletteSeed { bg: ui::panel(), fg: ui::ink(), accent: ui::accent() });
    let mut root = col()
        .w_full()
        .h_full()
        .fill(ui::panel())
        .child(top_bar(s, cx));
    let mut body = row().key("body").grow(1.0).min_h(0.0).w_full().items_stretch();
    if !viewing {
        body = body.child(layers::view(s, cx));
    }
    body = body.child(stage::view(s, cx));
    if !viewing {
        body = body.child(inspector::view(s, cx));
    }
    root = root.child(body);
    if let Some(list) = cloud::conflicts(s, cx.window_size().0) {
        root = root.child(list);
    }
    if let Some(picker) = inspector::picker(s, &kit, cx) {
        root = root.child(picker);
    }
    if let Some(open) = &s.popup {
        let mut layer = Vec::new();
        let _ = Menu::from_popup_menu("popup", open, |s: &mut State, picked, tx: &mut Tx| {
            s.popup = None;
            tx.resolve_popup_menu(picked);
        })
        .build(&kit, &mut layer);
        root = root.children(layer);
    }
    if let Some(dialog) = cloud::dialog(s) {
        root = root.child(dialog);
    }
    if let Some(dialog) = pages::dialog(s, cx.window_size()) {
        root = root.child(dialog);
    }
    // On top, as it may say why the dialog didn't do what it was asked.
    if let Some(note) = &s.notice {
        root = root.child(notice(note, cx.window_size().0));
    }
    if let Some(prompt) = s.prompt.as_ref().filter(|_| !menus::asks(s)) {
        root = root.child(unsaved(s, &prompt.0));
    }
    root
}

fn top_bar(s: &State, cx: &mut Cx<State>) -> El {
    let insets = cx.chrome_insets();
    let mut tools = row().key("tools").gap(2.0).center_y();
    let shown: &[_] = if s.cloud.read_only() { &[] } else { &TOOLS };
    for &(id, glyph, name, key) in shown {
        let on = s.engine.tool() == id;
        let help = format!("{name} ({})", key.to_uppercase());
        let button = el()
            .key(format!("tool-{id}"))
            .size(32.0, 30.0)
            .center()
            .radius(6.0)
            .label(name)
            .help(help)
            .checked(on)
            .keyboard_focus_only()
            .on_press(move |s: &mut State| set_tool(s, id))
            .child(icon(glyph, 16.0).color(if on { ui::on_tint() } else { ui::ink() }));
        tools = tools.child(if on { button.fill(ui::tint()) } else { button.hover_fill(ui::ground()) });
    }
    let name = row()
        .key("title")
        .h(28.0)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .radius(6.0)
        .hover_fill(ui::ground())
        .label("Document")
        .keyboard_focus_only()
        .on_press(document_menu)
        .child(text(s.title()).font(ui::NAME).color(ui::ink()).max_w(180.0).truncate())
        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(ui::mid()));
    let name = if let Some(status) = cloud::status_label(s) {
        name.child(status)
    } else if s.dirty() { name.child(text("Edited").font(ui::SMALL).color(ui::mid())) } else { name };
    let zoom = row()
        .key("zoom")
        .h(28.0)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .radius(5.0)
        .hover_fill(ui::ground())
        .label("Zoom")
        .help("Zoom")
        .keyboard_focus_only()
        .on_press(|s: &mut State, tx: &mut Tx| {
            s.settle();
            command_menu(s, &[Cmd::ZoomIn, Cmd::ZoomOut, Cmd::ZoomActual, Cmd::ZoomFit, Cmd::ZoomSelection], "zoom", tx);
        })
        .child(text(format!("{:.0}%", s.engine.zoom() * 100.0)).font(BODY).color(ui::ink()))
        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(ui::mid()));
    row()
        .key("top-bar")
        .w_full()
        .h(BAR)
        .pl(insets.leading.max(16.0))
        .pr(insets.trailing.max(12.0))
        .center_y()
        .justify_between()
        .fill(ui::panel())
        .border_sides([0.0, 0.0, 1.0, 0.0], ui::line())
        .window_drag()
        .child(row().key("left").grow(1.0).min_w(0.0).child(name))
        .child(tools)
        .child(
            row()
                .key("right")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .center_y()
                .justify_end()
                .child(zoom),
        )
}

/// A menu of commands under a control.
fn command_menu(s: &State, cmds: &'static [Cmd], anchor: &'static str, tx: &mut Tx) {
    let menu = cmds.iter().fold(PopupMenu::new(), |menu, &cmd| menu.item(app::menu_item(s, cmd)));
    tx.popup_menu(menu, anchor, move |s: &mut State, picked, tx| {
        if let Some(&cmd) = cmds.iter().find(|&&c| picked.is_some_and(|p| app::command(c).title == p)) {
            run(s, cmd, tx);
        }
    });
}

/// The menu under the document's name: file commands and recent documents.
fn document_menu(s: &mut State, tx: &mut Tx) {
    s.settle();
    let recent = menus::recent(s);
    let recent: Vec<PathBuf> = recent.into_iter().filter(|p| s.path.as_ref() != Some(p)).collect();
    let mut cmds = vec![Cmd::New, Cmd::Open, Cmd::OpenCloud, Cmd::Save, Cmd::SaveAs];
    cmds.extend(match s.cloud.open {
        Some(_) => &[Cmd::RenameCloud, Cmd::ShareCloud][..],
        None => &[Cmd::SaveCloud],
    });
    cmds.extend([Cmd::PlaceImage, Cmd::Export, Cmd::ExportAll]);
    let mut menu = PopupMenu::new();
    for &cmd in &cmds {
        if cmd == Cmd::Save {
            if !recent.is_empty() {
                menu = menu.separator();
            }
            for (i, path) in recent.iter().enumerate() {
                menu = menu.item(PopupItem::new(format!("recent-{i}"), file::name(path)));
            }
        }
        if matches!(cmd, Cmd::Save | Cmd::SaveCloud | Cmd::RenameCloud | Cmd::PlaceImage) {
            menu = menu.separator();
        }
        menu = menu.item(app::menu_item(s, cmd));
    }
    tx.popup_menu(menu, "title", move |s: &mut State, picked, tx| {
        let Some(picked) = picked else { return };
        if let Some(i) = picked.strip_prefix("recent-").and_then(|i| i.parse::<usize>().ok()) {
            windows::open(s, &recent[i..=i]);
        } else if let Some(&cmd) = cmds.iter().find(|&&c| app::command(c).title == picked) {
            run(s, cmd, tx);
        }
    });
}

fn notice(message: &str, window: f32) -> El {
    let w = 440.0_f32.min(window - 32.0);
    row()
        .key("notice")
        .absolute((window - w) / 2.0, BAR + 12.0)
        .w(w)
        .px(14.0)
        .py(10.0)
        .gap(12.0)
        .center_y()
        .radius(8.0)
        .fill(ui::ink())
        .shadow(6.0, 18.0, rune::Color::BLACK.alpha(0.2))
        .hit()
        .role("alert")
        .child(text(message.to_string()).font(BODY).color(ui::panel()).wrap().grow(1.0).min_w(0.0))
        .child(
            text("Dismiss")
                .key("dismiss")
                .font(ui::HEADING)
                .color(ui::panel())
                .keyboard_focus_only()
                .on_press(|s: &mut State| s.notice = None),
        )
}

/// The question before unsaved changes would be lost.
fn unsaved(s: &State, next: &Next) -> El {
    let button = |key: &str, title: &str, main: bool, f: fn(&mut State, &mut Tx)| {
        let b = el()
            .key(key.to_string())
            .h(30.0)
            .px(14.0)
            .center()
            .radius(6.0)
            .on_press(f)
            .child(text(title.to_string()).font(BODY).color(if main { ui::on_accent() } else { ui::ink() }));
        if main { b.fill(ui::accent()).default_button().autofocus() } else { b.border(1.0, ui::line()).hover_fill(ui::ground()) }
    };
    let (question, detail) = menus::question(s, next);
    let card = col()
        .key("unsaved")
        .w(400.0)
        .padding(20.0)
        .gap(8.0)
        .radius(12.0)
        .fill(ui::panel())
        .shadow(12.0, 40.0, rune::Color::BLACK.alpha(0.25))
        .hit()
        .child(
            text(question)
                .font(rune::tok::TextStyle::new(14.0, 600.0))
                .color(ui::ink())
                .wrap(),
        )
        .child(text(detail).font(BODY).color(ui::mid()).wrap())
        .child(
            row()
                .key("answers")
                .mt(8.0)
                .gap(8.0)
                .child(button("discard", "Don't Save", false, |s, tx| {
                    app::answer(s, Answer::Discard, tx);
                }))
                .child(el().grow(1.0))
                .child(button("cancel", "Cancel", false, |s, tx| app::answer(s, Answer::Cancel, tx)))
                .child(button("save", "Save", true, |s, tx| {
                    app::answer(s, Answer::Save, tx);
                })),
        );
    el().key("scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(rune::Color::BLACK.alpha(0.25))
        .modal(false, app::call_off)
        .hit()
        .child(card)
}

fn set_tool(s: &mut State, tool: &'static str) {
    if s.cloud.read_only() {
        return;
    }
    s.settle();
    s.engine.set_tool(tool);
}

/// Whether a key press is a command's shortcut.
fn is_shortcut(keys: &str, ev: &KeyEvent) -> bool {
    let mut parts: Vec<&str> = keys.split('+').collect();
    let Some(key) = parts.pop().filter(|k| !k.is_empty()) else { return false };
    let has = |m: &str| parts.contains(&m);
    if ev.mods.cmd != has("mod") || ev.mods.shift != has("shift") || ev.mods.alt != has("alt") {
        return false;
    }
    match &ev.key {
        Key::Command(c) => key.chars().eq([*c]),
        Key::Text(t) => has("alt") && *t == key,
        _ => false,
    }
}

fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.modal() {
        return false;
    }
    let in_field = tx.text_focused();
    // Shift is how = is typed as +, and some keyboards need it for [ and ].
    let plus = matches!(ev.key, Key::Command('+')) && !ev.mods.alt;
    let found = if plus { Some(app::command(Cmd::ZoomIn)) } else { COMMANDS.iter().find(|c| is_shortcut(c.keys, ev)) };
    if let Some(c) = found {
        if in_field && c.needs != Needs::File {
            return false;
        }
        run(s, c.cmd, tx);
        return true;
    }
    if in_field || ev.mods.cmd || ev.mods.ctrl || s.cloud.read_only() {
        return false;
    }
    if s.press != app::Press::None {
        // Keys would change what is being dragged; Escape gives it up.
        return ev.key == Key::Escape && stage::cancel_drag(s);
    }
    let step = if ev.mods.shift { 10.0 } else { 1.0 };
    match &ev.key {
        Key::Left => s.engine.nudge(-step, 0.0),
        Key::Right => s.engine.nudge(step, 0.0),
        Key::Up => s.engine.nudge(0.0, -step),
        Key::Down => s.engine.nudge(0.0, step),
        Key::Backspace | Key::Delete => run(s, Cmd::Delete, tx),
        Key::Enter if s.engine.pen_active() => s.engine.pen_commit(),
        Key::Enter => {
            // Return goes in: to type, to edit points, or to what a layer holds.
            if ev.mods.shift {
                return go(s, Engine::select_parent);
            }
            match s.engine.selected().map(|n| (n.id, n.kind)) {
                Some((id, NodeKind::Text)) => s.start_typing(id, tx),
                Some((id, NodeKind::Path)) => s.engine.enter_path_edit(id),
                _ => return go(s, Engine::select_children),
            }
        }
        Key::Tab => return go(s, |e| e.select_sibling(!ev.mods.shift)),
        Key::Escape if s.engine.path_edit_active() => s.engine.exit_path_edit(),
        Key::Escape => {
            s.settle();
            s.notice = None;
            s.engine.clear_selection();
            s.engine.set_tool("select");
        }
        Key::Text(t) if t == " " => {
            if s.space.is_none() && s.press == app::Press::None {
                s.space = Some(s.engine.tool());
                s.engine.set_tool("hand");
            }
        }
        Key::Text(t) if ev.mods.shift && (t == "1" || t == "!") => run(s, Cmd::ZoomFit, tx),
        Key::Text(t) if ev.mods.shift && (t == "2" || t == "@") => run(s, Cmd::ZoomSelection, tx),
        Key::Text(t) if ev.mods.shift && t.eq_ignore_ascii_case("h") => run(s, Cmd::FlipH, tx),
        Key::Text(t) if ev.mods.shift && t.eq_ignore_ascii_case("v") => run(s, Cmd::FlipV, tx),
        Key::Text(t) if t == "]" => run(s, Cmd::Front, tx),
        Key::Text(t) if t == "[" => run(s, Cmd::Back, tx),
        Key::Text(t) if !ev.mods.alt && !ev.mods.shift && t.len() == 1 && t.as_bytes()[0].is_ascii_digit() => {
            return opacity_digit(s, u32::from(t.as_bytes()[0] - b'0'));
        }
        Key::Text(t) if !ev.mods.alt => {
            let t = t.to_lowercase();
            let Some((tool, ..)) = TOOLS.iter().find(|(_, _, _, key)| *key == t) else { return false };
            set_tool(s, tool);
        }
        _ => return false,
    }
    true
}

/// Selects along the layer tree, and shows where that led.
fn go(s: &mut State, step: impl Fn(&mut Engine) -> bool) -> bool {
    s.settle();
    let moved = step(&mut s.engine);
    s.reveal_selection();
    moved
}

/// 5 makes the selection half see-through and 0 solid. Two digits in quick
/// succession are a percentage.
fn opacity_digit(s: &mut State, digit: u32) -> bool {
    let ids = s.engine.selection().to_vec();
    if ids.is_empty() {
        return false;
    }
    s.settle();
    let now = Instant::now();
    let first = s.digit.take().filter(|(_, at)| now.duration_since(*at) < Duration::from_millis(700));
    let percent = match first {
        Some((tens, _)) => {
            // Both digits are one edit.
            s.engine.undo();
            tens * 10 + digit
        }
        None => {
            s.digit = Some((digit, now));
            if digit == 0 { 100 } else { digit * 10 }
        }
    };
    s.engine.together(|e| ids.iter().for_each(|&id| e.set_field(id, "opacity", f64::from(percent) / 100.0)));
    true
}

fn on_key_up(s: &mut State, ev: &KeyEvent, _: &mut Tx) -> bool {
    if !matches!(&ev.key, Key::Text(t) if t == " ") {
        return false;
    }
    let Some(tool) = s.space.take() else { return false };
    s.engine.set_tool(tool);
    true
}

/// Loses the held space bar when the window does: its release goes elsewhere.
/// Coming back is when others' changes matter.
fn on_focus(s: &mut State, focused: bool, _: &mut Tx) {
    if focused {
        cloud::focused(s);
        disk::check(s);
    } else if let Some(tool) = s.space.take() {
        s.engine.set_tool(tool);
    }
}

fn demo(s: &mut State) {
    assert!(s.engine.load_json(include_str!("../demo.json")));
    s.engine.select(3, false);
    s.reveal_selection();
    s.saved = s.engine.doc_generation();
    s.engine.zoom_to_fit(800.0, 776.0);
}

// More states to look at with `--snap out.png --scene NAME`.

fn demo_typing(s: &mut State) {
    demo(s);
    s.engine.select_all();
    let texts = s.engine.nodes().iter().flat_map(|n| std::iter::once(n).chain(&n.children));
    if let Some(id) = texts.filter(|n| n.kind == NodeKind::Text).map(|n| n.id).next() {
        s.open_text(id);
    }
}

/// Type, shadows and corners, with one layer selected.
fn demo_looks(s: &mut State) {
    assert!(s.engine.load_json(include_str!("../looks.json")));
    s.engine.select(2, false);
    s.saved = s.engine.doc_generation();
    s.engine.zoom_to_fit(800.0, 776.0);
}

fn demo_file(s: &mut State) {
    demo_looks(s);
    s.engine.clear_selection();
}

fn demo_frames(s: &mut State) {
    demo(s);
    s.engine.clear_selection();
    s.engine.set_tool("frame");
}

fn demo_many(s: &mut State) {
    demo_looks(s);
    s.engine.set_selection(&[3, 4]);
}

/// Close to the corner of a turned frame.
fn demo_turned(s: &mut State) {
    demo(s);
    s.engine.clear_selection();
    s.engine.set_zoom(6.0, 561.0, 397.0);
}

fn demo_picker(s: &mut State) {
    demo(s);
    let hsv = rune_kit::Hsv { h: 200.0, s: 0.8, v: 0.9 };
    s.picker = Some(app::Picker { ids: [3].into(), kind: "fills", index: 0, stop: Some(0), hsv, live: false });
}

fn demo_asking(s: &mut State) {
    demo(s);
    s.engine.select_all();
    s.saved = 0;
    s.notice = Some("“Poster” can't be saved: the disk is full. Your changes are still here.".into());
    s.prompt = Some(app::Prompt(Next::Quit));
}

fn demo_cloud(s: &mut State) {
    demo(s);
    cloud::demo(s, "files");
}

fn demo_signin(s: &mut State) {
    demo(s);
    cloud::demo(s, "signin");
}

/// Pages of four shapes, some of them chosen.
fn demo_pages(s: &mut State) {
    demo(s);
    let mut other = State::new();
    let colors = ["#0ea5e9", "#f59e0b", "#10b981", "#ef4444", "#a1a1aa"];
    let sizes = [(400.0, 300.0), (300.0, 400.0), (600.0, 200.0), (300.0, 300.0)];
    let frames: Vec<u32> = (0..10).map(|i| {
        let (w, h) = sizes[i % 4];
        let id = other.engine.add_frame("Page", w, h, 800.0, 600.0);
        other.engine.update_paint(id, "fills", 0, colors[i % 5], 1.0);
        id
    }).collect();
    let file = other.pdf(&frames).and_then(pages::read).unwrap();
    let mut question = pages::Question::new(file, "Brand book", None);
    question.edit = rune::TextEdit::new("2-4, 6");
    question.draw_now();
    s.pages.push_back(question);
}

fn demo_conflicts(s: &mut State) {
    demo(s);
    cloud::demo(s, "conflicts");
}

/// Rune also builds without its file dialogs, and then every Open, Save and
/// Export fails when it is used. This makes the build fail instead.
const _: fn() -> rune::FileDialogs = rune::FileDialogs::native;

/// The app without its background work.
fn build() -> App<State> {
    let spec = AppSpec::<State> {
        min_size: Some((820.0, 520.0)),
        scenes: &[
            ("demo", demo), ("looks", demo_looks), ("frames", demo_frames), ("many", demo_many),
            ("turned", demo_turned),
            ("typing", demo_typing), ("picker", demo_picker), ("asking", demo_asking),
            ("cloud", demo_cloud), ("file", demo_file), ("signin", demo_signin), ("conflicts", demo_conflicts),
            ("pages", demo_pages),
        ],
        fonts: FONTS,
        families: ("Inter", "monospace"),
        on_key: Some(on_key),
        ..AppSpec::new("Ligma", (1280.0, 820.0), State::new, view)
    };
    let app = App::new(spec)
        .srgb_blend(true)
        .color_scheme(rune::ColorScheme::System)
        .titlebar(Titlebar::new(BAR))
        .on_key_up_capture(on_key_up)
        .on_modifiers(|s, _, tx| stage::modifiers_changed(s, tx))
        .on_focus(on_focus)
        .on_close_request(windows::on_close_request)
        .on_quit_request(windows::on_quit_request)
        .on_close(windows::on_close)
        .on_quit(windows::on_quit)
        .on_placement(windows::on_placement)
        .on_open_files(|s, paths, _| windows::open(s, paths))
        .standard_menus()
        .on_popup_menu(|s, request, _| s.popup = Some(request));
    app
}

fn main() {
    windows::run();
}
