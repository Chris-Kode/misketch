//! Fill: the layer's fill paints (text color for text layers).

use gpui::{Context, IntoElement, Window, prelude::*};

use misketch_core::StyleSlot;

use super::{
    paints::{PaintList, PaintsEditor},
    style_slot::StyleSlotControl,
};
use crate::{
    components::PanelSection,
    inspector::{Edits, Inspection, Section},
};

/// The fill paints.
pub struct FillSection {
    paints: PaintsEditor<FillSection>,
    style: StyleSlotControl<FillSection>,
}

impl Section for FillSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            paints: PaintsEditor::new(PaintList::Fills, edits, |section| &mut section.paints),
            style: StyleSlotControl::new(StyleSlot::Fills, edits, |section| &mut section.style),
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let applies = self.paints.show(inspection, window, cx);
        self.style.show(inspection);
        cx.notify();
        applies
    }
}

impl Render for FillSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A layer using a fill style shows the style instead of its paints.
        let styled = self.style.applied().is_some();
        let section = PanelSection::new("Fill")
            .action(self.style.button(cx))
            .children(self.style.render(window, cx));
        if styled {
            section
        } else {
            section
                .action(self.paints.add_button())
                .child(self.paints.render(window, cx))
        }
    }
}
