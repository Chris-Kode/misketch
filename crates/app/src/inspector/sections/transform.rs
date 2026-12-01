//! Position and size: X, Y, W, H (with constrained proportions), rotation,
//! flips, corner radius (uniform or per corner, with smoothing) and clip
//! content for frames.

use std::{cell::Cell, rc::Rc};

use gpui::{Context, IntoElement, Window, div, prelude::*};
use misketch_core::{BoundProperty, Node, NodeKind};
use misketch_editor::{
    CornerRadius, Properties,
    commands::{LayerFlipHorizontal, LayerFlipVertical},
};

use super::{Controls, cell, held_row, row};
use crate::{
    components::{IconButton, PanelSection},
    icons::Icon,
    inspector::{
        Edits, Inspection, Section, Write,
        bind::{NumberControl, Property, Toggle},
    },
    theme::metrics,
};

const CORNER_KINDS: [NodeKind; 7] = [
    NodeKind::Rectangle,
    NodeKind::Frame,
    NodeKind::Component,
    NodeKind::ComponentSet,
    NodeKind::Instance,
    NodeKind::Polygon,
    NodeKind::Star,
];

/// Position, size, rotation and corners.
pub struct TransformSection {
    edits: Edits,
    x: NumberControl,
    y: NumberControl,
    width: NumberControl,
    height: NumberControl,
    rotation: NumberControl,
    radius: NumberControl,
    corners: [NumberControl; 4],
    smoothing: NumberControl,
    clip: Toggle,
    proportional: Rc<Cell<bool>>,
    corners_expanded: bool,
    has_height: bool,
    has_corners: bool,
    has_clip: bool,
}

fn has_corners(node: &Node) -> bool {
    CORNER_KINDS.contains(&node.kind)
}

/// Sets `width` and, when proportions are constrained, the height that
/// keeps the layer's aspect ratio.
fn resize(node: &Node, width: Option<f64>, height: Option<f64>, proportional: bool) -> Properties {
    let size = node.size;
    let (width, height) = match (width, height, proportional) {
        (Some(width), None, true) if size.width > 0. => {
            (Some(width), Some(width * size.height / size.width))
        }
        (None, Some(height), true) if size.height > 0. => {
            (Some(height * size.width / size.height), Some(height))
        }
        other => (other.0, other.1),
    };
    Properties {
        width: width.map(|width| width.max(0.)),
        height: height.map(|height| height.max(0.)),
        ..Properties::default()
    }
}

fn corner(index: usize) -> Property<f64> {
    Property::new(
        &["corner_radii"],
        move |node| has_corners(node).then_some(node.corner_radii[index]),
        move |node, radius| {
            let mut radii = node.corner_radii;
            radii[index] = radius.max(0.);
            Some(Properties {
                corner_radius: Some(CornerRadius::Corners(radii)),
                ..Properties::default()
            })
        },
    )
    .bindable(BoundProperty::CornerRadius(index))
}

impl Section for TransformSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let proportional = Rc::new(Cell::new(false));
        let mut controls = Controls::new(edits, window, cx);
        let x = controls.number(
            "X",
            Property::new(
                &["transform"],
                |node| Some(node.position().x),
                |_, x| {
                    Some(Properties {
                        x: Some(*x),
                        ..Properties::default()
                    })
                },
            ),
        );
        let y = controls.number(
            "Y",
            Property::new(
                &["transform"],
                |node| Some(node.position().y),
                |_, y| {
                    Some(Properties {
                        y: Some(*y),
                        ..Properties::default()
                    })
                },
            ),
        );
        let lock = proportional.clone();
        let width = controls.number_in(
            "W",
            "",
            (0., f64::MAX),
            Property::new(
                &["size"],
                |node| Some(node.size.width),
                move |node, width| Some(resize(node, Some(*width), None, lock.get())),
            )
            .bindable(BoundProperty::Width),
        );
        let lock = proportional.clone();
        let height = controls.number_in(
            "H",
            "",
            (0., f64::MAX),
            Property::new(
                &["size"],
                |node| (node.kind != NodeKind::Line).then_some(node.size.height),
                move |node, height| Some(resize(node, None, Some(*height), lock.get())),
            )
            .bindable(BoundProperty::Height),
        );
        let rotation = controls.number_in(
            Icon::Rotation,
            "°",
            (-360., 360.),
            Property::new(
                &["transform"],
                |node| Some(node.rotation()),
                |_, degrees| {
                    Some(Properties {
                        rotation: Some(*degrees),
                        ..Properties::default()
                    })
                },
            ),
        );
        let radius = controls.number_in(
            Icon::CornerRadius,
            "",
            (0., f64::MAX),
            Property::new(
                &["corner_radii"],
                |node| {
                    let [first, rest @ ..] = node.corner_radii;
                    has_corners(node).then(|| {
                        if rest.iter().all(|radius| *radius == first) {
                            first
                        } else {
                            f64::NAN
                        }
                    })
                },
                |_, radius| {
                    Some(Properties {
                        corner_radius: Some(CornerRadius::Uniform(*radius)),
                        ..Properties::default()
                    })
                },
            ),
        );
        let corners = [0, 1, 2, 3].map(|index| {
            controls.number_in(CORNER_LABELS[index], "", (0., f64::MAX), corner(index))
        });
        let smoothing = controls.number_in(
            "S",
            "%",
            (0., 100.),
            Property::new(
                &["corner_smoothing"],
                |node| has_corners(node).then_some(node.corner_smoothing * 100.),
                |_, percent| {
                    Some(Properties {
                        corner_smoothing: Some(percent / 100.),
                        ..Properties::default()
                    })
                },
            ),
        );
        let clip = Toggle::checkbox(
            "Clip content",
            Property::new(
                &["clips_content"],
                |node| node.kind.is_container().then_some(node.clips_content),
                |_, clip| {
                    Some(Properties {
                        clips_content: Some(*clip),
                        ..Properties::default()
                    })
                },
            ),
            edits,
        );
        Self {
            edits: edits.clone(),
            x,
            y,
            width,
            height,
            rotation,
            radius,
            corners,
            smoothing,
            clip,
            proportional,
            corners_expanded: false,
            has_height: true,
            has_corners: false,
            has_clip: false,
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let applies = self.x.show(inspection, window, cx);
        self.y.show(inspection, window, cx);
        self.width.show(inspection, window, cx);
        let has_height = self.height.show(inspection, window, cx);
        self.rotation.show(inspection, window, cx);
        let has_corners = self.radius.show(inspection, window, cx);
        for corner in &mut self.corners {
            corner.show(inspection, window, cx);
        }
        self.smoothing.show(inspection, window, cx);
        let has_clip = self.clip.show(inspection);
        self.has_height = has_height;
        self.has_corners = has_corners;
        self.has_clip = has_clip;
        cx.notify();
        applies
    }
}

/// Mono labels for the four corners, top left first, clockwise.
const CORNER_LABELS: [&str; 4] = ["TL", "TR", "BR", "BL"];

impl Render for TransformSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locked = self.proportional.get();
        let lock = self.proportional.clone();
        let flip_edits = self.edits.clone();
        let flip_vertical_edits = self.edits.clone();
        let size_row = div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .child(
                row([cell(self.width.field())])
                    .flex_1()
                    .when(self.has_height, |this| {
                        this.child(div().flex_1().min_w_0().child(self.height.field()))
                    }),
            )
            .child(
                IconButton::new(
                    "constrain-proportions",
                    if locked { Icon::Link } else { Icon::Unlink },
                    "Constrain proportions",
                )
                .active(locked)
                .on_click(cx.listener(move |_, _, _, cx| {
                    lock.set(!lock.get());
                    cx.notify();
                })),
            );
        let rotation_row = div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .child(div().flex_1().min_w_0().child(self.rotation.field()))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .justify_end()
                    .child(
                        IconButton::new("flip-horizontal", Icon::FlipHorizontal, "Flip horizontal")
                            .shortcut("shift-h")
                            .on_click(move |_, _, cx| {
                                flip_edits
                                    .commit(Write::command(LayerFlipHorizontal::default()), cx)
                            }),
                    )
                    .child(
                        IconButton::new("flip-vertical", Icon::FlipVertical, "Flip vertical")
                            .shortcut("shift-v")
                            .on_click(move |_, _, cx| {
                                flip_vertical_edits
                                    .commit(Write::command(LayerFlipVertical::default()), cx)
                            }),
                    ),
            );
        let expanded = self.corners_expanded;
        let corners = self.has_corners.then(|| {
            let radius_row = div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_2)
                .child(div().flex_1().min_w_0().child(self.radius.field()))
                .child(
                    IconButton::new(
                        "independent-corners",
                        Icon::CornerRadius,
                        "Independent corners",
                    )
                    .active(expanded)
                    .on_click(cx.listener(|section, _, _, cx| {
                        section.corners_expanded = !section.corners_expanded;
                        cx.notify();
                    })),
                );
            let detail = expanded.then(|| {
                let [top_left, top_right, bottom_right, bottom_left] = &self.corners;
                div()
                    .flex()
                    .flex_col()
                    .gap(metrics::GROUP_GAP)
                    .child(held_row(
                        row([cell(top_left.field()), cell(top_right.field())]),
                        top_left.is_held() || top_right.is_held(),
                    ))
                    .child(row([cell(bottom_left.field()), cell(bottom_right.field())]))
                    .child(row([cell(self.smoothing.field()), cell(div())]))
            });
            div()
                .flex()
                .flex_col()
                .gap(metrics::GROUP_GAP)
                .child(held_row(radius_row, self.radius.is_held()))
                .children(detail)
        });
        PanelSection::new("Position and size")
            .child(held_row(
                row([cell(self.x.field()), cell(self.y.field())]),
                self.x.is_held() || self.y.is_held(),
            ))
            .child(held_row(
                size_row,
                self.width.is_held() || self.height.is_held(),
            ))
            .child(held_row(rotation_row, self.rotation.is_held()))
            .children(corners)
            .when(self.has_clip, |this| {
                this.child(self.clip.element("clip-content"))
            })
    }
}
