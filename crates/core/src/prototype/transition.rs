//! Where the two screens of a transition are drawn at a given moment.

use kurbo::{Size, Vec2};

use super::{Direction, Transition, TransitionKind, animate};
use crate::{Document, NodeId};

/// A screen of a transition: a top-level frame of a document. The two sides
/// of a transition may come from different documents, as when a variant
/// change morphs a screen into its next state.
#[derive(Clone, Copy, Debug)]
pub struct ScreenRef<'a> {
    /// The document the frame is in.
    pub document: &'a Document,
    /// The frame.
    pub frame: NodeId,
}

impl ScreenRef<'_> {
    fn size(&self) -> Size {
        self.document
            .node(self.frame)
            .map(|node| node.size)
            .unwrap_or_default()
    }
}

/// Which screen of a transition a placement draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The screen being left.
    From,
    /// The screen being shown.
    To,
}

/// One screen drawn during a transition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FramePlacement {
    /// Which screen.
    pub side: Side,
    /// How far its top-left corner is from where it rests, in pixels.
    pub offset: Vec2,
    /// Its opacity, 0 to 1.
    pub opacity: f64,
}

/// What a transition shows at one moment.
#[derive(Clone, Debug)]
pub enum TransitionFrame {
    /// The screens to draw, bottom first, each with its top-left corner at
    /// the screen's origin plus its offset.
    Frames(Vec<FramePlacement>),
    /// Smart animate: one frame, `frame` of `document`, holding the morphed
    /// layers. The document is temporary and only for drawing.
    Animated {
        /// The temporary document.
        document: Box<Document>,
        /// The morphed frame in it.
        frame: NodeId,
    },
}

/// What a transition from `from` to `to` shows at `progress`, the share of
/// its duration that has passed (0 to 1, clamped). The transition's easing
/// is applied here.
///
/// Dissolve fades the new screen in over the old one; move in and move out
/// slide one screen over the other; push moves both; slide in and slide out
/// move one screen fully and the other a third of the way, with a fade.
/// Smart animate morphs layers matched by name and place in the layer tree
/// and fades the others (see [`TransitionFrame::Animated`]). At progress 0
/// only `from` shows, at 1 only `to`.
pub fn transition_frame(
    from: ScreenRef,
    to: ScreenRef,
    transition: &Transition,
    progress: f64,
) -> TransitionFrame {
    let progress = progress.clamp(0.0, 1.0);
    let only = |side| {
        TransitionFrame::Frames(vec![FramePlacement {
            side,
            offset: Vec2::ZERO,
            opacity: 1.0,
        }])
    };
    if progress >= 1.0 || transition.is_instant() {
        return only(Side::To);
    }
    if progress <= 0.0 {
        return only(Side::From);
    }
    let eased = transition.easing.apply(progress);
    let place = |side, offset, opacity: f64| FramePlacement {
        side,
        offset,
        opacity: opacity.clamp(0.0, 1.0),
    };
    let still = |side| place(side, Vec2::ZERO, 1.0);
    // How far a screen of `size` travels to leave the screen going `direction`.
    let span = |direction: Direction, size: Size| match direction {
        Direction::Left => Vec2::new(-size.width, 0.0),
        Direction::Right => Vec2::new(size.width, 0.0),
        Direction::Up => Vec2::new(0.0, -size.height),
        Direction::Down => Vec2::new(0.0, size.height),
    };
    let (from_size, to_size) = (from.size(), to.size());
    let placements = match transition.kind {
        TransitionKind::Instant => unreachable!("instant transitions return above"),
        TransitionKind::Dissolve => vec![still(Side::From), place(Side::To, Vec2::ZERO, eased)],
        TransitionKind::MoveIn { direction } => vec![
            still(Side::From),
            place(Side::To, -span(direction, to_size) * (1.0 - eased), 1.0),
        ],
        TransitionKind::MoveOut { direction } => vec![
            still(Side::To),
            place(Side::From, span(direction, from_size) * eased, 1.0),
        ],
        TransitionKind::Push { direction } => vec![
            place(Side::From, span(direction, from_size) * eased, 1.0),
            place(Side::To, -span(direction, to_size) * (1.0 - eased), 1.0),
        ],
        TransitionKind::SlideIn { direction } => vec![
            place(Side::From, span(direction, from_size) * (eased / 3.0), 1.0),
            place(Side::To, -span(direction, to_size) * (1.0 - eased), eased),
        ],
        TransitionKind::SlideOut { direction } => vec![
            place(
                Side::To,
                -span(direction, to_size) * ((1.0 - eased) / 3.0),
                1.0,
            ),
            place(Side::From, span(direction, from_size) * eased, 1.0 - eased),
        ],
        TransitionKind::SmartAnimate => {
            let (document, frame) = animate::smart_animate(from, to, eased);
            return TransitionFrame::Animated {
                document: Box::new(document),
                frame,
            };
        }
    };
    TransitionFrame::Frames(placements)
}
