//! The top bar (DESIGN.md §6): 40px; file name and page switcher at the
//! left; the actor row, share and the zoom level in mono at the right.

use gpui::{App, Context, Entity, IntoElement, SharedString, Window, div, prelude::*, relative};

use super::Workspace;
use crate::{
    actor::{Actor, Avatar},
    app,
    components::{Button, Menu, Select},
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

impl Workspace {
    pub(super) fn render_top_bar(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let page = self.pages[self.page].clone();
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
                .children(self.actors.iter().map(|actor| {
                    let followed = actor.clone();
                    let canvas = self.canvas.clone();
                    div()
                        .id(SharedString::from(format!("actor-{}", actor.name)))
                        .child(Avatar::new(actor).on_click(move |_, _, cx| {
                            let followed = followed.clone();
                            canvas.update(cx, |canvas, cx| canvas.follow(Some(followed), cx))
                        }))
                        .tooltip(crate::components::tooltip::Tooltip::builder(
                            format!("Follow {}", actor.name),
                            None,
                        ))
                        .tooltip_show_delay(crate::theme::motion::TOOLTIP_DELAY)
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

        div()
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
                    .child(div().text_color(colors.text_3).child("/"))
                    .child(page_switcher),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_3)
                    .child(actors)
                    .child(Button::new("share", "Share").on_click(cx.listener(
                        |this, _, window, cx| this.run_command("view.share", window, cx),
                    )))
                    .child(zoom_control),
            )
    }

    fn open_page_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let pages = self.pages.clone();
        let current = self.page;
        let menu = Menu::build(window, cx, move |mut menu| {
            for (index, page) in pages.iter().enumerate() {
                let entity = entity.clone();
                menu = menu
                    .item(page.clone(), move |_, cx| {
                        entity.update(cx, |workspace, cx| {
                            workspace.page = index;
                            cx.notify();
                        })
                    })
                    .checked(index == current);
            }
            let entity = entity.clone();
            menu.separator().item("Create page", move |window, cx| {
                entity.update(cx, |workspace, cx| {
                    workspace.run_command("page.create", window, cx)
                })
            })
        });
        self.page_menu
            .open(menu, None, window, cx, |workspace: &mut Workspace| {
                &mut workspace.page_menu
            });
    }

    fn open_zoom_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let run = move |id: &'static str| {
            let entity = entity.clone();
            move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |workspace, cx| workspace.run_command(id, window, cx))
            }
        };
        let menu = Menu::build(window, cx, move |menu| {
            menu.item("Zoom in", run("view.zoom_in"))
                .shortcut("cmd-=")
                .item("Zoom out", run("view.zoom_out"))
                .shortcut("cmd--")
                .separator()
                .item("Zoom to 100%", run("view.zoom_reset"))
                .shortcut("shift-0")
                .item("Zoom to fit", run("view.zoom_fit"))
                .shortcut("shift-1")
                .item("Zoom to selection", run("view.zoom_selection"))
                .shortcut("shift-2")
                .separator()
                .submenu("Appearance", {
                    let run = run.clone();
                    move |menu| {
                        menu.item("System", run("view.theme_system"))
                            .item("Light", run("view.theme_light"))
                            .item("Dark", run("view.theme_dark"))
                    }
                })
                .item("Show or hide panels", run("view.toggle_panels"))
                .shortcut("cmd-\\")
        });
        self.zoom_menu
            .open(menu, None, window, cx, |workspace: &mut Workspace| {
                &mut workspace.zoom_menu
            });
    }
}

/// The share dialog's list: every actor in the file with their role. The
/// agent has a role like any collaborator (DESIGN.md §2.4).
pub(super) struct ShareList {
    actors: Vec<(Actor, Entity<Select>)>,
}

impl ShareList {
    pub(super) fn new(actors: Vec<Actor>, cx: &mut Context<Self>) -> Self {
        Self {
            actors: actors
                .into_iter()
                .map(|actor| {
                    let role =
                        cx.new(|cx| Select::new(["Editor", "Commenter", "Viewer"], Some(0), cx));
                    (actor, role)
                })
                .collect(),
        }
    }
}

impl Render for ShareList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        div()
            .flex()
            .flex_col()
            .children(self.actors.iter().map(|(actor, role)| {
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .h(metrics::ROW_HEIGHT)
                    .child(Avatar::new(actor))
                    .child(
                        div()
                            .flex_1()
                            .type_style(TypeStyle::Ui)
                            .text_color(colors.text)
                            .child(actor.name.clone()),
                    )
                    .when(actor.is_agent(), |this| {
                        this.child(
                            div()
                                .type_style(TypeStyle::Label)
                                .text_color(colors.text_2)
                                .child("agent"),
                        )
                    })
                    .child(div().w(metrics::SPACE_7 * 2.).child(role.clone()))
            }))
    }
}
