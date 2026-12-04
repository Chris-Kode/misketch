//! Layer: opacity, blend mode and visibility of whole layers, and how a
//! boolean combines its children.

use gpui::{AnyElement, Context, Div, IntoElement, Window, div, prelude::*};
use misketch_core::{BlendMode, BooleanOp, BoundProperty, NodeKind, PropertyTarget};
use misketch_editor::{Properties, Targets, commands::BooleanSetOperation};

use super::{Controls, cell, held_row, property_binding::PropertyBinding, row};
use crate::{
    components::PanelSection,
    icons::Icon,
    inspector::{
        Edits, Inspection, Section, Write,
        bind::{Choice, NumberControl, Opt, Property, Toggle},
    },
    theme::metrics,
};

/// Every blend mode a layer can use, with its menu name.
pub(crate) const BLEND_MODES: [(BlendMode, &str); 19] = [
    (BlendMode::PassThrough, "Pass through"),
    (BlendMode::Normal, "Normal"),
    (BlendMode::Darken, "Darken"),
    (BlendMode::Multiply, "Multiply"),
    (BlendMode::PlusDarker, "Plus darker"),
    (BlendMode::ColorBurn, "Color burn"),
    (BlendMode::Lighten, "Lighten"),
    (BlendMode::Screen, "Screen"),
    (BlendMode::PlusLighter, "Plus lighter"),
    (BlendMode::ColorDodge, "Color dodge"),
    (BlendMode::Overlay, "Overlay"),
    (BlendMode::SoftLight, "Soft light"),
    (BlendMode::HardLight, "Hard light"),
    (BlendMode::Difference, "Difference"),
    (BlendMode::Exclusion, "Exclusion"),
    (BlendMode::Hue, "Hue"),
    (BlendMode::Saturation, "Saturation"),
    (BlendMode::Color, "Color"),
    (BlendMode::Luminosity, "Luminosity"),
];

const BOOLEAN_OPS: [(BooleanOp, &str); 4] = [
    (BooleanOp::Union, "Union"),
    (BooleanOp::Subtract, "Subtract"),
    (BooleanOp::Intersect, "Intersect"),
    (BooleanOp::Exclude, "Exclude"),
];

/// Opacity, blend mode and visibility, and the operation of booleans.
pub struct LayerSection {
    opacity: NumberControl,
    blend_mode: Choice<BlendMode>,
    visible: Toggle,
    boolean_op: Choice<BooleanOp>,
    /// Whether every selected layer is a boolean.
    booleans: bool,
    /// Binds visibility to a boolean property of the component.
    visibility_property: PropertyBinding<LayerSection>,
}

impl Section for LayerSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut controls = Controls::new(edits, window, cx);
        let opacity = controls.number_in(
            "",
            "%",
            (0., 100.),
            Property::new(
                &["opacity"],
                |node| Some(node.opacity * 100.),
                |_, percent| {
                    Some(Properties {
                        opacity: Some(percent / 100.),
                        ..Properties::default()
                    })
                },
            )
            .bindable(BoundProperty::Opacity),
        );
        let blend_mode = controls.select(
            BLEND_MODES
                .iter()
                .map(|(mode, name)| Opt::new(*mode, *name))
                .collect(),
            Property::new(
                &["blend_mode"],
                |node| Some(node.blend_mode),
                |_, mode| {
                    Some(Properties {
                        blend_mode: Some(*mode),
                        ..Properties::default()
                    })
                },
            ),
        );
        // The operation is not a layer property; `boolean.set_operation`
        // changes it.
        let boolean_op = controls.select(
            BOOLEAN_OPS
                .iter()
                .map(|(operation, name)| Opt::new(*operation, *name))
                .collect(),
            Property::new(
                &["boolean_op"],
                |node| (node.kind == NodeKind::Boolean).then_some(node.boolean_op),
                |_, _| None,
            )
            .routed(|node, operation| {
                Some(Write::command(BooleanSetOperation {
                    layers: Targets::layers([node.id()]),
                    operation: *operation,
                }))
            }),
        );
        let visible = Toggle::swapping(
            Icon::Visible,
            Icon::Hidden,
            "Show/hide layer",
            Property::new(
                &["visible"],
                |node| Some(node.visible),
                |_, visible| {
                    Some(Properties {
                        visible: Some(*visible),
                        ..Properties::default()
                    })
                },
            ),
            edits,
        );
        Self {
            opacity,
            blend_mode,
            visible,
            boolean_op,
            booleans: false,
            visibility_property: PropertyBinding::new(PropertyTarget::Visible, edits, |section| {
                &mut section.visibility_property
            }),
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let applies = self.opacity.show(inspection, window, cx);
        self.blend_mode.show(inspection, cx);
        self.visible.show(inspection);
        self.visibility_property.show(&inspection.selection);
        self.booleans = self.boolean_op.show(inspection, cx)
            && inspection
                .selection
                .all(|node| node.kind == NodeKind::Boolean);
        cx.notify();
        applies
    }
}

impl Render for LayerSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut section = PanelSection::new("Layer");
        if let Some(button) = self.visibility_property.button(cx) {
            section = section.action(button);
        }
        section
            .action(self.visible.element("layer-visible"))
            .children(self.visibility_property.bound(cx))
            .child(held_row(
                blend_row(
                    self.blend_mode.element("blend-mode"),
                    cell(self.opacity.field()),
                ),
                self.opacity.is_held(),
            ))
            .when(self.booleans, |this| {
                this.child(row([self.boolean_op.element("boolean-op")]))
            })
    }
}

/// The blend mode beside the opacity: a percentage needs far less room than
/// a mode's name (`Pass through`, `Linear dodge`), so it takes the rest.
fn blend_row(blend_mode: AnyElement, opacity: AnyElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(metrics::SPACE_2)
        .child(div().flex_1().min_w_0().child(blend_mode))
        .child(
            div()
                .flex_none()
                .w(metrics::COLOR_ALPHA_FIELD)
                .child(opacity),
        )
        // The icon column other rows keep.
        .child(div().flex_none().w(metrics::HIT_TARGET))
}
