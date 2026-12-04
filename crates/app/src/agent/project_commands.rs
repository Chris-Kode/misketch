//! The *Allow project commands?* dialog (DESIGN.md §8, *Project commands*):
//! what a project folder would run, and the one place it can be allowed.

use gpui::{
    App, AppContext, Context, Entity, IntoElement, Role, SharedString, Window, div, prelude::*,
};
use misketch_agent::ProjectItem;

use super::Agent;
use crate::components::{ButtonKind, Dialog};
use crate::session::Session;
use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics};

/// The line in the Agent tab while something waits (DESIGN.md §10).
pub const NOTICE: &str =
    "Claude is not using this project’s servers and settings until you allow them.";

const EXPLANATION: &str = "These come from files in this project folder. Once allowed, they run on \
     this computer, as you, when you message Claude. Allow them only for a project you trust.";

const NOTHING_WAITING: &str = "Nothing in this project is waiting to be allowed.";

/// The dialog for `session`'s project, as its files are now.
pub fn dialog(session: &Entity<Session>, cx: &mut App) -> Entity<Dialog> {
    let agent = Agent::for_session(session, cx);
    let items = agent.update(cx, |agent, cx| {
        agent.check_project_commands(cx);
        agent.waiting_commands().to_vec()
    });
    if items.is_empty() {
        return cx.new(|cx| {
            Dialog::new("Allow project commands?", cx)
                .body(NOTHING_WAITING)
                .action("Done", ButtonKind::Primary, |_, _| {}, cx)
        });
    }
    let list = cx.new(|_| Items(items.clone()));
    cx.new(|cx| {
        Dialog::new("Allow project commands?", cx)
            .body(EXPLANATION)
            .content(list)
            .action(
                "Allow",
                ButtonKind::Default,
                move |_, cx| {
                    // Exactly what was shown: a file changed since then
                    // keeps waiting.
                    let allowed =
                        agent.update(cx, |agent, cx| agent.allow_project_commands(&items, cx));
                    if let Err(problem) = allowed {
                        crate::workspace::show_error(problem, cx);
                    }
                },
                cx,
            )
            .action("Keep off", ButtonKind::Primary, |_, _| {}, cx)
    })
}

/// The items of the dialog, each with everything it runs.
struct Items(Vec<ProjectItem>);

impl Render for Items {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        div()
            .id("project-commands")
            .flex()
            .flex_col()
            .gap(metrics::SPACE_2)
            .max_h(metrics::DIALOG_LIST_MAX)
            .overflow_y_scroll()
            .children(self.0.iter().map(|item| {
                div()
                    .id(SharedString::from(format!("item-{}", item.name)))
                    .role(Role::ListItem)
                    .aria_label(SharedString::from(format!("{}: {}", item.name, item.runs)))
                    .flex()
                    .flex_col()
                    .flex_none()
                    .child(
                        div()
                            .type_style(TypeStyle::UiStrong)
                            .text_color(colors.text)
                            .child(SharedString::from(item.name.clone())),
                    )
                    .child(
                        div()
                            .type_style(TypeStyle::Label)
                            .text_color(colors.text_2)
                            .child(SharedString::from(item.runs.clone())),
                    )
            }))
    }
}
