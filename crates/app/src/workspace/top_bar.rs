//! The top bar (DESIGN.md §6): 40px; the live mark, file name and page
//! switcher at the left; the update affordance and the zoom level in mono at
//! the right.

use gpui::{
    App, Context, IntoElement, MouseButton, Role, SharedString, Window, div, prelude::*, relative,
};
use misketch_core::NodeId;
use misketch_editor::{ActorKind, Editor};
use serde_json::json;

use super::Workspace;
use crate::{
    app, commands,
    components::{Button, Mark, Menu, button::focus_handle_for, tooltip::Tooltip},
    icons::Icon,
    keymap::RunCommand,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion, radius},
};

impl Workspace {
    pub(super) fn render_top_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let editor = self.session.read(cx).editor();
        let page = current_page(editor)
            .map(|page| page_name(editor, page))
            .unwrap_or_default();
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
                            .on_mouse_down(MouseButton::Left, app::keep_press)
                            .child(self.render_mark(window, cx)),
                    )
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
                    .child(zoom_control),
            )
    }

    /// The live mark: Claude's anchor is filled while an agent is in the
    /// file. Pressing it opens the welcome page.
    fn render_mark(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = gpui::ElementId::from("mark");
        let focus = focus_handle_for(&id, window, cx);
        let claude_present = self.agent.read(cx).needs_attention()
            || self
                .session
                .read(cx)
                .editor()
                .actors()
                .any(|actor| actor.kind == ActorKind::Agent);
        let name = if claude_present {
            "Welcome · Claude is in the file"
        } else {
            "Welcome"
        };
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(name)
            .track_focus(&focus)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(metrics::HIT_TARGET)
            .rounded(radius::R2)
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .hover(|style| style.bg(colors.surface_hover))
            .focus_visible(|style| style.focus_ring(theme))
            .tooltip(Tooltip::builder(name, None))
            .tooltip_show_delay(motion::TOOLTIP_DELAY)
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(RunCommand::new("app.welcome")), cx)
            })
            .child(Mark::new(metrics::MARK_BAR).claude_present(claude_present))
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
