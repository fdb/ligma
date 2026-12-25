//! Keeps a copy of the scene elsewhere up to date, sending only what changed.
//! A user interface that isn't written in Rust reads the scene as JSON, and
//! writing out thousands of layers for each frame of a drag is too slow.

use crate::{Engine, Node};
use serde::Serialize;
use std::collections::HashMap;

/// What the other side has.
#[derive(Default)]
pub struct Mirror {
    /// Every layer without its children, and the ids of those.
    layers: HashMap<u32, (Node, Vec<u32>)>,
}

/// A layer in an update.
#[derive(Serialize)]
#[serde(untagged)]
enum Change {
    /// The same as before, with everything in it.
    Same(u32),
    /// The layer itself is as before, but not what it holds.
    Inside(u32, Vec<Change>),
    /// The layer is new or different.
    New(Box<Node>, Vec<Change>),
}

impl Engine {
    /// The scene's layers as JSON, written as what changed since the last call
    /// with the same mirror: an id for a layer that is as it was, or a pair of
    /// the layer (or its id, if only its children changed) and its children.
    pub fn changes(&mut self, mirror: &mut Mirror) -> String {
        let before = std::mem::take(&mut mirror.layers);
        mirror.layers.reserve(before.len());
        let changes = compare(&mut self.nodes, before, &mut mirror.layers);
        serde_json::to_string(&changes).unwrap_or_default()
    }
}

fn compare(
    nodes: &mut [Node],
    mut before: HashMap<u32, (Node, Vec<u32>)>,
    now: &mut HashMap<u32, (Node, Vec<u32>)>,
) -> Vec<Change> {
    fn walk(
        nodes: &mut [Node],
        before: &mut HashMap<u32, (Node, Vec<u32>)>,
        now: &mut HashMap<u32, (Node, Vec<u32>)>,
    ) -> Vec<Change> {
        nodes
            .iter_mut()
            .map(|n| {
                // Compared on its own, a layer is equal whatever it holds.
                let mut children = std::mem::take(&mut n.children);
                let ids: Vec<u32> = children.iter().map(|c| c.id).collect();
                let changes = walk(&mut children, before, now);
                let (layer, held) = match before.remove(&n.id) {
                    Some((layer, held)) if layer == *n => (layer, Some(held)),
                    _ => (n.clone(), None),
                };
                n.children = children;
                let change = match held {
                    Some(held)
                        if held == ids && changes.iter().all(|c| matches!(c, Change::Same(_))) =>
                    {
                        Change::Same(n.id)
                    }
                    Some(_) => Change::Inside(n.id, changes),
                    None => Change::New(Box::new(layer.clone()), changes),
                };
                now.insert(n.id, (layer, ids));
                change
            })
            .collect()
    }
    walk(nodes, &mut before, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn changes(e: &mut Engine, m: &mut Mirror) -> Value {
        serde_json::from_str(&e.changes(m)).unwrap()
    }

    #[test]
    fn only_what_changed_is_sent() {
        let mut e = Engine::new();
        let mut m = Mirror::default();
        let node = |id: u32, children: Value| {
            json!({"id": id, "name": "n", "kind": "frame", "x": 0, "y": 0, "w": 50, "h": 50,
                "opacity": 1, "cornerRadius": 0, "fills": [], "text": "", "fontSize": 16,
                "children": children})
        };
        let doc = json!({"version": 2, "next_id": 9, "nodes":
            [node(1, json!([node(2, json!([])), node(3, json!([]))])), node(4, json!([]))]});
        assert!(e.load_json(&doc.to_string()));

        let first = changes(&mut e, &mut m);
        assert_eq!(first[0][0]["id"], 1);
        assert_eq!(first[0][1][1][0]["id"], 3);
        assert_eq!(changes(&mut e, &mut m), json!([1, 4]));

        e.set_field(3, "opacity", 0.5);
        let second = changes(&mut e, &mut m);
        assert_eq!(second[0][0], 1);
        assert_eq!(second[0][1][0], 2);
        assert_eq!(second[0][1][1][0]["opacity"], 0.5);
        assert_eq!(second[1], 4);

        e.select(2, false);
        e.delete_selection();
        assert_eq!(changes(&mut e, &mut m), json!([[1, [3]], 4]));

        // A layer that comes back is sent again.
        e.undo();
        assert_eq!(changes(&mut e, &mut m)[0][1][0][0]["id"], 2);
        assert_eq!(e.scene().matches("\"id\"").count(), 4);
    }
}
