//! Combines two copies of a document that were edited separately.
//!
//! The merge compares each copy with the version both started from, layer by
//! layer and property by property. Changes that don't touch each other are all
//! kept. Where both copies changed the same thing, "theirs" (the version on
//! the server) stays, and the conflict carries what is needed to take "ours"
//! instead.
//!
//! Stored coordinates are absolute, so moving a frame changes every layer in
//! it. The merge therefore works with each layer's movement relative to its
//! container: moving a frame in one copy and a layer inside it in the other
//! gives both movements.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use super::*;

mod text;

/// Short ids for the layers of the open document, kept stable across merges
/// so that the selection and the undo history stay valid.
#[derive(Default)]
pub(crate) struct Ids {
    known: HashMap<Uid, u32>,
    next: u32,
}

impl Ids {
    pub fn new(next: u32) -> Ids {
        Ids { known: HashMap::new(), next }
    }

    pub fn learn(&mut self, nodes: &[Node]) {
        for n in nodes {
            self.known.entry(n.uid).or_insert(n.id);
            self.next = self.next.max(n.id.saturating_add(1));
            self.learn(&n.children);
        }
    }

    fn get(&mut self, uid: Uid) -> u32 {
        *self.known.entry(uid).or_insert_with(|| {
            self.next += 1;
            self.next - 1
        })
    }

    pub fn next(&self) -> u32 {
        self.next
    }
}

pub(crate) struct Merged {
    pub nodes: Vec<Node>,
    pub conflicts: Vec<Conflict>,
}

/// Something both copies changed in different ways.
#[derive(Clone)]
pub(crate) struct Conflict {
    pub uid: Uid,
    /// The layer's name, for when the layer itself is gone.
    pub name: String,
    /// What both changed, such as "Fill".
    pub what: &'static str,
    /// Short forms of both values, or empty if they can't be put in words.
    pub mine: String,
    pub theirs: String,
    /// Whether the merge kept our side. That only happens for a layer that
    /// was deleted there and changed here.
    pub kept_mine: bool,
    pub fix: Fix,
}

/// What it takes to get the side that the merge didn't choose.
#[derive(Clone)]
pub(crate) enum Fix {
    /// Set these properties.
    Props(Map<String, Value>),
    /// Give the layer this position, size and outline.
    Geometry(Box<Placed>),
    /// Move the whole group.
    Shift(f64, f64),
    /// Put the layer in this container, below the first of `above` found there.
    Place { parent: Option<Uid>, below: Vec<Uid>, at: Option<Box<Placed>> },
    /// Delete the layer.
    Delete,
}

/// A layer's geometry, and where its frame was at the time.
#[derive(Clone)]
pub(crate) struct Placed {
    node: Node,
    frame: Option<(Uid, f64, f64)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Ours,
    Theirs,
}

const EPS: f64 = 1e-6;

type Vec2 = (f64, f64);

fn near(a: Vec2, b: Vec2) -> bool {
    (a.0 - b.0).abs() < EPS && (a.1 - b.1).abs() < EPS
}

fn sub(a: Vec2, b: Vec2) -> Vec2 {
    (a.0 - b.0, a.1 - b.1)
}

fn add(a: Vec2, b: Vec2) -> Vec2 {
    (a.0 + b.0, a.1 + b.1)
}

/// Whether a container's box is computed from its children.
fn derived_box(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Group | NodeKind::Bool)
}

fn is_frame(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Frame | NodeKind::Component)
}

/// A copy of a layer without its children.
fn bare(n: &Node) -> Node {
    // Every field is named, so that a new one can't be forgotten here.
    Node {
        id: n.id,
        uid: n.uid,
        name: n.name.clone(),
        kind: n.kind,
        x: n.x,
        y: n.y,
        w: n.w,
        h: n.h,
        rotation: n.rotation,
        visible: n.visible,
        locked: n.locked,
        fills: n.fills.clone(),
        strokes: n.strokes.clone(),
        stroke_weight: n.stroke_weight,
        stroke_cap: n.stroke_cap,
        stroke_join: n.stroke_join,
        miter_limit: n.miter_limit,
        dashes: n.dashes.clone(),
        dash_offset: n.dash_offset,
        opacity: n.opacity,
        blend_mode: n.blend_mode.clone(),
        corner_radius: n.corner_radius,
        corner_radii: n.corner_radii,
        shadows: n.shadows.clone(),
        blur: n.blur,
        text: n.text.clone(),
        font_size: n.font_size,
        font_family: n.font_family.clone(),
        font_weight: n.font_weight,
        line_height: n.line_height,
        letter_spacing: n.letter_spacing,
        text_fit: n.text_fit,
        text_align: n.text_align.clone(),
        text_valign: n.text_valign.clone(),
        image: n.image.clone(),
        points: n.points.clone(),
        closed: n.closed,
        inner: n.inner.clone(),
        open_inner: n.open_inner.clone(),
        fill_rule: n.fill_rule,
        spans: n.spans.clone(),
        component: n.component,
        bool_op: n.bool_op.clone(),
        export_presets: n.export_presets.clone(),
        children: Vec::new(),
    }
}

/// The properties that merge one by one: everything except identity,
/// geometry, text, the component reference and the children.
fn same_props(a: &Node, b: &Node) -> bool {
    // Every field is named, so that a new one can't be forgotten here.
    let Node {
        id: _,
        uid: _,
        name,
        kind: _,
        x: _,
        y: _,
        w: _,
        h: _,
        rotation: _,
        visible,
        locked,
        fills,
        strokes,
        stroke_weight,
        stroke_cap,
        stroke_join,
        miter_limit,
        dashes,
        dash_offset,
        opacity,
        blend_mode,
        corner_radius,
        corner_radii,
        shadows,
        blur,
        text: _,
        font_size,
        font_family,
        font_weight,
        line_height,
        letter_spacing,
        text_fit,
        text_align,
        text_valign,
        image,
        points: _,
        closed: _,
        inner: _,
        open_inner: _,
        fill_rule,
        spans: _,
        component: _,
        bool_op,
        export_presets,
        children: _,
    } = a;
    *name == b.name
        && *visible == b.visible
        && *locked == b.locked
        && *fills == b.fills
        && *strokes == b.strokes
        && *stroke_weight == b.stroke_weight
        && *stroke_cap == b.stroke_cap
        && *stroke_join == b.stroke_join
        && *miter_limit == b.miter_limit
        && *dashes == b.dashes
        && *dash_offset == b.dash_offset
        && *opacity == b.opacity
        && *blend_mode == b.blend_mode
        && *corner_radius == b.corner_radius
        && *corner_radii == b.corner_radii
        && *shadows == b.shadows
        && *blur == b.blur
        && *font_size == b.font_size
        && *font_family == b.font_family
        && *font_weight == b.font_weight
        && *line_height == b.line_height
        && *letter_spacing == b.letter_spacing
        && *text_fit == b.text_fit
        && *text_align == b.text_align
        && *text_valign == b.text_valign
        && *image == b.image
        && *fill_rule == b.fill_rule
        && *bool_op == b.bool_op
        && *export_presets == b.export_presets
}

/// The keys `same_props` leaves out, as they appear in JSON.
const NOT_PROPS: [&str; 17] = [
    "id", "uid", "kind", "x", "y", "w", "h", "rotation", "text", "points", "closed", "inner",
    "openInner", "spans", "component", "children", "",
];

fn props(n: &Node) -> Map<String, Value> {
    let Ok(Value::Object(mut map)) = serde_json::to_value(bare(n)) else { return Map::new() };
    for key in NOT_PROPS {
        map.remove(key);
    }
    map
}

fn set_props(n: &mut Node, changes: &Map<String, Value>) {
    let children = std::mem::take(&mut n.children);
    if let Ok(Value::Object(mut map)) = serde_json::to_value(&*n) {
        map.extend(changes.iter().map(|(k, v)| (k.clone(), v.clone())));
        if let Ok(changed) = serde_json::from_value(Value::Object(map)) {
            *n = changed;
        }
    }
    n.children = children;
}

/// What a property is called in the app's panels.
fn prop_label(key: &str) -> &'static str {
    match key {
        "name" => "Name",
        "visible" => "Visibility",
        "locked" => "Lock",
        "fills" => "Fill",
        "strokes" => "Stroke",
        "strokeWeight" => "Stroke width",
        "strokeCap" | "strokeJoin" | "miterLimit" | "dashes" | "dashOffset" => "Stroke style",
        "opacity" => "Opacity",
        "blendMode" => "Blend mode",
        "cornerRadius" | "cornerRadii" => "Corner radius",
        "shadows" => "Shadow",
        "blur" => "Blur",
        "fontSize" => "Font size",
        "fontFamily" => "Font",
        "fontWeight" => "Font weight",
        "lineHeight" => "Line height",
        "letterSpacing" => "Letter spacing",
        "textFit" => "Text box",
        "textAlign" | "textValign" => "Text alignment",
        "image" => "Image",
        "fillRule" => "Fill rule",
        "boolOp" => "Boolean operation",
        "exportPresets" => "Export settings",
        _ => "Properties",
    }
}

/// A value in a few words, or nothing if that isn't possible.
fn brief(key: &str, v: &Value) -> String {
    match v {
        Value::Number(n) if key == "opacity" => {
            format!("{}%", (n.as_f64().unwrap_or(0.0) * 100.0).round())
        }
        Value::Bool(b) => if *b { "on" } else { "off" }.to_string(),
        Value::Number(n) => format!("{}", (n.as_f64().unwrap_or(0.0) * 100.0).round() / 100.0),
        Value::String(s) => clip(s),
        Value::Array(paints) => {
            let colors: Vec<&str> =
                paints.iter().filter_map(|p| p.get("color")?.as_str()).collect();
            match colors[..] {
                [] if paints.is_empty() => "none".to_string(),
                _ => colors.join(", "),
            }
        }
        _ => String::new(),
    }
}

fn clip(s: &str) -> String {
    let short: String = s.chars().take(40).collect();
    if short.len() < s.len() { format!("{short}…") } else { short }
}

struct Entry<'a> {
    node: &'a Node,
    parent: Option<Uid>,
}

/// One copy of the document, by layer identity.
struct Copy<'a> {
    by_uid: HashMap<Uid, Entry<'a>>,
    by_id: HashMap<u32, Uid>,
    roots: &'a [Node],
    /// Every layer, containers before their contents.
    order: Vec<Uid>,
}

impl<'a> Copy<'a> {
    fn new(roots: &'a [Node]) -> Copy<'a> {
        fn walk<'a>(c: &mut Copy<'a>, nodes: &'a [Node], parent: Option<Uid>) {
            for node in nodes {
                c.by_uid.insert(node.uid, Entry { node, parent });
                c.by_id.insert(node.id, node.uid);
                c.order.push(node.uid);
                walk(c, &node.children, Some(node.uid));
            }
        }
        let mut c =
            Copy { by_uid: HashMap::new(), by_id: HashMap::new(), roots, order: Vec::new() };
        walk(&mut c, roots, None);
        c
    }

    fn has(&self, u: Uid) -> bool {
        self.by_uid.contains_key(&u)
    }

    fn node(&self, u: Uid) -> Option<&'a Node> {
        self.by_uid.get(&u).map(|e| e.node)
    }

    fn parent(&self, u: Uid) -> Option<Uid> {
        self.by_uid.get(&u).and_then(|e| e.parent)
    }

    fn children(&self, parent: Option<Uid>) -> &'a [Node] {
        match parent {
            None => self.roots,
            Some(p) => self.node(p).map_or(&[], |n| &n.children),
        }
    }

    /// The master of an instance, if it still exists.
    fn master(&self, n: &Node) -> Option<Uid> {
        self.by_id.get(&n.component).copied()
    }
}

/// How far a path moved, or `None` if its outline changed too.
fn path_shift(from: &Node, to: &Node) -> Option<Vec2> {
    if from.kind != to.kind
        || from.closed != to.closed
        || from.open_inner != to.open_inner
        || from.points.len() != to.points.len()
        || from.inner.len() != to.inner.len()
        || from.inner.iter().zip(&to.inner).any(|(a, b)| a.len() != b.len())
    {
        return None;
    }
    let pairs = || {
        let a = from.points.iter().chain(from.inner.iter().flatten());
        a.zip(to.points.iter().chain(to.inner.iter().flatten())).flat_map(|(a, b)| {
            [
                (b.x - a.x, b.y - a.y),
                (b.hx_in - a.hx_in, b.hy_in - a.hy_in),
                (b.hx_out - a.hx_out, b.hy_out - a.hy_out),
            ]
        })
    };
    let first = pairs().next().unwrap_or((to.x - from.x, to.y - from.y));
    pairs().all(|d| near(d, first)).then_some(first)
}

/// How one copy moved the layers it shares with the base.
struct Moves {
    /// Absolute movement. Containers with a derived box count as moved when
    /// all their contents moved equally, and otherwise follow their container.
    abs: HashMap<Uid, Vec2>,
    /// Layers whose outline changed, not just its position.
    reshaped: HashSet<Uid>,
}

impl Moves {
    fn new(base: &Copy, side: &Copy) -> Moves {
        fn own(
            base: &Copy,
            side: &Copy,
            n: &Node,
            out: &mut HashMap<Uid, Vec2>,
        ) -> Option<Vec2> {
            let below: Vec<(Uid, Option<Vec2>)> =
                n.children.iter().map(|c| (c.uid, own(base, side, c, out))).collect();
            let now = side.node(n.uid)?;
            let shift = if derived_box(n) {
                let mut inside = below
                    .iter()
                    .filter(|(c, _)| side.has(*c) && side.parent(*c) == Some(n.uid))
                    .map(|(_, d)| *d);
                let first = inside.next()??;
                inside.all(|d| d.is_some_and(|d| near(d, first))).then_some(first)
            } else if n.kind == NodeKind::Path || now.kind != n.kind {
                path_shift(n, now)
            } else {
                Some((now.x - n.x, now.y - n.y))
            }?;
            out.insert(n.uid, shift);
            Some(shift)
        }
        let mut abs = HashMap::new();
        for n in base.roots {
            own(base, side, n, &mut abs);
        }
        let mut reshaped = HashSet::new();
        for &u in &base.order {
            if abs.contains_key(&u) {
                continue;
            }
            let n = base.node(u).unwrap();
            if side.has(u) && !derived_box(n) {
                reshaped.insert(u);
            }
            let inherited = base.parent(u).and_then(|p| abs.get(&p).copied()).unwrap_or_default();
            abs.insert(u, inherited);
        }
        Moves { abs, reshaped }
    }

    fn of(&self, u: Option<Uid>) -> Vec2 {
        u.and_then(|u| self.abs.get(&u).copied()).unwrap_or_default()
    }
}

/// Copies position, size and outline onto a layer. What is inside a frame
/// moves along.
fn set_geometry(n: &mut Node, from: &Node) {
    if !n.children.is_empty() {
        let (dx, dy) = (from.x - n.x, from.y - n.y);
        for c in &mut n.children {
            shift_subtree(c, dx, dy);
        }
    }
    n.kind = from.kind;
    (n.x, n.y, n.w, n.h, n.rotation) = (from.x, from.y, from.w, from.h, from.rotation);
    n.points = from.points.clone();
    n.closed = from.closed;
    n.inner = from.inner.clone();
    n.open_inner = from.open_inner.clone();
}

struct Merge<'a> {
    base: Copy<'a>,
    ours: Copy<'a>,
    theirs: Copy<'a>,
    our_moves: Moves,
    their_moves: Moves,
    kept: HashSet<Uid>,
    /// Each kept layer's container, and the copy that decided it.
    parents: HashMap<Uid, (Option<Uid>, Side)>,
    /// Final absolute movement of layers that are in the base.
    moved: HashMap<Uid, Vec2>,
    built: HashMap<Uid, Node>,
    conflicts: Vec<Conflict>,
}

pub(crate) fn merge(base: &[Node], ours: &[Node], theirs: &[Node], ids: &mut Ids) -> Merged {
    let (base, ours, theirs) = (Copy::new(base), Copy::new(ours), Copy::new(theirs));
    let (our_moves, their_moves) = (Moves::new(&base, &ours), Moves::new(&base, &theirs));
    let mut m = Merge {
        base,
        ours,
        theirs,
        our_moves,
        their_moves,
        kept: HashSet::new(),
        parents: HashMap::new(),
        moved: HashMap::new(),
        built: HashMap::new(),
        conflicts: Vec::new(),
    };
    m.choose_layers();
    m.choose_parents();
    let layers = m.layers();
    for &u in &layers {
        m.build(u);
    }
    let mut lists = m.sort_children(&layers);
    let mut nodes = m.assemble(None, &mut lists);

    // Containers sized by their contents, and the short ids, come last.
    dissolve_empty_groups(&mut nodes);
    recompute_group_bounds(&mut nodes);
    let masters: HashMap<Uid, Option<Uid>> = layers.iter().map(|&u| (u, m.master(u))).collect();
    let alive: HashSet<Uid> = Copy::new(&nodes).order.into_iter().collect();
    number(&mut nodes, &masters, &alive, ids);
    m.conflicts.retain(|c| alive.contains(&c.uid));
    Merged { nodes, conflicts: m.conflicts }
}

fn number(
    nodes: &mut [Node],
    masters: &HashMap<Uid, Option<Uid>>,
    alive: &HashSet<Uid>,
    ids: &mut Ids,
) {
    for n in nodes {
        n.id = ids.get(n.uid);
        let master = masters.get(&n.uid).copied().flatten().filter(|m| alive.contains(m));
        n.component = master.map_or(0, |m| ids.get(m));
        number(&mut n.children, masters, alive, ids);
    }
}

/// `nodes` with the short ids that this document uses.
pub(crate) fn renumber(nodes: &[Node], ids: &mut Ids) -> Vec<Node> {
    let copy = Copy::new(nodes);
    let masters = copy.order.iter().map(|&u| (u, copy.master(copy.node(u).unwrap()))).collect();
    let alive = copy.order.iter().copied().collect();
    let mut nodes = nodes.to_vec();
    number(&mut nodes, &masters, &alive, ids);
    nodes
}

/// Whether two copies are the same document, whatever short ids they use.
pub(crate) fn same_document(a: &[Node], b: &[Node]) -> bool {
    fn same(a: &[Node], b: &[Node], ca: &Copy, cb: &Copy) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(m, n)| {
                m.uid == n.uid
                    && m.kind == n.kind
                    && (m.x, m.y, m.w, m.h, m.rotation) == (n.x, n.y, n.w, n.h, n.rotation)
                    && same_props(m, n)
                    && (&m.text, &m.spans) == (&n.text, &n.spans)
                    && (&m.points, m.closed) == (&n.points, n.closed)
                    && (&m.inner, &m.open_inner) == (&n.inner, &n.open_inner)
                    && ca.master(m) == cb.master(n)
                    && same(&m.children, &n.children, ca, cb)
            })
    }
    same(a, b, &Copy::new(a), &Copy::new(b))
}

impl Merge<'_> {
    fn side(&self, side: Side) -> (&Copy<'_>, &Moves) {
        match side {
            Side::Ours => (&self.ours, &self.our_moves),
            Side::Theirs => (&self.theirs, &self.their_moves),
        }
    }

    fn conflict(&mut self, u: Uid, what: &'static str, mine: String, theirs: String, fix: Fix) {
        let name = self.theirs.node(u).or(self.ours.node(u)).map_or("", |n| &n.name).to_string();
        let kept_mine = false;
        self.conflicts.push(Conflict { uid: u, name, what, mine, theirs, kept_mine, fix });
    }

    // ----- which layers there are -----

    /// Whether a copy took a group apart instead of deleting what is in it.
    fn ungrouped(&self, u: Uid, deleter: &Copy) -> bool {
        self.base.node(u).is_some_and(|n| {
            n.kind == NodeKind::Group
                && !deleter.has(u)
                && n.children.iter().any(|c| deleter.has(c.uid))
        })
    }

    /// Whether a copy changed a base layer itself or added something to it.
    fn edited(&self, u: Uid, side: Side) -> bool {
        let (copy, moves) = self.side(side);
        let (Some(old), Some(now)) = (self.base.node(u), copy.node(u)) else { return false };
        let parent = self.base.parent(u);
        !same_props(old, now)
            || copy.parent(u) != parent
            || moves.reshaped.contains(&u)
            || !near(moves.of(Some(u)), moves.of(parent))
            || (!derived_box(old) && !same_size(old, now))
            || (&old.text, &old.spans) != (&now.text, &now.spans)
            || self.base.master(old) != copy.master(now)
            || now.children.iter().any(|c| self.base.parent(c.uid) != Some(u))
    }

    /// Decides which layers stay. A layer that one copy deleted and the other
    /// changed stays, together with everything that was deleted with it.
    fn choose_layers(&mut self) {
        let mut deleted: Vec<(Uid, Uid)> = Vec::new();
        let mut rescued: HashMap<Uid, Side> = HashMap::new();
        for &u in &self.base.order {
            let editor = match (self.ours.has(u), self.theirs.has(u)) {
                (true, true) => {
                    self.kept.insert(u);
                    continue;
                }
                (false, false) => continue,
                (true, false) => Side::Ours,
                (false, true) => Side::Theirs,
            };
            let (alive, _) = self.side(editor);
            let gone = if editor == Side::Ours { &self.theirs } else { &self.ours };
            if self.ungrouped(u, gone) {
                continue;
            }
            let mut root = u;
            while let Some(p) = self.base.parent(root) {
                if gone.has(p)
                    || alive.parent(root) != Some(p)
                    || !alive.has(p)
                    || self.ungrouped(p, gone)
                {
                    break;
                }
                root = p;
            }
            if self.edited(u, editor) {
                rescued.insert(root, editor);
            }
            deleted.push((u, root));
        }
        for (u, root) in deleted {
            let Some(&editor) = rescued.get(&root) else { continue };
            self.kept.insert(u);
            if u == root {
                let kept_mine = editor == Side::Ours;
                let (mine, theirs) =
                    if kept_mine { ("changed", "deleted") } else { ("deleted", "changed") };
                self.conflict(u, "Deleted layer", mine.into(), theirs.into(), Fix::Delete);
                self.conflicts.last_mut().unwrap().kept_mine = kept_mine;
            }
        }
        for copy in [&self.ours, &self.theirs] {
            self.kept.extend(copy.order.iter().filter(|u| !self.base.has(**u)));
        }
    }

    /// The nearest layer around `u` in the base that is still there.
    fn base_container(&self, u: Uid) -> Option<Uid> {
        let mut at = self.base.parent(u);
        while at.is_some_and(|p| !self.kept.contains(&p)) {
            at = at.and_then(|p| self.base.parent(p));
        }
        at
    }

    /// The nearest layer around `u` in one copy that is still there.
    fn container(&self, u: Uid, side: Side) -> Option<Uid> {
        let (copy, _) = self.side(side);
        let mut at = copy.parent(u);
        while at.is_some_and(|p| !self.kept.contains(&p)) {
            at = at.and_then(|p| copy.parent(p));
        }
        at
    }

    /// How a copy moved a base layer relative to its container.
    fn own_move(&self, u: Uid, side: Side) -> Vec2 {
        let (_, moves) = self.side(side);
        sub(moves.of(Some(u)), moves.of(self.base_container(u)))
    }

    // ----- where they go -----

    fn choose_parents(&mut self) {
        let mut fallen_back: Vec<Uid> = Vec::new();
        for u in self.layers() {
            let choice = match (self.ours.has(u), self.theirs.has(u)) {
                (true, false) => (self.container(u, Side::Ours), Side::Ours),
                (false, _) => (self.container(u, Side::Theirs), Side::Theirs),
                (true, true) => {
                    let (o, t) = (self.container(u, Side::Ours), self.container(u, Side::Theirs));
                    let b = self.base_container(u);
                    if !self.base.has(u) || o == b || o == t {
                        (t, Side::Theirs)
                    } else if t == b && !self.both_moved(u) {
                        (o, Side::Ours)
                    } else {
                        (t, Side::Theirs)
                    }
                }
            };
            if self.ours.has(u) && self.theirs.has(u) && choice.1 == Side::Ours {
                fallen_back.push(u);
            }
            self.parents.insert(u, choice);
        }
        // Each copy can put one of two layers inside the other. Together that
        // makes a loop, which taking theirs always breaks.
        for u in fallen_back {
            let mut at = self.parents[&u].0;
            let mut steps = 0;
            while let Some(p) = at.filter(|p| *p != u && steps <= self.parents.len()) {
                at = self.parents.get(&p).and_then(|e| e.0);
                steps += 1;
            }
            if at == Some(u) {
                let to = self.container(u, Side::Theirs);
                self.parents.insert(u, (to, Side::Theirs));
            }
        }
    }

    fn both_moved(&self, u: Uid) -> bool {
        let moved = |s| {
            !near(self.own_move(u, s), (0.0, 0.0)) || self.side(s).1.reshaped.contains(&u)
        };
        moved(Side::Ours) && moved(Side::Theirs)
    }

    /// Kept layers in the order that they are processed.
    fn layers(&self) -> Vec<Uid> {
        let mut seen = HashSet::new();
        [&self.theirs, &self.ours]
            .iter()
            .flat_map(|c| c.order.iter().copied())
            .filter(|u| self.kept.contains(u) && seen.insert(*u))
            .collect()
    }

    /// How much further than in one copy a container's contents end up.
    fn carry(&mut self, container: Option<Uid>, side: Side) -> Vec2 {
        let Some(c) = container else { return (0.0, 0.0) };
        if self.base.has(c) {
            let to = self.final_move(c);
            return sub(to, self.side(side).1.of(Some(c)));
        }
        let (parent, from) = self.parents[&c];
        self.carry(parent, from)
    }

    /// Where a base layer ends up, as movement since the base.
    fn final_move(&mut self, u: Uid) -> Vec2 {
        if let Some(&d) = self.moved.get(&u) {
            return d;
        }
        let (parent, from) = self.parents[&u];
        let carried = self.carry(parent, from);
        let copied = self.side(from).1.of(Some(u));
        let d = if self.ours.has(u) && self.theirs.has(u) {
            let correction = sub(self.merged_move(u).0, self.own_move(u, from));
            add(add(copied, carried), correction)
        } else {
            add(copied, carried)
        };
        self.moved.insert(u, d);
        d
    }

    /// Movement relative to the container with both copies combined, and
    /// whether they disagree about the layer's position or shape.
    fn merged_move(&self, u: Uid) -> (Vec2, bool) {
        let (o, t) = (self.own_move(u, Side::Ours), self.own_move(u, Side::Theirs));
        if self.place_conflict(u) {
            return (t, true);
        }
        let clash = |a: f64, b: f64| a.abs() >= EPS && b.abs() >= EPS && (a - b).abs() >= EPS;
        let mut conflict = clash(o.0, t.0) || clash(o.1, t.1);
        let base = self.base.node(u).unwrap();
        if !derived_box(base) {
            let (on, tn) = (self.ours.node(u).unwrap(), self.theirs.node(u).unwrap());
            let (or, tr) =
                (self.our_moves.reshaped.contains(&u), self.their_moves.reshaped.contains(&u));
            conflict |= match (or, tr) {
                (true, true) => {
                    // The same new outline is fine, wherever its container went.
                    let apart = sub(self.their_moves.of(Some(u)), self.our_moves.of(Some(u)));
                    !path_shift(on, tn).is_some_and(|d| near(d, apart))
                }
                (true, false) => !same_size(base, tn) && base.kind != NodeKind::Path,
                (false, true) => !same_size(base, on) && base.kind != NodeKind::Path,
                (false, false) => {
                    base.kind != NodeKind::Path
                        && [
                            (base.w, on.w, tn.w),
                            (base.h, on.h, tn.h),
                            (base.rotation, on.rotation, tn.rotation),
                        ]
                        .iter()
                        .any(|&(b, o, t)| clash(o - b, t - b))
                }
            };
        }
        if conflict {
            return (t, true);
        }
        let pick = |o: f64, t: f64| if o.abs() >= EPS { o } else { t };
        ((pick(o.0, t.0), pick(o.1, t.1)), false)
    }

    // ----- what they look like -----

    fn build(&mut self, u: Uid) {
        let (ours, theirs) = (self.ours.node(u), self.theirs.node(u));
        let node = match (self.base.node(u), ours, theirs) {
            (Some(base), Some(o), Some(t)) => self.build_shared(u, &bare(base), &bare(o), &bare(t)),
            (Some(_), one, other) => {
                let side = if one.is_some() { Side::Ours } else { Side::Theirs };
                let mut n = bare(one.or(other).unwrap());
                let (dx, dy) = sub(self.final_move(u), self.side(side).1.of(Some(u)));
                shift_subtree(&mut n, dx, dy);
                n
            }
            (None, one, other) => {
                let mut n = bare(other.or(one).unwrap());
                let (parent, side) = self.parents[&u];
                let (dx, dy) = self.carry(parent, side);
                shift_subtree(&mut n, dx, dy);
                n
            }
        };
        self.built.insert(u, node);
    }

    fn build_shared(&mut self, u: Uid, base: &Node, ours: &Node, theirs: &Node) -> Node {
        let mut n = self.merge_props(u, base, ours, theirs);
        self.merge_text(u, base, ours, theirs, &mut n);
        self.merge_geometry(u, base, ours, theirs, &mut n);
        self.merge_place(u);
        n
    }

    fn merge_props(&mut self, u: Uid, base: &Node, ours: &Node, theirs: &Node) -> Node {
        if same_props(base, ours) || same_props(ours, theirs) {
            return bare(theirs);
        }
        if same_props(base, theirs) {
            return bare(ours);
        }
        let (b, o, t) = (props(base), props(ours), props(theirs));
        let mut take = Map::new();
        // Conflicts with the same label, such as dashes and caps, are one.
        let mut clashes: Vec<(&'static str, Map<String, Value>, String, String)> = Vec::new();
        for (key, mine) in &o {
            let (was, yours) = (b.get(key), t.get(key));
            if Some(mine) == was || Some(mine) == yours {
                continue;
            }
            if yours == was {
                take.insert(key.clone(), mine.clone());
                continue;
            }
            let label = prop_label(key);
            let i = clashes.iter().position(|c| c.0 == label).unwrap_or_else(|| {
                let theirs = yours.map(|v| brief(key, v)).unwrap_or_default();
                clashes.push((label, Map::new(), brief(key, mine), theirs));
                clashes.len() - 1
            });
            clashes[i].1.insert(key.clone(), mine.clone());
        }
        for (label, map, mine, yours) in clashes {
            // Equal in words, such as two gradients with the same first color.
            let (mine, yours) =
                if mine == yours { Default::default() } else { (mine, yours) };
            self.conflict(u, label, mine, yours, Fix::Props(map));
        }
        let mut n = bare(theirs);
        set_props(&mut n, &take);
        n
    }

    fn merge_text(&mut self, u: Uid, base: &Node, ours: &Node, theirs: &Node, n: &mut Node) {
        let same = |a: &Node, b: &Node| a.text == b.text && a.spans == b.spans;
        let from = if same(base, ours) || same(ours, theirs) {
            theirs
        } else if same(base, theirs) {
            ours
        } else if let Some((text, spans)) = text::merge(base, ours, theirs) {
            (n.text, n.spans) = (text, spans);
            return;
        } else {
            let mut mine = Map::new();
            mine.insert("text".into(), ours.text.clone().into());
            mine.insert("spans".into(), serde_json::to_value(&ours.spans).unwrap_or_default());
            let (a, b) = (clip(&ours.text), clip(&theirs.text));
            let (a, b) = if a == b { Default::default() } else { (a, b) };
            self.conflict(u, "Text", a, b, Fix::Props(mine));
            theirs
        };
        (n.text, n.spans) = (from.text.clone(), from.spans.clone());
    }

    fn merge_geometry(&mut self, u: Uid, base: &Node, ours: &Node, theirs: &Node, n: &mut Node) {
        let to = self.final_move(u);
        let (_, conflict) = self.merged_move(u);
        let (our_abs, their_abs) = (self.our_moves.of(Some(u)), self.their_moves.of(Some(u)));
        let apart = sub(self.own_move(u, Side::Ours), self.own_move(u, Side::Theirs));

        // Copying from the copy that already has the layer there is exact.
        let reshaped = self.our_moves.reshaped.contains(&u);
        let from_ours = !conflict
            && (reshaped
                || (near(to, our_abs)
                    && !near(to, their_abs)
                    && !self.their_moves.reshaped.contains(&u)));
        let (source, was) = if from_ours { (ours, our_abs) } else { (theirs, their_abs) };
        let mut g = bare(source);
        if !near(to, was) {
            let (dx, dy) = sub(to, was);
            shift_subtree(&mut g, dx, dy);
        }
        if !conflict && !derived_box(base) && base.kind != NodeKind::Path && g.kind == base.kind {
            let pick = |b: f64, o: f64, t: f64| if (o - b).abs() >= EPS { o } else { t };
            g.w = pick(base.w, ours.w, theirs.w);
            g.h = pick(base.h, ours.h, theirs.h);
            g.rotation = pick(base.rotation, ours.rotation, theirs.rotation);
        }
        set_geometry(n, &g);

        let (parent, _) = self.parents[&u];
        // A layer in another container is reported as a whole.
        if !conflict || self.place_conflict(u) {
            return;
        }
        let what = if near(apart, (0.0, 0.0)) { "Size and shape" } else { "Position and size" };
        let fix = if derived_box(base) {
            Fix::Shift(apart.0, apart.1)
        } else {
            let mut mine = bare(ours);
            let (dx, dy) = sub(add(to, apart), our_abs);
            shift_subtree(&mut mine, dx, dy);
            Fix::Geometry(Box::new(self.placed(mine, parent)))
        };
        self.conflict(u, what, String::new(), String::new(), fix);
    }

    /// A layer's geometry together with where the frame around it ends up.
    fn placed(&mut self, node: Node, mut parent: Option<Uid>) -> Placed {
        while let Some(p) = parent {
            if let Some(f) = self.base.node(p).filter(|f| is_frame(f)) {
                let (dx, dy) = self.final_move(p);
                return Placed { node, frame: Some((p, f.x + dx, f.y + dy)) };
            }
            parent = self.parents.get(&p).and_then(|e| e.0);
        }
        Placed { node, frame: None }
    }

    /// Whether ours wanted the layer in a container that theirs didn't.
    fn place_conflict(&self, u: Uid) -> bool {
        self.base.has(u)
            && self.parents[&u].1 == Side::Theirs
            && self.container(u, Side::Ours) != self.parents[&u].0
            && (self.container(u, Side::Ours) != self.base_container(u) || self.both_moved(u))
    }

    fn merge_place(&mut self, u: Uid) {
        if !self.place_conflict(u) {
            return;
        }
        let parent = self.container(u, Side::Ours);
        let mut mine = bare(self.ours.node(u).unwrap());
        let at = if derived_box(&mine) {
            None
        } else {
            let (dx, dy) = self.carry(parent, Side::Ours);
            shift_subtree(&mut mine, dx, dy);
            Some(Box::new(self.placed(mine, parent)))
        };
        let below = above(self.ours.children(parent), u);
        self.conflict(u, "Place in the layers", String::new(), String::new(), Fix::Place {
            parent,
            below,
            at,
        });
    }

    fn master(&self, u: Uid) -> Option<Uid> {
        let of = |c: &Copy| c.node(u).map(|n| c.master(n));
        match (of(&self.base), of(&self.ours), of(&self.theirs)) {
            (Some(b), Some(o), Some(t)) => if t == b { o } else { t },
            (_, o, t) => t.or(o).flatten(),
        }
    }

    // ----- in which order -----

    fn sort_children(&mut self, layers: &[Uid]) -> HashMap<Option<Uid>, Vec<Uid>> {
        let mut containers: Vec<Option<Uid>> = Vec::new();
        let mut wanted: HashMap<Option<Uid>, Vec<Uid>> = HashMap::new();
        for &u in layers {
            let parent = self.parents[&u].0;
            wanted.entry(parent).or_insert_with(|| { containers.push(parent); Vec::new() }).push(u);
        }
        let mut sorted = HashMap::new();
        for parent in containers {
            let members = wanted.remove(&parent).unwrap();
            let here: HashSet<Uid> = members.iter().copied().collect();
            let list = |c: &Copy| -> Vec<Uid> {
                c.children(parent).iter().map(|n| n.uid).filter(|u| here.contains(u)).collect()
            };
            let (base, ours, theirs) =
                (list(&self.base), list(&self.ours), list(&self.theirs));
            let mut out = theirs.clone();
            let (our_moved, their_moved) = (displaced(&base, &ours), displaced(&base, &theirs));
            let shared = |l: &[Uid], other: &[Uid]| -> Vec<Uid> {
                let other: HashSet<_> = other.iter().collect();
                l.iter().copied().filter(|u| other.contains(u)).collect()
            };
            if shared(&ours, &theirs) != shared(&theirs, &ours) {
                for &u in &our_moved {
                    if their_moved.contains(&u) {
                        let below = above(self.ours.children(parent), u);
                        let fix = Fix::Place { parent, below, at: None };
                        self.conflict(u, "Layer order", String::new(), String::new(), fix);
                    } else {
                        out.retain(|v| *v != u);
                    }
                }
            }
            // Ours goes right above the layer it was above.
            let mut present: HashSet<Uid> = out.iter().copied().collect();
            for (i, &u) in ours.iter().enumerate() {
                if !present.insert(u) {
                    continue;
                }
                let index = |v: &Uid| out.iter().position(|w| w == v);
                let at = ours[..i]
                    .iter()
                    .rev()
                    .find_map(index)
                    .map(|p| p + 1)
                    .or_else(|| ours[i + 1..].iter().find_map(index))
                    .unwrap_or(out.len());
                out.insert(at, u);
            }
            // Layers whose container is gone join the one around it.
            out.extend(members.iter().filter(|u| !present.contains(u)));
            sorted.insert(parent, out);
        }
        sorted
    }

    fn assemble(
        &mut self,
        parent: Option<Uid>,
        lists: &mut HashMap<Option<Uid>, Vec<Uid>>,
    ) -> Vec<Node> {
        let list = lists.remove(&parent).unwrap_or_default();
        list.into_iter()
            .filter_map(|u| {
                let mut n = self.built.remove(&u)?;
                n.children = self.assemble(Some(u), lists);
                Some(n)
            })
            .collect()
    }
}

fn same_size(a: &Node, b: &Node) -> bool {
    near((a.w, a.h), (b.w, b.h)) && (a.rotation - b.rotation).abs() < EPS
}

/// The layers below `u` in a list, nearest first.
fn above(list: &[Node], u: Uid) -> Vec<Uid> {
    let at = list.iter().position(|n| n.uid == u).unwrap_or(0);
    list[..at].iter().rev().map(|n| n.uid).collect()
}

/// The layers of `list` that must have been moved to get from the order in
/// `base` to this one: all but the longest run that is still in order.
fn displaced(base: &[Uid], list: &[Uid]) -> HashSet<Uid> {
    let rank: HashMap<Uid, usize> = base.iter().enumerate().map(|(i, u)| (*u, i)).collect();
    let items: Vec<(Uid, usize)> =
        list.iter().filter_map(|u| rank.get(u).map(|r| (*u, *r))).collect();
    // tails[k] is the item that ends the best increasing run of length k + 1.
    let mut tails: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let k = tails.partition_point(|&t| items[t].1 < item.1);
        before.push(k.checked_sub(1).map(|k| tails[k]));
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut moved: HashSet<Uid> = items.iter().map(|i| i.0).collect();
    let mut at = tails.last().copied();
    while let Some(i) = at {
        moved.remove(&items[i].0);
        at = before[i];
    }
    moved
}

/// Applies the side of a conflict that the merge left out.
pub(crate) fn take_other(nodes: &mut Vec<Node>, c: &Conflict) {
    let find = |nodes: &[Node], u: Uid| Copy::new(nodes).node(u).map(|n| n.id);
    let Some(id) = find(nodes, c.uid) else { return };
    let set = |nodes: &mut Vec<Node>, placed: &Placed| {
        let mut to = placed.node.clone();
        if let Some((frame, x, y)) = placed.frame {
            if let Some(f) = find(nodes, frame).and_then(|f| find_node(nodes, f)) {
                let (dx, dy) = (f.x - x, f.y - y);
                shift_subtree(&mut to, dx, dy);
            }
        }
        if let Some(n) = find_node_mut(nodes, id) {
            set_geometry(n, &to);
        }
    };
    match &c.fix {
        Fix::Props(map) => {
            if let Some(n) = find_node_mut(nodes, id) {
                set_props(n, map);
            }
        }
        Fix::Geometry(placed) => set(nodes, placed),
        Fix::Shift(dx, dy) => {
            if let Some(n) = find_node_mut(nodes, id) {
                shift_subtree(n, *dx, *dy);
            }
        }
        Fix::Delete => {
            if let Some(path) = path_to(nodes, id) {
                list_at(nodes, &path).remove(*path.last().unwrap());
                dissolve_empty_groups(nodes);
            }
        }
        Fix::Place { parent, below, at } => {
            let to = parent.and_then(|p| find(nodes, p));
            // The container may be gone, or inside this very layer by now.
            if parent.is_some() && to.is_none_or(|t| t == id || is_within(nodes, id, t)) {
                return;
            }
            let Some(path) = path_to(nodes, id) else { return };
            let node = list_at(nodes, &path).remove(*path.last().unwrap());
            let list = match to {
                None => &mut *nodes,
                Some(t) => &mut find_node_mut(nodes, t).unwrap().children,
            };
            let index = below
                .iter()
                .find_map(|u| list.iter().position(|n| n.uid == *u))
                .map_or(0, |i| i + 1);
            list.insert(index, node);
            if let Some(placed) = at {
                set(nodes, placed);
            }
            dissolve_empty_groups(nodes);
        }
    }
    recompute_group_bounds(nodes);
}
