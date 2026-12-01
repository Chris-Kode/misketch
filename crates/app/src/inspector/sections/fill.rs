//! Fill: the layer's fill paints (text color for text layers).

use gpui::{Context, IntoElement, Window, prelude::*};

use super::paints::{PaintList, PaintsEditor};
use crate::{
    components::PanelSection,
    inspector::{Edits, Inspection, Section},
};

/// The fill paints.
pub struct FillSection {
    paints: PaintsEditor<FillSection>,
}

impl Section for FillSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            paints: PaintsEditor::new(PaintList::Fills, edits, |section| &mut section.paints),
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let applies = self.paints.show(inspection, window, cx);
        cx.notify();
        applies
    }
}

impl Render for FillSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        PanelSection::new("Fill")
            .action(self.paints.add_button())
            .child(self.paints.render(window, cx))
    }
}
