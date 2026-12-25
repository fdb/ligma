//! Node-tree helpers: lookup, paths, subtree transforms, and
//! derived bounds maintenance.

use crate::geometry::{bool_rings, sync_path_bounds};
use crate::model::rotate_point;
use crate::painter::{Affine, Bounds};
use crate::{Node, NodeKind, Uid};
use std::collections::{HashMap, HashSet};

pub fn find_node(nodes: &[Node], id: u32) -> Option<&Node> {
    for n in nodes {
        if n.id == id {
            return Some(n);
        }
        if let Some(found) = find_node(&n.children, id) {
            return Some(found);
        }
    }
    None
}

/// Several layers, in the order of `ids`. Ids without a layer are left out.
pub fn find_nodes<'a>(nodes: &'a [Node], ids: &[u32]) -> Vec<&'a Node> {
    fn walk<'a>(nodes: &'a [Node], places: &HashMap<u32, usize>, found: &mut Vec<Option<&'a Node>>) {
        for n in nodes {
            if let Some(&i) = places.get(&n.id) {
                found[i] = Some(n);
            }
            walk(&n.children, places, found);
        }
    }
    if let [id] = ids {
        return find_node(nodes, *id).into_iter().collect();
    }
    let places = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    let mut found = vec![None; ids.len()];
    walk(nodes, &places, &mut found);
    found.into_iter().flatten().collect()
}

/// Changes several layers. None of them may lie inside another, because what
/// is in a changed layer isn't visited.
pub fn change_nodes(nodes: &mut [Node], ids: &[u32], mut change: impl FnMut(&mut Node)) {
    fn walk(nodes: &mut [Node], ids: &HashSet<u32>, change: &mut impl FnMut(&mut Node)) {
        for n in nodes {
            if ids.contains(&n.id) {
                change(n);
            } else {
                walk(&mut n.children, ids, change);
            }
        }
    }
    walk(nodes, &ids.iter().copied().collect(), &mut change);
}

/// Takes the layers at some places out of a list, keeping their order.
pub fn take_at(list: &mut Vec<Node>, places: &[usize]) -> Vec<Node> {
    let places: HashSet<usize> = places.iter().copied().collect();
    let (taken, rest): (Vec<_>, Vec<_>) =
        std::mem::take(list).into_iter().enumerate().partition(|(i, _)| places.contains(i));
    *list = rest.into_iter().map(|(_, n)| n).collect();
    taken.into_iter().map(|(_, n)| n).collect()
}

/// Removes layers, wherever they are.
pub fn remove_nodes(nodes: &mut Vec<Node>, ids: &HashSet<u32>) {
    nodes.retain(|n| !ids.contains(&n.id));
    nodes.iter_mut().for_each(|n| remove_nodes(&mut n.children, ids));
}

pub fn find_node_mut(nodes: &mut [Node], id: u32) -> Option<&mut Node> {
    for n in nodes {
        if n.id == id {
            return Some(n);
        }
        if let Some(found) = find_node_mut(&mut n.children, id) {
            return Some(found);
        }
    }
    None
}

/// The frames at the top of a document, in reading order: a page each when
/// a whole document is exported.
pub fn artboards(root: &[Node]) -> Vec<u32> {
    let mut frames: Vec<&Node> = root.iter().filter(|n| n.visible && n.kind == NodeKind::Frame).collect();
    frames.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut out = Vec::new();
    while let Some(first) = frames.first() {
        // Whatever starts in the upper half of a row's first frame is beside
        // it. `max` keeps the row from being empty, whatever a file says.
        let middle = first.y.max(first.y + first.h / 2.0);
        let (mut row, rest): (Vec<&Node>, Vec<&Node>) = frames.iter().partition(|n| n.y <= middle);
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        out.extend(row.iter().map(|n| n.id));
        frames = rest;
    }
    out
}

/// Index path from the root list to the node (last entry is the index in
/// its parent's list).
pub fn path_to(nodes: &[Node], id: u32) -> Option<Vec<usize>> {
    for (i, n) in nodes.iter().enumerate() {
        if n.id == id {
            return Some(vec![i]);
        }
        if let Some(mut rest) = path_to(&n.children, id) {
            let mut path = vec![i];
            path.append(&mut rest);
            return Some(path);
        }
    }
    None
}

/// The sibling list containing the node a path points at.
pub fn list_at<'a>(nodes: &'a mut Vec<Node>, path: &[usize]) -> &'a mut Vec<Node> {
    let mut list = nodes;
    for &i in &path[..path.len() - 1] {
        list = &mut list[i].children;
    }
    list
}

/// Whether `id` lives anywhere inside `ancestor`'s subtree.
pub fn is_within(root: &[Node], ancestor: u32, id: u32) -> bool {
    find_node(root, ancestor).is_some_and(|a| find_node(&a.children, id).is_some())
}

/// The direct parent of a node, if it isn't at the root.
pub fn parent_of(nodes: &[Node], id: u32) -> Option<&Node> {
    for n in nodes {
        if n.children.iter().any(|c| c.id == id) {
            return Some(n);
        }
        if let Some(p) = parent_of(&n.children, id) {
            return Some(p);
        }
    }
    None
}

pub fn shift_subtree(n: &mut Node, dx: f64, dy: f64) {
    n.x += dx;
    n.y += dy;
    for a in n.points.iter_mut().chain(n.inner.iter_mut().flatten()) {
        a.x += dx;
        a.y += dy;
        a.hx_in += dx;
        a.hy_in += dy;
        a.hx_out += dx;
        a.hy_out += dy;
    }
    for c in &mut n.children {
        shift_subtree(c, dx, dy);
    }
}

/// Mirrors a subtree across a vertical line at x, or a horizontal one at y.
/// Writing and pictures move along but still read the right way around.
pub fn mirror_subtree(n: &mut Node, x: Option<f64>, y: Option<f64>) {
    let over = |line: Option<f64>, v: &mut f64, size: f64| {
        if let Some(line) = line {
            *v = 2.0 * line - *v - size;
        }
    };
    over(x, &mut n.x, n.w);
    over(y, &mut n.y, n.h);
    for a in n.points.iter_mut().chain(n.inner.iter_mut().flatten()) {
        [&mut a.x, &mut a.hx_in, &mut a.hx_out].into_iter().for_each(|v| over(x, v, 0.0));
        [&mut a.y, &mut a.hy_in, &mut a.hy_out].into_iter().for_each(|v| over(y, v, 0.0));
    }
    for sideways in [x.map(|_| true), y.map(|_| false)].into_iter().flatten() {
        n.rotation = -n.rotation;
        n.corner_radii = n.corner_radii.map(|[a, b, c, d]| if sideways { [b, a, d, c] } else { [d, c, b, a] });
        for p in n.fills.iter_mut().chain(&mut n.strokes) {
            p.angle = if sideways { 180.0 - p.angle } else { -p.angle }.rem_euclid(360.0);
            p.transform = p.transform.map(|[a, b, c, d, e, f]| {
                if sideways { [-a, b, -c, d, 1.0 - e, f] } else { [a, -b, c, -d, e, 1.0 - f] }
            });
        }
    }
    for c in &mut n.children {
        mirror_subtree(c, x, y);
    }
}

/// Maps a subtree from the old selection bbox (bx,by × fx,fy scale) into a
/// new one anchored at (nx,ny). Frame children don't scale (Figma
/// constraints): they keep their offset from the frame's top-left, only
/// shifting when that corner moves.
pub fn resize_subtree(n: &mut Node, bx: f64, by: f64, nx: f64, ny: f64, fx: f64, fy: f64) {
    let (ox, oy) = (n.x, n.y);
    n.x = nx + (n.x - bx) * fx;
    n.y = ny + (n.y - by) * fy;
    n.w *= fx;
    n.h *= fy;
    for a in n.points.iter_mut().chain(n.inner.iter_mut().flatten()) {
        a.x = nx + (a.x - bx) * fx;
        a.y = ny + (a.y - by) * fy;
        a.hx_in = nx + (a.hx_in - bx) * fx;
        a.hy_in = ny + (a.hy_in - by) * fy;
        a.hx_out = nx + (a.hx_out - bx) * fx;
        a.hy_out = ny + (a.hy_out - by) * fy;
    }
    if matches!(n.kind, NodeKind::Frame | NodeKind::Component) {
        for c in &mut n.children {
            shift_subtree(c, n.x - ox, n.y - oy);
        }
    } else {
        for c in &mut n.children {
            resize_subtree(c, bx, by, nx, ny, fx, fy);
        }
    }
}

/// Rigidly rotates a subtree by `deg` degrees around a world pivot.
/// Leaf nodes accumulate the rotation and their center orbits the pivot;
/// containers cascade to children (their own box is derived); paths bake
/// the turn into their anchors. Stored geometry stays world-true.
pub fn rotate_subtree(n: &mut Node, cx: f64, cy: f64, deg: f64) {
    match n.kind {
        NodeKind::Path => {
            let before = Bounds::of(n).unit_map();
            for a in n.points.iter_mut().chain(n.inner.iter_mut().flatten()) {
                (a.x, a.y) = rotate_point(a.x, a.y, cx, cy, deg);
                (a.hx_in, a.hy_in) = rotate_point(a.hx_in, a.hy_in, cx, cy, deg);
                (a.hx_out, a.hy_out) = rotate_point(a.hx_out, a.hy_out, cx, cy, deg);
            }
            sync_path_bounds(n);
            // Placed gradients turn with the anchors, inside the new box.
            let turn = Affine::rotate_about(deg, cx, cy).then_inner(before);
            if let Some(to_box) = Bounds::of(n).unit_map().inverse() {
                for t in n.fills.iter_mut().chain(&mut n.strokes).filter_map(|p| p.transform.as_mut()) {
                    *t = to_box.then_inner(turn).then_inner(Affine::from_array(*t)).to_array();
                }
            }
        }
        NodeKind::Group | NodeKind::Bool => {
            for c in &mut n.children {
                rotate_subtree(c, cx, cy, deg);
            }
        }
        _ => {
            let (ncx, ncy) = {
                let (ocx, ocy) = n.center();
                rotate_point(ocx, ocy, cx, cy, deg)
            };
            n.x = ncx - n.w / 2.0;
            n.y = ncy - n.h / 2.0;
            // Normalized into (-180, 180], the range the panel shows.
            n.rotation = (n.rotation + deg + 180.0).rem_euclid(360.0) - 180.0;
            for c in &mut n.children {
                rotate_subtree(c, cx, cy, deg);
            }
        }
    }
}

pub fn round_subtree(n: &mut Node) {
    // Rounding a path's box without its anchors would desync them, and
    // rounding anchors would warp curves — leave paths exact.
    if n.kind == NodeKind::Path {
        return;
    }
    n.x = n.x.round();
    n.y = n.y.round();
    n.w = n.w.round().max(1.0);
    n.h = n.h.round().max(1.0);
    for c in &mut n.children {
        round_subtree(c);
    }
}

/// Makes a copied subtree into new layers of its own.
pub fn assign_fresh_ids(n: &mut Node, next_id: &mut u32) {
    n.uid = Uid::random();
    n.id = *next_id;
    *next_id += 1;
    for c in &mut n.children {
        assign_fresh_ids(c, next_id);
    }
}

pub fn count_kind(nodes: &[Node], kind: NodeKind) -> usize {
    nodes
        .iter()
        .map(|n| usize::from(n.kind == kind) + count_kind(&n.children, kind))
        .sum()
}

/// Recompute every group's rect as the union of its children, bottom-up.
pub fn recompute_group_bounds(nodes: &mut [Node]) {
    for n in nodes {
        recompute_group_bounds(&mut n.children);
        if n.kind == NodeKind::Group && !n.children.is_empty() {
            // Rotated children count by their world (visual) extents.
            let boxes: Vec<(f64, f64, f64, f64)> =
                n.children.iter().map(|c| c.world_aabb()).collect();
            let min_x = boxes.iter().map(|b| b.0).fold(f64::MAX, f64::min);
            let min_y = boxes.iter().map(|b| b.1).fold(f64::MAX, f64::min);
            let max_x = boxes.iter().map(|b| b.2).fold(f64::MIN, f64::max);
            let max_y = boxes.iter().map(|b| b.3).fold(f64::MIN, f64::max);
            n.x = min_x;
            n.y = min_y;
            n.w = max_x - min_x;
            n.h = max_y - min_y;
        }
        // A boolean group's box is its computed result's bounds (an
        // intersect can be much smaller than its sources' union).
        if n.kind == NodeKind::Bool {
            let pts: Vec<(f64, f64)> = bool_rings(n).into_iter().flatten().collect();
            if !pts.is_empty() {
                let min_x = pts.iter().map(|p| p.0).fold(f64::MAX, f64::min);
                let min_y = pts.iter().map(|p| p.1).fold(f64::MAX, f64::min);
                n.x = min_x;
                n.y = min_y;
                n.w = pts.iter().map(|p| p.0).fold(f64::MIN, f64::max) - min_x;
                n.h = pts.iter().map(|p| p.1).fold(f64::MIN, f64::max) - min_y;
            }
        }
    }
}

/// Remove groups that lost all their children (e.g. after deletes).
pub fn dissolve_empty_groups(nodes: &mut Vec<Node>) {
    for n in nodes.iter_mut() {
        dissolve_empty_groups(&mut n.children);
    }
    nodes.retain(|n| {
        !matches!(n.kind, NodeKind::Group | NodeKind::Bool) || !n.children.is_empty()
    });
}


