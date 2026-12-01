//! Scroll behavior (Prototype mode): which way a frame's content scrolls
//! when it is larger than the frame, and how a layer inside a frame moves
//! while it scrolls (with the content, fixed, or sticky at the top).

use gpui::{Context, IntoElement, Window, prelude::*};
use misketch_core::{
    NodeKind,
    prototype::{Overflow, ScrollPosition},
};
use misketch_editor::Properties;

use super::{Controls, labeled};
use crate::{
    components::PanelSection,
    inspector::{
        Edits, Inspection, Section,
        bind::{Choice, Opt, Property},
    },
};

const FRAMES: [NodeKind; 3] = [NodeKind::Frame, NodeKind::Component, NodeKind::Instance];

/// Overflow on frames, position on layers inside frames.
pub struct ScrollBehaviorSection {
    overflow: Choice<Overflow>,
    position: Choice<ScrollPosition>,
    /// Whether every selected layer is a frame (overflow applies).
    frames: bool,
    /// Whether every selected layer sits in a frame (position applies).
    in_frames: bool,
}

impl Section for ScrollBehaviorSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut controls = Controls::new(edits, window, cx);
        let overflow = controls.select(
            vec![
                Opt::new(Overflow::None, "None"),
                Opt::new(Overflow::Vertical, "Vertical"),
                Opt::new(Overflow::Horizontal, "Horizontal"),
                Opt::new(Overflow::Both, "Both"),
            ],
            Property::new(
                &["overflow"],
                |node| FRAMES.contains(&node.kind).then_some(node.overflow),
                |_, overflow| {
                    Some(Properties {
                        overflow: Some(*overflow),
                        ..Properties::default()
                    })
                },
            ),
        );
        let position = controls.select(
            vec![
                Opt::new(ScrollPosition::Scrolls, "Scrolls"),
                Opt::new(ScrollPosition::Fixed, "Fixed"),
                Opt::new(ScrollPosition::Sticky, "Sticky"),
            ],
            Property::new(
                &["scroll_position"],
                |node| Some(node.scroll_position),
                |_, position| {
                    Some(Properties {
                        scroll_position: Some(*position),
                        ..Properties::default()
                    })
                },
            ),
        );
        Self {
            overflow,
            position,
            frames: false,
            in_frames: false,
        }
    }

    fn show(&mut self, inspection: &Inspection, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let selection = &inspection.selection;
        self.frames = self.overflow.show(inspection, cx) && selection.all_kinds(&FRAMES);
        self.position.show(inspection, cx);
        self.in_frames = selection.all(|node| {
            selection
                .parent_of(node)
                .is_some_and(|parent| FRAMES.contains(&parent.kind))
        });
        cx.notify();
        self.frames || self.in_frames
    }
}

impl Render for ScrollBehaviorSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overflow = self
            .frames
            .then(|| labeled("Overflow", self.overflow.element("overflow"), cx));
        let position = self
            .in_frames
            .then(|| labeled("Position", self.position.element("scroll-position"), cx));
        PanelSection::new("Scroll behavior")
            .children(overflow)
            .children(position)
    }
}
