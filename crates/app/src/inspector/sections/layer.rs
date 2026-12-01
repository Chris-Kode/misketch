//! Layer: opacity, blend mode and visibility of whole layers.

use gpui::{Context, IntoElement, Window, div, prelude::*};
use misketch_core::{BlendMode, BoundProperty};
use misketch_editor::Properties;

use super::{Controls, held_row};
use crate::{
    components::PanelSection,
    icons::Icon,
    inspector::{
        Edits, Inspection, Section,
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

/// Opacity, blend mode and visibility.
pub struct LayerSection {
    opacity: NumberControl,
    blend_mode: Choice<BlendMode>,
    visible: Toggle,
}

impl Section for LayerSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut controls = Controls::new(edits, window, cx);
        let opacity = controls.number_in(
            "O",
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
        cx.notify();
        applies
    }
}

impl Render for LayerSection {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        PanelSection::new("Layer")
            .action(self.visible.element("layer-visible"))
            .child(held_row(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.blend_mode.element("blend-mode")),
                    )
                    .child(
                        div()
                            .w(metrics::COLOR_ALPHA_FIELD)
                            .child(self.opacity.field()),
                    ),
                self.opacity.is_held(),
            ))
    }
}
