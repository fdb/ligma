//! The properties of the selection.

use std::rc::Rc;

use ligma_render::{BLEND_MODES, ExportFormat, GradientStop, Node, NodeKind, Paint};
use rune::{Cursor, Cx, Drag, El, Key, Phase, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{ColorPicker, Hsv, Kit};

use crate::app::{self, Cmd, Picker, State, command, run};
use crate::icons;
use crate::painter::blend_is_exact;
use crate::typing;
use crate::ui::{self, BODY, SMALL, field_input, icon_button, number, parse_hex, parse_number, section, select, well};

const WIDTH: f32 = 240.0;
const PICKER: f32 = 232.0;

pub fn view(s: &State, _: &mut Cx<State>) -> El {
    let mut body = col().key("inspector-body").w_full();
    match s.engine.selection() {
        [] => {
            let hint = text("Select a layer to see its properties.").font(BODY).color(ui::zinc_500()).wrap();
            body = body.child(section("design", "Design", None).child(hint));
        }
        [_] => {
            if let Some(n) = s.engine.selected() {
                if s.engine.can_align() {
                    body = body.child(arrange(1));
                }
                body = body.children(single(s, n));
            }
        }
        many => {
            let count = text(format!("{} layers selected", many.len())).font(BODY).color(ui::zinc_500());
            body = body.child(arrange(many.len())).child(section("design", "Design", None).child(count));
        }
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
    field: &'static str,
    value: f64,
    suffix: &'static str,
    /// Engine units per unit shown.
    scale: f64,
    min: f64,
    max: f64,
}

impl Num {
    fn new(label: &'static str, title: &'static str, field: &'static str, value: f64) -> Num {
        Num { label, title, field, value, suffix: "", scale: 1.0, min: f64::NEG_INFINITY, max: f64::INFINITY }
    }

    fn min(self, min: f64) -> Num {
        Num { min, ..self }
    }

    /// An input whose label can be dragged to change the value.
    fn build(self, s: &State, id: u32) -> El {
        let Num { label, title, field, value, suffix, scale, min, max } = self;
        let key = format!("{field}-{id}");
        let set = move |s: &mut State, v: f64| s.engine.set_field(id, field, v.clamp(min, max) * scale);
        let input = field_input(s, &key, title, number(value), move |s: &mut State, typed| {
            if let Some(v) = parse_number(typed) {
                set(s, v);
            }
        });
        // Up and down step the value while the field stays open.
        let step_key = key.clone();
        let input = input.on_key_preview(move |s: &mut State, ev, _: &mut Tx| {
            let step = match ev.key {
                Key::Up => 1.0,
                Key::Down => -1.0,
                _ => return false,
            };
            let typed = s.field.as_ref().filter(|f| f.key == step_key).and_then(|f| parse_number(&f.edit.text));
            let v = typed.unwrap_or(value) + step * if ev.mods.shift { 10.0 } else { 1.0 };
            let v = v.clamp(min, max);
            set(s, v);
            if let Some(f) = &mut s.field {
                f.edit = rune::TextEdit::new(number(v));
                f.edit.set_selection(0, f.edit.text.len());
                f.was = f.edit.text.clone();
            }
            true
        });
        let handle = text(label)
            .key(format!("scrub-{field}"))
            .font(SMALL)
            .color(ui::zinc_400())
            .cursor(Cursor::ResizeEw)
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| match d.phase {
                Phase::Down => {
                    s.commit_field();
                    s.scrub = (value, false);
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
                    let step = if tx.mods().shift { 10.0 } else { 1.0 };
                    let v = (s.scrub.0 + f64::from(d.dx) * step).round().clamp(min, max);
                    s.engine.set_field_live(id, field, v * scale);
                }
                Phase::Up => {
                    if std::mem::take(&mut s.scrub.1) {
                        if d.cancelled() {
                            s.engine.set_field_live(id, field, s.scrub.0 * scale);
                        }
                        s.engine.commit_edit();
                    }
                }
            });
        let mut out = well(&format!("well-{field}")).grow(1.0).min_w(0.0).help(title).child(handle).child(input);
        if !suffix.is_empty() {
            out = out.child(text(suffix).font(SMALL).color(ui::zinc_400()));
        }
        out
    }
}

fn pair(key: &str) -> El {
    row().key(key.to_string()).gap(8.0)
}

fn single(s: &State, n: &Node) -> Vec<El> {
    let id = n.id;
    let mut out = Vec::new();
    let (ox, oy) = s.engine.parent(id).map_or((0.0, 0.0), |p| (p.x, p.y));
    let mut place = section("place", &n.name, None)
        .child(
            pair("position")
                .child(Num::new("X", "X position", "x", n.x - ox).build(s, id))
                .child(Num::new("Y", "Y position", "y", n.y - oy).build(s, id)),
        )
        .child(
            pair("size")
                .child(Num::new("W", "Width", "w", n.w).min(1.0).build(s, id))
                .child(Num::new("H", "Height", "h", n.h).min(1.0).build(s, id)),
        );
    if !matches!(n.kind, NodeKind::Group | NodeKind::Bool | NodeKind::Path) {
        let turn = Num { suffix: "°", ..Num::new("∠", "Rotation", "rotation", n.rotation) };
        place = place.child(pair("turn").child(turn.build(s, id)).child(el().grow(1.0).min_w(0.0)));
    }
    out.push(place);
    out.push(appearance(s, n));
    if n.kind != NodeKind::Group {
        out.push(paints(s, n, "fills"));
        out.push(paints(s, n, "strokes"));
    }
    if n.kind == NodeKind::Text {
        out.push(type_section(s, n));
    }
    out.push(exports(n));
    out
}

fn appearance(s: &State, n: &Node) -> El {
    let id = n.id;
    let opacity = Num {
        suffix: "%",
        scale: 0.01,
        max: 100.0,
        ..Num::new("O", "Opacity", "opacity", n.opacity * 100.0).min(0.0)
    };
    let radius = if matches!(n.kind, NodeKind::Rect | NodeKind::Frame) {
        Num::new("R", "Corner radius", "cornerRadius", n.corner_radius).min(0.0).build(s, id)
    } else {
        el().grow(1.0).min_w(0.0)
    };
    let modes = BLEND_MODES
        .iter()
        .map(|m| {
            let mut title = m.replace('-', " ");
            title[..1].make_ascii_uppercase();
            (m.to_string(), title)
        })
        .collect();
    let mut out = section("appearance", "Appearance", None)
        .child(pair("opacity-row").child(opacity.build(s, id)).child(radius))
        .child(row().key("blend-row").child(select("blend", "Blend mode", modes, &n.blend_mode, move |s, mode, _| {
            s.engine.set_blend_mode(id, mode);
        })));
    if !blend_is_exact(&n.blend_mode) {
        let note = "Shown approximately here. Exported PNG files are exact.";
        out = out.child(text(note).font(SMALL).color(ui::zinc_500()).wrap());
    }
    out
}

fn paints(s: &State, n: &Node, kind: &'static str) -> El {
    let id = n.id;
    let (title, list) = if kind == "fills" { ("Fill", &n.fills) } else { ("Stroke", &n.strokes) };
    let mut out = section(kind, title, Some(Rc::new(move |s: &mut State| s.engine.add_paint(id, kind))));
    for (i, p) in list.iter().enumerate() {
        out = out.child(paint_row(s, id, kind, i, p));
        if p.stops.len() >= 2 {
            out = out.child(stops_row(s, id, i, p));
        }
    }
    if kind == "strokes" && !list.is_empty() {
        let weight = Num::new("W", "Stroke width", "strokeWeight", n.stroke_weight).min(0.0);
        out = out.child(pair("weight").child(weight.build(s, id)).child(el().grow(1.0).min_w(0.0)));
    }
    out
}

fn css(hex: &str) -> rune::Color {
    rune::hex(hex).unwrap_or(rune::Color::BLACK)
}

fn swatch_key(kind: &str, index: usize, stop: Option<usize>) -> String {
    format!("swatch-{kind}-{index}-{}", stop.map_or("flat".to_string(), |i| i.to_string()))
}

fn swatch(s: &State, id: u32, kind: &'static str, index: usize, stop: Option<usize>, color: &str) -> El {
    let key = swatch_key(kind, index, stop);
    let open = s.picker.as_ref().is_some_and(|p| p.kind == kind && p.index == index && p.stop == stop);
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
                s.picker = Some(Picker { id, kind, index, stop, hsv, live: false });
            }
        })
        .child(el().w_full().h_full().radius(3.0).fill(css(color)))
}

fn paint_row(s: &State, id: u32, kind: &'static str, i: usize, p: &Paint) -> El {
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
                    s.engine.update_paint(id, kind, i, &c, opacity);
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
                    s.engine.update_paint(id, kind, i, &color, v.clamp(0.0, 100.0) / 100.0);
                }
            },
        );
        out = out
            .child(swatch(s, id, kind, i, None, &p.color))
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
                    set_stops(s, id, i, "linear", 90.0, &[stop(0.0, &p.color), stop(1.0, "#ffffff")], false);
                }
                (true, "linear") => set_stops(s, id, i, "radial", p.angle, &p.stops, false),
                _ => s.engine.update_paint(id, kind, i, &p.stops[0].color, p.opacity),
            }
        }));
    }
    out.child(icon_button("remove", &icons::MINUS, "Remove", false, move |s, _| {
        s.end_picking();
        s.engine.remove_paint(id, kind, i);
    }))
}

fn set_stops(s: &mut State, id: u32, i: usize, kind: &str, angle: f64, stops: &[GradientStop], live: bool) {
    let Ok(json) = serde_json::to_string(stops) else { return };
    if live {
        s.engine.set_paint_gradient_live(id, i, kind, angle, &json);
    } else {
        s.engine.set_paint_gradient(id, i, kind, angle, &json);
    }
}

fn stops_row(s: &State, id: u32, i: usize, p: &Paint) -> El {
    let mut out = row().key(format!("stops-{i}")).gap(6.0).center_y();
    for si in [0, p.stops.len() - 1] {
        let stop = &p.stops[si];
        let paint = p.clone();
        let hex = field_input(
            s,
            &format!("stop-{i}-{si}-{id}"),
            "Gradient color",
            stop.color.trim_start_matches('#').to_uppercase(),
            move |s: &mut State, typed| {
                if let Some(c) = parse_hex(typed) {
                    let mut stops = paint.stops.clone();
                    stops[si].color = c;
                    set_stops(s, id, i, &paint.kind, paint.angle, &stops, false);
                }
            },
        );
        out = out
            .child(swatch(s, id, "fills", i, Some(si), &stop.color))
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
    let (id, kind, index, stop) = (p.id, p.kind, p.index, p.stop);
    let begin = !std::mem::replace(&mut p.live, true);
    let color = format!("#{}", hsv.hex().trim_start_matches('#').to_lowercase());
    let Some(n) = s.engine.node(id) else { return };
    let list = if kind == "fills" { &n.fills } else { &n.strokes };
    let Some(paint) = list.get(index).cloned() else { return };
    if begin {
        s.engine.begin_edit();
    }
    match stop {
        Some(i) if i < paint.stops.len() => {
            let mut stops = paint.stops;
            stops[i].color = color;
            set_stops(s, id, index, &paint.kind, paint.angle, &stops, true);
        }
        _ => s.engine.update_paint_live(id, kind, index, &color, paint.opacity),
    }
}

fn type_section(s: &State, n: &Node) -> El {
    let id = n.id;
    let mut families = s.families.clone();
    if !families.contains(&n.font_family) {
        families.insert(0, n.font_family.clone());
    }
    let families = families.into_iter().map(|f| (f.clone(), f)).collect();
    let refocus = |s: &State, tx: &mut Tx| {
        if s.typing.is_some() {
            tx.focus(typing::KEY, false);
        }
    };
    let style = |i, style: &'static str, help| {
        icon_button(style, i, help, s.is_styled(id, style), move |s, tx| {
            s.toggle_style(style);
            refocus(s, tx);
        })
    };
    let align = |i, to: &'static str, help| {
        icon_button(to, i, help, n.text_align == to, move |s, _| s.engine.set_text_align(id, to))
    };
    let valign = |i, to: &'static str, help| {
        icon_button(to, i, help, n.text_valign == to, move |s, _| s.engine.set_text_valign(id, to))
    };
    let missing = !s.families.contains(&n.font_family) && s.families.len() > 1;
    let mut out = section("type", "Text", None)
        .child(row().key("family-row").child(select("family", "Font", families, &n.font_family, move |s, f, _| {
            s.engine.set_font_family(id, f);
        })));
    if missing {
        let note = format!("{} isn't installed on this computer.", n.font_family);
        out = out.child(text(note).font(SMALL).color(ui::zinc_500()).wrap());
    }
    out.child(
        pair("size-row").child(Num::new("S", "Font size", "fontSize", n.font_size).min(1.0).build(s, id)).child(
            row()
                .key("styles")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .center_y()
                .child(style(&icons::BOLD, "bold", "Bold"))
                .child(style(&icons::ITALIC, "italic", "Italic")),
        ),
    )
    .child(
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
            ),
    )
}

fn exports(n: &Node) -> El {
    let id = n.id;
    let mut out = section("export", "Export", Some(Rc::new(move |s: &mut State| s.engine.add_export_preset(id))));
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
    out.child(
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
            .child(text("Export…").font(BODY).color(ui::zinc_700())),
    )
}
