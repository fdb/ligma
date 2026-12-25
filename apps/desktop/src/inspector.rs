//! The properties of the selection. Every control works on all selected
//! layers at once, and shows where they differ.

use std::borrow::Cow;
use std::rc::Rc;

use ligma_editor::{Engine, FRAME_SIZES};
use ligma_render::text::CharStyle;
use ligma_render::{BLEND_MODES, ExportFormat, GradientStop, Node, NodeKind, Paint, Shadow, TextFit};
use rune::{Cursor, Cx, Drag, El, Key, Phase, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{ColorPicker, Hsv, Kit};

use crate::app::{self, Cmd, Picker, State, command, run};
use crate::icons;
use crate::painter::blend_is_exact;
use crate::typing;
use crate::ui::{self, BODY, SMALL, field_input, icon_button, number, parse_hex, parse_number, section, select, well};

const WIDTH: f32 = 240.0;
const PICKER: f32 = 232.0;
const MIXED: &str = "Mixed";

/// The layers a control changes.
type Ids = Rc<[u32]>;

pub fn view(s: &State, _: &mut Cx<State>) -> El {
    let nodes: Vec<&Node> = s.engine.selection().iter().filter_map(|&id| s.engine.node(id)).collect();
    let mut body = col().key("inspector-body").w_full();
    if s.engine.tool() == "frame" {
        body = body.children(frame_sizes());
    } else if nodes.is_empty() {
        let hint = text("Select a layer to see its properties.").font(BODY).color(ui::zinc_500()).wrap();
        body = body.child(section("design", "Design", None).child(hint));
    } else {
        if s.engine.can_align() {
            body = body.child(arrange(nodes.len()));
        }
        body = body.children(properties(s, &nodes));
    }
    col()
        .key("inspector")
        .w(WIDTH)
        .h_full()
        .fill(ui::white())
        .border_sides([0.0, 0.0, 0.0, 1.0], ui::zinc_200())
        .scroll(ScrollSpec::default())
        .child(body)
}

/// Artboards to start from, while the frame tool is chosen.
fn frame_sizes() -> Vec<El> {
    let mut out: Vec<El> = Vec::new();
    for sizes in FRAME_SIZES.chunk_by(|a, b| a.group == b.group) {
        let mut group = section(sizes[0].group, sizes[0].group, None).gap(0.0);
        for f in sizes {
            group = group.child(
                row()
                    .key(format!("frame-{}", f.name))
                    .h(26.0)
                    .px(6.0)
                    .center_y()
                    .justify_between()
                    .radius(5.0)
                    .hover_fill(ui::zinc_100())
                    .keyboard_focus_only()
                    .label(format!("Add a {} frame", f.name))
                    .on_press(move |s: &mut State| {
                        s.settle();
                        let (vw, vh) = s.view();
                        s.engine.add_frame(f.name, f.w, f.h, vw, vh);
                        s.reveal_selection();
                    })
                    .child(text(f.name).font(BODY).color(ui::zinc_700()))
                    .child(text(format!("{} × {}", f.w, f.h)).font(SMALL).color(ui::zinc_400())),
            );
        }
        out.push(group);
    }
    out
}

/// Runs an edit on every layer, as one undo step.
fn each(s: &mut State, ids: &[u32], f: impl Fn(&mut Engine, u32)) {
    s.engine.together(|e| ids.iter().for_each(|&id| f(e, id)));
}

/// The value all layers share, if they do.
fn shared<T: PartialEq>(nodes: &[&Node], f: impl Fn(&Node) -> T) -> Option<T> {
    let first = f(nodes[0]);
    nodes[1..].iter().all(|n| f(n) == first).then_some(first)
}

/// Whether all layers are of kinds that have a property.
fn all(nodes: &[&Node], f: impl Fn(NodeKind) -> bool) -> bool {
    nodes.iter().all(|n| f(n.kind))
}

fn arrange(count: usize) -> El {
    let button = |i, cmd: Cmd| {
        let title = command(cmd).title;
        icon_button(title, i, title, false, move |s: &mut State, tx: &mut Tx| run(s, cmd, tx))
    };
    let align = row()
        .key("align")
        .justify_between()
        .child(button(&icons::ALIGN_LEFT, Cmd::AlignLeft))
        .child(button(&icons::ALIGN_HCENTER, Cmd::AlignCenter))
        .child(button(&icons::ALIGN_RIGHT, Cmd::AlignRight))
        .child(button(&icons::ALIGN_TOP, Cmd::AlignTop))
        .child(button(&icons::ALIGN_VCENTER, Cmd::AlignMiddle))
        .child(button(&icons::ALIGN_BOTTOM, Cmd::AlignBottom));
    let mut out = section("arrange", "Arrange", None).child(align);
    if count >= 3 {
        out = out.child(
            row()
                .key("spread")
                .gap(8.0)
                .child(button(&icons::DIST_H, Cmd::SpreadH))
                .child(button(&icons::DIST_V, Cmd::SpreadV)),
        );
    }
    out
}

struct Num {
    label: &'static str,
    title: &'static str,
    /// The engine's name for the property.
    field: Cow<'static, str>,
    /// One value per layer.
    values: Vec<f64>,
    suffix: &'static str,
    /// Engine units per unit shown.
    scale: f64,
    min: f64,
    max: f64,
}

impl Num {
    fn new(label: &'static str, title: &'static str, field: impl Into<Cow<'static, str>>, values: Vec<f64>) -> Num {
        let (min, max) = (f64::NEG_INFINITY, f64::INFINITY);
        Num { label, title, field: field.into(), values, suffix: "", scale: 1.0, min, max }
    }

    fn min(self, min: f64) -> Num {
        Num { min, ..self }
    }

    /// Shows a fraction as a percentage.
    fn percent(self) -> Num {
        let values = self.values.iter().map(|v| v * 100.0).collect();
        Num { values, scale: 0.01, suffix: "%", ..self }
    }

    /// An input whose label can be dragged to change the value.
    fn build(self, s: &State, ids: &Ids) -> El {
        let Num { label, title, field, values, suffix, scale, min, max } = self;
        let key = format!("{field}-{}", ids[0]);
        let same = values.iter().all(|v| number(*v) == number(values[0]));
        let shown = if same { number(values[0]) } else { MIXED.to_string() };
        let set = {
            let (ids, field) = (ids.clone(), field.clone());
            move |s: &mut State, v: f64| each(s, &ids, |e, id| e.set_field(id, &field, v.clamp(min, max) * scale))
        };
        let input = {
            let set = set.clone();
            field_input(s, &key, title, shown, move |s: &mut State, typed| {
                if let Some(v) = parse_number(typed) {
                    set(s, v);
                }
            })
        };
        // Up and down step the value while the field stays open.
        let step_key = key.clone();
        let first = values[0];
        let input = input.on_key_preview(move |s: &mut State, ev, _: &mut Tx| {
            let step = match ev.key {
                Key::Up => 1.0,
                Key::Down => -1.0,
                _ => return false,
            };
            let typed = s.field.as_ref().filter(|f| f.key == step_key).and_then(|f| parse_number(&f.edit.text));
            let v = typed.unwrap_or(first) + step * if ev.mods.shift { 10.0 } else { 1.0 };
            let v = v.clamp(min, max);
            set(s, v);
            if let Some(f) = &mut s.field {
                f.edit = rune::TextEdit::new(number(v));
                f.edit.set_selection(0, f.edit.text.len());
                f.was = f.edit.text.clone();
            }
            true
        });
        let ids = ids.clone();
        let handle = text(label)
            .key(format!("scrub-{field}"))
            .font(SMALL)
            .color(ui::zinc_400())
            .cursor(Cursor::ResizeEw)
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                // Layers that differ keep their differences.
                let to = |s: &mut State, by: f64| {
                    for (&id, from) in ids.iter().zip(s.scrub.0.clone()) {
                        let v = if by == 0.0 { from } else { (from + by).round().clamp(min, max) };
                        s.engine.set_field_live(id, &field, v * scale);
                    }
                };
                match d.phase {
                    Phase::Down => {
                        s.commit_field();
                        s.scrub = (values.clone(), false);
                    }
                    Phase::Move => {
                        tx.instant();
                        if !s.scrub.1 {
                            if d.dx.abs() < 2.0 {
                                return;
                            }
                            s.scrub.1 = true;
                            s.engine.begin_edit();
                        }
                        to(s, f64::from(d.dx) * if tx.mods().shift { 10.0 } else { 1.0 });
                    }
                    Phase::Up => {
                        if std::mem::take(&mut s.scrub.1) {
                            if d.cancelled() {
                                to(s, 0.0);
                            }
                            s.engine.commit_edit();
                        }
                    }
                }
            });
        let mut out = well(&format!("well-{}", key)).grow(1.0).min_w(0.0).help(title).child(handle).child(input);
        if !suffix.is_empty() {
            out = out.child(text(suffix).font(SMALL).color(ui::zinc_400()));
        }
        out
    }
}

fn pair(key: &str) -> El {
    row().key(key.to_string()).gap(8.0)
}

/// Keeps a lone control at half the panel's width.
fn blank() -> El {
    el().grow(1.0).min_w(0.0)
}

fn properties(s: &State, nodes: &[&Node]) -> Vec<El> {
    let ids: Ids = nodes.iter().map(|n| n.id).collect();
    let values = |f: &dyn Fn(&Node) -> f64| nodes.iter().map(|n| f(n)).collect::<Vec<f64>>();
    let mut out = Vec::new();
    let origin = |n: &Node| s.engine.parent(n.id).map_or((0.0, 0.0), |p| (p.x, p.y));
    let title = match nodes {
        [n] => n.name.clone(),
        many => format!("{} layers", many.len()),
    };
    let mut place = section("place", &title, None)
        .child(
            pair("position")
                .child(Num::new("X", "X position", "x", values(&|n| n.x - origin(n).0)).build(s, &ids))
                .child(Num::new("Y", "Y position", "y", values(&|n| n.y - origin(n).1)).build(s, &ids)),
        )
        .child(
            pair("size")
                .child(Num::new("W", "Width", "w", values(&|n| n.w)).min(1.0).build(s, &ids))
                .child(Num::new("H", "Height", "h", values(&|n| n.h)).min(1.0).build(s, &ids)),
        );
    if all(nodes, |k| k == NodeKind::Frame) {
        place = place.child(row().key("frame-size-row").child(frame_size(nodes, &ids)));
    }
    if all(nodes, |k| !matches!(k, NodeKind::Group | NodeKind::Bool | NodeKind::Path)) {
        let turn = Num { suffix: "°", ..Num::new("∠", "Rotation", "rotation", values(&|n| n.rotation)) };
        place = place.child(pair("turn").child(turn.build(s, &ids)).child(blank()));
    }
    out.push(place);
    out.push(appearance(s, nodes, &ids));
    if all(nodes, |k| k == NodeKind::Text) {
        out.extend(type_sections(s, nodes, &ids));
    }
    if all(nodes, |k| k != NodeKind::Group) {
        out.push(paints(s, nodes, &ids, "fills"));
        out.push(paints(s, nodes, &ids, "strokes"));
    }
    out.push(effects(s, nodes, &ids));
    out.push(exports(nodes));
    out
}

/// Turns a frame into one of the known sizes.
fn frame_size(nodes: &[&Node], ids: &Ids) -> El {
    let known = |n: &Node| FRAME_SIZES.iter().position(|f| (f.w, f.h) == (n.w, n.h));
    let current = shared(nodes, known).flatten().map_or("Custom size".to_string(), |i| i.to_string());
    let options = FRAME_SIZES
        .iter()
        .enumerate()
        .map(|(i, f)| (i.to_string(), format!("{} ({} × {})", f.name, f.w, f.h)))
        .collect();
    let ids = ids.clone();
    select("frame-size", "Artboard size", options, &current, move |s, picked, _| {
        let Some(f) = picked.parse::<usize>().ok().and_then(|i| FRAME_SIZES.get(i)) else { return };
        each(s, &ids, |e, id| e.set_frame_size(id, f.w, f.h));
    })
}

fn appearance(s: &State, nodes: &[&Node], ids: &Ids) -> El {
    let values = |f: &dyn Fn(&Node) -> f64| nodes.iter().map(|n| f(n)).collect::<Vec<f64>>();
    let opacity = Num { max: 100.0, ..Num::new("O", "Opacity", "opacity", values(&|n| n.opacity)).min(0.0).percent() };
    let has_corners =
        all(nodes, |k| matches!(k, NodeKind::Rect | NodeKind::Frame | NodeKind::Component | NodeKind::Image));
    let differ = nodes.iter().any(|n| n.corner_radii.is_some());
    let split = has_corners && (differ || s.corners);
    let mut top = pair("opacity-row").center_y().child(opacity.build(s, ids));
    if has_corners {
        let radius = Num::new("R", "Corner radius", "cornerRadius", values(&|n| n.corner_radius)).min(0.0);
        top = top.child(if split { blank() } else { radius.build(s, ids) });
        let all_ids = ids.clone();
        top = top.child(icon_button("corners", &icons::CORNERS, "A radius for each corner", split, move |s, _| {
            s.corners = !split;
            if differ {
                // Back to one radius: the first corner's.
                each(s, &all_ids, |e, id| {
                    let first = e.node(id).and_then(|n| n.corner_radii).map(|r| r[0]);
                    first.into_iter().for_each(|r| e.set_field(id, "cornerRadius", r));
                });
            }
        }));
    } else {
        top = top.child(blank());
    }
    let mut out = section("appearance", "Appearance", None).child(top);
    if split {
        let corner = |i: usize, label, title, field: &'static str| {
            let radii = values(&|n| n.corner_radii.map_or(n.corner_radius, |r| r[i]));
            Num::new(label, title, field, radii).min(0.0).build(s, ids)
        };
        out = out
            .child(
                pair("corners-top")
                    .child(corner(0, "⌜", "Top left radius", "radiusTopLeft"))
                    .child(corner(1, "⌝", "Top right radius", "radiusTopRight")),
            )
            .child(
                pair("corners-bottom")
                    .child(corner(3, "⌞", "Bottom left radius", "radiusBottomLeft"))
                    .child(corner(2, "⌟", "Bottom right radius", "radiusBottomRight")),
            );
    }
    let modes = BLEND_MODES
        .iter()
        .map(|m| {
            let mut title = m.replace('-', " ");
            title[..1].make_ascii_uppercase();
            (m.to_string(), title)
        })
        .collect();
    let mode = shared(nodes, |n| n.blend_mode.clone()).unwrap_or(MIXED.into());
    let ids = ids.clone();
    out = out.child(row().key("blend-row").child(select("blend", "Blend mode", modes, &mode, move |s, mode, _| {
        each(s, &ids, |e, id| e.set_blend_mode(id, mode));
    })));
    if nodes.iter().any(|n| !blend_is_exact(&n.blend_mode)) {
        let note = "Shown approximately here. Exported PNG files are exact.";
        out = out.child(text(note).font(SMALL).color(ui::zinc_500()).wrap());
    }
    out
}

/// Shadows and blur.
fn effects(s: &State, nodes: &[&Node], ids: &Ids) -> El {
    let values = |f: &dyn Fn(&Node) -> f64| nodes.iter().map(|n| f(n)).collect::<Vec<f64>>();
    let add = ids.clone();
    let add = Rc::new(move |s: &mut State| each(s, &add, |e, id| e.add_shadow(id, false)));
    let mut out = section("shadow", "Shadow", Some(add));
    if let Some(list) = shared(nodes, |n| n.shadows.clone()) {
        for (i, shadow) in list.iter().enumerate() {
            out = out.children(shadow_rows(s, ids, i, shadow));
        }
    } else {
        out = out.child(note("The layers have different shadows. Press + to add one to each."));
    }
    let blur = Num::new("B", "Blur the layer itself", "blur", values(&|n| n.blur)).min(0.0);
    out.child(pair("blur-row").center_y().child(text("Layer blur").font(BODY).color(ui::zinc_500()).w(100.0)).child(blur.build(s, ids)))
}

fn note(message: &'static str) -> El {
    text(message).font(SMALL).color(ui::zinc_500()).wrap()
}

fn shadow_rows(s: &State, ids: &Ids, i: usize, shadow: &Shadow) -> [El; 3] {
    let num = |label, title, part: &str, v: f64| Num::new(label, title, format!("shadow.{i}.{part}"), vec![v; ids.len()]);
    let kinds = vec![("drop".to_string(), "Drop shadow".to_string()), ("inner".to_string(), "Inner shadow".to_string())];
    let (all, now) = (ids.clone(), shadow.clone());
    let kind = select(&format!("shadow-kind-{i}"), "Kind of shadow", kinds, if shadow.inner { "inner" } else { "drop" }, move |s, k, _| {
        each(s, &all, |e, id| e.set_shadow(id, i, Shadow { inner: k == "inner", ..now.clone() }));
    });
    let all = ids.clone();
    let remove = icon_button("remove", &icons::MINUS, "Remove", false, move |s, _| {
        s.end_picking();
        each(s, &all, |e, id| e.remove_shadow(id, i));
    });
    let opacity = Num { max: 100.0, ..num("", "Shadow opacity", "opacity", shadow.opacity).min(0.0).percent() };
    [
        row()
            .key(format!("shadow-{i}"))
            .gap(4.0)
            .center_y()
            .child(swatch(s, ids, "shadows", i, None, &shadow.color))
            .child(kind)
            .child(remove),
        pair(&format!("shadow-place-{i}"))
            .child(num("X", "Shadow offset to the right", "x", shadow.x).build(s, ids))
            .child(num("Y", "Shadow offset down", "y", shadow.y).build(s, ids))
            .child(opacity.build(s, ids)),
        pair(&format!("shadow-size-{i}"))
            .child(num("B", "Shadow blur", "blur", shadow.blur).min(0.0).build(s, ids))
            .child(num("S", "Shadow spread", "spread", shadow.spread).build(s, ids)),
    ]
}

fn paints(s: &State, nodes: &[&Node], ids: &Ids, kind: &'static str) -> El {
    let title = if kind == "fills" { "Fill" } else { "Stroke" };
    let list = shared(nodes, |n| if kind == "fills" { n.fills.clone() } else { n.strokes.clone() });
    let (all, same) = (ids.clone(), list.is_some());
    let add = Rc::new(move |s: &mut State| match same {
        true => each(s, &all, |e, id| e.add_paint(id, kind)),
        false => s.engine.share_paints(&all, kind),
    });
    let mut out = section(kind, title, Some(add));
    let Some(list) = list else {
        return out.child(note("The layers differ. Press + to give them all the first one's."));
    };
    for (i, p) in list.iter().enumerate() {
        out = out.child(paint_row(s, ids, kind, i, p));
        if p.stops.len() >= 2 {
            out = out.child(stops_row(s, ids, i, p));
        }
    }
    if kind == "strokes" && !list.is_empty() {
        let widths = nodes.iter().map(|n| n.stroke_weight).collect();
        let weight = Num::new("W", "Stroke width", "strokeWeight", widths).min(0.0);
        out = out.child(pair("weight").child(weight.build(s, ids)).child(blank()));
    }
    out
}

fn css(hex: &str) -> rune::Color {
    rune::hex(hex).unwrap_or(rune::Color::BLACK)
}

fn swatch_key(kind: &str, index: usize, stop: Option<usize>) -> String {
    format!("swatch-{kind}-{index}-{}", stop.map_or("flat".to_string(), |i| i.to_string()))
}

fn swatch(s: &State, ids: &Ids, kind: &'static str, index: usize, stop: Option<usize>, color: &str) -> El {
    let key = swatch_key(kind, index, stop);
    let open = s.picker.as_ref().is_some_and(|p| p.kind == kind && p.index == index && p.stop == stop);
    let ids = ids.clone();
    let hsv = Hsv::from_hex(color).unwrap_or(Hsv { h: 0.0, s: 0.0, v: 0.0 });
    el().key(key)
        .size(28.0, 28.0)
        .padding(3.0)
        .radius(6.0)
        .border(1.0, if open { ui::sky_400() } else { ui::zinc_200() })
        .label("Edit color")
        .keyboard_focus_only()
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.commit_field();
            tx.blur();
            let was = s.picker.as_ref().is_some_and(|p| p.kind == kind && p.index == index && p.stop == stop);
            s.end_picking();
            if !was {
                s.picker = Some(Picker { ids: ids.clone(), kind, index, stop, hsv, live: false });
            }
        })
        .child(el().w_full().h_full().radius(3.0).fill(css(color)))
}

fn paint_row(s: &State, ids: &Ids, kind: &'static str, i: usize, p: &Paint) -> El {
    let id = ids[0];
    let (for_hex, for_alpha, for_gradient, for_remove) = (ids.clone(), ids.clone(), ids.clone(), ids.clone());
    let gradient = p.stops.len() >= 2;
    let (color, opacity) = (p.color.clone(), p.opacity);
    let mut out = row().key(format!("{kind}-{i}")).gap(4.0).center_y();
    if gradient {
        let name = if p.kind == "radial" { "Radial gradient" } else { "Linear gradient" };
        out = out.child(well("gradient-name").grow(1.0).min_w(0.0).child(text(name).font(BODY).color(ui::zinc_700())));
    } else {
        let hex = field_input(
            s,
            &format!("hex-{kind}-{i}-{id}"),
            "Color",
            color.trim_start_matches('#').to_uppercase(),
            move |s: &mut State, typed| {
                if let Some(c) = parse_hex(typed) {
                    each(s, &for_hex, |e, id| e.update_paint(id, kind, i, &c, opacity));
                }
            },
        );
        let percent = field_input(
            s,
            &format!("alpha-{kind}-{i}-{id}"),
            "Opacity",
            number(opacity * 100.0),
            move |s: &mut State, typed| {
                if let Some(v) = parse_number(typed) {
                    let v = v.clamp(0.0, 100.0) / 100.0;
                    each(s, &for_alpha, |e, id| e.update_paint(id, kind, i, &color, v));
                }
            },
        );
        out = out
            .child(swatch(s, ids, kind, i, None, &p.color))
            .child(well("hex").px(6.0).grow(1.0).min_w(0.0).child(hex))
            .child(well("alpha").w(56.0).px(6.0).gap(2.0).child(percent).child(text("%").font(SMALL).color(ui::zinc_400())));
    }
    if kind == "fills" {
        let p = p.clone();
        let (help, glyph) = match (gradient, p.kind.as_str()) {
            (false, _) => ("Switch to a linear gradient", &icons::GRADIENT),
            (true, "linear") => ("Switch to a radial gradient", &icons::GRADIENT),
            _ => ("Switch to a flat color", &icons::RADIAL),
        };
        out = out.child(icon_button("gradient", glyph, help, gradient, move |s, _| {
            s.end_picking();
            match (gradient, p.kind.as_str()) {
                (false, _) => {
                    let stop = |position, color: &str| GradientStop { position, color: color.into(), opacity: 1.0 };
                    set_stops(s, &for_gradient, i, "linear", 90.0, &[stop(0.0, &p.color), stop(1.0, "#ffffff")], false);
                }
                (true, "linear") => set_stops(s, &for_gradient, i, "radial", p.angle, &p.stops, false),
                _ => each(s, &for_gradient, |e, id| e.update_paint(id, kind, i, &p.stops[0].color, p.opacity)),
            }
        }));
    }
    out.child(icon_button("remove", &icons::MINUS, "Remove", false, move |s, _| {
        s.end_picking();
        each(s, &for_remove, |e, id| e.remove_paint(id, kind, i));
    }))
}

fn set_stops(s: &mut State, ids: &[u32], i: usize, kind: &str, angle: f64, stops: &[GradientStop], live: bool) {
    let Ok(json) = serde_json::to_string(stops) else { return };
    if live {
        ids.iter().for_each(|&id| s.engine.set_paint_gradient_live(id, i, kind, angle, &json));
    } else {
        each(s, ids, |e, id| e.set_paint_gradient(id, i, kind, angle, &json));
    }
}

fn stops_row(s: &State, ids: &Ids, i: usize, p: &Paint) -> El {
    let id = ids[0];
    let mut out = row().key(format!("stops-{i}")).gap(6.0).center_y();
    for si in [0, p.stops.len() - 1] {
        let stop = &p.stops[si];
        let (paint, all) = (p.clone(), ids.clone());
        let hex = field_input(
            s,
            &format!("stop-{i}-{si}-{id}"),
            "Gradient color",
            stop.color.trim_start_matches('#').to_uppercase(),
            move |s: &mut State, typed| {
                if let Some(c) = parse_hex(typed) {
                    let mut stops = paint.stops.clone();
                    stops[si].color = c;
                    set_stops(s, &all, i, &paint.kind, paint.angle, &stops, false);
                }
            },
        );
        out = out
            .child(swatch(s, ids, "fills", i, Some(si), &stop.color))
            .child(well(&format!("stop-well-{si}")).grow(1.0).min_w(0.0).child(hex));
    }
    out
}

/// The color picker, beside the panel.
pub fn picker(s: &State, kit: &Kit, cx: &mut Cx<State>) -> Option<El> {
    let p = s.picker.as_ref()?;
    let window = cx.window_size();
    let y = cx.window_layout(&swatch_key(p.kind, p.index, p.stop)).map_or(100.0, |r| r[1]);
    let used: Vec<String> = serde_json::from_str(&s.engine.document_colors()).unwrap_or_default();
    let picker = ColorPicker::new(p.hsv)
        .size(PICKER - 24.0, 150.0)
        .swatches(used.iter().filter_map(|c| Hsv::from_hex(c)).take(16))
        .on_change(|s: &mut State, hsv, _: &mut Tx| pick(s, hsv))
        .on_commit(|s: &mut State, hsv, _: &mut Tx| {
            pick(s, hsv);
            if let Some(p) = &mut s.picker
                && std::mem::take(&mut p.live)
            {
                s.engine.commit_edit();
            }
        })
        .build(kit);
    let height = 270.0;
    Some(
        el().key("color-picker")
            .absolute(window.0 - WIDTH - PICKER - 8.0, y.min(window.1 - height - 8.0).max(52.0))
            .w(PICKER)
            .padding(12.0)
            .radius(10.0)
            .fill(ui::white())
            .border(1.0, ui::zinc_200())
            .shadow(8.0, 24.0, rune::Color::BLACK.alpha(0.12))
            .hit()
            .on_escape(|s: &mut State, tx: &mut Tx| {
                s.end_picking();
                // Otherwise the next field takes the focus, and the keyboard.
                tx.blur();
            })
            .child(picker),
    )
}

fn pick(s: &mut State, hsv: Hsv) {
    let Some(p) = &mut s.picker else { return };
    p.hsv = hsv;
    let (ids, kind, index, stop) = (p.ids.clone(), p.kind, p.index, p.stop);
    let begin = !std::mem::replace(&mut p.live, true);
    let color = format!("#{}", hsv.hex().trim_start_matches('#').to_lowercase());
    let Some(n) = s.engine.node(ids[0]) else { return };
    let list = if kind == "fills" { &n.fills } else { &n.strokes };
    let (paint, shadow) = (list.get(index).cloned(), n.shadows.get(index).cloned());
    if begin {
        s.keep_typed();
        s.engine.begin_edit();
    }
    match (kind, paint, shadow, stop) {
        ("span", ..) => {
            if let Some((start, len)) = s.styled_range(ids[0]) {
                s.engine.set_span_color_live(ids[0], start, len, &color);
            }
        }
        ("shadows", _, Some(shadow), _) => {
            ids.iter().for_each(|&id| s.engine.set_shadow_live(id, index, Shadow { color: color.clone(), ..shadow.clone() }));
        }
        ("shadows", ..) => {}
        (_, Some(paint), _, Some(i)) if i < paint.stops.len() => {
            let mut stops = paint.stops;
            stops[i].color = color;
            set_stops(s, &ids, index, &paint.kind, paint.angle, &stops, true);
        }
        (_, Some(paint), ..) => {
            ids.iter().for_each(|&id| s.engine.update_paint_live(id, kind, index, &color, paint.opacity));
        }
        _ => {}
    }
}

const WEIGHTS: [(u16, &str); 9] = [
    (100, "Thin"), (200, "Extra light"), (300, "Light"), (400, "Regular"), (500, "Medium"), (600, "Semibold"),
    (700, "Bold"), (800, "Extra bold"), (900, "Black"),
];

/// How the characters look that the controls apply to: the selected ones, or
/// all of them.
fn char_looks(s: &State, n: &Node) -> Vec<CharStyle> {
    let mut styles = ligma_render::text::char_styles(n);
    if let Some((start, len)) = s.styled_range(n.id) {
        styles = styles.into_iter().skip(start).take(len).collect();
    }
    if styles.is_empty() {
        styles.push(CharStyle::default());
    }
    styles
}

fn type_sections(s: &State, nodes: &[&Node], ids: &Ids) -> Vec<El> {
    // Font, weight and size follow the characters selected while typing.
    let part = s.selected_characters();
    let looks: Vec<(&Node, Vec<CharStyle>)> = nodes.iter().map(|n| (*n, char_looks(s, n))).collect();
    let each_look = |f: &dyn Fn(&Node, &CharStyle) -> String| {
        let mut all = looks.iter().flat_map(|(n, looks)| looks.iter().map(|c| f(n, c)));
        let first = all.next().unwrap_or_default();
        if all.all(|v| v == first) { first } else { MIXED.to_string() }
    };
    let font = each_look(&|n, c| c.family_in(n).to_string());
    let weight = each_look(&|n, c| c.weight_in(n).to_string());

    let mut families = s.families.clone();
    if font != MIXED && !families.contains(&font) {
        families.insert(0, font.clone());
    }
    let families = families.into_iter().map(|f| (f.clone(), f)).collect();
    let all = ids.clone();
    let family = select("family", "Font", families, &font, move |s, f, _| match part {
        Some(_) => s.restyle(all[0], |e, start, len| e.set_span_family(all[0], start, len, f)),
        None => each(s, &all, |e, id| e.set_font_family(id, f)),
    });
    let mut weights: Vec<(String, String)> = WEIGHTS.iter().map(|(w, t)| (w.to_string(), t.to_string())).collect();
    if weight != MIXED && !weights.iter().any(|(w, _)| *w == weight) {
        weights.push((weight.clone(), weight.clone()));
    }
    let all = ids.clone();
    let weight = select("weight", "Font weight", weights, &weight, move |s, w, _| {
        let Ok(w) = w.parse::<u16>() else { return };
        match part {
            Some(_) => s.restyle(all[0], |e, start, len| e.set_span_weight(all[0], start, len, w)),
            None => each(s, &all, |e, id| {
                e.set_field(id, "fontWeight", f64::from(w));
                // Bold words would otherwise stay as they are.
                let len = e.node(id).map_or(0, |n| n.text.chars().count());
                e.set_span_weight(id, 0, len, 0);
            }),
        }
    });
    let size = match part {
        None => Num::new("S", "Font size", "fontSize", nodes.iter().map(|n| n.font_size).collect()).min(1.0).build(s, ids),
        Some(_) => {
            let shown = each_look(&|n, c| number(c.size_in(n)));
            let id = ids[0];
            let input = field_input(s, &format!("span-size-{id}"), "Font size", shown, move |s: &mut State, typed| {
                if let Some(v) = parse_number(typed) {
                    s.restyle(id, |e, start, len| e.set_span_size(id, start, len, v.clamp(1.0, 400.0)));
                }
            });
            well("span-size").grow(1.0).min_w(0.0).child(text("S").font(SMALL).color(ui::zinc_400())).child(input)
        }
    };
    let style = |i, style: &'static str, help| {
        let all = ids.clone();
        let on = ids.iter().all(|&id| s.is_styled(id, style));
        icon_button(style, i, help, on, move |s, tx| {
            s.toggle_style(&all, style);
            if s.typing.is_some() {
                tx.focus(typing::KEY, false);
            }
        })
    };
    let title = if part.is_some() { "Selected characters" } else { "Text" };
    let mut letters = section("type", title, None).child(row().key("family-row").child(family));
    if font != MIXED && !s.families.contains(&font) && s.families.len() > 1 {
        let missing = format!("{font} isn't installed on this computer.");
        letters = letters.child(text(missing).font(SMALL).color(ui::zinc_500()).wrap());
    }
    letters = letters.child(
        pair("weight-row")
            .center_y()
            .child(weight)
            .child(style(&icons::BOLD, "bold", "Bold"))
            .child(style(&icons::ITALIC, "italic", "Italic")),
    );
    let values = |f: &dyn Fn(&Node) -> f64| nodes.iter().map(|n| f(n)).collect::<Vec<f64>>();
    let line = Num::new("LH", "Line height", "lineHeight", values(&|n| n.line_height)).min(0.1).percent();
    let spacing = Num::new("LS", "Letter spacing", "letterSpacing", values(&|n| n.letter_spacing)).percent();
    let Some(_) = part else {
        letters = letters
            .child(pair("size-row").child(size).child(line.build(s, ids)))
            .child(pair("spacing-row").child(spacing.build(s, ids)).child(fit(nodes, ids)));
        return vec![letters.child(alignment(nodes, ids))];
    };
    let n = nodes[0];
    let color = each_look(&|n, c| match &c.color {
        c if c.is_empty() => n.fills.first().map_or("#000000".into(), |f| f.color.clone()),
        c => c.clone(),
    });
    let shown = if color == MIXED { color.clone() } else { color.trim_start_matches('#').to_uppercase() };
    let id = n.id;
    let hex = field_input(s, &format!("span-hex-{id}"), "Color", shown, move |s: &mut State, typed| {
        if let Some(c) = parse_hex(typed) {
            s.restyle(id, |e, start, len| e.set_span_color(id, start, len, &c));
        }
    });
    letters = letters.child(pair("size-row").child(size).child(blank())).child(
        row()
            .key("span-color")
            .gap(4.0)
            .center_y()
            .child(swatch(s, ids, "span", 0, None, &color))
            .child(well("hex").px(6.0).grow(1.0).min_w(0.0).child(hex)),
    );
    let whole = section("paragraph", "Text", None)
        .child(pair("spacing-row").child(line.build(s, ids)).child(spacing.build(s, ids)))
        .child(row().key("fit-row").child(fit(nodes, ids)))
        .child(alignment(nodes, ids));
    vec![letters, whole]
}

/// How the box follows the text.
fn fit(nodes: &[&Node], ids: &Ids) -> El {
    let now = shared(nodes, |n| n.text_fit);
    let button = |i, fit: TextFit, name: &'static str, help| {
        let ids = ids.clone();
        icon_button(name, i, help, now == Some(fit), move |s, _| each(s, &ids, |e, id| e.set_text_fit(id, name)))
    };
    row()
        .key("fit")
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .center_y()
        .child(button(&icons::FIT_WIDTH, TextFit::Width, "width", "As wide as the text"))
        .child(button(&icons::FIT_HEIGHT, TextFit::Height, "height", "As high as the text"))
        .child(button(&icons::RECT, TextFit::Fixed, "fixed", "A size of its own"))
}

fn alignment(nodes: &[&Node], ids: &Ids) -> El {
    let (h, v) = (shared(nodes, |n| n.text_align.clone()), shared(nodes, |n| n.text_valign.clone()));
    let align = |i, to: &'static str, help| {
        let ids = ids.clone();
        icon_button(to, i, help, h.as_deref() == Some(to), move |s, _| each(s, &ids, |e, id| e.set_text_align(id, to)))
    };
    let valign = |i, to: &'static str, help| {
        let ids = ids.clone();
        icon_button(to, i, help, v.as_deref() == Some(to), move |s, _| each(s, &ids, |e, id| e.set_text_valign(id, to)))
    };
    row()
        .key("text-align")
        .justify_between()
        .child(
            row()
                .key("h")
                .gap(2.0)
                .child(align(&icons::ALIGN_LEFT, "left", "Align text left"))
                .child(align(&icons::ALIGN_HCENTER, "center", "Center text"))
                .child(align(&icons::ALIGN_RIGHT, "right", "Align text right")),
        )
        .child(
            row()
                .key("v")
                .gap(2.0)
                .child(valign(&icons::ALIGN_TOP, "top", "Align text to the top"))
                .child(valign(&icons::ALIGN_VCENTER, "middle", "Center text vertically"))
                .child(valign(&icons::ALIGN_BOTTOM, "bottom", "Align text to the bottom")),
        )
}

fn exports(nodes: &[&Node]) -> El {
    let ids: Ids = nodes.iter().map(|n| n.id).collect();
    let add = Rc::new(move |s: &mut State| each(s, &ids, |e, id| e.add_export_preset(id)));
    let mut out = section("export", "Export", Some(add));
    let (n, id) = (nodes[0], nodes[0].id);
    let title = if nodes.len() > 1 { format!("Export {} layers…", nodes.len()) } else { "Export…".to_string() };
    if nodes.len() > 1 {
        return out.child(export_button(title));
    }
    for (i, p) in n.export_presets.iter().enumerate() {
        let (scale, format) = (p.scale, p.format);
        let name = |f| if f == ExportFormat::Svg { "svg" } else { "png" };
        let scales = [0.5, 1.0, 1.5, 2.0, 3.0, 4.0].map(|k| (k.to_string(), format!("{k}x"))).to_vec();
        let formats = vec![("png".to_string(), "PNG".to_string()), ("svg".to_string(), "SVG".to_string())];
        out = out.child(
            row()
                .key(format!("preset-{i}"))
                .gap(6.0)
                .center_y()
                .child(select(&format!("scale-{i}"), "Scale", scales, &scale.to_string(), move |s, k, _| {
                    s.engine.set_export_preset(id, i, k.parse().unwrap_or(1.0), name(format));
                }))
                .child(select(&format!("format-{i}"), "Format", formats, name(format), move |s, f, _| {
                    s.engine.set_export_preset(id, i, scale, f);
                }))
                .child(icon_button("save", &icons::DOWNLOAD, "Export this size", false, move |s, tx| {
                    s.settle();
                    app::export(s, id, scale, format, tx);
                }))
                .child(icon_button("remove", &icons::MINUS, "Remove", false, move |s, _| {
                    s.engine.remove_export_preset(id, i);
                })),
        );
    }
    out.child(export_button(title))
}

fn export_button(title: String) -> El {
    row()
        .key("export-button")
        .h(28.0)
        .center()
        .gap(6.0)
        .radius(6.0)
        .border(1.0, ui::zinc_200())
        .color(ui::zinc_700())
        .hover_fill(ui::zinc_50())
        .keyboard_focus_only()
        .label("Export")
        .on_press(|s: &mut State, tx: &mut Tx| run(s, Cmd::Export, tx))
        .child(icon(&icons::DOWNLOAD, 12.0).color(ui::zinc_700()))
        .child(text(title).font(BODY).color(ui::zinc_700()))
}
