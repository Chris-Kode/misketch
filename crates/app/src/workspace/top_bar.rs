//! The top bar (DESIGN.md §6): 40px; file name and page switcher at the
//! left; the actor row, share and the zoom level in mono at the right.

use gpui::{
    App, Context, Entity, IntoElement, MouseButton, SharedString, Subscription, Window, div,
    prelude::*, relative,
};
use misketch_core::NodeId;
use misketch_editor::{AGENT_NAME, ActorId, ActorKind, Editor, Role};
use serde_json::json;

use super::Workspace;
use crate::{
    actor::{Actor, Avatar},
    agent::Agent,
    app, commands,
    components::{Button, IconButton, Menu, Select, select::SelectEvent, tooltip::Tooltip},
    icons::Icon,
    keymap::RunCommand,
    session::{Session, SessionEvent},
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion, radius},
};

impl Workspace {
    pub(super) fn render_top_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let agent = Agent::for_session(&self.session, cx);
        let editor = self.session.read(cx).editor();
        let you = editor.you();
        let page = current_page(editor)
            .map(|page| page_name(editor, page))
            .unwrap_or_default();
        // Everyone in the file (DESIGN.md §6): the people in join order,
        // then one Claude per working thread in the order its thread
        // started, named by its thread. Everyone but you can be followed.
        let humans = editor
            .actors()
            .filter(|actor| actor.kind == ActorKind::Human)
            .map(|actor| {
                let shown = Actor::from_editor(actor);
                let tooltip = if actor.id == you {
                    format!("{} (you)", shown.name)
                } else {
                    format!("Follow {}", shown.name)
                };
                (actor.id, shown, tooltip)
            });
        let agents = agent.read(cx).agent_actors().into_iter().map(|agent| {
            let tooltip = match agent.thread {
                Some((_, title)) => format!("Follow {AGENT_NAME}: {title}"),
                None => format!("Follow {AGENT_NAME}"),
            };
            (agent.actor, Actor::agent(AGENT_NAME), tooltip)
        });
        let everyone: Vec<(ActorId, Actor, String)> = humans.chain(agents).collect();
        let zoom = self.zoom_label(cx);

        let page_switcher = div()
            .relative()
            .child(
                div()
                    .id("page-switcher")
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_1)
                    .h(metrics::CONTROL_HEIGHT)
                    .pl(metrics::SPACE_2)
                    .pr(metrics::SPACE_1)
                    .rounded(radius::R2)
                    .text_color(colors.text_2)
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.surface_hover).text_color(colors.text))
                    .when(self.page_menu.is_open(), |this| {
                        this.bg(colors.surface_active).text_color(colors.text)
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.open_page_menu(window, cx)))
                    .child(page)
                    .child(Icon::ChevronDown.element()),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(relative(1.))
                    .mt(metrics::SPACE_1)
                    .children(
                        self.page_menu
                            .render(cx, |workspace: &mut Workspace| &mut workspace.page_menu),
                    ),
            );

        let actors =
            div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_1)
                .children(everyone.into_iter().map(|(id, actor, tooltip)| {
                    let follow = RunCommand::with_arguments("view.follow", json!({ "actor": id }));
                    let avatar = if id == you {
                        Avatar::new(&actor)
                    } else {
                        Avatar::new(&actor).on_click(move |_, window, cx| {
                            window.dispatch_action(Box::new(follow.clone()), cx)
                        })
                    };
                    div()
                        .id(SharedString::from(format!("actor-{id}")))
                        .child(avatar)
                        .tooltip(Tooltip::builder(tooltip, None))
                        .tooltip_show_delay(motion::TOOLTIP_DELAY)
                }));

        let zoom_control = div()
            .relative()
            .child(
                div()
                    .id("zoom")
                    .flex()
                    .items_center()
                    .h(metrics::CONTROL_HEIGHT)
                    .px(metrics::SPACE_2)
                    .rounded(radius::R2)
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.surface_hover).text_color(colors.text))
                    .when(self.zoom_menu.is_open(), |this| {
                        this.bg(colors.surface_active).text_color(colors.text)
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.open_zoom_menu(window, cx)))
                    .child(zoom),
            )
            .child(
                div()
                    .absolute()
                    .right_0()
                    .top(relative(1.))
                    .mt(metrics::SPACE_1)
                    .children(
                        self.zoom_menu
                            .render(cx, |workspace: &mut Workspace| &mut workspace.zoom_menu),
                    ),
            );

        app::movable_title_bar(div(), window, cx)
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(metrics::TOP_BAR_HEIGHT)
            .pl(metrics::PANEL_PADDING + app::title_bar_inset())
            .pr(metrics::SPACE_2)
            .bg(colors.surface)
            .border_b(metrics::HAIRLINE)
            .border_color(colors.rule)
            .type_style(TypeStyle::Ui)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .min_w_0()
                    .child(
                        div()
                            .type_style(TypeStyle::UiStrong)
                            .text_color(colors.text)
                            .truncate()
                            .child(self.project.clone()),
                    )
                    .children(self.render_save_error(cx))
                    .child(div().text_color(colors.text_3).child("/"))
                    .child(
                        div()
                            .on_mouse_down(MouseButton::Left, app::keep_press)
                            .child(page_switcher),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_3)
                    .on_mouse_down(MouseButton::Left, app::keep_press)
                    .children(self.render_update(cx))
                    .child(actors)
                    .child(
                        div()
                            .relative()
                            .child(
                                IconButton::new("comments", Icon::Comment, "Comments")
                                    .active(self.comments.is_some())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run_command("comments.list", window, cx)
                                    })),
                            )
                            .children(self.comments.as_ref().map(|(list, _)| {
                                div()
                                    .absolute()
                                    .right_0()
                                    .top(relative(1.))
                                    .mt(metrics::SPACE_1)
                                    .child(gpui::deferred(list.clone()).with_priority(1))
                            })),
                    )
                    .child(Button::new("share", "Share").on_click(cx.listener(
                        |this, _, window, cx| this.run_command("view.share", window, cx),
                    )))
                    .child(zoom_control),
            )
    }

    /// The update affordance: progress or an answer in `--text-2`, an error
    /// in `--danger`, and a quiet button to restart when a version is ready.
    fn render_update(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let colors = *Theme::of(cx).colors();
        let updates = crate::updates::Updates::entity(cx);
        let state = updates.read(cx).state().clone();
        let message = state.message()?;
        Some(match state {
            crate::updates::UpdateState::Ready(_) => Button::new("restart-to-update", message)
                .kind(crate::components::ButtonKind::Quiet)
                .on_click(move |_, _, cx| updates.update(cx, |updates, cx| updates.restart(cx)))
                .into_any_element(),
            crate::updates::UpdateState::Failed(_) => div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_1)
                .text_color(colors.danger)
                .child(Icon::Error.element())
                .child(message)
                .into_any_element(),
            _ => div()
                .text_color(colors.text_2)
                .child(message)
                .into_any_element(),
        })
    }

    /// A warning mark beside the project name while the last save failed;
    /// its tooltip says why and what to do.
    fn render_save_error(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let message = self.session.read(cx).save_error()?.to_string();
        let colors = Theme::of(cx).colors();
        Some(
            div()
                .id("save-error")
                .flex()
                .items_center()
                .text_color(colors.warning)
                .child(Icon::Warning.element())
                .tooltip(Tooltip::builder(format!("Not saved. {message}"), None))
                .tooltip_show_delay(motion::TOOLTIP_DELAY)
                .into_any_element(),
        )
    }

    /// The page switcher's menu: every page (the current one checked), then
    /// the page commands for the current page.
    fn open_page_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.session.read(cx).editor();
        let pages: Vec<(NodeId, SharedString)> = editor
            .document()
            .canvas_pages()
            .into_iter()
            .map(|page| (page, page_name(editor, page)))
            .collect();
        let current = current_page(editor);
        let position = pages.iter().position(|(page, _)| Some(*page) == current);
        let catalog = commands::catalog(editor, cx);
        let entity = cx.entity();
        let menu = Menu::build(window, cx, move |mut menu| {
            for (page, name) in &pages {
                let switch = RunCommand::with_arguments("page.switch", json!({ "page": page }));
                menu = menu
                    .item(name.clone(), dispatch(switch))
                    .checked(Some(*page) == current);
            }
            menu = menu.separator();
            if let Some(create) = commands::find(&catalog, "page.create", &json!({})) {
                menu = menu.command(create);
            }
            let entity = entity.clone();
            // Deferred so the menu restores focus first and the dialog's
            // field keeps it.
            menu = menu.item("Rename page…", move |window, cx| {
                let entity = entity.clone();
                window.defer(cx, move |window, cx| {
                    entity.update(cx, |workspace, cx| workspace.open_rename_page(window, cx))
                })
            });
            if let Some(duplicate) = commands::find(&catalog, "page.duplicate", &json!({})) {
                menu = menu.command(duplicate);
            }
            let last = pages.len().saturating_sub(1);
            for (label, target) in [
                (
                    "Move page up",
                    position.and_then(|index| index.checked_sub(1)),
                ),
                (
                    "Move page down",
                    position
                        .filter(|&index| index < last)
                        .map(|index| index + 1),
                ),
            ] {
                let index = target.unwrap_or_default();
                let move_page = RunCommand::with_arguments("page.move", json!({ "index": index }));
                menu = menu
                    .item(label, dispatch(move_page))
                    .disabled(target.is_none());
            }
            if let Some(delete) = commands::find(&catalog, "page.delete", &json!({})) {
                // A file keeps at least one page.
                let only_page = pages.len() < 2;
                menu = menu
                    .separator()
                    .command(delete)
                    .disabled(only_page || !delete.enabled);
            }
            menu
        });
        self.page_menu
            .open(menu, None, window, cx, |workspace: &mut Workspace| {
                &mut workspace.page_menu
            });
    }

    /// Asks for a new name for the current page and renames it on Enter or
    /// "Rename".
    fn open_rename_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.session.read(cx).editor();
        let Some(page) = current_page(editor) else {
            return;
        };
        let name = page_name(editor, page).to_string();
        self.ask_for_name(
            "Rename page",
            "Rename",
            name,
            move |name, window, cx| {
                let rename = RunCommand::with_arguments(
                    "page.rename",
                    json!({ "page": page, "name": name }),
                );
                window.dispatch_action(Box::new(rename), cx);
            },
            window,
            cx,
        );
    }

    /// The zoom level's menu: the view commands with their shortcuts.
    fn open_zoom_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let catalog = commands::catalog(self.session.read(cx).editor(), cx);
        let menu = Menu::build(window, cx, move |menu| {
            let entry = |menu: Menu, id: &str, arguments: serde_json::Value| match commands::find(
                &catalog, id, &arguments,
            ) {
                Some(command) => menu.command(command),
                None => menu,
            };
            let mut menu = entry(menu, "view.zoom_in", json!({}));
            menu = entry(menu, "view.zoom_out", json!({})).separator();
            for id in [
                "view.zoom_to_100",
                "view.zoom_to_fit",
                "view.zoom_to_selection",
            ] {
                menu = entry(menu, id, json!({}));
            }
            let themes: Vec<_> = ["system", "light", "dark"]
                .into_iter()
                .filter_map(|theme| {
                    commands::find(&catalog, "theme.set", &json!({ "theme": theme }))
                })
                .cloned()
                .collect();
            menu = menu.separator().submenu("Appearance", move |mut menu| {
                for theme in &themes {
                    menu = menu.command(theme);
                }
                menu
            });
            entry(menu, "panels.toggle", json!({}))
        });
        self.zoom_menu
            .open(menu, None, window, cx, |workspace: &mut Workspace| {
                &mut workspace.zoom_menu
            });
    }
}

/// The page you are looking at.
fn current_page(editor: &Editor) -> Option<NodeId> {
    editor.actor(editor.you()).map(|you| you.page)
}

fn page_name(editor: &Editor, page: NodeId) -> SharedString {
    editor
        .document()
        .node(page)
        .map(|node| SharedString::from(node.name.clone()))
        .unwrap_or_default()
}

/// A menu handler that runs `command` through the window's handler.
fn dispatch(command: RunCommand) -> impl Fn(&mut Window, &mut App) + 'static {
    move |window, cx| window.dispatch_action(Box::new(command.clone()), cx)
}

/// The share dialog's list: everyone in the file with their role. People
/// change through `actor.set_role`; Claude is listed once, whether or not a
/// thread works, with the one role every agent actor has, which changes
/// through `agent.set_role` (DESIGN.md §2.4, §8 *Share dialog*). Your own
/// role shows as text.
pub(super) struct ShareList {
    session: Entity<Session>,
    rows: Vec<ShareRow>,
    _session_events: Subscription,
}

struct ShareRow {
    actor: Actor,
    role: Role,
    is_you: bool,
    select: Entity<Select>,
    _changes: Subscription,
}

/// The roles in the order the select lists them.
const ROLES: [(Role, &str, &str); 3] = [
    (Role::Editor, "Editor", "editor"),
    (Role::Commenter, "Commenter", "commenter"),
    (Role::Viewer, "Viewer", "viewer"),
];

/// Where `role` is in [`ROLES`].
fn role_index(role: Role) -> Option<usize> {
    ROLES.iter().position(|(candidate, ..)| *candidate == role)
}

/// Whose role a row sets.
#[derive(Clone, Copy)]
enum RoleHolder {
    /// One person.
    Person(ActorId),
    /// Every agent actor, now and later.
    Agents,
}

impl RoleHolder {
    /// The command that gives this holder `role` (`editor`, `commenter`,
    /// `viewer`).
    fn set_role(self, role: &str) -> RunCommand {
        match self {
            RoleHolder::Person(actor) => RunCommand::with_arguments(
                "actor.set_role",
                json!({ "actor": actor, "role": role }),
            ),
            RoleHolder::Agents => {
                RunCommand::with_arguments("agent.set_role", json!({ "role": role }))
            }
        }
    }
}

impl ShareList {
    pub(super) fn new(
        session: Entity<Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let session_events = cx.subscribe_in(&session, window, |this, _, event, window, cx| {
            if matches!(event, SessionEvent::Actor(_)) {
                this.refresh(window, cx);
            }
        });
        let mut list = Self {
            session,
            rows: Vec::new(),
            _session_events: session_events,
        };
        list.rebuild(window, cx);
        list
    }

    /// The rows as the file has them now: each person with their role, then
    /// Claude with the agents' role.
    fn current(editor: &Editor) -> Vec<(RoleHolder, Actor, Role)> {
        editor
            .actors()
            .filter(|actor| actor.kind == ActorKind::Human)
            .map(|actor| {
                (
                    RoleHolder::Person(actor.id),
                    Actor::from_editor(actor),
                    actor.role,
                )
            })
            .chain(std::iter::once((
                RoleHolder::Agents,
                Actor::agent(AGENT_NAME),
                editor.agent_role(),
            )))
            .collect()
    }

    /// Follows the file: new roles show in the rows' selects, kept as they
    /// are so a focused select keeps focus; someone joining or leaving
    /// rebuilds the rows.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = Self::current(self.session.read(cx).editor());
        let same_people = current.len() == self.rows.len()
            && current
                .iter()
                .zip(&self.rows)
                .all(|((_, actor, _), row)| *actor == row.actor);
        if !same_people {
            self.rebuild(window, cx);
            return;
        }
        for ((_, _, role), row) in current.into_iter().zip(&mut self.rows) {
            if row.role != role {
                row.role = role;
                row.select
                    .update(cx, |select, cx| select.set_selected(role_index(role), cx));
                cx.notify();
            }
        }
    }

    fn rebuild(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.session.read(cx).editor();
        let you = editor.you();
        let rows = Self::current(editor);
        self.rows = rows
            .into_iter()
            .map(|(holder, actor, role)| {
                let index = role_index(role);
                let select =
                    cx.new(|cx| Select::new(ROLES.iter().map(|(_, label, _)| *label), index, cx));
                let changes = cx.subscribe_in(&select, window, move |_, _, event, window, cx| {
                    let SelectEvent::Changed(index) = event;
                    let set_role = holder.set_role(ROLES[*index].2);
                    window.dispatch_action(Box::new(set_role), cx);
                });
                ShareRow {
                    actor,
                    role,
                    is_you: matches!(holder, RoleHolder::Person(id) if id == you),
                    select,
                    _changes: changes,
                }
            })
            .collect();
        cx.notify();
    }
}

impl Render for ShareList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        div()
            .flex()
            .flex_col()
            .children(self.rows.iter().map(|row| {
                let role_label = ROLES
                    .iter()
                    .find(|(role, ..)| *role == row.role)
                    .map_or("", |(_, label, _)| *label);
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .h(metrics::ROW_HEIGHT)
                    .child(Avatar::new(&row.actor))
                    .child(
                        div()
                            .flex_1()
                            .type_style(TypeStyle::Ui)
                            .text_color(colors.text)
                            .child(row.actor.name.clone()),
                    )
                    .when(row.actor.is_agent(), |this| {
                        this.child(
                            div()
                                .type_style(TypeStyle::Label)
                                .text_color(colors.text_2)
                                .child("agent"),
                        )
                    })
                    .child(div().w(metrics::SPACE_7 * 2.).map(|this| {
                        if row.is_you {
                            this.px(metrics::SPACE_2)
                                .type_style(TypeStyle::Ui)
                                .text_color(colors.text_2)
                                .child(role_label)
                        } else {
                            this.child(row.select.clone())
                        }
                    }))
            }))
    }
}
