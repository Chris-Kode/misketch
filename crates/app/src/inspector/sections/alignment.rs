//! Alignment: six aligns, two distributes and tidy up, each one command.
//! A single layer aligns to its parent; distributing needs three layers and
//! tidying up two, so those buttons stay disabled until then.

use gpui::{Context, IntoElement, Window, div, prelude::*};
use misketch_editor::commands::{Alignment, Axis, LayerAlign, LayerDistribute, LayerTidyUp};
use misketch_editor::{Command, Targets};

use crate::{
    components::{IconButton, PanelSection},
    icons::Icon,
    inspector::{Edits, Inspection, Section, Write},
};

const ALIGNMENTS: [(Icon, &str, Alignment, &str); 6] = [
    (Icon::AlignLeft, "Align left", Alignment::Left, "alt-a"),
    (
        Icon::AlignCenterHorizontal,
        "Align horizontal centers",
        Alignment::Center,
        "alt-h",
    ),
    (Icon::AlignRight, "Align right", Alignment::Right, "alt-d"),
    (Icon::AlignTop, "Align top", Alignment::Top, "alt-w"),
    (
        Icon::AlignCenterVertical,
        "Align vertical centers",
        Alignment::Middle,
        "alt-v",
    ),
    (
        Icon::AlignBottom,
        "Align bottom",
        Alignment::Bottom,
        "alt-s",
    ),
];

const DISTRIBUTIONS: [(Icon, &str, Axis, &str); 2] = [
    (
        Icon::DistributeHorizontal,
        "Distribute horizontal spacing",
        Axis::Horizontal,
        "alt-shift-h",
    ),
    (
        Icon::DistributeVertical,
        "Distribute vertical spacing",
        Axis::Vertical,
        "alt-shift-v",
    ),
];

/// The alignment row.
pub struct AlignmentSection {
    edits: Edits,
    count: usize,
}

impl Section for AlignmentSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            count: 0,
        }
    }

    fn show(&mut self, inspection: &Inspection, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let count = inspection.selection.nodes().len();
        if count != self.count {
            self.count = count;
            cx.notify();
        }
        count > 0
    }
}

impl AlignmentSection {
    fn button(
        &self,
        icon: Icon,
        name: &'static str,
        keys: &'static str,
        write: Write,
        enabled: bool,
    ) -> IconButton {
        let edits = self.edits.clone();
        IconButton::new(name, icon, name)
            .shortcut(keys)
            .disabled(!enabled)
            .on_click(move |_, _, cx| edits.commit(write.clone(), cx))
    }
}

impl Render for AlignmentSection {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let aligns = ALIGNMENTS.map(|(icon, name, alignment, keys)| {
            let write = Write::command(LayerAlign {
                layers: Targets::selection(),
                alignment,
            });
            self.button(icon, name, keys, write, self.count >= 1)
        });
        let distributes = DISTRIBUTIONS.map(|(icon, name, axis, keys)| {
            let write = Write::command(LayerDistribute {
                layers: Targets::selection(),
                axis,
            });
            self.button(icon, name, keys, write, self.count >= 3)
        });
        let tidy = self.button(
            Icon::TidyUp,
            LayerTidyUp::LABEL,
            "ctrl-alt-t",
            Write::command(LayerTidyUp::default()),
            self.count >= 2,
        );
        PanelSection::new("Alignment").first().child(
            div()
                .flex()
                .justify_between()
                .children(aligns)
                .children(distributes)
                .child(tidy),
        )
    }
}
