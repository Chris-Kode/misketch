//! Constraints: how a layer follows its frame when the frame is resized,
//! for children of frames without auto layout (and absolute children of
//! auto layout). Two selects and the small diagram Figma shows.

use gpui::{Context, IntoElement, Window, div, prelude::*};
use misketch_core::{Constraint, LayoutMode, Node};
use misketch_editor::{ConstraintArgs, Properties};

use super::{Controls, row};
use crate::{
    components::{
        PanelSection,
        constraint_diagram::{ConstraintDiagram, Pin, PinAxis},
    },
    inspector::{
        Edits, Inspection, Section, Selection,
        bind::{Choice, Opt, Property},
    },
    theme::metrics,
};

const PINS: [(Constraint, Pin); 5] = [
    (Constraint::Min, Pin::Start),
    (Constraint::Max, Pin::End),
    (Constraint::Stretch, Pin::Both),
    (Constraint::Center, Pin::Center),
    (Constraint::Scale, Pin::Scale),
];

fn pin_of(constraint: Constraint) -> Pin {
    PINS.iter()
        .find(|(candidate, _)| *candidate == constraint)
        .map_or(Pin::Start, |(_, pin)| *pin)
}

fn constraint_of(pin: Pin) -> Constraint {
    PINS.iter()
        .find(|(_, candidate)| *candidate == pin)
        .map_or(Constraint::Min, |(constraint, _)| *constraint)
}

/// Whether `node` sits in a frame that resizes it by constraints.
fn is_constrained(selection: &Selection, node: &Node) -> bool {
    selection.parent_of(node).is_some_and(|parent| {
        parent.kind.is_container()
            && parent.kind != misketch_core::NodeKind::Page
            && (parent.layout.mode == LayoutMode::None || node.layout_item.absolute)
    })
}

fn axis(horizontal: bool) -> Property<Constraint> {
    Property::new(
        &["constraints"],
        move |node| {
            Some(if horizontal {
                node.constraints.horizontal
            } else {
                node.constraints.vertical
            })
        },
        move |_, constraint| {
            Some(Properties {
                constraints: Some(if horizontal {
                    ConstraintArgs {
                        horizontal: Some(*constraint),
                        vertical: None,
                    }
                } else {
                    ConstraintArgs {
                        horizontal: None,
                        vertical: Some(*constraint),
                    }
                }),
                ..Properties::default()
            })
        },
    )
}

/// The constraints of children of plain frames.
pub struct ConstraintsSection {
    edits: Edits,
    horizontal: Choice<Constraint>,
    vertical: Choice<Constraint>,
}

impl Section for ConstraintsSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut controls = Controls::new(edits, window, cx);
        let names = |horizontal: bool| {
            let (start, end, both, center) = if horizontal {
                ("Left", "Right", "Left and right", "Center")
            } else {
                ("Top", "Bottom", "Top and bottom", "Center")
            };
            vec![
                Opt::new(Constraint::Min, start),
                Opt::new(Constraint::Max, end),
                Opt::new(Constraint::Stretch, both),
                Opt::new(Constraint::Center, center),
                Opt::new(Constraint::Scale, "Scale"),
            ]
        };
        let horizontal = controls.select(names(true), axis(true));
        let vertical = controls.select(names(false), axis(false));
        Self {
            edits: edits.clone(),
            horizontal,
            vertical,
        }
    }

    fn show(&mut self, inspection: &Inspection, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let selection = &inspection.selection;
        let applies = selection.all(|node| is_constrained(selection, node));
        self.horizontal.show(inspection, cx);
        self.vertical.show(inspection, cx);
        cx.notify();
        applies
    }
}

impl Render for ConstraintsSection {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let edits = self.edits.clone();
        let diagram = ConstraintDiagram::new(
            "constraints-diagram",
            self.horizontal.value().copied().map(pin_of),
            self.vertical.value().copied().map(pin_of),
        )
        .on_pin(move |pin_axis, pin, _, cx| {
            let property = axis(pin_axis == PinAxis::Horizontal);
            edits.commit(property.set(constraint_of(pin)), cx);
        });
        PanelSection::new("Constraints").child(
            div().flex().gap(metrics::SPACE_2).child(diagram).child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(metrics::GROUP_GAP)
                    .child(row([self.horizontal.element("constraint-horizontal")]))
                    .child(row([self.vertical.element("constraint-vertical")])),
            ),
        )
    }
}
