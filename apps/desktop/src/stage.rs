//! The canvas: draws the document and turns pointer input into calls on the
//! engine.

use std::path::PathBuf;

use ligma_editor::Mods;
use ligma_render::NodeKind;
use rune::{
    Color, Cursor, Cx, Drag, El, InputPress, MagnifyEvent, Phase, PointerButton, PointerEvent, PopupMenu,
    Tx, WheelEvent, el, text_input,
};

use crate::app::{Cmd, GROUP_STARTS, Press, State, command, menu_item, place_files, run};
use crate::painter::RunePainter;
use crate::typing;
use crate::ui::{self, field_input};

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let [w, h] = cx.layout_size("canvas").unwrap_or([s.canvas[2], s.canvas[3]]);
    let sheet = {
        let mut cache = s.cache.borrow_mut();
        let mut p = RunePainter::new(&mut cache, w, h);
        s.engine.render(&mut p, f64::from(w), f64::from(h));
        p.with_type(|p, type_| s.draw_typing(p, type_));
        p.finish()
    };
    let mut stage = el()
        .key("canvas")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .clip_rounded(0.0)
        .cursor(s.cursor)
        .label("Canvas")
        .pointer_buttons([PointerButton::Middle])
        .on_layout(|s: &mut State, rect| {
            let first = s.canvas[2] != rect[2] || s.canvas[3] != rect[3];
            s.canvas = rect;
            if first && s.engine.nodes().is_empty() {
                s.engine.zoom_to_fit(f64::from(rect[2]), f64::from(rect[3]));
            }
        })
        .on_drag(drag)
        .on_pointer_move_local(|s: &mut State, e: PointerEvent, tx: &mut Tx| hover(s, e.x, e.y, tx))
        .on_wheel(wheel)
        .on_magnify(|s: &mut State, e: MagnifyEvent, tx: &mut Tx| {
            tx.instant();
            let zoom = s.engine.zoom() * (1.0 + f64::from(e.delta)).max(0.1);
            s.engine.set_zoom(zoom, f64::from(e.x), f64::from(e.y));
            true
        })
        .on_secondary_press_local(|s: &mut State, e: PointerEvent, tx: &mut Tx| {
            context_menu(s, f64::from(e.x), f64::from(e.y), tx);
        })
        .accepts_extensions(&["png", "jpg", "jpeg", "gif", "webp", "svg", "pdf", "ai", "ligma"])
        .on_drop_move(|s: &mut State, e: PointerEvent, _: &mut Tx| s.pointer = (f64::from(e.x), f64::from(e.y)))
        .on_drop_files(|s: &mut State, paths: &[PathBuf], tx: &mut Tx| {
            let (docs, pictures): (Vec<PathBuf>, Vec<PathBuf>) =
                paths.iter().cloned().partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ligma")));
            if let Some(doc) = docs.into_iter().next() {
                crate::app::leave(s, crate::app::Next::Open(Some(doc)), tx);
            } else {
                place_files(s, &pictures, Some(s.pointer));
            }
        })
        .child(sheet);
    if let Some(t) = &s.typing {
        let (x, y) = s.caret_point();
        let clear = Color::TRANSPARENT;
        stage = stage.child(
            text_input(&t.edit, ui::BODY)
                .key(typing::KEY)
                .label("Text")
                .absolute(x as f32, y as f32)
                .size(2.0, 16.0)
                .clip_rounded(0.0)
                .color(clear)
                .caret_color(clear)
                .selection_color(clear)
                .return_inserts_newline(true)
                .on_edit_opt(|s: &mut State| s.typing.as_mut().map(|t| &mut t.edit))
                .on_input_key(|s: &mut State, ev, tx: &mut Tx| s.typing_key(ev, tx))
                .on_input_press(|_: &mut State, _: &InputPress, _: &mut Tx| true)
                .on_input_change(|s: &mut State, _: &mut Tx| s.typed()),
        );
    }
    if let Some(name) = frame_name(s) {
        stage = stage.child(name);
    }
    if let Some((c, h)) = aim_handle(s) {
        let dot = |(x, y): (f64, f64), r: f32| {
            el().absolute(x as f32 - r, y as f32 - r).size(r * 2.0, r * 2.0).radius(r).fill(ui::sky_500()).border(1.5, ui::white())
        };
        stage = stage.child(dot(c, 4.0)).child(dot(h, 7.0).key("gradient-handle"));
    }
    stage
}

/// The inline editor for a frame's label.
fn frame_name(s: &State) -> Option<El> {
    let id = s.engine.editing_node()?;
    let n = s.engine.node(id)?;
    let ((px, py), z) = (s.engine.pan(), s.engine.zoom());
    let (x, y, _, _) = n.world_aabb();
    let input = field_input(s, "frame-name", "Frame name", n.name.clone(), move |s: &mut State, name: &str| {
        if !name.trim().is_empty() {
            s.engine.set_name(id, name.trim());
        }
    });
    Some(
        el().absolute((x * z + px - 5.0) as f32, (y * z + py - 21.0) as f32)
            .size(180.0, 20.0)
            .px(4.0)
            .center_y()
            .radius(3.0)
            .fill(ui::white())
            .border(1.0, ui::sky_400())
            .child(input),
    )
}

/// The center and tip of the spoke that aims a linear gradient.
fn aim_handle(s: &State) -> Option<((f64, f64), (f64, f64))> {
    if s.engine.path_edit_active() || s.typing.is_some() {
        return None;
    }
    let n = s.engine.selected()?;
    let g = n.fills.first().filter(|g| g.kind == "linear" && g.stops.len() >= 2)?;
    let ((px, py), z) = (s.engine.pan(), s.engine.zoom());
    let (cx, cy) = n.center();
    let (cx, cy) = (cx * z + px, cy * z + py);
    let (sin, cos) = (g.angle + n.rotation).to_radians().sin_cos();
    let len = n.w.min(n.h) / 2.0 * z * 0.8;
    Some(((cx, cy), (cx + cos * len, cy + sin * len)))
}

fn mods(tx: &Tx) -> Mods {
    let m = tx.mods();
    Mods { shift: m.shift, alt: m.alt, ctrl: m.cmd }
}

/// Shift, Alt and Cmd change what a drag does, also when the pointer stays
/// where it is.
pub fn modifiers_changed(s: &mut State, tx: &mut Tx) {
    if s.prompt.is_some() || !matches!(s.press, Press::None | Press::Engine) {
        return;
    }
    let (x, y) = s.pointer;
    s.engine.pointer_move_with(x, y, mods(tx));
    set_cursor(s);
}

/// Stops a drag on the canvas and puts everything back.
pub fn cancel_drag(s: &mut State) -> bool {
    match s.press {
        Press::Engine if s.engine.cancel_drag() => {}
        Press::Aim(true) => {
            s.engine.commit_edit();
            s.engine.undo();
        }
        _ => return false,
    }
    s.press = Press::None;
    set_cursor(s);
    true
}

fn hover(s: &mut State, x: f32, y: f32, tx: &mut Tx) {
    let (x, y) = (f64::from(x), f64::from(y));
    s.pointer = (x, y);
    if s.press == Press::None && s.prompt.is_none() {
        s.engine.pointer_move_with(x, y, mods(tx));
    }
    set_cursor(s);
}

fn set_cursor(s: &mut State) {
    let (x, y) = s.pointer;
    s.cursor = match s.press {
        Press::Pan { .. } | Press::Aim(_) => Cursor::Grabbing,
        _ if s.typing.is_some() && s.over_typing(x, y) => Cursor::Text,
        _ if aim_handle(s).is_some_and(|(_, h)| (h.0 - x).hypot(h.1 - y) < 9.0) => Cursor::Grab,
        _ => match s.engine.cursor(x, y).as_str() {
            "grab" => Cursor::Grab,
            "grabbing" => Cursor::Grabbing,
            "text" => Cursor::Text,
            "crosshair" => Cursor::Crosshair,
            "nwse-resize" => Cursor::ResizeNwse,
            "nesw-resize" => Cursor::ResizeNesw,
            "ns-resize" => Cursor::ResizeNs,
            "ew-resize" => Cursor::ResizeEw,
            "rotate" => Cursor::Alias,
            _ => Cursor::Default,
        },
    };
}

fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx) {
    tx.instant();
    let (x, y) = (f64::from(d.x), f64::from(d.y));
    match d.phase {
        Phase::Down => press(s, x, y, d.clicks, tx),
        Phase::Move => match s.press {
            Press::None => {}
            Press::Pan { x: fx, y: fy } => {
                s.engine.wheel(fx - x, fy - y, false, 0.0, 0.0);
                s.press = Press::Pan { x, y };
            }
            Press::Aim(moved) => aim(s, x, y, moved),
            Press::Text => s.drag_text(x, y),
            Press::Engine => s.engine.pointer_move_with(x, y, mods(tx)),
        },
        Phase::Up if d.cancelled() && cancel_drag(s) => {}
        Phase::Up => {
            let was = std::mem::replace(&mut s.press, Press::None);
            match was {
                Press::Aim(true) => s.engine.commit_edit(),
                Press::Engine => release(s, x, y, d, tx),
                _ => {}
            }
        }
    }
    s.pointer = (x, y);
    if d.phase != Phase::Move {
        s.reveal_selection();
    }
    set_cursor(s);
}

fn press(s: &mut State, x: f64, y: f64, clicks: u32, tx: &mut Tx) {
    s.notice = None;
    if tx.button() == PointerButton::Middle {
        s.press = Press::Pan { x, y };
        return;
    }
    if s.typing.is_some() && s.over_typing(x, y) {
        s.press_text(x, y, clicks, tx.mods().shift);
        s.press = Press::Text;
        tx.focus(typing::KEY, false);
        return;
    }
    s.settle();
    tx.blur();
    if aim_handle(s).is_some_and(|(_, h)| (h.0 - x).hypot(h.1 - y) < 9.0) {
        s.press = Press::Aim(false);
        return;
    }
    let m = tx.mods();
    s.engine.pointer_down(x, y, m.shift, m.alt, m.cmd);
    s.press = Press::Engine;
}

fn release(s: &mut State, x: f64, y: f64, d: &Drag, tx: &mut Tx) {
    let drew_text = s.engine.tool() == "text";
    s.engine.pointer_up();
    if d.cancelled() {
        return;
    }
    if drew_text {
        // A new text is for typing into, right away.
        if let Some(id) = s.engine.selected().filter(|n| n.kind == NodeKind::Text).map(|n| n.id) {
            s.start_typing(id, tx);
        }
    } else if d.clicks == 2 && d.dx.hypot(d.dy) < 4.0 {
        double_press(s, x, y, tx);
    }
}

fn aim(s: &mut State, x: f64, y: f64, moved: bool) {
    let Some(((cx, cy), _)) = aim_handle(s) else { return };
    let Some(n) = s.engine.selected() else { return };
    let (id, turn) = (n.id, n.rotation);
    let Ok(stops) = serde_json::to_string(&n.fills[0].stops) else { return };
    if !moved {
        s.engine.begin_edit();
        s.press = Press::Aim(true);
    }
    let mut angle = (y - cy).atan2(x - cx).to_degrees() - turn;
    angle = (angle + 360.0) % 360.0;
    s.engine.set_paint_gradient_live(id, 0, "linear", angle, &stops);
}

/// Goes one level deeper: into a group, a text, a path, or a frame's name.
fn double_press(s: &mut State, x: f64, y: f64, tx: &mut Tx) {
    let e = &mut s.engine;
    if e.tool() != "select" {
        return;
    }
    if e.path_edit_active() {
        if !e.path_toggle_anchor(x, y) {
            e.exit_path_edit();
        }
        return;
    }
    if let Some(id) = e.frame_label_at(x, y) {
        e.set_editing_node(id);
        tx.focus("frame-name", false);
        return;
    }
    if e.deep_select(x, y) {
        return;
    }
    let Some(hit) = e.node_at(x, y) else { return };
    let Some((id, kind)) = e.selected().or(e.node(hit)).map(|n| (n.id, n.kind)) else { return };
    match kind {
        NodeKind::Text => s.start_typing(id, tx),
        NodeKind::Path | NodeKind::Rect | NodeKind::Ellipse => e.enter_path_edit(id),
        _ => {}
    }
}

fn wheel(s: &mut State, e: WheelEvent, tx: &mut Tx) -> bool {
    tx.instant();
    let (x, y) = (f64::from(e.x), f64::from(e.y));
    let (mut dx, mut dy) = (-f64::from(e.dx), -f64::from(e.dy));
    let zooming = e.mods.cmd || e.mods.ctrl;
    if zooming && !e.precise {
        // A wheel notch is much larger than a trackpad step.
        dy = dy.clamp(-20.0, 20.0);
    }
    if e.mods.shift && dx == 0.0 && !zooming {
        (dx, dy) = (dy, 0.0);
    }
    s.engine.wheel(dx, dy, zooming, x, y);
    if s.press == Press::Engine {
        s.engine.pointer_move_with(x, y, mods(tx));
    }
    true
}

fn context_menu(s: &mut State, x: f64, y: f64, tx: &mut Tx) {
    s.settle();
    match s.engine.node_at(x, y) {
        Some(id) if !s.engine.selection().contains(&id) => s.engine.select(id, false),
        Some(_) => {}
        None => s.engine.clear_selection(),
    }
    s.reveal_selection();
    let items = [
        Cmd::Cut, Cmd::Copy, Cmd::Paste, Cmd::PasteHere, Cmd::CopySvg, Cmd::CopyStyle, Cmd::PasteStyle, Cmd::Duplicate,
        Cmd::Delete, Cmd::Forward, Cmd::Front, Cmd::Backward, Cmd::Back, Cmd::Group,
        Cmd::Ungroup, Cmd::Frame, Cmd::Flatten, Cmd::Union, Cmd::Subtract, Cmd::Intersect, Cmd::Outline,
        Cmd::Component, Cmd::Instance, Cmd::Hide, Cmd::Lock, Cmd::Export,
    ];
    let mut menu = PopupMenu::new();
    for cmd in items {
        if GROUP_STARTS.contains(&cmd) && cmd != Cmd::Cut || matches!(cmd, Cmd::Forward | Cmd::Export) {
            menu = menu.separator();
        }
        menu = menu.item(menu_item(s, cmd));
    }
    let at = (s.canvas[0] + x as f32, s.canvas[1] + y as f32);
    tx.popup_menu(menu, at, move |s: &mut State, picked, tx| {
        if let Some(&cmd) = items.iter().find(|&&c| Some(command(c).title) == picked) {
            run(s, cmd, tx);
        }
    });
}
