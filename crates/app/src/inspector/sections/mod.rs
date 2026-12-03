//! The inspector's sections, one file each, in the order the panel shows
//! them, plus the few layout helpers they share.

mod alignment;
mod auto_layout;
mod color_row;
mod component_properties;
mod components;
mod constraints;
mod effect_kinds;
mod effects;
mod export;
mod fill;
mod flow_start;
mod grid_tracks;
mod handoff;
mod instance_properties;
mod interactions;
mod layer;
mod layout_grids;
mod local_styles;
mod page;
mod paint_popover;
mod paints;
mod property_binding;
mod prototype_settings;
mod scroll_behavior;
mod stroke;
mod style_slot;
mod text;
mod transform;
mod type_details;
mod variable_modes;

use gpui::{
    Anchor, AnyElement, App, Context, Div, ElementId, IntoElement, MouseButton, SharedString,
    Window, anchored, deferred, div, point, prelude::*, px,
};

use super::{
    Edits, SectionSlot,
    bind::{Choice, NumberControl, Opt, Property, TextControl},
};
use crate::{
    components::{
        Field,
        drag::{CancelGesture, ESCAPE_CONTEXT},
        field::FieldLabel,
        popover::Popover,
    },
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

/// The Design mode's sections, in panel order.
pub fn design(edits: &Edits, window: &mut Window, cx: &mut App) -> Vec<SectionSlot> {
    vec![
        SectionSlot::new::<page::PageSection>(edits, window, cx),
        SectionSlot::new::<local_styles::LocalStylesSection>(edits, window, cx),
        SectionSlot::new::<alignment::AlignmentSection>(edits, window, cx),
        SectionSlot::new::<components::ComponentsSection>(edits, window, cx),
        SectionSlot::new::<component_properties::ComponentPropertiesSection>(edits, window, cx),
        SectionSlot::new::<transform::TransformSection>(edits, window, cx).live(),
        SectionSlot::new::<constraints::ConstraintsSection>(edits, window, cx),
        SectionSlot::new::<auto_layout::AutoLayoutSection>(edits, window, cx),
        SectionSlot::new::<layer::LayerSection>(edits, window, cx),
        SectionSlot::new::<variable_modes::VariableModesSection>(edits, window, cx),
        SectionSlot::new::<fill::FillSection>(edits, window, cx),
        SectionSlot::new::<stroke::StrokeSection>(edits, window, cx),
        SectionSlot::new::<effects::EffectsSection>(edits, window, cx),
        SectionSlot::new::<layout_grids::LayoutGridsSection>(edits, window, cx),
        SectionSlot::new::<text::TextSection>(edits, window, cx),
        SectionSlot::new::<export::ExportSection>(edits, window, cx),
        SectionSlot::new::<handoff::HandoffSection>(edits, window, cx),
    ]
}

/// The Prototype mode's sections, in panel order.
pub fn prototype(edits: &Edits, window: &mut Window, cx: &mut App) -> Vec<SectionSlot> {
    vec![
        SectionSlot::new::<prototype_settings::PrototypeSettingsSection>(edits, window, cx),
        SectionSlot::new::<flow_start::FlowStartSection>(edits, window, cx),
        SectionSlot::new::<interactions::InteractionsSection>(edits, window, cx),
        SectionSlot::new::<scroll_behavior::ScrollBehaviorSection>(edits, window, cx),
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
        let bindable = property.variable().is_some();
        let field = self.cx.new(|cx| {
            let field = Field::number(label, 0., self.window, cx);
            if bindable { field.bindable() } else { field }
        });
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
        let bindable = property.variable().is_some();
        let field = self.cx.new(|cx| {
            let field = Field::number(label, 0., self.window, cx)
                .unit(unit, cx)
                .range(min, max);
            if bindable { field.bindable() } else { field }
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
        let bindable = property.variable().is_some();
        let field = self.cx.new(|cx| {
            let field = Field::text(label, "", self.window, cx).mono();
            if bindable { field.bindable() } else { field }
        });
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
    row_with(cells, div())
}

/// The panel's grid: the cells share the width equally (two columns in
/// the panel) and `trailing` sits in an icon column at the right (the
/// constrain, expand and settings buttons), so fields line up across rows
/// and sections whether or not a row has a button.
pub(crate) fn row_with(
    cells: impl IntoIterator<Item = AnyElement>,
    trailing: impl IntoElement,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(metrics::SPACE_2)
        .children(
            cells
                .into_iter()
                .map(|cell| div().flex_1().min_w_0().child(cell)),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .justify_center()
                .w(metrics::HIT_TARGET)
                .child(trailing),
        )
}

/// A row naming a setting in `--text-2` in a 72px label column with its
/// control filling the rest (variable modes, scroll behavior, prototype settings).
pub fn labeled(label: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    let colors = *Theme::of(cx).colors();
    div()
        .flex()
        .items_center()
        .gap(metrics::SPACE_2)
        .child(
            div()
                .flex_none()
                .w(metrics::SETTING_LABEL)
                .truncate()
                .type_style(TypeStyle::Ui)
                .text_color(colors.text_2)
                .child(label.into()),
        )
        .child(div().flex_1().min_w_0().child(control))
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

/// A popover opened from a row of the inspector: it floats to the left of
/// the panel level with the row, follows the row while the panel scrolls,
/// and `on_dismiss` runs on a press anywhere outside it or on Esc. Place
/// the result as a child of the (relatively positioned) row.
pub(crate) fn side_popover(
    id: impl Into<ElementId>,
    content: impl IntoElement,
    on_dismiss: impl Fn(&(), &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let id: ElementId = id.into();
    let on_dismiss = std::rc::Rc::new(on_dismiss);
    // The popover takes focus when it opens (unless something in it, such
    // as a search field, already has it), so Esc reaches it.
    let focus = window
        .use_keyed_state(id.clone(), cx, |window, cx| {
            let focus = cx.focus_handle();
            let opening = focus.clone();
            window.defer(cx, move |window, cx| {
                if !opening.contains_focused(window, cx) {
                    window.focus(&opening, cx);
                }
            });
            focus
        })
        .read(cx)
        .clone();
    // A press outside lands on this backdrop, drawn under the popover and
    // over everything else, so it closes the popover without reaching what
    // is underneath.
    let viewport = window.viewport_size();
    let pressed = on_dismiss.clone();
    let backdrop = div()
        .w(viewport.width)
        .h(viewport.height)
        .occlude()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            pressed(&(), window, cx)
        });
    div()
        .absolute()
        .top_0()
        .left(-metrics::PANEL_PADDING - metrics::SPACE_2)
        .child(deferred(
            anchored().position(point(px(0.), px(0.))).child(backdrop),
        ))
        .child(
            Popover::new(id).anchor(Anchor::TopRight).child(
                div()
                    .key_context(ESCAPE_CONTEXT)
                    .track_focus(&focus)
                    .on_action(move |_: &CancelGesture, window, cx| on_dismiss(&(), window, cx))
                    .child(content),
            ),
        )
}
