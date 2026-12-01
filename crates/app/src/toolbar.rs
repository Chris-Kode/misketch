//! The floating toolbar (DESIGN.md §6, §8): bottom center, 40px tall, one row
//! of tools with hairline dividers between groups. No labels; tooltips only.

use std::rc::Rc;

use gpui::{App, IntoElement, SharedString, Window, div, prelude::*};

use crate::{
    components::IconButton,
    icons::Icon,
    theme::{Theme, ThemeStyled, metrics},
};

/// Every tool. Tools are state machines in the canvas; the toolbar only shows
/// and selects them, through their `tool.*` commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    /// Select and move.
    Move,
    /// Scale layers with their contents.
    Scale,
    /// Draw frames.
    Frame,
    /// Draw sections.
    Section,
    /// Draw rectangles.
    Rectangle,
    /// Draw lines.
    Line,
    /// Draw arrows.
    Arrow,
    /// Draw ellipses.
    Ellipse,
    /// Draw polygons.
    Polygon,
    /// Draw stars.
    Star,
    /// Draw bezier paths.
    Pen,
    /// Draw freehand.
    Pencil,
    /// Add text.
    Text,
    /// Add comments.
    Comment,
    /// Pan the canvas.
    Hand,
}

impl Tool {
    /// Every tool, in toolbar and menu order.
    pub const ALL: [Tool; 15] = [
        Tool::Move,
        Tool::Scale,
        Tool::Frame,
        Tool::Section,
        Tool::Rectangle,
        Tool::Line,
        Tool::Arrow,
        Tool::Ellipse,
        Tool::Polygon,
        Tool::Star,
        Tool::Pen,
        Tool::Pencil,
        Tool::Text,
        Tool::Comment,
        Tool::Hand,
    ];

    /// The tool's name, as its tooltip and command label show it.
    pub fn name(self) -> &'static str {
        match self {
            Tool::Move => "Move",
            Tool::Scale => "Scale",
            Tool::Frame => "Frame",
            Tool::Section => "Section",
            Tool::Rectangle => "Rectangle",
            Tool::Line => "Line",
            Tool::Arrow => "Arrow",
            Tool::Ellipse => "Ellipse",
            Tool::Polygon => "Polygon",
            Tool::Star => "Star",
            Tool::Pen => "Pen",
            Tool::Pencil => "Pencil",
            Tool::Text => "Text",
            Tool::Comment => "Comment",
            Tool::Hand => "Hand",
        }
    }

    /// The tool's icon.
    pub fn icon(self) -> Icon {
        match self {
            Tool::Move => Icon::Move,
            Tool::Scale => Icon::Scale,
            Tool::Frame => Icon::Frame,
            Tool::Section => Icon::Section,
            Tool::Rectangle => Icon::Rectangle,
            Tool::Line => Icon::Line,
            Tool::Arrow => Icon::Arrow,
            Tool::Ellipse => Icon::Ellipse,
            Tool::Polygon => Icon::Polygon,
            Tool::Star => Icon::Star,
            Tool::Pen => Icon::Pen,
            Tool::Pencil => Icon::Pencil,
            Tool::Text => Icon::Text,
            Tool::Comment => Icon::Comment,
            Tool::Hand => Icon::Hand,
        }
    }

    /// The default shortcut, in neutral notation.
    pub fn shortcut(self) -> Option<&'static str> {
        Some(match self {
            Tool::Move => "v",
            Tool::Scale => "k",
            Tool::Frame => "f",
            Tool::Section => "shift-s",
            Tool::Rectangle => "r",
            Tool::Line => "l",
            Tool::Arrow => "shift-l",
            Tool::Ellipse => "o",
            Tool::Pen => "p",
            Tool::Pencil => "shift-p",
            Tool::Text => "t",
            Tool::Comment => "c",
            Tool::Hand => "h",
            Tool::Polygon | Tool::Star => return None,
        })
    }

    /// The command that selects this tool (`tool.rectangle`).
    pub fn command(self) -> SharedString {
        format!("tool.{}", self.name().to_lowercase()).into()
    }

    /// The tool for a `tool.*` command id.
    pub fn from_command(id: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|tool| tool.command() == id)
    }

    /// Whether this tool and `other` share a toolbar slot (shape variants,
    /// frame and section, pen and pencil).
    pub fn shares_slot_with(self, other: Tool) -> bool {
        self.slot() == other.slot()
    }

    /// The toolbar slot that shows this tool: shapes share one slot, as do
    /// frame and section, and pen and pencil.
    fn slot(self) -> Slot {
        match self {
            Tool::Move | Tool::Scale => Slot::Move,
            Tool::Frame | Tool::Section => Slot::Frame,
            Tool::Rectangle
            | Tool::Line
            | Tool::Arrow
            | Tool::Ellipse
            | Tool::Polygon
            | Tool::Star => Slot::Shape,
            Tool::Pen | Tool::Pencil => Slot::Pen,
            Tool::Text => Slot::Text,
            Tool::Comment => Slot::Comment,
            Tool::Hand => Slot::Hand,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Move,
    Frame,
    Shape,
    Pen,
    Text,
    Comment,
    Hand,
}

/// The toolbar's groups, separated by hairlines.
const GROUPS: [&[Slot]; 3] = [
    &[Slot::Move],
    &[Slot::Frame, Slot::Shape, Slot::Pen, Slot::Text],
    &[Slot::Comment, Slot::Hand],
];

/// The toolbar. Each slot shows the last tool used in it; clicking a slot
/// selects that tool, clicking the active slot again offers its variants.
#[derive(IntoElement)]
pub struct Toolbar {
    active: Tool,
    remembered: Vec<Tool>,
    on_select: Option<Rc<dyn Fn(&Tool, &mut Window, &mut App)>>,
    on_variants: Option<Rc<dyn Fn(&Tool, &mut Window, &mut App)>>,
}

impl Toolbar {
    /// A toolbar with `active` selected. `remembered` are the last tools used
    /// in each slot (missing slots show their first tool).
    pub fn new(active: Tool, remembered: impl IntoIterator<Item = Tool>) -> Self {
        Self {
            active,
            remembered: remembered.into_iter().collect(),
            on_select: None,
            on_variants: None,
        }
    }

    /// A toolbar with the move tool active and no handlers (the gallery).
    pub fn preview() -> Self {
        Self::new(Tool::Move, [])
    }

    /// Runs when a tool is chosen.
    pub fn on_select(mut self, handler: impl Fn(&Tool, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// Runs when the active slot is clicked again, to offer its variants.
    pub fn on_variants(mut self, handler: impl Fn(&Tool, &mut Window, &mut App) + 'static) -> Self {
        self.on_variants = Some(Rc::new(handler));
        self
    }

    fn shown(&self, slot: Slot) -> Tool {
        if self.active.slot() == slot {
            return self.active;
        }
        self.remembered
            .iter()
            .copied()
            .find(|tool| tool.slot() == slot)
            .or_else(|| Tool::ALL.into_iter().find(|tool| tool.slot() == slot))
            .unwrap_or(Tool::Move)
    }
}

impl RenderOnce for Toolbar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let inset =
            (metrics::TOOLBAR_HEIGHT - metrics::HIT_TARGET_TOOLBAR) / 2. - metrics::HAIRLINE;
        let mut row = div()
            .flex()
            .items_center()
            .gap(metrics::HAIRLINE)
            .h(metrics::TOOLBAR_HEIGHT)
            .px(inset)
            .floating(theme);
        for (group_index, group) in GROUPS.iter().enumerate() {
            if group_index > 0 {
                row = row.child(
                    div()
                        .mx(metrics::SPACE_1)
                        .w(metrics::HAIRLINE)
                        .h(metrics::ICON)
                        .bg(colors.rule),
                );
            }
            for slot in group.iter() {
                let tool = self.shown(*slot);
                let active = self.active.slot() == *slot;
                let on_select = self.on_select.clone();
                let on_variants = self.on_variants.clone();
                let mut button = IconButton::new(tool.name(), tool.icon(), tool.name())
                    .in_toolbar()
                    .active(active)
                    .on_click(move |_, window, cx| {
                        let handler = if active { &on_variants } else { &on_select };
                        if let Some(handler) = handler {
                            handler(&tool, window, cx);
                        }
                    });
                if let Some(keys) = tool.shortcut() {
                    button = button.shortcut(keys);
                }
                row = row.child(button);
            }
        }
        row
    }
}
