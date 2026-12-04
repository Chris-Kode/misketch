//! The steps line under a reply (DESIGN.md §8, *Steps line*): what the run
//! is doing or did, opening to one row per tool call. It keeps whether it is
//! open itself, collapsed at first.

use gpui::{App, ElementId, IntoElement, Role, Window, div, prelude::*};

use crate::{
    agent::{StepRow, StepState, StepsLine},
    components::button::focus_handle_for,
    icons::Icon,
    theme::{PresenceColor, Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// One reply's steps line.
#[derive(IntoElement)]
pub(super) struct Steps {
    id: ElementId,
    line: StepsLine,
}

impl Steps {
    /// The line saying `line`. `id` tells it from the other lines around it.
    pub(super) fn new(id: impl Into<ElementId>, line: StepsLine) -> Self {
        Self {
            id: id.into(),
            line,
        }
    }
}

impl RenderOnce for Steps {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Steps { id, line } = self;
        let focus = focus_handle_for(&id, window, cx);
        let open_state = window.use_keyed_state((id.clone(), "open"), cx, |_, _| false);
        let can_open = !line.steps.is_empty();
        let open = can_open && *open_state.read(cx);
        let theme = Theme::of(cx);
        let colors = *theme.colors();

        let spoken = format!(
            "{}{}{}",
            line.count.as_deref().unwrap_or_default(),
            line.words,
            line.time.as_deref().unwrap_or_default()
        );
        let header = div()
            .id(id)
            .role(if can_open { Role::Button } else { Role::Label })
            .aria_label(spoken)
            .when(can_open, |this| this.aria_expanded(open))
            .flex()
            .items_center()
            .min_w_0()
            .min_h(metrics::CONTROL_HEIGHT)
            .mx(-metrics::SPACE_1)
            .px(metrics::SPACE_1)
            .rounded(radius::R2)
            .border_1()
            .border_color(gpui::transparent_black())
            .when(can_open, |this| {
                this.track_focus(&focus)
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.surface_hover))
                    .focus_visible(|style| style.focus_ring(theme))
                    .on_click(move |_, _, cx| {
                        open_state.update(cx, |open, cx| {
                            *open = !*open;
                            cx.notify();
                        })
                    })
                    .child(if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    })
            })
            .when(line.working, |this| {
                this.child(
                    div()
                        .flex_none()
                        .mr(metrics::SPACE_1)
                        .size(metrics::AGENT_MARKER)
                        .bg(PresenceColor::Agent.fill()),
                )
            })
            .when_some(line.count, |this, count| {
                this.child(div().flex_none().whitespace_nowrap().child(count))
            })
            // A step's label gives way to its time; a finished line's
            // words are all worth reading, so they wrap.
            .child(
                div()
                    .min_w_0()
                    .when(line.working, |this| this.truncate())
                    .child(line.words),
            )
            .when_some(line.time, |this, time| {
                this.child(div().flex_none().whitespace_nowrap().child(time))
            });

        div()
            .flex()
            .flex_col()
            .min_w_0()
            .type_style(TypeStyle::Label)
            .text_color(colors.text_2)
            .child(header)
            .when(open, |this| {
                this.children(line.steps.into_iter().map(|step| step_row(step, cx)))
                    .when_some(line.spent, |this, spent| this.child(spent))
            })
    }
}

/// A step's state mark, label and duration, with its error under them.
fn step_row(step: StepRow, cx: &App) -> impl IntoElement + use<> {
    let colors = *Theme::of(cx).colors();
    let mark = match step.state {
        StepState::Running => div()
            .size(metrics::AGENT_MARKER)
            .bg(PresenceColor::Agent.fill())
            .into_any_element(),
        StepState::Done => Icon::Check.into_any_element(),
        StepState::Failed => div()
            .text_color(colors.danger)
            .child(Icon::Warning)
            .into_any_element(),
    };
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_1)
                .h(metrics::CONTROL_HEIGHT)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(metrics::ICON)
                        .child(mark),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.text)
                        .child(step.label),
                )
                .child(div().flex_none().child(step.duration)),
        )
        .when_some(step.error, |this, error| {
            this.child(
                div()
                    .pl(metrics::ICON + metrics::SPACE_1)
                    .line_clamp(2)
                    .text_color(colors.danger)
                    .child(error),
            )
        })
}
