//! Keeping instances in step with their main components, as part of
//! settling an edit.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::properties::keeps_characters;
use super::{follows_source, overridable};
use crate::touch::{Origin, Touch, Touched};
use crate::{Edit, LayoutMode, NodeId, NodeKind, NodePatch};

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
///    main component as it is now;
/// 5. component property values (and defaults, in main components) reach
///    the layers bound to them, and component sets' variant properties
///    follow their variants' names.
///
/// An ordinary edit of a layer's property that a component property
/// controls sets the property's value instead of an override (step 1).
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
    let mut resolve = BTreeSet::new();
    let mut sets = BTreeSet::new();
    for touch in touches {
        match &touch.what {
            Touched::Placed { id, old_parent } => {
                note_parent(edit.parent(*id), &mut parents);
                note_parent(*old_parent, &mut parents);
                if edit
                    .node(*id)
                    .is_some_and(|node| node.kind == NodeKind::Instance)
                {
                    resolve.insert(*id);
                }
                sets.extend(edit.parent(*id));
                sets.extend(*old_parent);
            }
            Touched::Removed { parent } => {
                note_parent(*parent, &mut parents);
                sets.extend(*parent);
            }
            // Derived layout is never mirrored: each instance settles its own.
            Touched::Patched { .. } if touch.origin == Origin::Settled => {}
            Touched::Patched { id, fields } => {
                note_properties(edit, *id, fields, &mut resolve);
                if fields.contains(&"name") {
                    sets.extend(edit.parent(*id));
                }
                patched.entry(*id).or_default().extend(fields);
                if touch.origin == Origin::User {
                    user_patched.entry(*id).or_default().extend(fields);
                }
            }
        }
    }

    if !replaying {
        for (id, fields) in &user_patched {
            let captured = edit.capture_bound_edit(*id, fields);
            if !captured.is_empty()
                && let Some(owner) = edit.property_owner(*id)
            {
                // A main component's default changed: its instances follow.
                resolve.insert(owner);
                resolve.extend(edit.instances_of(owner));
            }
            if captured.is_empty() {
                mark_overrides(edit, *id, fields);
            } else {
                let fields: BTreeSet<&'static str> =
                    fields.difference(&captured).copied().collect();
                mark_overrides(edit, *id, &fields);
            }
        }
    }
    for parent in parents {
        reconcile(edit, parent);
    }
    for (id, fields) in &patched {
        push(edit, *id, fields, &mut resolve);
    }
    if replaying {
        for (id, fields) in &patched {
            pull(edit, *id, fields);
        }
    }
    for set in sets {
        edit.sync_variant_definitions(set);
    }
    for owner in resolve {
        edit.apply_properties(owner);
    }
}

/// Notes which owners must apply their property values again after `id`'s
/// `fields` changed: an instance whose values or component changed, a
/// component (and its instances) whose definitions changed, and the owner
/// of a layer whose bindings changed.
fn note_properties(
    edit: &Edit<'_>,
    id: NodeId,
    fields: &[&'static str],
    resolve: &mut BTreeSet<NodeId>,
) {
    let Some(node) = edit.node(id) else { return };
    if node.kind == NodeKind::Instance
        && (fields.contains(&"property_values") || fields.contains(&"component"))
    {
        resolve.insert(id);
        resolve.extend(edit.inheriting_instances(id));
    }
    if fields.contains(&"property_refs") {
        resolve.extend(edit.property_owner(id));
    }
    if fields.contains(&"component_properties") {
        let components: Vec<NodeId> = match node.kind {
            NodeKind::ComponentSet => node.children().to_vec(),
            _ => vec![id],
        };
        for component in components {
            resolve.insert(component);
            resolve.extend(edit.instances_of(component));
        }
    }
}

/// Where the mirror of layer `source` goes when its parent is sized
/// differently from `source`'s (an instance resized away from its main
/// component): `source`'s box carried over by its constraints. `None` when
/// the parents have the same size, or the mirror's parent lays it out
/// itself (auto layout) or is not a frame.
fn constrained_geometry(
    edit: &Edit<'_>,
    source: NodeId,
    mirror: NodeId,
) -> Option<(kurbo::Size, kurbo::Affine)> {
    let source_node = edit.node(source)?;
    let source_parent = edit.node(edit.parent(source)?)?;
    let mirror_parent = edit.node(edit.parent(mirror)?)?;
    let frame_like = matches!(
        mirror_parent.kind,
        NodeKind::Frame | NodeKind::Component | NodeKind::Instance
    );
    let differs = (source_parent.size.width - mirror_parent.size.width).abs() > 1e-6
        || (source_parent.size.height - mirror_parent.size.height).abs() > 1e-6;
    if !frame_like || mirror_parent.layout.mode != LayoutMode::None || !differs {
        return None;
    }
    Some(crate::layout::constrained_box(
        source_node,
        source_parent.size,
        mirror_parent.size,
    ))
}

fn transforms_differ(a: kurbo::Affine, b: kurbo::Affine) -> bool {
    a.as_coeffs()
        .iter()
        .zip(b.as_coeffs())
        .any(|(a, b)| (a - b).abs() > 1e-6)
}

/// `patch` (which makes `target` like the layer it mirrors) without the
/// text characters a component property controls on `target`.
fn keep_bound_characters(target: &crate::Node, patch: &mut NodePatch) {
    if keeps_characters(target)
        && let Some(text) = &mut patch.text
    {
        text.characters.clone_from(&target.text.characters);
        if *text == target.text {
            patch.text = None;
        }
    }
}

/// Records the properties an ordinary edit changed on an instance layer as
/// overrides. An edit that sets `overrides` itself says what it wants.
fn mark_overrides(edit: &mut Edit<'_>, id: NodeId, fields: &BTreeSet<&'static str>) {
    let Some(node) = edit.node(id) else { return };
    // Only instance layers keep overrides.
    if node.source.is_none() || fields.contains("overrides") {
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
fn push(
    edit: &mut Edit<'_>,
    id: NodeId,
    fields: &BTreeSet<&'static str>,
    resolve: &mut BTreeSet<NodeId>,
) {
    for mirror in edit.mirrors_of(id) {
        let (Some(source), Some(target)) = (edit.node(id), edit.node(mirror)) else {
            continue;
        };
        let mut patch = target.diff(source);
        patch.retain(|field| fields.contains(field) && follows_source(target, field));
        keep_bound_characters(target, &mut patch);
        if (patch.transform.is_some() || patch.size.is_some())
            && let Some((size, transform)) = constrained_geometry(edit, id, mirror)
            && let Some(current) = edit.node(mirror)
        {
            // Keep only what the carried-over box actually changes.
            patch.transform = patch
                .transform
                .and(Some(transform))
                .filter(|transform| transforms_differ(*transform, current.transform));
            patch.size = patch
                .size
                .and(Some(size))
                .filter(|size| *size != current.size);
        }
        if patch.is_empty() {
            continue;
        }
        let applied: BTreeSet<&'static str> = patch.fields().into_iter().collect();
        let applied_list: Vec<&'static str> = applied.iter().copied().collect();
        edit.with_origin(Origin::Propagated, |edit| edit.patch(mirror, patch));
        note_properties(edit, mirror, &applied_list, resolve);
        push(edit, mirror, &applied, resolve);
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
    keep_bound_characters(node, &mut patch);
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
                        edit.node(*id).is_some_and(|node| {
                            node.source == Some(*child) || node.swapped == Some(*child)
                        })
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
                let source = edit
                    .node(stale)
                    .and_then(|node| node.swapped.or(node.source));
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
