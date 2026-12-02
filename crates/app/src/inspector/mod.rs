//! The inspector's sections and the machinery they share.
//!
//! Each section is a small view in its own file under [`sections`]: it is
//! given the [`Edits`] to change the file with, declares its properties and
//! controls once ([`bind`]), and on every refresh is shown an
//! [`Inspection`] (your selection plus who else is changing what) and says
//! whether it applies. The panel (`workspace/inspector.rs`) only lists
//! sections in order, so adding one (local styles, variables) is adding a
//! file and a line.

pub mod bind;
pub mod color;
#[cfg(debug_assertions)]
pub mod demo;
pub mod edits;
pub mod gallery;
pub mod presence;
pub mod sections;
pub mod selection;
pub mod variable_picker;
pub mod variables_dialog;

use gpui::{AnyView, App, AppContext, Context, Entity, Render, Window};

pub use edits::{Edits, LinkedAssets, Write};
pub use presence::Holders;
pub use selection::{Selection, Shared};

/// The text selected while a text layer is edited in place, in character
/// indices (as `text.set_style` takes them). While there is one, the Text
/// section shows and styles that range instead of the whole layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextRange {
    /// The text layer being edited.
    pub layer: misketch_core::NodeId,
    /// First selected character.
    pub start: usize,
    /// One past the last selected character; equal to `start` at a caret.
    pub end: usize,
}

impl TextRange {
    /// The range as byte offsets into `characters` (clamped to its end).
    pub fn bytes(&self, characters: &str) -> std::ops::Range<usize> {
        let offset = |index: usize| {
            characters
                .char_indices()
                .nth(index)
                .map_or(characters.len(), |(byte, _)| byte)
        };
        offset(self.start)..offset(self.end.max(self.start))
    }
}

/// What the inspector is showing right now.
#[derive(Clone)]
pub struct Inspection {
    /// Your selection.
    pub selection: Selection,
    /// Who else is changing which of its properties.
    pub holders: Holders,
}

/// One section of the inspector.
pub trait Section: Render + Sized + 'static {
    /// Builds the section's controls.
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self;

    /// Brings the section up to date with `inspection` and answers whether
    /// it applies (shown) or not (hidden). Called on every change to the
    /// file, the selection or presence; touch widgets only when what they
    /// show changed.
    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool;

    /// Brings up to date only what visibly follows a canvas drag, for
    /// sections kept current during drags ([`SectionSlot::live`]); the
    /// full [`Section::show`] follows when the drag ends. Defaults to
    /// `show`.
    fn show_live(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.show(inspection, window, cx)
    }
}

type ShowSection = dyn Fn(&Inspection, &mut Window, &mut App) -> bool;

/// A section, type-erased so the panel can hold a list of them.
pub struct SectionSlot {
    view: AnyView,
    show: Box<ShowSection>,
    show_live: Box<ShowSection>,
    visible: bool,
    live: bool,
}

impl SectionSlot {
    /// Builds the section `S`.
    pub fn new<S: Section>(edits: &Edits, window: &mut Window, cx: &mut App) -> Self {
        let section: Entity<S> = cx.new(|cx| S::new(edits, window, cx));
        let (target, live_target) = (section.clone(), section.clone());
        Self {
            view: section.into(),
            show: Box::new(move |inspection, window, cx| {
                target.update(cx, |section, cx| section.show(inspection, window, cx))
            }),
            show_live: Box::new(move |inspection, window, cx| {
                live_target.update(cx, |section, cx| section.show_live(inspection, window, cx))
            }),
            visible: false,
            live: false,
        }
    }

    /// Keeps the section current during canvas drags, when the panel
    /// updates only such sections (their numbers visibly follow the drag)
    /// and catches the others up when the drag ends.
    pub fn live(mut self) -> Self {
        self.live = true;
        self
    }

    /// Refreshes during a canvas drag: live sections bring up to date
    /// what follows the drag; the others wait for the drag to end.
    pub fn show_during_drag(&mut self, inspection: &Inspection, window: &mut Window, cx: &mut App) {
        if self.live {
            self.visible = (self.show_live)(inspection, window, cx);
        }
    }

    /// Refreshes the section for `inspection`.
    pub fn show(&mut self, inspection: &Inspection, window: &mut Window, cx: &mut App) {
        self.visible = (self.show)(inspection, window, cx);
    }

    /// The section's view, if it applies to what is inspected.
    pub fn view(&self) -> Option<AnyView> {
        self.visible.then(|| self.view.clone())
    }
}
