//! The misketch mark (DESIGN.md §8, *Mark*): a curve between two square
//! anchor points, yours in your color and Claude's in Claude's. [`name`] is
//! the name and its line, which [`Lockup`] sets beside the mark.

use gpui::{
    App, Bounds, Hsla, IntoElement, PathBuilder, Pixels, Point, Window, canvas, div, fill, outline,
    point, prelude::*, px, size,
};

use crate::theme::{PresenceColor, Theme, ThemeStyled, TypeStyle, metrics};

/// The name, always lowercase.
const NAME: &str = "misketch";
/// The line under the name.
const LINE: &str = "One canvas, two hands";

/// Where the curve's two control points lie, as fractions of the way from
/// your anchor to Claude's; the app icon's curve.
const CONTROL_A: (f32, f32) = (0.21, 0.86);
const CONTROL_B: (f32, f32) = (0.79, 0.14);

/// The mark, `side` pixels square.
#[derive(IntoElement)]
pub struct Mark {
    side: Pixels,
    claude_present: bool,
}

impl Mark {
    /// The mark with both anchors filled.
    pub fn new(side: Pixels) -> Self {
        Self {
            side,
            claude_present: true,
        }
    }

    /// Draws Claude's anchor filled while `present`, else as an outline.
    pub fn claude_present(mut self, present: bool) -> Self {
        self.claude_present = present;
        self
    }

    /// The middle of Claude's anchor in a mark `side` pixels square, from
    /// its top-left corner: where Claude's cursor goes.
    pub fn claude_anchor(side: Pixels) -> Point<Pixels> {
        let half = anchor_side(side) / 2.;
        point(side - half, half)
    }
}

/// A quarter of the mark's side, and never under the agent's marker.
fn anchor_side(side: Pixels) -> Pixels {
    (side / 4.).max(metrics::AGENT_MARKER)
}

impl RenderOnce for Mark {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let claude_present = self.claude_present;
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                paint(bounds, claude_present, colors.text, colors.text_2, window)
            },
        )
        .flex_none()
        .size(self.side)
    }
}

fn paint(
    bounds: Bounds<Pixels>,
    claude_present: bool,
    ink: Hsla,
    quiet: Hsla,
    window: &mut Window,
) {
    let side = f32::from(bounds.size.width);
    let anchor = f32::from(anchor_side(bounds.size.width));
    let stroke = (side / 12.).max(1.5);
    let half = anchor / 2.;
    // Anchor centers, relative to the mark's corner.
    let (you, claude) = ((half, side - half), (side - half, half));
    let at = |(x, y): (f32, f32)| bounds.origin + point(px(x), px(y));
    let toward = |(across, down): (f32, f32)| {
        at((
            you.0 + (claude.0 - you.0) * across,
            you.1 + (claude.1 - you.1) * down,
        ))
    };

    let mut curve = PathBuilder::stroke(px(stroke));
    curve.move_to(at(you));
    curve.cubic_bezier_to(at(claude), toward(CONTROL_A), toward(CONTROL_B));
    if let Ok(curve) = curve.build() {
        window.paint_path(curve, ink);
    }

    let square = |center: (f32, f32)| {
        Bounds::new(
            at((center.0 - half, center.1 - half)),
            size(px(anchor), px(anchor)),
        )
    };
    window.paint_quad(fill(square(you), PresenceColor::You.fill()));
    if claude_present {
        window.paint_quad(fill(square(claude), PresenceColor::Agent.fill()));
    } else {
        window.paint_quad(outline(square(claude), quiet, Default::default()));
    }
}

/// The mark at its largest beside the name and its line, as About shows it.
#[derive(IntoElement)]
pub struct Lockup;

impl RenderOnce for Lockup {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_4)
            .child(Mark::new(metrics::MARK_HERO))
            .child(name(cx))
    }
}

/// The name over its line.
pub fn name(cx: &App) -> impl IntoElement + use<> {
    let colors = *Theme::of(cx).colors();
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .type_style(TypeStyle::Wordmark)
                .text_color(colors.text)
                .child(NAME),
        )
        .child(
            div()
                .type_style(TypeStyle::Body)
                .text_color(colors.text_2)
                .child(LINE),
        )
}
