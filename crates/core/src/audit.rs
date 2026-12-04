//! The design check: problems on a page that can be measured rather than
//! judged. Text that is hard to read against what is behind it (WCAG 2.1
//! contrast), things to press that are too small for a finger, and colors
//! that are not among the file's tokens.
//!
//! The check reads what is drawn only as far as it needs to: backgrounds
//! are the solid fills of the boxes under a text's middle, and where a
//! gradient or an image is under it, nothing is claimed.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::geometry::Point;
use crate::library::{BoundProperty, StyleSlot, StyleValue, VariableValue};
use crate::{Color, Document, Node, NodeId, NodeKind, Paint, PaintKind};

/// The smallest side of something to press, in pixels.
const TAP_TARGET: f64 = 44.0;
/// The contrast body text needs against its background.
const TEXT_CONTRAST: f64 = 4.5;
/// The contrast large text needs.
const LARGE_TEXT_CONTRAST: f64 = 3.0;
/// The most findings one check reports.
const MOST_FINDINGS: usize = 200;

/// What kind of problem a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    /// Text too close in lightness to its background.
    Contrast,
    /// A button or hotspot smaller than 44 × 44.
    TapTarget,
    /// A color that is no variable's or style's.
    OffToken,
}

/// One problem with one layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Finding {
    /// The layer.
    pub layer: NodeId,
    /// The kind of problem.
    pub rule: Rule,
    /// What is wrong, with the measure.
    pub message: String,
}

impl Document {
    /// The problems on `page`, in the order the layers are drawn. Hidden
    /// layers are left alone.
    pub fn check_design(&self, page: NodeId) -> Vec<Finding> {
        let mut check = Check {
            document: self,
            tokens: tokens(self),
            findings: Vec::new(),
            painted: Vec::new(),
        };
        let background = self
            .node(page)
            .and_then(|page| page.fills.first())
            .and_then(solid)
            .map_or(Color::WHITE, |(color, _)| color);
        for layer in self.children(page) {
            check.visit(*layer, background, Inside::default(), 1.0);
        }
        check.findings.truncate(MOST_FINDINGS);
        check.findings
    }
}

/// What the layers above a layer say about it.
#[derive(Clone, Copy, Default)]
struct Inside {
    /// It is part of a button, whose size is what matters.
    button: bool,
    /// It follows a component, whose colors are checked there.
    instance: bool,
}

/// A box already drawn, for finding what is behind later text.
struct Painted {
    bounds: crate::geometry::Rect,
    /// `None` for a gradient or an image: its color is not one color.
    color: Option<(Color, f64)>,
}

struct Check<'a> {
    document: &'a Document,
    /// The colors of the file's color variables and paint styles.
    tokens: BTreeSet<(u8, u8, u8)>,
    findings: Vec<Finding>,
    painted: Vec<Painted>,
}

impl Check<'_> {
    /// Checks `id` and what is in it, in the order they are drawn.
    fn visit(&mut self, id: NodeId, page: Color, inside: Inside, opacity: f64) {
        let Some(node) = self.document.node(id) else {
            return;
        };
        if !node.visible || node.opacity <= 0.0 {
            return;
        }
        let opacity = opacity * node.opacity;
        if node.kind == NodeKind::Text {
            self.check_contrast(node, page, opacity);
        }
        let button = !inside.button && self.check_tap_target(node);
        if !inside.instance {
            self.check_tokens(node);
        }
        if paints_its_box(node.kind) {
            for fill in node.fills.iter().filter(|fill| fill.visible) {
                self.painted.push(Painted {
                    bounds: self.document.world_bounds(id),
                    color: solid(fill).map(|(color, alpha)| (color, alpha * opacity)),
                });
            }
        }
        let inside = Inside {
            button: inside.button || button,
            instance: inside.instance || node.kind == NodeKind::Instance,
        };
        for child in node.children() {
            self.visit(*child, page, inside, opacity);
        }
    }

    fn check_contrast(&mut self, node: &Node, page: Color, opacity: f64) {
        // The topmost fill is what the letters show.
        let Some((ink, alpha)) = node
            .fills
            .iter()
            .rev()
            .find(|fill| fill.visible)
            .and_then(solid)
        else {
            return;
        };
        if node.text.characters.trim().is_empty() {
            return;
        }
        let middle = self.document.world_bounds(node.id()).center();
        let Some(behind) = self.behind(middle, page) else {
            return;
        };
        let ink = over(ink, alpha * opacity, behind);
        let ratio = contrast(ink, behind);
        let style = &node.text.style;
        let large =
            style.font_size >= 24.0 || (style.font_size >= 18.66 && style.font_weight >= 700);
        let needed = if large {
            LARGE_TEXT_CONTRAST
        } else {
            TEXT_CONTRAST
        };
        if ratio < needed {
            self.findings.push(Finding {
                layer: node.id(),
                rule: Rule::Contrast,
                message: format!("Contrast {ratio:.1}:1 of {ink} on {behind}, needs {needed}:1"),
            });
        }
    }

    /// The color at `point` under what is drawn next; `None` when a
    /// gradient or an image shows there.
    fn behind(&self, point: Point, page: Color) -> Option<Color> {
        let mut color = page;
        for painted in self
            .painted
            .iter()
            .filter(|painted| painted.bounds.contains(point))
        {
            match painted.color {
                Some((fill, alpha)) => color = over(fill, alpha, color),
                None => return None,
            }
        }
        Some(color)
    }

    /// Reports `node` if it is something to press and too small. Returns
    /// whether it is something to press.
    fn check_tap_target(&mut self, node: &Node) -> bool {
        if matches!(node.kind, NodeKind::Text | NodeKind::Page | NodeKind::Slice) {
            return false;
        }
        let name = node.name.to_lowercase();
        let named = name.contains("button") || name.split_whitespace().any(|word| word == "btn");
        // A set of variants is a shelf, not a button.
        let pressed = !node.interactions.is_empty() || named;
        if !pressed || node.kind == NodeKind::ComponentSet {
            return false;
        }
        let size = node.size;
        if size.width < TAP_TARGET || size.height < TAP_TARGET {
            self.findings.push(Finding {
                layer: node.id(),
                rule: Rule::TapTarget,
                message: format!(
                    "{} × {}px to press, below {TAP_TARGET} × {TAP_TARGET}px",
                    size.width.round(),
                    size.height.round()
                ),
            });
        }
        true
    }

    /// Reports solid colors of `node` that no token holds, once per color.
    fn check_tokens(&mut self, node: &Node) {
        if self.tokens.is_empty() {
            return;
        }
        let mut reported = BTreeSet::new();
        let lists = [
            (&node.fills, node.fill_style, "Fill"),
            (&node.strokes, node.stroke_style, "Stroke"),
        ];
        for (paints, style, what) in lists {
            if style.is_some() {
                continue;
            }
            for (index, paint) in paints.iter().enumerate() {
                let bound = if what == "Fill" {
                    BoundProperty::FillColor { paint: index }
                } else {
                    BoundProperty::StrokeColor { paint: index }
                };
                let Some((color, _)) = solid(paint).filter(|_| paint.visible) else {
                    continue;
                };
                if node.bindings.contains_key(&bound)
                    || self.tokens.contains(&(color.r, color.g, color.b))
                    || !reported.insert((color.r, color.g, color.b))
                {
                    continue;
                }
                self.findings.push(Finding {
                    layer: node.id(),
                    rule: Rule::OffToken,
                    message: format!(
                        "{what} {} is not a color variable or style",
                        color.with_alpha(255)
                    ),
                });
            }
        }
    }
}

/// The colors of every color variable (in every mode) and paint style.
fn tokens(document: &Document) -> BTreeSet<(u8, u8, u8)> {
    let library = document.library();
    let variables = library.collections().into_iter().flat_map(|(id, _)| {
        library
            .variables(id)
            .into_iter()
            .flat_map(move |(_, variable)| {
                let modes = library
                    .collection(id)
                    .map(|collection| collection.modes.clone())
                    .unwrap_or_default();
                modes
                    .iter()
                    .filter_map(|mode| match variable.value_in(mode.id, &modes) {
                        Some(VariableValue::Color(color)) => Some(*color),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
    });
    let styles = library
        .styles()
        .into_iter()
        .filter(|(_, style)| style.value.kind() == StyleSlot::Fills.kind())
        .flat_map(|(_, style)| match &style.value {
            StyleValue::Paint { paints } => paints
                .iter()
                .filter_map(|paint| solid(paint).map(|(color, _)| color))
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        });
    variables
        .chain(styles)
        .map(|color| (color.r, color.g, color.b))
        .collect()
}

/// A solid paint's color and how much of it shows.
fn solid(paint: &Paint) -> Option<(Color, f64)> {
    match paint.kind {
        PaintKind::Solid { color } => Some((color, color.opacity() * paint.opacity)),
        _ => None,
    }
}

/// Whether a layer's fills cover its box, near enough to stand behind text.
fn paints_its_box(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Frame
            | NodeKind::Section
            | NodeKind::Rectangle
            | NodeKind::Ellipse
            | NodeKind::Component
            | NodeKind::ComponentSet
            | NodeKind::Instance
    )
}

/// `color` at `alpha` painted over the opaque `behind`.
fn over(color: Color, alpha: f64, behind: Color) -> Color {
    let alpha = alpha.clamp(0.0, 1.0);
    let mix = |top: u8, bottom: u8| {
        (f64::from(top) * alpha + f64::from(bottom) * (1.0 - alpha)).round() as u8
    };
    Color::rgb(
        mix(color.r, behind.r),
        mix(color.g, behind.g),
        mix(color.b, behind.b),
    )
}

/// The WCAG contrast ratio of two opaque colors, 1 to 21.
fn contrast(a: Color, b: Color) -> f64 {
    let luminance = |color: Color| {
        let linear = |channel: u8| {
            let value = f64::from(channel) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
