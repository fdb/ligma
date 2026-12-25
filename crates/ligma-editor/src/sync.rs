//! Bringing in changes that were saved elsewhere, and settling conflicts.

use serde::Serialize;

use super::merge::{merge, renumber, same_document, take_other, Ids};
use super::*;

/// What [`Engine::update`] did with a version from elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Update {
    /// The document now equals the version that came in.
    Same,
    /// The document has changes of its own as well, which need saving.
    Ahead,
    /// Something is being dragged or typed. Try again in a moment.
    Busy,
    /// One of the versions can't be read, for instance because a newer
    /// Ligma saved it.
    Unreadable,
}

/// The document right before and after a merge.
pub(crate) struct MergeRecord {
    before: Vec<Node>,
    after: Vec<Node>,
}

/// Approximate bytes of merge records kept for undo.
const MAX_MERGE_WEIGHT: usize = 128 << 20;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConflictInfo<'a> {
    /// The layer, or 0 if it no longer exists.
    id: u32,
    name: &'a str,
    what: &'a str,
    mine: &'a str,
    theirs: &'a str,
    /// Whether the document has our side now, rather than theirs.
    kept_mine: bool,
}

/// Gives layers from an app that doesn't know about identities the ones that
/// the same layers have in the base.
fn adopt_uids(nodes: &mut [Node], base: &[Node]) {
    for n in nodes {
        if let Some(known) = find_node(base, n.id) {
            n.uid = known.uid;
        }
        adopt_uids(&mut n.children, base);
    }
}

fn find_uid(nodes: &[Node], uid: Uid) -> Option<&Node> {
    nodes.iter().find_map(|n| if n.uid == uid { Some(n) } else { find_uid(&n.children, uid) })
}

impl Engine {
    /// Merges a version saved elsewhere into the open document. `base` is the
    /// version that this document's own changes started from. The undo history
    /// keeps working, and only undoes changes made here.
    pub fn update(&mut self, base: &str, theirs: &str) -> Update {
        if self.dragging() || self.pending_undo.is_some() || self.editing.is_some_and(|id| id != 0)
        {
            return Update::Busy;
        }
        let (Some(base), Some(mut theirs)) = (read_document(base), read_document(theirs)) else {
            return Update::Unreadable;
        };
        if theirs.version < 5 && base.version >= 5 {
            adopt_uids(&mut theirs.nodes, &base.nodes);
        }
        if same_document(&base.nodes, &theirs.nodes) || same_document(&self.nodes, &theirs.nodes) {
            let same = same_document(&self.nodes, &theirs.nodes);
            return if same { Update::Same } else { Update::Ahead };
        }

        self.settle_selection();
        let mut ids = self.ids(theirs.next_id);
        let (nodes, conflicts) = if same_document(&base.nodes, &self.nodes) {
            (renumber(&theirs.nodes, &mut ids), Vec::new())
        } else {
            let merged = merge(&base.nodes, &self.nodes, &theirs.nodes, &mut ids);
            (merged.nodes, merged.conflicts)
        };
        let before = std::mem::replace(&mut self.nodes, nodes);
        self.next_id = ids.next();
        self.merges.push(MergeRecord { before, after: self.nodes.clone() });
        self.forget_merges();
        for c in conflicts {
            self.conflicts.retain(|old| (old.uid, old.what) != (c.uid, c.what));
            self.conflicts.push(c);
        }
        self.after_change_elsewhere();
        if same_document(&self.nodes, &theirs.nodes) { Update::Same } else { Update::Ahead }
    }

    /// Replaces the contents, for instance with an earlier version, as one
    /// undo step.
    pub fn replace_document(&mut self, json: &str) -> bool {
        let Some(doc) = read_document(json) else { return false };
        self.snapshot_now();
        let mut ids = self.ids(doc.next_id);
        self.nodes = renumber(&doc.nodes, &mut ids);
        self.next_id = ids.next();
        self.conflicts.clear();
        self.after_change_elsewhere();
        true
    }

    /// The short ids in use, including those of layers that undo brings back.
    fn ids(&self, next: u32) -> Ids {
        let mut ids = Ids::new(self.next_id.max(next));
        ids.learn(&self.nodes);
        for record in &self.merges {
            ids.learn(&record.before);
            ids.learn(&record.after);
        }
        for step in self.undo.iter().chain(&self.redo) {
            ids.learn(step.nodes.as_deref().unwrap_or_default());
        }
        ids
    }

    pub(crate) fn merge_count(&self) -> usize {
        self.forgotten_merges + self.merges.len()
    }

    /// Gives a step of the undo history the changes that were merged since,
    /// so that undo never takes away someone else's work. This happens as
    /// late as possible, to keep merges fast.
    pub(crate) fn catch_up(&mut self, mut step: Step) -> Step {
        let missed = step.merges - self.forgotten_merges;
        if let Some(nodes) = step.nodes.as_mut().filter(|_| missed < self.merges.len()) {
            let mut ids = self.ids(0);
            ids.learn(nodes);
            for record in &self.merges[missed..] {
                *nodes = merge(&record.before, nodes, &record.after, &mut ids).nodes;
            }
            self.next_id = ids.next();
        }
        step.merges = self.merge_count();
        step
    }

    /// Drops merge records that no step needs, and the oldest steps when the
    /// records take too much memory.
    pub(crate) fn forget_merges(&mut self) {
        let oldest = |e: &Engine| {
            let steps = e.undo.iter().chain(&e.redo);
            steps.filter(|s| s.nodes.is_some()).map(|s| s.merges).min()
        };
        let mut keep_from = oldest(self).unwrap_or(self.merge_count());
        let mut weight = 0;
        for (i, record) in self.merges.iter().enumerate().rev() {
            weight += doc_weight(&record.before) + doc_weight(&record.after);
            if weight > MAX_MERGE_WEIGHT {
                keep_from = keep_from.max(self.forgotten_merges + i + 1);
                break;
            }
        }
        // A step can only go together with all that lie beyond it.
        for steps in [&mut self.undo, &mut self.redo] {
            let cut = steps.iter().rposition(|s| s.merges < keep_from && s.nodes.is_some());
            steps.drain(..cut.map_or(0, |i| i + 1));
            for s in steps {
                s.merges = s.merges.max(keep_from);
            }
        }
        self.merges.drain(..keep_from - self.forgotten_merges);
        self.forgotten_merges = keep_from;
    }

    fn after_change_elsewhere(&mut self) {
        self.retain_valid_selection();
        self.validate_path_edit();
        self.settled = self.selection.clone();
        self.touch_doc();
        self.touch();
    }

    pub fn conflict_count(&self) -> usize {
        self.conflicts.len()
    }

    /// The conflicts that nobody has settled yet, as JSON.
    pub fn conflicts(&self) -> String {
        let list: Vec<ConflictInfo> = self
            .conflicts
            .iter()
            .map(|c| {
                let layer = find_uid(&self.nodes, c.uid);
                ConflictInfo {
                    id: layer.map_or(0, |n| n.id),
                    name: layer.map_or(&c.name, |n| &n.name),
                    what: c.what,
                    mine: &c.mine,
                    theirs: &c.theirs,
                    kept_mine: c.kept_mine,
                }
            })
            .collect();
        serde_json::to_string(&list).unwrap_or_default()
    }

    /// Settles one conflict: by keeping what the document has, or by taking
    /// the other side as one undo step.
    pub fn settle_conflict(&mut self, index: usize, mine: bool) {
        if index >= self.conflicts.len() {
            return;
        }
        let c = self.conflicts.remove(index);
        if mine != c.kept_mine {
            self.snapshot_now();
            take_other(&mut self.nodes, &c);
            self.retain_valid_selection();
            self.validate_path_edit();
        }
        self.touch();
    }

    pub fn dismiss_conflicts(&mut self) {
        self.conflicts.clear();
        self.touch();
    }
}
