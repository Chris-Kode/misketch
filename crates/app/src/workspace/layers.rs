//! The Layers panel: the current page's layer tree, top of the stack first,
//! as a virtualized list that stays smooth with tens of thousands of layers.
//!
//! It reads the document and the actors from the session and changes them
//! only by dispatching `RunCommand`s (select, rename, show/hide, lock, move
//! into), so every change goes through the same path as a shortcut and
//! reports errors the same way. Selection runs both ways: clicks select, and
//! a selection made on the canvas expands and scrolls the list to it. The
//! layer under the pointer is shared with the canvas through the session.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, Hsla, IntoElement, KeyBinding, MouseButton,
    MouseDownEvent, Pixels, SharedString, Subscription, UniformListScrollHandle, Window, actions,
    div, prelude::*,
};
use misketch_core::{Document, LayoutMode, NodeId, NodeKind, PaintKind};
use misketch_editor::commands::SelectionSet;
use serde_json::{Value, json};

use crate::{
    actor::Actor,
    commands,
    components::{IconButton, Menu, MenuSlot, Row, TextInput, TextInputEvent, VirtualList},
    icons::Icon,
    keymap::{NO_ARGUMENTS, RunCommand},
    session::{Session, SessionEvent},
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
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

/// The commands a layer's context menu offers, in order; `None` divides
/// groups.
const CONTEXT_MENU: &[Option<&str>] = &[
    Some("layer.duplicate"),
    Some("layer.delete"),
    None,
    Some("clipboard.copy"),
    Some("clipboard.paste"),
    Some("clipboard.copy_properties"),
    Some("clipboard.paste_properties"),
    None,
    Some("layer.group"),
    Some("layer.ungroup"),
    Some("layer.frame"),
    Some("auto_layout.add"),
    None,
    Some("layer.set_visible"),
    Some("layer.set_locked"),
    None,
    Some("layer.bring_to_front"),
    Some("layer.bring_forward"),
    Some("layer.send_backward"),
    Some("layer.send_to_back"),
];

/// One visible row, flattened from the document when it changes, so drawing
/// a frame never walks the tree.
struct FlatLayer {
    id: NodeId,
    depth: usize,
    name: SharedString,
    icon: Icon,
    has_children: bool,
    expanded: bool,
    container: bool,
    visible: bool,
    locked: bool,
    selected: bool,
    presence: Option<Hsla>,
}

struct Renaming {
    id: NodeId,
    input: Entity<TextInput>,
    _subscription: Subscription,
}

/// Where a drag would drop, relative to the row under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropZone {
    /// Above the row: higher in the same parent's stack.
    Above,
    /// Below the row: lower in the same parent's stack.
    Below,
    /// Into the row, a container, at the top of its stack.
    Into,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DropTarget {
    row: usize,
    zone: DropZone,
}

/// The layers being dragged, and what the drag preview says.
#[derive(Clone)]
struct DraggedLayers {
    ids: Vec<NodeId>,
    label: SharedString,
}

impl Render for DraggedLayers {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        div()
            .px(metrics::SPACE_2)
            .py(metrics::SPACE_1)
            .floating(theme)
            .type_style(TypeStyle::Ui)
            .text_color(theme.colors().text)
            .child(self.label.clone())
    }
}

/// The layer list of one project window.
pub struct LayersPanel {
    session: Entity<Session>,
    focus_handle: FocusHandle,
    page: Option<NodeId>,
    expanded: HashSet<NodeId>,
    rows: Vec<FlatLayer>,
    scroll: UniformListScrollHandle,
    renaming: Option<Renaming>,
    anchor: Option<NodeId>,
    drop_target: Option<DropTarget>,
    menu: MenuSlot,
    _session_events: Subscription,
}

impl Focusable for LayersPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl LayersPanel {
    /// The layer list of `session`'s project, on your current page.
    pub fn new(session: Entity<Session>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session_events =
            cx.subscribe(&session, |this, _, event: &SessionEvent, cx| match event {
                SessionEvent::Document => this.rebuild(cx),
                SessionEvent::Selection(_) | SessionEvent::Actor(_) => this.refresh_selection(cx),
                SessionEvent::Hovered => cx.notify(),
                _ => {}
            });
        let mut panel = Self {
            session,
            focus_handle: cx.focus_handle(),
            page: None,
            expanded: HashSet::new(),
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            renaming: None,
            anchor: None,
            drop_target: None,
            menu: MenuSlot::default(),
            _session_events: session_events,
        };
        panel.rebuild(cx);
        panel
    }

    /// Re-reads the tree (after the document changed). Expansion is kept.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let editor = session.editor();
        let document = editor.document();
        let you = editor.actor(editor.you());
        let page = you
            .map(|you| you.page)
            .filter(|page| document.contains(*page));
        let selection: HashSet<NodeId> = you
            .map(|you| you.selection.iter().copied().collect())
            .unwrap_or_default();
        let presence = presence_by_layer(session);
        let mut rows = Vec::new();
        if let Some(page) = page {
            flatten(document, page, 0, &self.expanded, &mut rows);
        }
        for row in &mut rows {
            row.selected = selection.contains(&row.id);
            row.presence = presence.get(&row.id).copied();
        }
        self.page = page;
        self.rows = rows;
        cx.notify();
    }

    /// Updates selection and presence marks without re-reading the tree,
    /// opening the ancestors of a selection made elsewhere and scrolling to
    /// it.
    fn refresh_selection(&mut self, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let editor = session.editor();
        let document = editor.document();
        let Some(you) = editor.actor(editor.you()) else {
            return;
        };
        if Some(you.page) != self.page {
            self.rebuild(cx);
            return;
        }
        let selection: HashSet<NodeId> = you.selection.iter().copied().collect();
        let hidden_ancestors: Vec<NodeId> = you
            .selection
            .iter()
            .flat_map(|id| document.ancestors(*id).skip(1))
            .filter(|ancestor| Some(*ancestor) != self.page && !self.expanded.contains(ancestor))
            .collect();
        let presence = presence_by_layer(session);
        let first_selected = you.selection.first().copied();
        if hidden_ancestors.is_empty() {
            for row in &mut self.rows {
                row.selected = selection.contains(&row.id);
                row.presence = presence.get(&row.id).copied();
            }
        } else {
            self.expanded.extend(hidden_ancestors);
            self.rebuild(cx);
        }
        if let Some(index) =
            first_selected.and_then(|id| self.rows.iter().position(|row| row.id == id))
        {
            VirtualList::reveal(&self.scroll, index);
        }
        cx.notify();
    }

    fn toggle(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        self.rebuild(cx);
    }

    /// Runs a command the way a shortcut would, so the window reports its
    /// errors.
    fn dispatch(&self, id: &str, arguments: Value, window: &mut Window, cx: &mut App) {
        let command = RunCommand {
            id: id.to_string().into(),
            arguments: arguments.to_string().into(),
        };
        window.dispatch_action(Box::new(command), cx);
    }

    fn select(
        &mut self,
        id: NodeId,
        modifiers: gpui::Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if modifiers.secondary(cx) {
            let selected = self.rows.iter().any(|row| row.id == id && row.selected);
            let toggle = if selected {
                "selection.remove"
            } else {
                "selection.add"
            };
            self.dispatch(toggle, json!({ "layers": [id] }), window, cx);
            self.anchor = Some(id);
            return;
        }
        if modifiers.shift
            && let Some(range) = self.range_from_anchor(id)
        {
            let ids: Vec<NodeId> = self.rows[range].iter().map(|row| row.id).collect();
            self.dispatch("selection.set", json!({ "layers": ids }), window, cx);
            return;
        }
        self.anchor = Some(id);
        self.dispatch("selection.set", json!({ "layers": [id] }), window, cx);
    }

    fn range_from_anchor(&self, id: NodeId) -> Option<Range<usize>> {
        let anchor = self
            .rows
            .iter()
            .position(|row| Some(row.id) == self.anchor)?;
        let target = self.rows.iter().position(|row| row.id == id)?;
        Some(anchor.min(target)..anchor.max(target) + 1)
    }

    fn select_offset(&mut self, offset: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let next = match self.rows.iter().position(|row| row.selected) {
            Some(index) => {
                (index as isize + offset).clamp(0, self.rows.len() as isize - 1) as usize
            }
            None => 0,
        };
        let id = self.rows[next].id;
        self.anchor = Some(id);
        self.dispatch("selection.set", json!({ "layers": [id] }), window, cx);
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
        if let Some(row) = self.rows.iter().find(|row| row.selected)
            && row.has_children
            && !row.expanded
        {
            let id = row.id;
            self.toggle(id, cx);
        }
    }

    fn collapse_selected(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.iter().find(|row| row.selected)
            && row.expanded
        {
            let id = row.id;
            self.toggle(id, cx);
        }
    }

    fn rename_selected(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        self.rename_selection(window, cx);
    }

    /// Starts renaming the first selected layer in place (⌘R, Enter).
    pub fn rename_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.rows.iter().find(|row| row.selected).map(|row| row.id) {
            self.start_rename(id, window, cx);
        }
    }

    fn start_rename(&mut self, id: NodeId, window: &mut Window, cx: &mut Context<Self>) {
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
                    let name = input.read(cx).text().trim().to_string();
                    let unchanged = this
                        .rows
                        .iter()
                        .any(|row| row.id == id && row.name.as_ref() == name);
                    this.finish_rename(window, cx);
                    if !name.is_empty() && !unchanged {
                        let arguments = json!({ "layers": [id], "name": name });
                        this.dispatch("layer.rename", arguments, window, cx);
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

    fn hover(&mut self, id: NodeId, hovered: bool, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| {
            if hovered {
                session.set_hovered_layer(Some(id), cx);
            } else if session.hovered_layer() == Some(id) {
                session.set_hovered_layer(None, cx);
            }
        });
    }

    fn open_context_menu(
        &mut self,
        id: NodeId,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Keep the click from moving focus back to the list: the menu takes it.
        window.prevent_default();
        if !self.rows.iter().any(|row| row.id == id && row.selected) {
            // The menu acts on the selection, so select the row first; the
            // menu's enabled states then reflect it.
            self.session
                .update(cx, |session, cx| {
                    session.run(SelectionSet { layers: vec![id] }, cx)
                })
                .ok();
        }
        let catalog = commands::catalog(self.session.read(cx).editor());
        let panel = cx.entity();
        let menu = Menu::build(window, cx, move |mut menu| {
            // Rename needs a name, so it is not a runnable catalog entry: it
            // starts renaming in place, as ⌘R does.
            let rename_panel = panel.clone();
            menu = menu
                .item("Rename", move |window, cx| {
                    rename_panel.update(cx, |panel, cx| panel.start_rename(id, window, cx))
                })
                .shortcut("cmd-r");
            for entry in CONTEXT_MENU {
                let Some(command_id) = entry else {
                    menu = menu.separator();
                    continue;
                };
                let Some(command) = catalog.iter().find(|command| {
                    command.id == *command_id && command.arguments.as_ref() == NO_ARGUMENTS
                }) else {
                    continue;
                };
                let action = command.action();
                menu = menu
                    .item(command.label.clone(), move |window, cx| {
                        window.dispatch_action(Box::new(action.clone()), cx);
                    })
                    .disabled(!command.enabled);
                if let Some(keys) = command.shortcut.clone() {
                    menu = menu.shortcut(keys);
                }
            }
            menu
        });
        self.menu.open(
            menu,
            Some(event.position),
            window,
            cx,
            |panel: &mut LayersPanel| &mut panel.menu,
        );
    }

    fn start_drag(&self, id: NodeId) -> DraggedLayers {
        let selected: Vec<NodeId> = self
            .rows
            .iter()
            .filter(|row| row.selected)
            .map(|row| row.id)
            .collect();
        let ids = if selected.contains(&id) {
            selected
        } else {
            vec![id]
        };
        let label = match ids.as_slice() {
            [only] => self
                .rows
                .iter()
                .find(|row| row.id == *only)
                .map(|row| row.name.clone())
                .unwrap_or_default(),
            many => format!("{} layers", many.len()).into(),
        };
        DraggedLayers { ids, label }
    }

    /// Works out the drop target under `position` (window coordinates) in
    /// the list whose top is `top`.
    fn track_drop(&mut self, position: gpui::Point<Pixels>, top: Pixels, cx: &mut Context<Self>) {
        let scrolled = self.scroll.0.borrow().base_handle.offset().y;
        let within = position.y - top - scrolled;
        let row = (within / metrics::ROW_HEIGHT).floor();
        let target = (row >= 0. && (row as usize) < self.rows.len()).then(|| {
            let row = row as usize;
            let fraction = (within - metrics::ROW_HEIGHT * row as f32) / metrics::ROW_HEIGHT;
            let zone = if self.rows[row].container && (0.25..0.75).contains(&fraction) {
                DropZone::Into
            } else if fraction < 0.5 {
                DropZone::Above
            } else {
                DropZone::Below
            };
            DropTarget { row, zone }
        });
        if target != self.drop_target {
            self.drop_target = target;
            cx.notify();
        }
    }

    fn drop_layers(
        &mut self,
        dragged: &DraggedLayers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.drop_target.take() else {
            return;
        };
        let row = &self.rows[target.row];
        let session = self.session.read(cx);
        let document = session.editor().document();
        let destination = match target.zone {
            DropZone::Into => Some((row.id, None)),
            DropZone::Above | DropZone::Below => document.parent(row.id).map(|parent| {
                let index = document.index_in_parent(row.id).unwrap_or(0);
                // Rows list the top of the stack first: above a row is one
                // higher in its parent.
                let index = if target.zone == DropZone::Above {
                    index + 1
                } else {
                    index
                };
                (parent, Some(index))
            }),
        };
        let Some((parent, index)) = destination else {
            return;
        };
        let into_itself = dragged
            .ids
            .iter()
            .any(|id| *id == parent || document.is_ancestor(*id, parent));
        if into_itself {
            cx.notify();
            return;
        }
        let mut arguments = json!({ "layers": dragged.ids, "parent": parent });
        if let Some(index) = index {
            arguments["index"] = json!(index);
        }
        self.dispatch("layer.move_into", arguments, window, cx);
        cx.notify();
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let colors = *Theme::of(cx).colors();
        let renaming = self
            .renaming
            .as_ref()
            .map(|renaming| (renaming.id, renaming.input.clone()));
        let hovered = self.session.read(cx).hovered_layer();
        let drop_target = self.drop_target.filter(|_| cx.has_active_drag());
        range
            .map(|index| {
                let row = &self.rows[index];
                let id = row.id;
                let mut item = Row::new(("layer", id.0), row.name.clone())
                    .icon(row.icon)
                    .depth(row.depth)
                    .selected(row.selected)
                    .highlighted(hovered == Some(id))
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
                            this.select(id, event.modifiers(), window, cx)
                        }),
                    )
                    .on_double_click(
                        cx.listener(move |this, _, window, cx| this.start_rename(id, window, cx)),
                    )
                    .on_hover(
                        cx.listener(move |this, hovered: &bool, _, cx| {
                            this.hover(id, *hovered, cx)
                        }),
                    )
                    .on_disclosure(cx.listener(move |this, _, _, cx| this.toggle(id, cx)))
                    .hover_control(
                        IconButton::new(
                            ("visible", id.0),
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
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                let arguments = json!({ "layers": [id] });
                                this.dispatch("layer.set_visible", arguments, window, cx)
                            },
                        )),
                    )
                    .hover_control(
                        IconButton::new(
                            ("locked", id.0),
                            if row.locked { Icon::Lock } else { Icon::Unlock },
                            if row.locked {
                                "Unlock layer"
                            } else {
                                "Lock layer"
                            },
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                let arguments = json!({ "layers": [id] });
                                this.dispatch("layer.set_locked", arguments, window, cx)
                            },
                        )),
                    )
                    .pin_controls(row.locked || !row.visible);
                item = if row.has_children {
                    item.disclosure(row.expanded)
                } else {
                    item.leaf()
                };
                let indicator = drop_target
                    .filter(|target| target.row == index)
                    .map(|target| drop_indicator(target.zone, row.depth, colors.accent));
                div()
                    .id(("layer-row", id.0))
                    .relative()
                    .on_drag(self.start_drag(id), |dragged, _, _, cx| {
                        cx.new(|_| dragged.clone())
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_context_menu(id, event, window, cx)
                        }),
                    )
                    .child(item)
                    .children(indicator)
                    .into_any_element()
            })
            .collect()
    }
}

/// The accent mark showing where a drop lands: a 2px line above or below
/// the row (indented to its depth), or an outline around a container.
fn drop_indicator(zone: DropZone, depth: usize, accent: Hsla) -> gpui::AnyElement {
    let inset = metrics::SPACE_2 + metrics::INDENT * depth as f32;
    let line = div()
        .absolute()
        .left(inset)
        .right_0()
        .h(metrics::PRESENCE_BAR)
        .bg(accent);
    match zone {
        DropZone::Above => line.top_0().into_any_element(),
        DropZone::Below => line.bottom_0().into_any_element(),
        DropZone::Into => div()
            .absolute()
            .inset_0()
            .border(metrics::HAIRLINE)
            .border_color(accent)
            .into_any_element(),
    }
}

/// Every layer another actor has selected, with that actor's color (the
/// first actor wins when several select the same layer).
fn presence_by_layer(session: &Session) -> HashMap<NodeId, Hsla> {
    let editor = session.editor();
    let you = editor.you();
    let mut presence = HashMap::new();
    for actor in editor.actors().filter(|actor| actor.id != you) {
        let fill = Actor::from_editor(actor).fill();
        for id in &actor.selection {
            presence.entry(*id).or_insert(fill);
        }
    }
    presence
}

/// Appends the rows under `parent`, top of the stack first.
fn flatten(
    document: &Document,
    parent: NodeId,
    depth: usize,
    expanded: &HashSet<NodeId>,
    rows: &mut Vec<FlatLayer>,
) {
    for id in document.children(parent).iter().rev() {
        let Some(node) = document.node(*id) else {
            continue;
        };
        let has_children = !document.children(*id).is_empty();
        let is_expanded = has_children && expanded.contains(id);
        rows.push(FlatLayer {
            id: *id,
            depth,
            name: if node.name.is_empty() {
                node.kind.label().into()
            } else {
                node.name.clone().into()
            },
            icon: icon_for(node),
            has_children,
            expanded: is_expanded,
            container: node.kind.is_container(),
            visible: node.visible,
            locked: node.locked,
            selected: false,
            presence: None,
        });
        if is_expanded {
            flatten(document, *id, depth + 1, expanded, rows);
        }
    }
}

/// The icon of a layer's kind (auto-layout frames and image-filled shapes
/// get their own).
fn icon_for(node: &misketch_core::Node) -> Icon {
    match node.kind {
        NodeKind::Frame => match node.layout.mode {
            LayoutMode::Horizontal => Icon::AutoLayoutHorizontal,
            LayoutMode::Vertical => Icon::AutoLayoutVertical,
            LayoutMode::None => Icon::Frame,
        },
        NodeKind::Rectangle
            if node
                .fills
                .iter()
                .any(|fill| matches!(fill.kind, PaintKind::Image(_))) =>
        {
            Icon::Image
        }
        NodeKind::Rectangle => Icon::Rectangle,
        NodeKind::Group => Icon::Group,
        NodeKind::Section => Icon::Section,
        NodeKind::Ellipse => Icon::Ellipse,
        NodeKind::Line => Icon::Line,
        NodeKind::Polygon => Icon::Polygon,
        NodeKind::Star => Icon::Star,
        NodeKind::Vector => Icon::Vector,
        NodeKind::Text => Icon::Text,
        NodeKind::Boolean => Icon::Boolean,
        NodeKind::Component | NodeKind::ComponentSet => Icon::Component,
        NodeKind::Instance => Icon::Instance,
        NodeKind::Slice => Icon::Frame,
        NodeKind::Page | NodeKind::Document => Icon::Page,
    }
}

impl Render for LayersPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::of(cx).colors();
        let empty = self.rows.is_empty();
        div()
            .id("layers")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::expand_selected))
            .on_action(cx.listener(Self::collapse_selected))
            .on_action(cx.listener(Self::rename_selected))
            .on_drag_move(
                cx.listener(|this, event: &gpui::DragMoveEvent<DraggedLayers>, _, cx| {
                    if event.bounds.contains(&event.event.position) {
                        this.track_drop(event.event.position, event.bounds.top(), cx);
                    }
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedLayers, window, cx| {
                this.drop_layers(dragged, window, cx)
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    this.session
                        .update(cx, |session, cx| session.set_hovered_layer(None, cx));
                }
            }))
            .size_full()
            .map(|this| {
                if empty {
                    this.child(
                        div()
                            .px(metrics::PANEL_PADDING)
                            .py(metrics::SPACE_1)
                            .type_style(TypeStyle::Ui)
                            .text_color(colors.text_2)
                            .child("No layers on this page"),
                    )
                } else {
                    this.child(VirtualList::new(
                        "layer-rows",
                        self.rows.len(),
                        &self.scroll,
                        cx.processor(Self::render_rows),
                    ))
                }
            })
            .children(
                self.menu
                    .render(cx, |panel: &mut LayersPanel| &mut panel.menu),
            )
    }
}
