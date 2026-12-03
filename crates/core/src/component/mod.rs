//! Components and instances: creating them, overrides, detaching, swapping,
//! and keeping instances in step with their main components.
//!
//! Every layer of an instance names the layer it mirrors in its `source`; the
//! instance's root also names its main component in `component` (and its
//! `source` is that component). Nested instances chain: a layer of an
//! instance placed inside a component mirrors the layer of the nested
//! instance in the component, which mirrors the nested component's layer.
//!
//! Callers never synchronize anything: when an edit finishes, changes to main
//! components are mirrored into their instances (see [`sync`]), and ordinary
//! edits to instance layers are recorded as overrides.

mod index;
mod properties;
mod sync;

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::touch::Origin;
use crate::{Document, Edit, Node, NodeId, NodeKind};

pub(crate) use index::Mirrors;
pub use properties::{
    ComponentProperty, ComponentPropertyKind, InstanceProperty, PropertyTarget, PropertyValue,
};
pub(crate) use sync::sync;

/// Properties that never travel from a layer to the layers mirroring it.
///
/// An instance's `property_values` are its own: a nested instance's value
/// falls back to the value its main component's nested instance sets (see
/// [`Document::instance_properties`]) rather than being copied from it.
const LINK_FIELDS: [&str; 11] = [
    "source",
    "overrides",
    "description",
    "component_properties",
    "swapped",
    "property_values",
    "linked_libraries",
    "library_imports",
    "library_key",
    "library_version",
    "library_page",
];

/// Properties of an instance's root that belong to the instance itself.
const ROOT_FIELDS: [&str; 7] = [
    "kind",
    "component",
    "transform",
    "visible",
    "locked",
    "constraints",
    "exposed",
];

/// Fields an ordinary edit changes without making an override.
const NOT_OVERRIDES: [&str; 4] = ["kind", "component", "property_refs", "exposed"];

/// Whether `node` is the root of an instance (as opposed to a layer inside
/// one, which may itself be a nested instance mirroring a layer).
fn is_instance_root(node: &Node) -> bool {
    node.source.is_some() && node.source == node.component
}

/// Whether a change to `field` on the layer `node` mirrors may be copied
/// into `node`: not a link, not the root's own placement, not overridden.
fn follows_source(node: &Node, field: &str) -> bool {
    // A property the layer takes from its own style or variable resolves in
    // the layer's own context (its modes may differ from the main's).
    !LINK_FIELDS.contains(&field)
        && !crate::library::derives(node, field)
        && !properties::bound(node, field)
        && !(is_instance_root(node) && ROOT_FIELDS.contains(&field))
        && !node.overrides.contains(field)
}

/// Whether an ordinary edit of `field` on the instance layer `node` counts as
/// an override.
///
/// Component property settings (bindings, values, exposure) never are: they
/// are how components are meant to be customized, not deviations.
fn overridable(node: &Node, field: &str) -> bool {
    node.source.is_some()
        && !LINK_FIELDS.contains(&field)
        && !NOT_OVERRIDES.contains(&field)
        && !(is_instance_root(node) && ROOT_FIELDS.contains(&field))
}

impl Document {
    /// The instance `id` belongs to: `id` itself if it is an instance, else
    /// its nearest ancestor that is one. `None` for layers outside instances.
    pub fn instance_of(&self, id: NodeId) -> Option<NodeId> {
        std::iter::once(id).chain(self.ancestors(id)).find(|id| {
            self.node(*id)
                .is_some_and(|node| node.kind == NodeKind::Instance)
        })
    }

    /// The main component of an instance, or of the instance a layer is in.
    /// The component may have been deleted; check with [`Document::contains`].
    pub fn main_component(&self, id: NodeId) -> Option<NodeId> {
        self.node(self.instance_of(id)?)?.component
    }

    /// Every instance of `component` in the document, including copies of
    /// instances nested inside other components, in id order.
    pub fn instances_of(&self, component: NodeId) -> Vec<NodeId> {
        let mut found = BTreeSet::new();
        let mut pending = vec![component];
        let mut seen = HashSet::new();
        while let Some(id) = pending.pop() {
            for mirror in self.mirrors_of(id) {
                let Some(node) = self.node(mirror) else {
                    continue;
                };
                if node.kind == NodeKind::Instance
                    && node.component == Some(component)
                    && seen.insert(mirror)
                {
                    found.insert(mirror);
                    pending.push(mirror);
                }
            }
        }
        found.into_iter().collect()
    }

    /// A variant's properties, read from its name as Figma writes them:
    /// `Size=Large, State=Hover`. Parts without `=` are ignored.
    pub fn variant_properties(&self, component: NodeId) -> BTreeMap<String, String> {
        let Some(node) = self.node(component) else {
            return BTreeMap::new();
        };
        properties::parse_variant_name(&node.name)
            .into_iter()
            .collect()
    }

    /// The nearest component that contains `id` (or is `id`).
    fn component_root(&self, id: NodeId) -> Option<NodeId> {
        std::iter::once(id).chain(self.ancestors(id)).find(|id| {
            self.node(*id)
                .is_some_and(|node| node.kind == NodeKind::Component)
        })
    }

    /// Whether placing an instance of `component` inside `container` would
    /// make the component contain itself.
    fn would_nest_in_itself(&self, component: NodeId, container: NodeId) -> bool {
        let Some(host) = self.component_root(container) else {
            return false;
        };
        let mut pending = vec![component];
        let mut seen = HashSet::new();
        while let Some(current) = pending.pop() {
            if current == host {
                return true;
            }
            if !seen.insert(current) {
                continue;
            }
            for id in std::iter::once(current).chain(self.descendants(current)) {
                if let Some(nested) = self.node(id).and_then(|node| node.component) {
                    pending.push(nested);
                }
            }
        }
        false
    }
}

impl Edit<'_> {
    /// Makes a main component from layers, as Figma's "Create component"
    /// does, and returns it. A single frame becomes the component itself;
    /// anything else is wrapped in a new component at the layers' bounds.
    ///
    /// Layers that do not share the first layer's parent are ignored.
    /// Returns `None` if nothing is left, or if the layers are inside an
    /// instance or another component.
    pub fn create_component(&mut self, ids: &[NodeId]) -> Option<NodeId> {
        let (parent, selected) = self.siblings(ids)?;
        if self.instance_of(parent).is_some() || self.component_root(parent).is_some() {
            return None;
        }
        if let [only] = selected[..]
            && self.node(only)?.kind == NodeKind::Frame
        {
            self.update(only, |node| node.kind = NodeKind::Component);
            return Some(only);
        }
        let mut component = Node::new(NodeKind::Component);
        if let [only] = selected[..] {
            component.name = self.node(only)?.name.clone();
        }
        self.wrap(&selected, component)
    }

    /// Combines sibling components into a component set whose variants they
    /// become, and returns the set. Name the components `Property=Value,
    /// Other=Value` to give them variant properties (see
    /// [`Document::variant_properties`]). Returns `None` unless at least one
    /// of `ids` is a component; other layers are ignored.
    pub fn combine_as_variants(&mut self, ids: &[NodeId]) -> Option<NodeId> {
        let components: Vec<NodeId> = ids
            .iter()
            .copied()
            .filter(|id| {
                self.node(*id)
                    .is_some_and(|node| node.kind == NodeKind::Component)
            })
            .collect();
        let (_, selected) = self.siblings(&components)?;
        self.wrap(&selected, Node::new(NodeKind::ComponentSet))
    }

    /// Places a new instance of `component` under `parent` at `index` and
    /// returns it. The instance starts where the component is (relative to
    /// its own parent); move it with [`Edit::update`].
    ///
    /// Returns `None` if `component` is not a component, if `parent` is
    /// inside an instance, or if the component would end up containing
    /// itself.
    pub fn create_instance(
        &mut self,
        component: NodeId,
        parent: NodeId,
        index: usize,
    ) -> Option<NodeId> {
        let main = self.node(component)?;
        if main.kind != NodeKind::Component
            || self.instance_of(parent).is_some()
            || self.would_nest_in_itself(component, parent)
        {
            return None;
        }
        let mut root = mirror_of(main);
        root.kind = NodeKind::Instance;
        root.component = Some(component);
        let instance = self.insert(root, parent, index)?;
        self.with_origin(Origin::Derived, |edit| {
            for child in edit.children(component).to_vec() {
                edit.insert_mirror(child, instance, usize::MAX);
            }
        });
        Some(instance)
    }

    /// Clears every override of the instance layer `id` and of the layers
    /// below it, so they show their main component's values again. Does
    /// nothing outside instances.
    ///
    /// Swapped nested instances return to their main component's choice,
    /// and instances return to their properties' defaults.
    pub fn reset_overrides(&mut self, id: NodeId) {
        let swapped: Vec<NodeId> = std::iter::once(id)
            .chain(self.descendants(id))
            .filter(|layer| self.node(*layer).is_some_and(|node| node.swapped.is_some()))
            .collect();
        for layer in swapped {
            self.unswap(layer);
        }
        let layers: Vec<NodeId> = std::iter::once(id).chain(self.descendants(id)).collect();
        for layer in &layers {
            let instance = self
                .node(*layer)
                .is_some_and(|node| node.kind == NodeKind::Instance);
            if instance
                && self
                    .node(*layer)
                    .is_some_and(|node| !node.property_values.is_empty())
            {
                self.update(*layer, |node| node.property_values.clear());
            }
        }
        for layer in layers {
            let overridden: Vec<String> = self
                .node(layer)
                .map(|node| node.overrides.iter().cloned().collect())
                .unwrap_or_default();
            for property in overridden {
                self.reset_override(layer, &property);
            }
        }
    }

    /// Clears one override (a property name such as `fills`) of the instance
    /// layer `id`, restoring the value of the layer it mirrors. Does nothing
    /// if the property is not overridden there.
    pub fn reset_override(&mut self, id: NodeId, property: &str) {
        let Some(node) = self.node(id) else { return };
        if !node.overrides.contains(property) {
            return;
        }
        let source = node.source.and_then(|source| self.node(source));
        let mut patch = source.map(|source| node.diff(source)).unwrap_or_default();
        patch.retain(|field| field == property && overridable(node, field));
        let mut overrides = node.overrides.clone();
        overrides.remove(property);
        patch.overrides = Some(overrides);
        self.with_origin(Origin::Derived, |edit| edit.patch(id, patch));
    }

    /// Turns an instance into an ordinary frame with the same content, no
    /// longer linked to its main component. Instances nested inside it stay
    /// instances of their own components, keeping their overrides. Does
    /// nothing unless `id` is an instance that is not inside another one.
    pub fn detach_instance(&mut self, id: NodeId) {
        let is_instance = self
            .node(id)
            .is_some_and(|node| node.kind == NodeKind::Instance);
        let nested = self.parent(id).and_then(|parent| self.instance_of(parent));
        if !is_instance || nested.is_some() {
            return;
        }
        let plan = unlink_plan(self, self, id, id, false);
        self.with_origin(Origin::Derived, |edit| {
            edit.update(id, |node| {
                node.kind = NodeKind::Frame;
                node.component = None;
                node.source = None;
                node.overrides.clear();
                node.property_values.clear();
                node.swapped = None;
            });
            apply_unlink(edit, plan);
        });
    }

    /// Makes an instance follow another component, as Figma's instance swap
    /// does. Overrides carry over to layers of the new component that have
    /// the same name and kind at the same place in the tree, and the
    /// instance keeps its position, visibility and constraints, and the
    /// values it sets for properties the new component also has (same name
    /// and type). A nested instance inside an instance can be swapped too;
    /// [`Edit::reset_overrides`] swaps it back. Does nothing unless
    /// `component` is a component that would not end up containing itself.
    pub fn swap_component(&mut self, instance: NodeId, component: NodeId) {
        let Some(root) = self.node(instance) else {
            return;
        };
        let Some(main) = self.node(component) else {
            return;
        };
        if !properties::swappable(self, root)
            || main.kind != NodeKind::Component
            || root.component == Some(component)
            || self
                .parent(instance)
                .is_some_and(|parent| self.would_nest_in_itself(component, parent))
        {
            return;
        }
        let saved = saved_overrides(self, instance);
        let previous = self.component_properties(instance);
        // A nested instance (in an instance or a main component) remembers
        // what it stands in for, so resetting it can swap it back.
        let nested = self.parent(instance).is_some_and(|parent| {
            self.instance_of(parent).is_some() || self.component_root(parent).is_some()
        });
        let swapped = root.swapped.or(root.source.filter(|_| nested));
        self.with_origin(Origin::Derived, |edit| {
            for child in edit.children(instance).to_vec() {
                edit.remove_unchecked(child);
            }
            let (Some(root), Some(main)) = (edit.node(instance), edit.node(component)) else {
                return;
            };
            let mut relinked = root.clone();
            relinked.component = Some(component);
            relinked.source = Some(component);
            let mut patch = relinked.diff(main);
            patch.retain(|field| follows_source(&relinked, field));
            patch.component = Some(Some(component));
            patch.source = Some(Some(component));
            patch.swapped = Some(swapped);
            // It no longer mirrors the layer it inherited values from.
            patch.property_values = Some(edit.inherited_values(instance));
            edit.patch(instance, patch);
            for child in edit.children(component).to_vec() {
                edit.insert_mirror(child, instance, usize::MAX);
            }
            restore_overrides(edit, instance, &saved);
            edit.keep_matching_values(instance, &previous);
        });
    }

    /// Switches an instance of a variant to the variant in the same
    /// component set whose properties match its current ones except
    /// `property`, which becomes `value`. Does nothing if no variant
    /// matches.
    pub fn set_variant(&mut self, instance: NodeId, property: &str, value: &str) {
        let Some(current) = self.node(instance).and_then(|node| node.component) else {
            return;
        };
        let Some(set) = self.parent(current) else {
            return;
        };
        if self
            .node(set)
            .is_none_or(|node| node.kind != NodeKind::ComponentSet)
        {
            return;
        }
        let mut wanted = self.variant_properties(current);
        wanted.insert(property.to_owned(), value.to_owned());
        let target = self
            .children(set)
            .iter()
            .copied()
            .find(|id| *id != current && self.variant_properties(*id) == wanted);
        if let Some(target) = target {
            self.swap_component(instance, target);
        }
    }

    /// Inserts a mirror of the layer `source` (and of everything below it)
    /// under `parent` at `index`, and returns it.
    fn insert_mirror(&mut self, source: NodeId, parent: NodeId, index: usize) -> Option<NodeId> {
        let node = mirror_of(self.node(source)?);
        let mirror = self.insert_unchecked(node, parent, index)?;
        for child in self.children(source).to_vec() {
            self.insert_mirror(child, mirror, usize::MAX);
        }
        Some(mirror)
    }
}

/// A new layer mirroring `source`: the same properties, no overrides.
fn mirror_of(source: &Node) -> Node {
    let mut node = source.clone();
    node.source = Some(source.id());
    node.overrides.clear();
    node.description.clear();
    node.component_properties.clear();
    node.swapped = None;
    node.library_key = None;
    node.library_version.clear();
    node
}

/// For each layer below an instance's root: the path of (name, kind) that
/// identifies it for a swap, its overrides and its values.
type SavedOverrides = Vec<(Vec<(String, NodeKind)>, Node)>;

fn saved_overrides(document: &Document, root: NodeId) -> SavedOverrides {
    let mut saved = Vec::new();
    let mut pending: Vec<(NodeId, Vec<(String, NodeKind)>)> = document
        .children(root)
        .iter()
        .map(|id| (*id, Vec::new()))
        .collect();
    while let Some((id, mut path)) = pending.pop() {
        let Some(node) = document.node(id) else {
            continue;
        };
        path.push((node.name.clone(), node.kind));
        if !node.overrides.is_empty() {
            saved.push((path.clone(), node.clone()));
        }
        for child in node.children() {
            pending.push((*child, path.clone()));
        }
    }
    saved
}

/// Reapplies saved overrides to the layers below `root` that match them by
/// path; each saved layer is used once.
fn restore_overrides(edit: &mut Edit<'_>, root: NodeId, saved: &SavedOverrides) {
    let mut used = vec![false; saved.len()];
    let mut pending: Vec<(NodeId, Vec<(String, NodeKind)>)> = edit
        .children(root)
        .iter()
        .map(|id| (*id, Vec::new()))
        .collect();
    while let Some((id, mut path)) = pending.pop() {
        let Some(node) = edit.node(id) else { continue };
        path.push((node.name.clone(), node.kind));
        for child in node.children() {
            pending.push((*child, path.clone()));
        }
        let Some(index) = (0..saved.len()).find(|index| !used[*index] && saved[*index].0 == path)
        else {
            continue;
        };
        used[index] = true;
        let old = &saved[index].1;
        let mut patch = node.diff(old);
        patch.retain(|field| old.overrides.contains(field) && overridable(node, field));
        patch.overrides = Some(old.overrides.clone());
        edit.patch(id, patch);
    }
}

/// How one layer is unlinked.
struct Unlinked {
    id: NodeId,
    /// Its new `source`.
    source: Option<NodeId>,
    /// Its new `overrides`.
    overrides: BTreeSet<String>,
    /// Its new `property_values`: a nested instance takes over the values
    /// it inherited from the layer it mirrored.
    property_values: BTreeMap<String, PropertyValue>,
}

type UnlinkPlan = Vec<Unlinked>;

/// Works out how to unlink the layers below `original` (and `original`
/// itself when `include_root`), read from `lookup`, whose copies are the
/// layers below `target` in `edit` in the same order. A layer inside a
/// nested instance moves its link one level down, to what its source
/// mirrors, and inherits the source's overrides; any other layer loses its
/// link.
fn unlink_plan(
    edit: &Edit<'_>,
    lookup: &Document,
    original: NodeId,
    target: NodeId,
    include_root: bool,
) -> UnlinkPlan {
    let mut plan = Vec::new();
    let mut pending = Vec::new();
    if include_root {
        pending.push((original, target, false));
    } else {
        let pairs = lookup.children(original).iter().zip(edit.children(target));
        pending.extend(pairs.map(|(original, target)| (*original, *target, false)));
    }
    while let Some((original, target, in_nested)) = pending.pop() {
        let Some(node) = lookup.node(original) else {
            continue;
        };
        let in_nested = in_nested || node.kind == NodeKind::Instance;
        let mut property_values = node.property_values.clone();
        let (source, overrides) = match node.source.and_then(|source| lookup.node(source)) {
            // A layer mirroring a main component's own layer (in a swapped
            // nested instance) keeps that link.
            Some(source) if in_nested => {
                let mut overrides = node.overrides.clone();
                overrides.extend(source.overrides.iter().cloned());
                if source.kind == NodeKind::Instance {
                    for (name, value) in &source.property_values {
                        property_values
                            .entry(name.clone())
                            .or_insert_with(|| value.clone());
                    }
                }
                (source.source.or(node.source), overrides)
            }
            _ => (None, BTreeSet::new()),
        };
        plan.push(Unlinked {
            id: target,
            source,
            overrides,
            property_values,
        });
        let pairs = lookup.children(original).iter().zip(edit.children(target));
        pending.extend(pairs.map(|(original, target)| (*original, *target, in_nested)));
    }
    plan
}

fn apply_unlink(edit: &mut Edit<'_>, plan: UnlinkPlan) {
    for unlinked in plan {
        edit.update(unlinked.id, |node| {
            node.source = unlinked.source;
            node.overrides = unlinked.overrides;
            node.property_values = unlinked.property_values;
            node.swapped = None;
        });
    }
}

/// Called after [`Edit::copy_from`] copied `original` from `source` as
/// `copy`. A copy of a whole instance stays linked to its component; a copy
/// of layers taken from inside an instance becomes ordinary layers (with
/// nested instances linked one level down, as when detaching).
pub(crate) fn unlink_copy(edit: &mut Edit<'_>, source: &Document, original: NodeId, copy: NodeId) {
    let Some(node) = source.node(original) else {
        return;
    };
    if node.source.is_none() || is_instance_root(node) {
        return;
    }
    let plan = unlink_plan(edit, source, original, copy, true);
    edit.with_origin(Origin::Derived, |edit| apply_unlink(edit, plan));
}
