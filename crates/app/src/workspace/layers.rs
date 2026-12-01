//! The Layers panel: the page's layer tree as a virtualized list of rows
//! with disclosure, visibility and lock controls, rename in place, keyboard
//! navigation, and other actors' presence bars.

use std::ops::Range;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, KeyBinding,
    SharedString, Subscription, UniformListScrollHandle, Window, actions, div, prelude::*,
};

use crate::{
    components::{IconButton, Row, TextInput, TextInputEvent, TreeExpansion, VirtualList},
    icons::Icon,
    seams::{Layer, LayerAction, LayerId},
};

actions!(
    layers,
    [
        SelectNextLayer,
        SelectPreviousLayer,
        Expand,
        Collapse,
        Rename
    ]
);

const KEY_CONTEXT: &str = "Layers";

/// Binds the layer list's keys. Call once at startup.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNextLayer, context),
        KeyBinding::new("up", SelectPreviousLayer, context),
        KeyBinding::new("right", Expand, context),
        KeyBinding::new("left", Collapse, context),
        KeyBinding::new("enter", Rename, context),
        KeyBinding::new("f2", Rename, context),
    ]);
}

/// One visible row, flattened from the tree when the layers or the
/// expansion change, so drawing a frame never walks the whole tree.
struct FlatLayer {
    id: LayerId,
    depth: usize,
    name: SharedString,
    icon: Icon,
    has_children: bool,
    expanded: bool,
    visible: bool,
    locked: bool,
    selected: bool,
    presence: Option<Hsla>,
}

struct Renaming {
    id: LayerId,
    input: Entity<TextInput>,
    _subscription: Subscription,
}

/// The layer list. Feed it with [`LayersPanel::set_layers`]; it emits a
/// [`LayerAction`] for everything the person does.
pub struct LayersPanel {
    focus_handle: FocusHandle,
    roots: Vec<Layer>,
    expansion: TreeExpansion<LayerId>,
    rows: Vec<FlatLayer>,
    scroll: UniformListScrollHandle,
    renaming: Option<Renaming>,
}

impl EventEmitter<LayerAction> for LayersPanel {}

impl Focusable for LayersPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl LayersPanel {
    /// An empty panel.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            roots: Vec::new(),
            expansion: TreeExpansion::default(),
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            renaming: None,
        }
    }

    /// Shows `roots`, keeping the expansion of layers that still exist.
    pub fn set_layers(&mut self, roots: Vec<Layer>, cx: &mut Context<Self>) {
        self.roots = roots;
        self.flatten();
        cx.notify();
    }

    /// Expands `id` so its children show.
    pub fn expand(&mut self, id: LayerId, cx: &mut Context<Self>) {
        self.expansion.expand(id);
        self.flatten();
        cx.notify();
    }

    fn flatten(&mut self) {
        self.rows = self
            .expansion
            .flatten(&self.roots)
            .into_iter()
            .map(|row| FlatLayer {
                id: row.node.id,
                depth: row.depth,
                name: row.node.name.clone(),
                icon: row.node.icon,
                has_children: row.has_children,
                expanded: row.expanded,
                visible: row.node.visible,
                locked: row.node.locked,
                selected: row.node.selected,
                presence: row.node.selected_by.as_ref().map(|actor| actor.fill()),
            })
            .collect();
    }

    fn toggle(&mut self, id: LayerId, cx: &mut Context<Self>) {
        self.expansion.toggle(&id);
        self.flatten();
        cx.notify();
    }

    fn act(&self, action: LayerAction, cx: &mut Context<Self>) {
        cx.emit(action);
    }

    fn selected_index(&self) -> Option<usize> {
        self.rows.iter().position(|row| row.selected)
    }

    fn select_offset(&mut self, offset: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let next = match self.selected_index() {
            Some(index) => {
                (index as isize + offset).clamp(0, self.rows.len() as isize - 1) as usize
            }
            None => 0,
        };
        VirtualList::reveal(&self.scroll, next);
        self.act(
            LayerAction::Select {
                id: self.rows[next].id,
                extend: false,
            },
            cx,
        );
    }

    fn select_next(&mut self, _: &SelectNextLayer, window: &mut Window, cx: &mut Context<Self>) {
        self.select_offset(1, window, cx);
    }

    fn select_previous(
        &mut self,
        _: &SelectPreviousLayer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_offset(-1, window, cx);
    }

    fn expand_selected(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.selected_index().map(|index| &self.rows[index])
            && row.has_children
            && !row.expanded
        {
            let id = row.id;
            self.toggle(id, cx);
        }
    }

    fn collapse_selected(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.selected_index().map(|index| &self.rows[index])
            && row.expanded
        {
            let id = row.id;
            self.toggle(id, cx);
        }
    }

    fn rename_selected(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.selected_index() {
            let id = self.rows[index].id;
            self.start_rename(id, window, cx);
        }
    }

    fn start_rename(&mut self, id: LayerId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.iter().find(|row| row.id == id) else {
            return;
        };
        let name = row.name.clone();
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_text(name, cx);
            input.select_all_text(cx);
            input
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, input, event, window, cx| match event {
                TextInputEvent::Submitted | TextInputEvent::Blurred => {
                    let name: SharedString = input.read(cx).text().trim().to_string().into();
                    this.finish_rename(window, cx);
                    if !name.is_empty() {
                        this.act(LayerAction::Rename { id, name }, cx);
                    }
                }
                TextInputEvent::Cancelled => this.finish_rename(window, cx),
                TextInputEvent::Changed => {}
            },
        );
        let focus = input.focus_handle(cx);
        window.focus(&focus, cx);
        self.renaming = Some(Renaming {
            id,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn finish_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.take().is_some() {
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let renaming = self
            .renaming
            .as_ref()
            .map(|renaming| (renaming.id, renaming.input.clone()));
        self.rows[range]
            .iter()
            .map(|row| {
                let id = row.id;
                let mut item = Row::new(("layer", id), row.name.clone())
                    .icon(row.icon)
                    .depth(row.depth)
                    .selected(row.selected)
                    .muted(!row.visible)
                    .presence(row.presence)
                    .renaming(
                        renaming
                            .as_ref()
                            .filter(|(renaming_id, _)| *renaming_id == id)
                            .map(|(_, input)| input.clone()),
                    )
                    .on_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            let modifiers = event.modifiers();
                            window.focus(&this.focus_handle, cx);
                            this.act(
                                LayerAction::Select {
                                    id,
                                    extend: modifiers.shift || modifiers.secondary(cx),
                                },
                                cx,
                            );
                        }),
                    )
                    .on_double_click(
                        cx.listener(move |this, _, window, cx| this.start_rename(id, window, cx)),
                    )
                    .on_disclosure(cx.listener(move |this, _, _, cx| this.toggle(id, cx)))
                    .hover_control(
                        IconButton::new(
                            ("visible", id),
                            if row.visible {
                                Icon::Visible
                            } else {
                                Icon::Hidden
                            },
                            if row.visible {
                                "Hide layer"
                            } else {
                                "Show layer"
                            },
                        )
                        .shortcut("cmd-shift-h")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.act(LayerAction::ToggleVisible(id), cx)
                            },
                        )),
                    )
                    .hover_control(
                        IconButton::new(
                            ("locked", id),
                            if row.locked { Icon::Lock } else { Icon::Unlock },
                            if row.locked {
                                "Unlock layer"
                            } else {
                                "Lock layer"
                            },
                        )
                        .shortcut("cmd-shift-l")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.act(LayerAction::ToggleLocked(id), cx)
                            },
                        )),
                    );
                item = if row.has_children {
                    item.disclosure(row.expanded)
                } else {
                    item.leaf()
                };
                item = item.pin_controls(row.locked || !row.visible);
                item.into_any_element()
            })
            .collect()
    }
}

impl Render for LayersPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("layers")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::expand_selected))
            .on_action(cx.listener(Self::collapse_selected))
            .on_action(cx.listener(Self::rename_selected))
            .size_full()
            .child(VirtualList::new(
                "layer-rows",
                self.rows.len(),
                &self.scroll,
                cx.processor(Self::render_rows),
            ))
    }
}
