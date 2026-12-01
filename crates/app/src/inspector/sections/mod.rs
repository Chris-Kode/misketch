//! The inspector's sections, one file each, in the order the panel shows
//! them, plus the few layout helpers they share.

mod alignment;
mod fill;
mod layer;
mod paint_popover;
mod paints;
mod stroke;
mod transform;

use gpui::{AnyElement, App, Context, Div, IntoElement, SharedString, Window, div, prelude::*};

use super::{
    Edits, SectionSlot,
    bind::{Choice, NumberControl, Opt, Property, TextControl},
};
use crate::{
    components::{Field, field::FieldLabel},
    theme::metrics,
};

/// Every section, in panel order.
pub fn all(edits: &Edits, window: &mut Window, cx: &mut App) -> Vec<SectionSlot> {
    vec![
        SectionSlot::new::<alignment::AlignmentSection>(edits, window, cx),
        SectionSlot::new::<transform::TransformSection>(edits, window, cx),
        SectionSlot::new::<layer::LayerSection>(edits, window, cx),
        SectionSlot::new::<fill::FillSection>(edits, window, cx),
        SectionSlot::new::<stroke::StrokeSection>(edits, window, cx),
    ]
}

/// Builds bound controls for a section: one place for the field set-up
/// every section repeats.
pub(crate) struct Controls<'a, 'b, V: 'static> {
    edits: &'a Edits,
    window: &'a mut Window,
    cx: &'a mut Context<'b, V>,
}

impl<'a, 'b, V: 'static> Controls<'a, 'b, V> {
    /// Controls that write through `edits`.
    pub fn new(edits: &'a Edits, window: &'a mut Window, cx: &'a mut Context<'b, V>) -> Self {
        Self { edits, window, cx }
    }

    /// A number field labelled `label`.
    pub fn number(
        &mut self,
        label: impl Into<FieldLabel>,
        property: Property<f64>,
    ) -> NumberControl {
        let label = label.into();
        let field = self.cx.new(|cx| Field::number(label, 0., self.window, cx));
        NumberControl::new(field, property, self.edits, self.window, self.cx)
    }

    /// A number field labelled `label` that shows and accepts `unit`, and
    /// clamps to `min..=max`.
    pub fn number_in(
        &mut self,
        label: impl Into<FieldLabel>,
        unit: &'static str,
        (min, max): (f64, f64),
        property: Property<f64>,
    ) -> NumberControl {
        let label = label.into();
        let field = self.cx.new(|cx| {
            Field::number(label, 0., self.window, cx)
                .unit(unit, cx)
                .range(min, max)
        });
        NumberControl::new(field, property, self.edits, self.window, self.cx)
    }

    /// A mono text field labelled `label` (hex colors, suffixes).
    pub fn text(
        &mut self,
        label: impl Into<FieldLabel>,
        property: Property<SharedString>,
    ) -> TextControl {
        let label = label.into();
        let field = self
            .cx
            .new(|cx| Field::text(label, "", self.window, cx).mono());
        TextControl::new(field, property, self.edits, self.window, self.cx)
    }

    /// A select menu of `options`.
    pub fn select<T: Clone + PartialEq + 'static>(
        &mut self,
        options: Vec<Opt<T>>,
        property: Property<T>,
    ) -> Choice<T> {
        Choice::select(options, property, self.edits, self.window, self.cx)
    }
}

/// A row of controls sharing the width equally (two per row in the panel).
pub(crate) fn row(cells: impl IntoIterator<Item = AnyElement>) -> Div {
    div().flex().items_center().gap(metrics::SPACE_2).children(
        cells
            .into_iter()
            .map(|cell| div().flex_1().min_w_0().child(cell)),
    )
}

/// Room above a row whose field carries another actor's tag, so the tag
/// never covers the row above.
pub(crate) fn held_row(row: Div, held: bool) -> Div {
    row.when(held, |this| this.mt(metrics::HELD_TAG_CLEARANCE))
}

/// Shorthand for placing a field entity in a row.
pub(crate) fn cell(element: impl IntoElement) -> AnyElement {
    element.into_any_element()
}
