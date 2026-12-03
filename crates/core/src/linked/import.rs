//! Copying library assets into a document, and bringing copies up to date.

use std::collections::{BTreeMap, HashMap};

use kurbo::Affine;

use super::snapshot::{LibrarySnapshot, publish_root};
use super::{ImportedAsset, ImportedCollection, LibraryAsset, LibraryKey, LinkedLibraryId};
use crate::library::{
    CollectionId, Mode, ModeId, StyleId, Variable, VariableCollection, VariableId, VariableValue,
};
use crate::{ComponentPropertyKind, Edit, Node, NodeId, NodeKind, Op, PropertyValue};

/// One import or update pass: copies assets of one library into the edit's
/// document, reusing copies already there, and maps library ids to local
/// ones.
pub(super) struct Importer<'e, 'a, 's> {
    edit: &'e mut Edit<'a>,
    library: LinkedLibraryId,
    snapshot: &'s LibrarySnapshot,
    /// Local copies of library nodes, by library node id.
    nodes: HashMap<NodeId, NodeId>,
}

impl<'e, 'a, 's> Importer<'e, 'a, 's> {
    pub(super) fn new(
        edit: &'e mut Edit<'a>,
        library: LinkedLibraryId,
        snapshot: &'s LibrarySnapshot,
    ) -> Self {
        let mut nodes = HashMap::new();
        if let Some(page) = edit.library_page() {
            for id in edit.descendants(page) {
                if let Some(key) = edit.node(id).and_then(|node| node.library_key)
                    && key.library == library
                {
                    nodes.insert(NodeId(key.key), id);
                }
            }
        }
        Self {
            edit,
            library,
            snapshot,
            nodes,
        }
    }

    /// The local copy of a library component (a variant's set is copied
    /// whole), copying it if needed. Returns the local copy of `component`.
    pub(super) fn component(&mut self, component: NodeId) -> Option<NodeId> {
        if let Some(local) = self.nodes.get(&component) {
            return Some(*local);
        }
        let LibraryAsset::Component(root) = self.snapshot.asset_of_component(component)? else {
            return None;
        };
        self.copy_root(root)?;
        self.nodes.get(&component).copied()
    }

    /// Brings the copy of the component asset `root` up to date, copying it
    /// first if there is none.
    pub(super) fn copy_root(&mut self, root: NodeId) -> Option<NodeId> {
        let library_document = self.snapshot.document();
        let source = library_document.node(root)?;
        let local = match self.nodes.get(&root) {
            Some(local) => *local,
            None => {
                let page = self.edit.make_library_page();
                let mut node = self.translate(source);
                // Stacked down the hidden page, out of each other's way.
                let bottom = self
                    .edit
                    .children(page)
                    .iter()
                    .filter_map(|id| self.edit.node(*id))
                    .map(|node| node.position().y + node.size.height)
                    .fold(0.0, f64::max);
                node.transform = Affine::translate((0.0, bottom + 40.0));
                let local = self.edit.insert_unchecked(node, page, usize::MAX)?;
                self.nodes.insert(root, local);
                local
            }
        };
        self.sync(root, local);
        self.fix_references(root);
        let version = self
            .snapshot
            .version(LibraryAsset::Component(root))?
            .to_owned();
        self.edit
            .update(local, |node| node.library_version = version);
        Some(local)
    }

    /// Makes the local node `local` (and everything below it) match the
    /// library node `source`, keeping local ids so instances stay linked.
    /// References to other nodes are set by [`Self::fix_references`].
    fn sync(&mut self, source: NodeId, local: NodeId) {
        let library_document = self.snapshot.document();
        let Some(source_node) = library_document.node(source) else {
            return;
        };
        let translated = self.translate(source_node);
        if let Some(current) = self.edit.node(local) {
            let mut patch = current.diff(&translated);
            let is_root = current.parent().is_some_and(|parent| {
                self.edit
                    .node(parent)
                    .is_some_and(|parent| parent.library_page)
            });
            patch.retain(|field| {
                !REFERENCE_FIELDS.contains(&field) && !(is_root && field == "transform")
            });
            if !patch.is_empty() {
                self.edit.patch(local, patch);
            }
        }
        let wanted: Vec<NodeId> = library_document.children(source).to_vec();
        for (index, child) in wanted.iter().enumerate() {
            let existing = self
                .nodes
                .get(child)
                .copied()
                .filter(|id| self.edit.contains(*id));
            let copy = match existing {
                Some(copy) => {
                    if self.edit.parent(copy) != Some(local)
                        || self.edit.index_in_parent(copy) != Some(index)
                    {
                        self.edit.move_unchecked(copy, local, index);
                    }
                    copy
                }
                None => {
                    let Some(child_node) = library_document.node(*child) else {
                        continue;
                    };
                    let node = self.translate(child_node);
                    let Some(copy) = self.edit.insert_unchecked(node, local, index) else {
                        continue;
                    };
                    self.nodes.insert(*child, copy);
                    copy
                }
            };
            self.sync(*child, copy);
        }
        for stale in self.edit.children(local).to_vec() {
            let key = self.edit.node(stale).and_then(|node| node.library_key);
            if !key.is_some_and(|key| wanted.contains(&NodeId(key.key))) {
                self.edit.remove_unchecked(stale);
            }
        }
    }

    /// Points the copies of `root`'s nodes at the local copies of what the
    /// library nodes point at (nested instances' components and the layers
    /// they mirror, instance swap values), copying those components first.
    fn fix_references(&mut self, root: NodeId) {
        let library_document = self.snapshot.document();
        let ids: Vec<NodeId> = std::iter::once(root)
            .chain(library_document.descendants(root))
            .collect();
        for id in ids {
            let Some(source) = library_document.node(id).cloned() else {
                continue;
            };
            let Some(local) = self.nodes.get(&id).copied() else {
                continue;
            };
            let component = source.component.and_then(|c| self.component(c));
            let source_ref = source.source.and_then(|s| self.mirrored(s));
            let swapped = source.swapped.and_then(|s| self.mirrored(s));
            let property_values: BTreeMap<String, PropertyValue> = source
                .property_values
                .iter()
                .map(|(name, value)| {
                    let value = match value {
                        PropertyValue::InstanceSwap(Some(c)) => {
                            PropertyValue::InstanceSwap(self.component(*c))
                        }
                        other => other.clone(),
                    };
                    (name.clone(), value)
                })
                .collect();
            let mut properties = source.component_properties.clone();
            for property in &mut properties {
                if let ComponentPropertyKind::InstanceSwap { default, preferred } =
                    &mut property.kind
                {
                    *default = default.and_then(|c| self.component(c));
                    *preferred = preferred
                        .iter()
                        .filter_map(|c| self.component(*c))
                        .collect();
                }
            }
            let Some(current) = self.edit.node(local) else {
                continue;
            };
            let changed = current.component != component
                || current.source != source_ref
                || current.swapped != swapped
                || current.property_values != property_values
                || current.component_properties != properties;
            if changed {
                self.edit.update(local, |node| {
                    node.component = component;
                    node.source = source_ref;
                    node.swapped = swapped;
                    node.property_values = property_values;
                    node.component_properties = properties;
                });
            }
        }
    }

    /// The local copy of the library node `id` mirrored by a nested
    /// instance: a component (copied if needed) or a layer of one.
    fn mirrored(&mut self, id: NodeId) -> Option<NodeId> {
        if let Some(local) = self.nodes.get(&id) {
            return Some(*local);
        }
        let library_document = self.snapshot.document();
        // Copy the component asset holding the layer, then look again.
        let owner = std::iter::once(id)
            .chain(library_document.ancestors(id))
            .find(|candidate| {
                library_document
                    .node(*candidate)
                    .is_some_and(|node| node.kind == NodeKind::Component)
            })?;
        let LibraryAsset::Component(root) = publish_root(library_document, owner)? else {
            return None;
        };
        self.copy_root(root)?;
        self.nodes.get(&id).copied()
    }

    /// A copy of the library node `source` for this document: keyed to its
    /// library node, with styles and variables mapped to local copies.
    /// References to nodes are left out (see [`Self::fix_references`]).
    fn translate(&mut self, source: &Node) -> Node {
        let mut node = source.clone();
        node.library_key = Some(self.key(source.id().0));
        node.library_version.clear();
        node.library_page = false;
        node.linked_libraries.clear();
        node.library_imports = super::LibraryImports::default();
        node.component = None;
        node.source = None;
        node.swapped = None;
        node.property_values.clear();
        node.component_properties.clear();
        // Prototype links point at screens of the library file.
        node.interactions.clear();
        node.fill_style = node.fill_style.and_then(|id| self.existing_style(id));
        node.stroke_style = node.stroke_style.and_then(|id| self.existing_style(id));
        node.text_style = node.text_style.and_then(|id| self.existing_style(id));
        node.effect_style = node.effect_style.and_then(|id| self.existing_style(id));
        node.grid_style = node.grid_style.and_then(|id| self.existing_style(id));
        node.bindings = source
            .bindings
            .iter()
            .filter_map(|(property, id)| Some((*property, self.existing_variable(*id)?)))
            .collect();
        node.variable_modes = source
            .variable_modes
            .iter()
            .filter_map(|(collection, mode)| {
                let (local, modes) = self.collection(*collection)?;
                Some((local, *modes.get(mode)?))
            })
            .collect();
        node
    }

    /// The local copy of a library style, copied if there is none (an
    /// existing copy is used as it is).
    pub(super) fn existing_style(&mut self, id: StyleId) -> Option<StyleId> {
        let key = self.key(id.0);
        let existing = self
            .edit
            .imports()
            .styles
            .into_iter()
            .find(|(local, imported)| {
                imported.key == key && self.edit.library().style(*local).is_some()
            });
        match existing {
            Some((local, _)) => Some(local),
            None => self.style(id),
        }
    }

    /// The local copy of a library variable, copied if there is none (an
    /// existing copy is used as it is).
    pub(super) fn existing_variable(&mut self, id: VariableId) -> Option<VariableId> {
        let key = self.key(id.0);
        let existing = self
            .edit
            .imports()
            .variables
            .into_iter()
            .find(|(local, imported)| {
                imported.key == key && self.edit.library().variable(*local).is_some()
            });
        match existing {
            Some((local, _)) => Some(local),
            None => self.variable(id),
        }
    }

    fn key(&self, key: u64) -> LibraryKey {
        LibraryKey {
            library: self.library,
            key,
        }
    }

    /// The local copy of a library style, copied or brought up to date.
    pub(super) fn style(&mut self, id: StyleId) -> Option<StyleId> {
        let style = self.snapshot.document().library().style(id)?.clone();
        let version = self.snapshot.version(LibraryAsset::Style(id))?.to_owned();
        let key = self.key(id.0);
        let existing = self
            .edit
            .imports()
            .styles
            .into_iter()
            .find(|(_, imported)| imported.key == key);
        let local = match existing {
            Some((local, imported)) => {
                if imported.version != version || self.edit.library().style(local).is_none() {
                    self.edit.record(Op::Style {
                        id: local,
                        style: Some(Box::new(style)),
                    });
                }
                local
            }
            None => {
                let local = StyleId(self.edit.fresh_id());
                self.edit.record(Op::Style {
                    id: local,
                    style: Some(Box::new(style)),
                });
                local
            }
        };
        self.edit.update_imports(|imports| {
            imports.styles.insert(local, ImportedAsset { key, version });
        });
        Some(local)
    }

    /// The local copy of a library variable (with its collection), copied
    /// or brought up to date.
    pub(super) fn variable(&mut self, id: VariableId) -> Option<VariableId> {
        let variable = self.snapshot.document().library().variable(id)?.clone();
        let version = self
            .snapshot
            .version(LibraryAsset::Variable(id))?
            .to_owned();
        let key = self.key(id.0);
        let (collection, modes) = self.collection(variable.collection)?;
        let existing = self
            .edit
            .imports()
            .variables
            .into_iter()
            .find(|(_, imported)| imported.key == key)
            .map(|(local, imported)| (local, imported.version));
        let local = match &existing {
            Some((local, _)) => *local,
            None => VariableId(self.edit.fresh_id()),
        };
        // Registered before translating values, so aliases that lead back
        // here find it.
        self.edit.update_imports(|imports| {
            imports.variables.insert(
                local,
                ImportedAsset {
                    key,
                    version: version.clone(),
                },
            );
        });
        let up_to_date = existing
            .as_ref()
            .is_some_and(|(_, current)| *current == version)
            && self.edit.library().variable(local).is_some();
        if !up_to_date {
            let values = variable
                .values
                .iter()
                .filter_map(|(mode, value)| {
                    let value = match value {
                        VariableValue::Alias(target) => {
                            VariableValue::Alias(self.existing_variable(*target)?)
                        }
                        concrete => concrete.clone(),
                    };
                    Some((*modes.get(mode)?, value))
                })
                .collect();
            self.edit.record(Op::Variable {
                id: local,
                variable: Some(Box::new(Variable {
                    collection,
                    values,
                    ..variable
                })),
            });
        }
        Some(local)
    }

    /// The local copy of a library collection and how its modes map, copied
    /// or brought up to date (modes added and renamed) if needed.
    fn collection(&mut self, id: CollectionId) -> Option<(CollectionId, BTreeMap<ModeId, ModeId>)> {
        let source = self.snapshot.document().library().collection(id)?.clone();
        let key = self.key(id.0);
        let existing = self
            .edit
            .imports()
            .collections
            .into_iter()
            .find(|(_, imported)| imported.key == key)
            .map(|(local, imported)| (local, imported.modes));
        let (local, mut modes) =
            existing.unwrap_or_else(|| (CollectionId(self.edit.fresh_id()), BTreeMap::new()));
        for mode in &source.modes {
            if let std::collections::btree_map::Entry::Vacant(entry) = modes.entry(mode.id) {
                entry.insert(ModeId(self.edit.fresh_id()));
            }
        }
        let current = self.edit.library().collection(local).cloned();
        let variable_order = current
            .as_ref()
            .map(|collection| collection.variable_order.clone())
            .unwrap_or_default();
        let wanted = VariableCollection {
            name: source.name.clone(),
            modes: source
                .modes
                .iter()
                .map(|mode| Mode {
                    id: modes[&mode.id],
                    name: mode.name.clone(),
                })
                .collect(),
            variable_order,
        };
        if current.as_ref() != Some(&wanted) {
            self.edit.record(Op::Collection {
                id: local,
                collection: Some(Box::new(wanted)),
            });
        }
        let mode_map = modes.clone();
        self.edit.update_imports(|imports| {
            imports.collections.insert(
                local,
                ImportedCollection {
                    key,
                    modes: mode_map,
                },
            );
        });
        Some((local, modes))
    }
}

/// Fields that point at other nodes, set by [`Importer::fix_references`]
/// rather than copied.
const REFERENCE_FIELDS: [&str; 5] = [
    "component",
    "source",
    "swapped",
    "property_values",
    "component_properties",
];
