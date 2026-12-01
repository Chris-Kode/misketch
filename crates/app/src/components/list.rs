//! Virtualized lists and trees of 28px rows that stay smooth with tens of
//! thousands of rows: only the visible rows are built each frame.

use std::{collections::HashSet, hash::Hash, ops::Range};

use gpui::{
    AnyElement, App, ElementId, IntoElement, ScrollStrategy, UniformListScrollHandle, Window, div,
    prelude::*, uniform_list,
};

use super::scroll::Scrollbar;

type RenderRows = Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>;

/// A scrolling list of `count` uniform rows with a scrollbar. `render_rows`
/// builds the rows of a visible range; keep each row exactly one
/// [`crate::theme::metrics::ROW_HEIGHT`] tall.
#[derive(IntoElement)]
pub struct VirtualList {
    id: ElementId,
    count: usize,
    handle: UniformListScrollHandle,
    render_rows: RenderRows,
}

impl VirtualList {
    /// A list of `count` rows scrolled by `handle`.
    pub fn new<R: IntoElement>(
        id: impl Into<ElementId>,
        count: usize,
        handle: &UniformListScrollHandle,
        render_rows: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<R> + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            count,
            handle: handle.clone(),
            render_rows: Box::new(move |range, window, cx| {
                render_rows(range, window, cx)
                    .into_iter()
                    .map(IntoElement::into_any_element)
                    .collect()
            }),
        }
    }

    /// Scrolls `handle`'s list so row `index` is visible (no-op if it is).
    pub fn reveal(handle: &UniformListScrollHandle, index: usize) {
        handle.scroll_to_item(index, ScrollStrategy::Nearest);
    }
}

impl RenderOnce for VirtualList {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let base = self.handle.0.borrow().base_handle.clone();
        let render_rows = self.render_rows;
        div()
            .relative()
            .size_full()
            .min_h_0()
            .child(
                uniform_list(self.id.clone(), self.count, move |range, window, cx| {
                    render_rows(range, window, cx)
                })
                .track_scroll(&self.handle)
                .size_full(),
            )
            .child(Scrollbar::new(self.id, base))
    }
}

/// A node of a tree shown in a [`VirtualList`].
pub trait TreeNode {
    /// What identifies a node across updates.
    type Key: Clone + Eq + Hash;

    /// This node's key.
    fn key(&self) -> Self::Key;

    /// This node's children, in display order.
    fn children(&self) -> &[Self]
    where
        Self: Sized;
}

/// One visible row of a flattened tree.
pub struct TreeRow<'a, N> {
    /// The node.
    pub node: &'a N,
    /// Nesting depth, 0 for roots.
    pub depth: usize,
    /// Whether the node has children.
    pub has_children: bool,
    /// Whether the node's children are shown.
    pub expanded: bool,
}

/// Which nodes of a tree are expanded. Owned by the view showing the tree.
pub struct TreeExpansion<K> {
    expanded: HashSet<K>,
}

impl<K: Clone + Eq + Hash> Default for TreeExpansion<K> {
    fn default() -> Self {
        Self {
            expanded: HashSet::new(),
        }
    }
}

impl<K: Clone + Eq + Hash> TreeExpansion<K> {
    /// Whether `key` is expanded.
    pub fn is_expanded(&self, key: &K) -> bool {
        self.expanded.contains(key)
    }

    /// Expands a collapsed node or collapses an expanded one.
    pub fn toggle(&mut self, key: &K) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.clone());
        }
    }

    /// Expands `key` (no-op if it already is).
    pub fn expand(&mut self, key: K) {
        self.expanded.insert(key);
    }

    /// The rows visible with the current expansion, depth first.
    pub fn flatten<'a, N: TreeNode<Key = K>>(&self, roots: &'a [N]) -> Vec<TreeRow<'a, N>> {
        let mut rows = Vec::new();
        let mut stack: Vec<(&'a N, usize)> = roots.iter().rev().map(|node| (node, 0)).collect();
        while let Some((node, depth)) = stack.pop() {
            let has_children = !node.children().is_empty();
            let expanded = has_children && self.is_expanded(&node.key());
            rows.push(TreeRow {
                node,
                depth,
                has_children,
                expanded,
            });
            if expanded {
                stack.extend(node.children().iter().rev().map(|child| (child, depth + 1)));
            }
        }
        rows
    }
}
