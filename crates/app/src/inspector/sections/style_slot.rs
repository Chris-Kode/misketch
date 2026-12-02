//! The style control Fill, Stroke, Text and Effects share (Figma's style
//! button): a picker of the file's styles of the slot's kind, grouped by
//! the `/` in their names, with "Create style" from the selection's current
//! value; and, while the selection uses a style, the style shown as one row
//! with detach. The section owns it and forwards `show` and `render`;
//! `slot` finds it inside the section.

use gpui::{
    AnyElement, Context, Entity, Hsla, IntoElement, SharedString, Subscription, Window, div,
    prelude::*,
};
use misketch_core::{
    LibraryAsset, LinkedLibraryId, Node, PaintKind, StyleId, StyleSlot, StyleValue,
};
use misketch_editor::{
    Targets,
    commands::{StyleApply, StyleCreate, StyleDetach, StyleUpdate},
};

use super::side_popover;
use crate::{
    components::{
        Button, ButtonKind, Field, IconButton, Swatch,
        search_list::{SearchItem, SearchList, SearchListEvent},
    },
    icons::Icon,
    inspector::{Edits, Inspection, Selection, Shared, Write, color},
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

/// The color a paint style shows as.
pub(crate) fn style_swatch(value: &StyleValue) -> Option<Hsla> {
    let StyleValue::Paint { paints } = value else {
        return None;
    };
    paints.iter().rev().find_map(|paint| match &paint.kind {
        PaintKind::Solid { color } => Some(color::to_hsla(*color)),
        PaintKind::Gradient(gradient) => gradient
            .stops
            .first()
            .map(|stop| color::to_hsla(stop.color)),
        PaintKind::Image(_) => None,
    })
}

/// A style name split at its last `/`: the group and the name in it.
pub(crate) fn split_name(name: &str) -> (Option<SharedString>, SharedString) {
    match name.rsplit_once('/') {
        Some((group, leaf)) => (
            Some(group.trim().to_string().into()),
            leaf.trim().to_string().into(),
        ),
        None => (None, name.to_string().into()),
    }
}

struct Picker {
    list: Entity<SearchList>,
    name: Entity<Field>,
    _events: Subscription,
}

/// The style control of one slot.
pub struct StyleSlotControl<V: 'static> {
    slot: StyleSlot,
    edits: Edits,
    applied: Option<Shared<Option<StyleId>>>,
    selection: Option<Selection>,
    picker: Option<Picker>,
    owner: fn(&mut V) -> &mut StyleSlotControl<V>,
}

impl<V: 'static> StyleSlotControl<V> {
    /// A control for `slot`; `owner` finds it in the section.
    pub fn new(
        slot: StyleSlot,
        edits: &Edits,
        owner: fn(&mut V) -> &mut StyleSlotControl<V>,
    ) -> Self {
        Self {
            slot,
            edits: edits.clone(),
            applied: None,
            selection: None,
            picker: None,
            owner,
        }
    }

    /// Brings the control up to date.
    pub fn show(&mut self, inspection: &Inspection) {
        let slot = self.slot;
        self.applied = inspection.selection.common(|node| Some(slot.of(node)));
        self.selection = Some(inspection.selection.clone());
    }

    /// The style every selected layer uses in this slot, if they agree on
    /// one: then the section shows [`StyleSlotControl::render`] instead of
    /// its own controls.
    pub fn applied(&self) -> Option<StyleId> {
        match self.applied {
            Some(Shared::Same(style)) => style,
            _ => None,
        }
    }

    /// The button for the section's title row that opens the picker.
    pub fn button(&self, cx: &mut Context<V>) -> IconButton {
        let owner = self.owner;
        IconButton::new(("style-button", self.slot as usize), Icon::Style, "Styles")
            .active(self.picker.is_some())
            .on_click(
                cx.listener(move |section, _, window, cx| owner(section).toggle_picker(window, cx)),
            )
    }

    fn toggle_picker(&mut self, window: &mut Window, cx: &mut Context<V>) {
        if self.picker.take().is_some() {
            cx.notify();
            return;
        }
        let Some(selection) = &self.selection else {
            return;
        };
        let library = selection.document().library();
        let kind = self.slot.kind();
        let current = self.applied();
        let local = library
            .styles()
            .into_iter()
            .filter(|(_, style)| style.value.kind() == kind)
            .map(|(id, style)| {
                let (group, name) = split_name(&style.name);
                let item = SearchItem {
                    group,
                    swatch: style_swatch(&style.value),
                    checked: Some(id) == current,
                    ..SearchItem::new(name)
                };
                ((None, id), item)
            });
        // Linked libraries' styles follow, under the library's name.
        let linked = self.edits.libraries(cx).into_iter().flat_map(|linked| {
            let document = linked.snapshot.document();
            linked
                .snapshot
                .assets()
                .into_iter()
                .filter_map(|asset| match asset.asset {
                    LibraryAsset::Style(id) => Some(id),
                    _ => None,
                })
                .filter_map(|id| {
                    let style = document.library().style(id)?;
                    (style.value.kind() == kind).then(|| {
                        let item = SearchItem {
                            group: Some(linked.name.clone()),
                            swatch: style_swatch(&style.value),
                            ..SearchItem::new(style.name.clone())
                        };
                        ((Some(linked.id), id), item)
                    })
                })
                .collect::<Vec<_>>()
        });
        let styles: Vec<((Option<LinkedLibraryId>, StyleId), SearchItem)> =
            local.chain(linked).collect();
        let ids: Vec<(Option<LinkedLibraryId>, StyleId)> =
            styles.iter().map(|(id, _)| *id).collect();
        let items = styles.into_iter().map(|(_, item)| item).collect();
        let list = cx.new(|cx| SearchList::new("Search styles", items, window, cx));
        let name = cx.new(|cx| Field::text("", "", window, cx).placeholder("New style name", cx));
        let owner = self.owner;
        let slot = self.slot;
        let edits = self.edits.clone();
        let events = cx.subscribe(&list, move |section, _, event, cx| {
            let SearchListEvent::Chosen(index) = event;
            if let Some((library, style)) = ids.get(*index).copied() {
                // A library's style is copied into the file in the same
                // history entry, then applies as a local one.
                let write = Write::command(StyleApply {
                    layers: Targets::selection(),
                    style,
                    library,
                    slot: Some(slot),
                });
                edits.commit(write, cx);
            }
            owner(section).picker = None;
            cx.notify();
        });
        self.picker = Some(Picker {
            list,
            name,
            _events: events,
        });
        cx.notify();
    }

    /// Creates a style from the first selected layer's value in this slot,
    /// named as typed, and applies it to the whole selection.
    fn create(&mut self, cx: &mut Context<V>) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        let typed = picker.name.read(cx).typed(cx).trim().to_string();
        let name = if typed.is_empty() {
            format!("{} style", slot_name(self.slot))
        } else {
            typed
        };
        let slot = self.slot;
        let write = Write::steps(move |start, session, cx| {
            let Some(first) = start.nodes().first() else {
                return;
            };
            let created = session.run(
                StyleCreate {
                    name: name.clone(),
                    value: None,
                    from_layer: Some(first.id()),
                    slot: Some(slot),
                    description: None,
                },
                cx,
            );
            if let Ok(created) = created {
                let _ = session.run(
                    StyleApply {
                        layers: Targets::layers(start.ids()),
                        style: StyleId(created.id),
                        library: None,
                        slot: Some(slot),
                    },
                    cx,
                );
            }
        });
        self.edits.commit(write, cx);
        cx.notify();
    }

    /// The applied style as one row with detach (when there is one), and
    /// the picker when it is open; `None` when there is neither, so an
    /// empty section keeps its header's rhythm. Place it first in the
    /// section.
    pub fn render(&self, window: &mut Window, cx: &mut Context<V>) -> Option<AnyElement> {
        let colors = *Theme::of(cx).colors();
        let applied = self.applied().and_then(|id| {
            let selection = self.selection.as_ref()?;
            let style = selection.document().library().style(id)?;
            // The layer's own value can drift from its style (an override
            // in an instance, a change made while the style was detached
            // elsewhere): offer to make the style match it.
            let drifted = selection
                .nodes()
                .first()
                .is_some_and(|node| value_of(self.slot, node) != style.value);
            Some((id, style.name.clone(), style_swatch(&style.value), drifted))
        });
        let mixed = matches!(self.applied, Some(Shared::Mixed));
        let owner = self.owner;
        let row = match (applied, mixed) {
            (Some((id, name, swatch, drifted)), _) => {
                let edits = self.edits.clone();
                let update_edits = self.edits.clone();
                let slot = self.slot;
                Some(
                    div()
                        .flex()
                        .items_center()
                        .gap(metrics::SPACE_2)
                        .h(metrics::CONTROL_HEIGHT)
                        .child(match swatch {
                            Some(color) => Swatch::new(color).into_any_element(),
                            None => Icon::Style
                                .element()
                                .text_color(colors.text_2)
                                .into_any_element(),
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .type_style(TypeStyle::Ui)
                                .text_color(colors.text)
                                .child(name),
                        )
                        .when(drifted, |this| {
                            this.child(
                                IconButton::new(
                                    ("update-style", slot as usize),
                                    Icon::Check,
                                    "Update style from selection",
                                )
                                .on_click(move |_, _, cx| {
                                    update_edits.commit(update_from_selection(id, slot), cx)
                                }),
                            )
                        })
                        .child(
                            IconButton::new(
                                ("detach-style", slot as usize),
                                Icon::Unlink,
                                "Detach style",
                            )
                            .on_click(move |_, _, cx| {
                                let write = Write::command(StyleDetach {
                                    layers: Targets::selection(),
                                    slot,
                                });
                                edits.commit(write, cx);
                            }),
                        )
                        .into_any_element(),
                )
            }
            (None, true) => Some(
                div()
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text_2)
                    .child("Mixed styles")
                    .into_any_element(),
            ),
            (None, false) => None,
        };
        let popover = self.picker.as_ref().map(|picker| {
            let content = div()
                .w(metrics::INSPECTOR_POPOVER_WIDTH)
                .p(metrics::SPACE_2)
                .flex()
                .flex_col()
                .gap(metrics::SPACE_2)
                .child(picker.list.clone())
                .child(
                    div()
                        .flex()
                        .gap(metrics::SPACE_1)
                        .border_t(metrics::HAIRLINE)
                        .border_color(colors.rule)
                        .pt(metrics::SPACE_2)
                        .child(div().flex_1().min_w_0().child(picker.name.clone()))
                        .child(
                            Button::new(("create-style", self.slot as usize), "Create style")
                                .kind(ButtonKind::Default)
                                .on_click(
                                    cx.listener(move |section, _, _, cx| owner(section).create(cx)),
                                ),
                        ),
                );
            side_popover(
                ("style-picker", self.slot as usize),
                content,
                cx.listener(move |section, _, _, cx| {
                    owner(section).picker = None;
                    cx.notify();
                }),
                window,
                cx,
            )
        });
        if row.is_none() && popover.is_none() {
            return None;
        }
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .children(row)
                .children(popover)
                .into_any_element(),
        )
    }
}

fn slot_name(slot: StyleSlot) -> &'static str {
    match slot {
        StyleSlot::Fills => "Fill",
        StyleSlot::Strokes => "Stroke",
        StyleSlot::Text => "Text",
        StyleSlot::Effects => "Effect",
        StyleSlot::Grids => "Grid",
    }
}

/// The value a layer has in `slot`, as a style value.
fn value_of(slot: StyleSlot, node: &Node) -> StyleValue {
    match slot {
        StyleSlot::Fills => StyleValue::Paint {
            paints: node.fills.clone(),
        },
        StyleSlot::Strokes => StyleValue::Paint {
            paints: node.strokes.clone(),
        },
        StyleSlot::Text => StyleValue::Text {
            style: node.text.style.clone(),
        },
        StyleSlot::Effects => StyleValue::Effect {
            effects: node.effects.clone(),
        },
        StyleSlot::Grids => StyleValue::Grid {
            grids: node.layout_grids.clone(),
        },
    }
}

/// Gives the style `style` the first selected layer's value in `slot`
/// (`style.update`); every layer using the style follows.
fn update_from_selection(style: StyleId, slot: StyleSlot) -> Write {
    Write::steps(move |start, session, cx| {
        let Some(first) = start.nodes().first() else {
            return;
        };
        let _ = session.run(
            StyleUpdate {
                style,
                name: None,
                description: None,
                value: Some(value_of(slot, first)),
            },
            cx,
        );
    })
}
