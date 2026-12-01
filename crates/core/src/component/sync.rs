//! Keeping instances in step with their main components, as part of
//! settling an edit.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::{follows_source, overridable};
use crate::touch::{Origin, Touch, Touched};
use crate::{Edit, NodeId};

/// Properties whose instance values may legitimately differ from the main
/// component's without an override (resizing an instance moves its layers),
/// so they are never pulled back from the main component on replay.
const GEOMETRY_FIELDS: [&str; 2] = ["transform", "size"];

/// Brings instances in step with what `touches` changed:
///
/// 1. ordinary edits of instance layers become overrides (not on replay,
///    where recorded history already says what is overridden);
/// 2. layers added to, removed from or reordered in a main component are
///    added to, removed from or reordered in every instance;
/// 3. changed properties of main component layers are copied into the
///    layers mirroring them, except where overridden, and on through nested
///    instances;
/// 4. on replay, instance layers whose properties the replay touched and
///    that are not overridden take their main component's current values,
///    so undoing an override made before a main component change shows the
///    main component as it is now.
pub(crate) fn sync(edit: &mut Edit<'_>, touches: &[Touch]) {
    let replaying = edit.is_replaying();
    let mut patched: BTreeMap<NodeId, BTreeSet<&'static str>> = BTreeMap::new();
    let mut user_patched: BTreeMap<NodeId, BTreeSet<&'static str>> = BTreeMap::new();
    let mut parents: Vec<NodeId> = Vec::new();
    let mut seen_parents = HashSet::new();
    let mut note_parent = |parent: Option<NodeId>, parents: &mut Vec<NodeId>| {
        if let Some(parent) = parent
            && seen_parents.insert(parent)
        {
            parents.push(parent);
        }
    };
    for touch in touches {
        match &touch.what {
            Touched::Placed { id, old_parent } => {
                note_parent(edit.parent(*id), &mut parents);
                note_parent(*old_parent, &mut parents);
            }
            Touched::Removed { parent } => note_parent(*parent, &mut parents),
            // Derived layout is never mirrored: each instance settles its own.
            Touched::Patched { .. } if touch.origin == Origin::Settled => {}
            Touched::Patched { id, fields } => {
                patched.entry(*id).or_default().extend(fields);
                if touch.origin == Origin::User {
                    user_patched.entry(*id).or_default().extend(fields);
                }
            }
        }
    }

    if !replaying {
        for (id, fields) in &user_patched {
            mark_overrides(edit, *id, fields);
        }
    }
    for parent in parents {
        reconcile(edit, parent);
    }
    for (id, fields) in &patched {
        push(edit, *id, fields);
    }
    if replaying {
        for (id, fields) in &patched {
            pull(edit, *id, fields);
        }
    }
}

/// Records the properties an ordinary edit changed on an instance layer as
/// overrides. An edit that sets `overrides` itself says what it wants.
fn mark_overrides(edit: &mut Edit<'_>, id: NodeId, fields: &BTreeSet<&'static str>) {
    let Some(node) = edit.node(id) else { return };
    if fields.contains("overrides") {
        return;
    }
    let added: Vec<&str> = fields
        .iter()
        .copied()
        .filter(|field| overridable(node, field) && !node.overrides.contains(*field))
        .collect();
    if !added.is_empty() {
        edit.with_origin(Origin::Derived, |edit| {
            edit.update(id, |node| {
                node.overrides
                    .extend(added.iter().map(|field| (*field).to_owned()));
            });
        });
    }
}

/// Copies `fields` of layer `id` into every layer mirroring it (and on into
/// theirs), skipping overridden properties.
fn push(edit: &mut Edit<'_>, id: NodeId, fields: &BTreeSet<&'static str>) {
    for mirror in edit.mirrors_of(id) {
        let (Some(source), Some(target)) = (edit.node(id), edit.node(mirror)) else {
            continue;
        };
        let mut patch = target.diff(source);
        patch.retain(|field| fields.contains(field) && follows_source(target, field));
        if patch.is_empty() {
            continue;
        }
        let applied: BTreeSet<&'static str> = patch.fields().into_iter().collect();
        edit.with_origin(Origin::Propagated, |edit| edit.patch(mirror, patch));
        push(edit, mirror, &applied);
    }
}

/// Copies the touched, non-overridden, non-geometry `fields` of an instance
/// layer back from the layer it mirrors.
fn pull(edit: &mut Edit<'_>, id: NodeId, fields: &BTreeSet<&'static str>) {
    let Some(node) = edit.node(id) else { return };
    let Some(source) = node.source.and_then(|source| edit.node(source)) else {
        return;
    };
    let mut patch = node.diff(source);
    patch.retain(|field| {
        fields.contains(field) && !GEOMETRY_FIELDS.contains(&field) && follows_source(node, field)
    });
    if !patch.is_empty() {
        edit.with_origin(Origin::Propagated, |edit| edit.patch(id, patch));
    }
}

/// Makes the children of every layer mirroring `parent` mirror `parent`'s
/// children, in the same order: existing mirrors are kept (with their
/// overrides) and moved into place, missing ones are created, and mirrors of
/// layers that left the main component are removed. Continues into the
/// mirrors of the mirrors.
fn reconcile(edit: &mut Edit<'_>, parent: NodeId) {
    let Some(main) = edit.component_root(parent) else {
        return;
    };
    let children = edit.children(parent).to_vec();
    let wanted: HashSet<NodeId> = children.iter().copied().collect();
    for mirror_parent in edit.mirrors_of(parent) {
        if !edit.contains(mirror_parent) {
            continue;
        }
        // The copy of the main component this mirror belongs to.
        let copy = std::iter::once(mirror_parent)
            .chain(edit.ancestors(mirror_parent))
            .find(|id| edit.node(*id).is_some_and(|node| node.source == Some(main)));
        let Some(copy) = copy else { continue };
        let mut changed = false;
        edit.with_origin(Origin::Derived, |edit| {
            for (index, child) in children.iter().enumerate() {
                let existing = edit
                    .children(mirror_parent)
                    .iter()
                    .copied()
                    .find(|id| {
                        edit.node(*id)
                            .is_some_and(|node| node.source == Some(*child))
                    })
                    .or_else(|| {
                        edit.mirrors_of(*child)
                            .into_iter()
                            .find(|id| edit.contains(*id) && edit.is_ancestor(copy, *id))
                    });
                match existing {
                    Some(mirror) => {
                        if edit.parent(mirror) != Some(mirror_parent)
                            || edit.index_in_parent(mirror) != Some(index)
                        {
                            edit.move_unchecked(mirror, mirror_parent, index);
                            changed = true;
                        }
                    }
                    None => {
                        edit.insert_mirror(*child, mirror_parent, index);
                        changed = true;
                    }
                }
            }
            for stale in edit.children(mirror_parent).to_vec() {
                let source = edit.node(stale).and_then(|node| node.source);
                let left = source.is_none_or(|source| {
                    !wanted.contains(&source) && edit.component_root(source) != Some(main)
                });
                if left {
                    edit.remove_unchecked(stale);
                    changed = true;
                }
            }
        });
        if changed {
            reconcile(edit, mirror_parent);
        }
    }
}
