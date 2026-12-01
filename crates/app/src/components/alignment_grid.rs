//! Alignment grid: the 3×3 square of auto layout alignment. Each cell is a
//! position of the content inside its container; the chosen one shows a
//! bar, the others a dot. With space between, a whole row or column is
//! chosen at once along the flow direction.

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, Window, div, prelude::*};

use crate::theme::{Theme, metrics, radius};

type CellHandler = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;

/// What is chosen in the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridChoice {
    /// One cell: column and row, each 0 to 2.
    Cell(usize, usize),
    /// A whole column (space between, vertical flow), 0 to 2.
    Column(usize),
    /// A whole row (space between, horizontal flow), 0 to 2.
    Row(usize),
}

impl GridChoice {
    fn contains(self, column: usize, row: usize) -> bool {
        match self {
            GridChoice::Cell(c, r) => c == column && r == row,
            GridChoice::Column(c) => c == column,
            GridChoice::Row(r) => r == row,
        }
    }
}

/// The 3×3 alignment grid. `None` means a mixed selection.
#[derive(IntoElement)]
pub struct AlignmentGrid {
    id: ElementId,
    chosen: Option<GridChoice>,
    on_choose: Option<CellHandler>,
}

impl AlignmentGrid {
    /// A grid showing `chosen`.
    pub fn new(id: impl Into<ElementId>, chosen: Option<GridChoice>) -> Self {
        Self {
            id: id.into(),
            chosen,
            on_choose: None,
        }
    }

    /// Called with the column and row of the cell the person clicked.
    pub fn on_choose(
        mut self,
        handler: impl Fn(usize, usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_choose = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for AlignmentGrid {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let rows = (0..3).map(|row| {
            div().flex().flex_1().children((0..3).map(|column| {
                let chosen = self
                    .chosen
                    .is_some_and(|choice| choice.contains(column, row));
                let on_choose = self.on_choose.clone();
                div()
                    .id(column + row * 3)
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .rounded(radius::R1)
                    .hover(|style| style.bg(colors.surface_hover))
                    .on_click(move |_, window, cx| {
                        if let Some(handler) = &on_choose {
                            handler(column, row, window, cx);
                        }
                    })
                    .child(if chosen {
                        div()
                            .w(metrics::SPACE_2)
                            .h(metrics::SPACE_2)
                            .rounded(radius::R0)
                            .bg(colors.text)
                    } else {
                        div().size(metrics::FOCUS_RING).bg(colors.text_3)
                    })
            }))
        });
        div()
            .id(self.id)
            .flex()
            .flex_col()
            .flex_none()
            .size(metrics::HIT_TARGET * 3.)
            .p(metrics::HAIRLINE)
            .rounded(radius::R2)
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.rule)
            .children(rows)
    }
}
