//! The layer list: selecting, renaming, hiding, locking and reordering.

use std::borrow::Cow;
use std::collections::HashSet;
use std::rc::Rc;

use ligma_editor::Engine;
use ligma_render::{Node, NodeKind};
use rune::{Color, Cx, Drag, El, GrowthSpec, Icon, Phase, ScrollSpec, Tx, col, el, icon, row, text};

use crate::app::{LayerDrag, State, Zone};
use crate::icons;
use crate::ui::{self, BODY, HEADING, NAME, field_input};

const ROW: f32 = 26.0;

#[derive(Clone, Copy)]
struct Row {
    id: u32,
    depth: u16,
}

/// The rows on show, topmost layer first.
fn rows(e: &Engine, expanded: &HashSet<u32>) -> Vec<Row> {
    fn walk(list: &[Node], depth: u16, expanded: &HashSet<u32>, out: &mut Vec<Row>) {
        for n in list.iter().rev() {
            out.push(Row { id: n.id, depth });
            if !n.children.is_empty() && expanded.contains(&n.id) {
                walk(&n.children, depth + 1, expanded, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(e.nodes(), 0, expanded, &mut out);
    out
}

pub fn view(s: &State, _: &mut Cx<State>) -> El {
    let list: Rc<[Row]> = rows(&s.engine, &s.expanded).into();
    let body = if list.is_empty() {
        text("Nothing here yet. Draw a frame (F) or a rectangle (R) to get started.")
            .font(BODY)
            .color(ui::mid())
            .wrap()
            .px(14.0)
    } else {
        let by_index = list.clone();
        col().key("layer-rows").w_full().growth(GrowthSpec::default()).virtual_rows(
            list.len(),
            ROW,
            move |_: &State, i| Cow::Owned(format!("layer-{}", by_index[i].id)),
            move |s: &State, i| layer(s, &list, i),
        )
    };
    col()
        .key("layers")
        .w(232.0)
        .h_full()
        .fill(ui::panel())
        .border_sides([0.0, 1.0, 0.0, 0.0], ui::line())
        .child(row().key("layers-head").h(40.0).px(14.0).center_y().child(text("Layers").font(NAME).color(ui::ink())))
        .child(col().key("layer-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body))
}

pub fn kind_icon(kind: NodeKind) -> &'static Icon {
    match kind {
        NodeKind::Frame => &icons::FRAME,
        NodeKind::Group => &icons::GROUP,
        NodeKind::Rect => &icons::RECT,
        NodeKind::Ellipse => &icons::ELLIPSE,
        NodeKind::Text => &icons::TEXT,
        NodeKind::Image => &icons::IMAGE,
        NodeKind::Path => &icons::PATH,
        NodeKind::Component => &icons::COMPONENT,
        NodeKind::Instance => &icons::INSTANCE,
        NodeKind::Bool => &icons::BOOL,
    }
}

fn layer(s: &State, list: &Rc<[Row]>, i: usize) -> El {
    let Row { id, depth } = list[i];
    let Some(n) = s.engine.node(id) else { return el().h(ROW) };
    let selected = s.engine.selection().contains(&id);
    let ink = if selected { ui::on_tint() } else { ui::ink() };
    let font = if depth == 0 { HEADING } else { BODY };
    let key = format!("name-{id}");

    let toggle = if n.children.is_empty() {
        el().size(16.0, 16.0)
    } else {
        let open = s.expanded.contains(&id);
        el().key("toggle")
            .size(16.0, 16.0)
            .center()
            .label(if open { "Collapse" } else { "Expand" })
            .keyboard_focus_only()
            .on_press(move |s: &mut State| {
                if !s.expanded.remove(&id) {
                    s.expanded.insert(id);
                }
            })
            .child(icon(if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 12.0).color(ui::mid()))
    };
    let name = if s.renaming == Some(id) {
        field_input(s, &key, "Layer name", n.name.clone(), move |s: &mut State, name| {
            if !name.trim().is_empty() {
                s.engine.set_name(id, name.trim());
            }
        })
    } else {
        text(n.name.clone()).font(font).color(ink).truncate().grow(1.0).min_w(0.0)
    };
    let button = |key: &str, i: &'static Icon, help: &str, show: bool, f: fn(&mut State, u32)| {
        let b = el()
            .key(key.to_string())
            .size(18.0, 20.0)
            .center()
            .radius(4.0)
            .label(help.to_string())
            .help(help.to_string())
            .keyboard_focus_only()
            .on_press(move |s: &mut State| f(s, id))
            .child(icon(i, 13.0).color(ui::mid()));
        if show { b } else { b.group_opacity(0.0, 1.0) }
    };
    let (locked, visible) = (n.locked, n.visible);
    let mut r = row()
        .key(format!("layer-{id}"))
        .w_full()
        .h(ROW)
        .gap(6.0)
        .center_y()
        .pl(8.0 + f32::from(depth) * 16.0)
        .pr(8.0)
        .label(n.name.clone())
        .hover_group()
        .child(toggle)
        .child(icon(kind_icon(n.kind), 13.0).color(if selected { ui::on_tint() } else { ui::mid() }))
        .child(name)
        .child(button(
            "lock",
            if locked { &icons::LOCK } else { &icons::UNLOCK },
            if locked { "Unlock" } else { "Lock" },
            locked,
            |s, id| {
                let on = s.engine.node(id).is_some_and(|n| !n.locked);
                s.engine.set_locked(id, on);
            },
        ))
        .child(button(
            "eye",
            if visible { &icons::EYE } else { &icons::EYE_OFF },
            if visible { "Hide" } else { "Show" },
            !visible,
            |s, id| {
                let on = s.engine.node(id).is_some_and(|n| !n.visible);
                s.engine.set_visible(id, on);
            },
        ));
    if !visible {
        r = r.opacity(0.5);
    }
    r = if selected { r.fill(ui::tint()) } else { r.hover_fill(ui::ground()) };
    if let Some((_, zone)) = s.layer_drag.as_ref().and_then(|d| d.over).filter(|(over, _)| *over == id) {
        r = match zone {
            Zone::Above => r.border_sides([2.0, 0.0, 0.0, 0.0], ui::select_color()),
            Zone::Below => r.border_sides([0.0, 0.0, 2.0, 0.0], ui::select_color()),
            Zone::Into => r.fill(ui::tint()).border(1.0, ui::accent()),
        };
    }
    let list = list.clone();
    r.hover(Color::TRANSPARENT).on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag(s, d, tx, &list, i))
}

fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx, list: &[Row], i: usize) {
    let id = list[i].id;
    let (range, extend) = (tx.mods().shift, tx.mods().shift || tx.mods().cmd);
    match d.phase {
        Phase::Down => {
            if s.renaming == Some(id) {
                return;
            }
            s.settle();
            tx.blur();
            if d.clicks == 2 {
                s.renaming = Some(id);
                tx.focus(format!("name-{id}"), false);
                return;
            }
            // Pressing a selected row keeps the selection, so that a drag
            // moves all of it.
            let from = s.range_from.filter(|f| s.engine.selection().contains(f));
            let from = from.and_then(|f| list.iter().position(|r| r.id == f));
            if let Some(from) = from.filter(|_| range) {
                let rows = &list[from.min(i)..=from.max(i)];
                s.engine.set_selection(&rows.iter().map(|r| r.id).collect::<Vec<_>>());
            } else {
                if extend || !s.engine.selection().contains(&id) {
                    s.engine.select(id, extend);
                }
                s.range_from = Some(id);
            }
            let ids = topmost(s.engine.nodes(), s.engine.selection());
            s.layer_drag = Some(LayerDrag { ids, moved: false, over: None });
        }
        Phase::Move => {
            let Some(g) = &mut s.layer_drag else { return };
            g.moved |= d.dy.abs() > 4.0;
            if !g.moved {
                return;
            }
            let y = i as f32 + d.y / ROW;
            let at = (y.max(0.0) as usize).min(list.len() - 1);
            let part = y - at as f32;
            let over = list[at].id;
            let holds = s.engine.node(over).is_some_and(|n| {
                matches!(n.kind, NodeKind::Frame | NodeKind::Group | NodeKind::Component | NodeKind::Bool)
            });
            let zone = match part {
                p if holds && (0.3..0.7).contains(&p) => Zone::Into,
                p if p < 0.5 => Zone::Above,
                _ => Zone::Below,
            };
            g.over = (!g.ids.contains(&over)).then_some((over, zone));
        }
        Phase::Up => {
            let Some(g) = s.layer_drag.take() else { return };
            if d.cancelled() {
                return;
            }
            if !g.moved {
                if !extend && s.engine.selection().len() > 1 {
                    s.engine.select(id, false);
                }
            } else if let Some((over, zone)) = g.over {
                drop_on(s, &g.ids, over, zone);
            }
        }
    }
}

/// The selected nodes in storage order, without those inside another.
fn topmost(nodes: &[Node], keep: &[u32]) -> Vec<u32> {
    let mut out = Vec::new();
    for n in nodes {
        if keep.contains(&n.id) {
            out.push(n.id);
        } else {
            out.extend(topmost(&n.children, keep));
        }
    }
    out
}

pub fn drop_on(s: &mut State, ids: &[u32], over: u32, zone: Zone) {
    let e = &mut s.engine;
    if zone == Zone::Into {
        e.reparent_many(ids, over, 0);
        s.expanded.insert(over);
        return;
    }
    let parent = e.parent(over).map_or(0, |p| p.id);
    let list = e.parent(over).map_or(e.nodes(), |p| &p.children);
    // The list shows the front first: above a row means after it in storage.
    let before = if zone == Zone::Below {
        over
    } else {
        let at = list.iter().position(|n| n.id == over).unwrap_or(0);
        list[at + 1..].iter().find(|n| !ids.contains(&n.id)).map_or(0, |n| n.id)
    };
    e.reparent_many(ids, parent, before);
}
