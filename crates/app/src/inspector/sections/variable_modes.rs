//! Variable modes: on frames, a select per variable collection that has
//! more than one mode, choosing the mode the frame and its contents use
//! ("Auto" inherits it from the parent). Runs `variable.set_mode`.

use gpui::{Context, Entity, IntoElement, SharedString, Subscription, Window, div, prelude::*};
use misketch_core::{CollectionId, ModeId, NodeKind};
use misketch_editor::{Targets, commands::VariableSetMode};

use crate::{
    components::{PanelSection, Select, select::SelectEvent},
    inspector::{Edits, Inspection, Section, Shared, Write},
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

const CONTAINERS: [NodeKind; 4] = [
    NodeKind::Frame,
    NodeKind::Component,
    NodeKind::ComponentSet,
    NodeKind::Instance,
];

/// A collection with several modes: its id, name and (mode, name) pairs.
type Collection = (CollectionId, String, Vec<(ModeId, String)>);

struct ModeSelect {
    collection: CollectionId,
    name: SharedString,
    modes: Vec<ModeId>,
    select: Entity<Select>,
    _events: Subscription,
}

/// The variable modes of frames.
pub struct VariableModesSection {
    edits: Edits,
    selects: Vec<ModeSelect>,
}

impl Section for VariableModesSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            selects: Vec::new(),
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = &inspection.selection;
        if !selection.all_kinds(&CONTAINERS) {
            return false;
        }
        let library = selection.document().library();
        let collections: Vec<Collection> = library
            .collections()
            .into_iter()
            .filter(|(_, collection)| collection.modes.len() > 1)
            .map(|(id, collection)| {
                let modes = collection
                    .modes
                    .iter()
                    .map(|mode| (mode.id, mode.name.clone()))
                    .collect();
                (id, collection.name.clone(), modes)
            })
            .collect();
        let unchanged = collections.len() == self.selects.len()
            && collections
                .iter()
                .zip(&self.selects)
                .all(|((id, name, modes), select)| {
                    *id == select.collection
                        && *name == select.name.as_ref()
                        && modes
                            .iter()
                            .map(|(mode, _)| *mode)
                            .eq(select.modes.iter().copied())
                });
        if !unchanged {
            self.selects = collections
                .into_iter()
                .map(|(id, name, modes)| self.mode_select(id, name, modes, window, cx))
                .collect();
        }
        for select in &self.selects {
            let chosen =
                selection.common(|node| Some(node.variable_modes.get(&select.collection).copied()));
            // Option 0 is "Auto"; modes follow in order.
            let index = match chosen {
                Some(Shared::Same(None)) => Some(0),
                Some(Shared::Same(Some(mode))) => select
                    .modes
                    .iter()
                    .position(|candidate| *candidate == mode)
                    .map(|index| index + 1),
                _ => None,
            };
            select
                .select
                .update(cx, |select, cx| select.set_selected(index, cx));
        }
        cx.notify();
        !self.selects.is_empty()
    }
}

impl VariableModesSection {
    fn mode_select(
        &self,
        collection: CollectionId,
        name: String,
        modes: Vec<(ModeId, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ModeSelect {
        let options: Vec<SharedString> = std::iter::once(SharedString::from("Auto"))
            .chain(
                modes
                    .iter()
                    .map(|(_, name)| SharedString::from(name.clone())),
            )
            .collect();
        let select = cx.new(|cx| Select::new(options, None, cx));
        let ids: Vec<ModeId> = modes.iter().map(|(id, _)| *id).collect();
        let edits = self.edits.clone();
        let choices = ids.clone();
        let events = cx.subscribe_in(&select, window, move |_, _, event, _, cx| {
            let SelectEvent::Changed(index) = event;
            let mode = index
                .checked_sub(1)
                .and_then(|index| choices.get(index).copied());
            let write = Write::command(VariableSetMode {
                layers: Targets::selection(),
                collection,
                mode,
            });
            edits.commit(write, cx);
        });
        ModeSelect {
            collection,
            name: name.into(),
            modes: ids,
            select,
            _events: events,
        }
    }
}

impl Render for VariableModesSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let rows = self.selects.iter().map(|select| {
            div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_2)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .type_style(TypeStyle::Ui)
                        .text_color(colors.text_2)
                        .child(select.name.clone()),
                )
                .child(div().flex_1().min_w_0().child(select.select.clone()))
        });
        PanelSection::new("Variable modes").children(rows)
    }
}
