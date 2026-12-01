//! The Libraries dialog (DESIGN.md §8 "Libraries"): the projects linked to
//! this file, their state, and the updates waiting from each, which can be
//! accepted all at once or one by one. Linking, unlinking and updating run
//! the `library.*` commands.

use std::collections::HashSet;

use gpui::{
    Context, Entity, IntoElement, PathPromptOptions, SharedString, Subscription, Window, div,
    prelude::*,
};
use misketch_core::{LibraryAsset, LinkedLibraryId};
use serde_json::json;

use super::{Workspace, libraries::Libraries};
use crate::{
    components::{Button, ButtonKind, CheckState, Checkbox, Dialog},
    keymap::RunCommand,
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

impl Workspace {
    /// Opens the Libraries dialog.
    pub(super) fn open_libraries(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.libraries
            .update(cx, |libraries, cx| libraries.refresh(cx));
        let list = cx.new(|cx| LibraryList::new(self.libraries.clone(), cx));
        let workspace = cx.entity();
        let dialog = cx.new(|cx| {
            Dialog::new("Libraries", cx)
                .body("Components, styles and variables of linked projects can be used here and follow their changes.")
                .content(list)
                .action(
                    "Link a library…",
                    ButtonKind::Default,
                    move |_, cx| workspace.update(cx, |workspace, cx| workspace.link_library(cx)),
                    cx,
                )
                .action("Done", ButtonKind::Primary, |_, _| {}, cx)
        });
        self.open_dialog(dialog, window, cx);
    }

    /// Asks for a project folder, links it, and shows the dialog again.
    fn link_library(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Link".into()),
        });
        cx.spawn(async move |workspace, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            workspace
                .update(cx, |workspace, cx| {
                    let path = folder.to_string_lossy().into_owned();
                    workspace.run_editor_command("library.link", json!({ "path": path }), cx);
                })
                .ok();
        })
        .detach();
    }
}

/// The dialog's list of linked libraries.
struct LibraryList {
    libraries: Entity<Libraries>,
    /// The library whose updates are listed.
    reviewing: Option<LinkedLibraryId>,
    /// The updates ticked in that list.
    chosen: HashSet<LibraryAsset>,
    _libraries_changed: Subscription,
}

impl LibraryList {
    fn new(libraries: Entity<Libraries>, cx: &mut Context<Self>) -> Self {
        let changed = cx.observe(&libraries, |_, _, cx| cx.notify());
        Self {
            libraries,
            reviewing: None,
            chosen: HashSet::new(),
            _libraries_changed: changed,
        }
    }

    fn review(&mut self, library: LinkedLibraryId, cx: &mut Context<Self>) {
        self.reviewing = (self.reviewing != Some(library)).then_some(library);
        self.chosen.clear();
        cx.notify();
    }
}

fn dispatch(command: RunCommand, window: &mut Window, cx: &mut gpui::App) {
    window.dispatch_action(Box::new(command), cx)
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

impl Render for LibraryList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let libraries = self.libraries.read(cx).libraries().to_vec();
        if libraries.is_empty() {
            return div()
                .type_style(TypeStyle::Body)
                .text_color(colors.text_2)
                .child("No libraries yet. Link another project to use its components here.")
                .into_any_element();
        }
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        for library in &libraries {
            let id = library.linked.id;
            let details: SharedString = match &library.snapshot {
                Ok(snapshot) => {
                    let assets = snapshot.assets();
                    let count = |wanted: fn(&LibraryAsset) -> bool| {
                        assets.iter().filter(|asset| wanted(&asset.asset)).count()
                    };
                    format!(
                        "{} · {} · {} · {} used · {}",
                        plural(
                            count(|asset| matches!(asset, LibraryAsset::Component(_))),
                            "component",
                            "components"
                        ),
                        plural(
                            count(|asset| matches!(asset, LibraryAsset::Style(_))),
                            "style",
                            "styles"
                        ),
                        plural(
                            count(|asset| matches!(asset, LibraryAsset::Variable(_))),
                            "variable",
                            "variables"
                        ),
                        library.used,
                        library.linked.path
                    )
                    .into()
                }
                Err(_) => format!("Folder not found · {}", library.linked.path).into(),
            };
            let missing = library.snapshot.is_err();
            let updates = library.updates.len();
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .min_h(metrics::ROW_HEIGHT * 2.)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .type_style(TypeStyle::Ui)
                                    .text_color(colors.text)
                                    .truncate()
                                    .child(library.linked.name.clone()),
                            )
                            .child(
                                div()
                                    .type_style(TypeStyle::Label)
                                    .text_color(if missing {
                                        colors.danger
                                    } else {
                                        colors.text_2
                                    })
                                    .truncate()
                                    .child(details),
                            ),
                    )
                    .when(updates > 0, |this| {
                        this.child(
                            Button::new(
                                SharedString::from(format!("updates-{id}")),
                                plural(updates, "update", "updates"),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.review(id, cx))),
                        )
                    })
                    .child(
                        Button::new(SharedString::from(format!("unlink-{id}")), "Unlink")
                            .kind(ButtonKind::Destructive)
                            .on_click(move |_, window, cx| {
                                let unlink = RunCommand::with_arguments(
                                    "library.unlink",
                                    json!({ "library": id }),
                                );
                                dispatch(unlink, window, cx)
                            }),
                    )
                    .into_any_element(),
            );
            if self.reviewing != Some(id) || library.updates.is_empty() {
                continue;
            }
            for update in &library.updates {
                let asset = update.asset;
                let chosen = self.chosen.contains(&asset);
                let label = if update.removed {
                    format!("{} (removed from the library)", update.name)
                } else {
                    update.name.clone()
                };
                rows.push(
                    div()
                        .pl(metrics::SPACE_4)
                        .h(metrics::ROW_HEIGHT)
                        .flex()
                        .items_center()
                        .child(
                            Checkbox::new(
                                SharedString::from(format!("update-{id}-{asset:?}")),
                                if chosen {
                                    CheckState::Checked
                                } else {
                                    CheckState::Unchecked
                                },
                            )
                            .label(label)
                            .disabled(update.removed)
                            .on_toggle(cx.listener(
                                move |this, state: &CheckState, _, cx| {
                                    if *state == CheckState::Checked {
                                        this.chosen.insert(asset);
                                    } else {
                                        this.chosen.remove(&asset);
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .into_any_element(),
                );
            }
            let chosen: Vec<LibraryAsset> = self.chosen.iter().copied().collect();
            rows.push(
                div()
                    .flex()
                    .justify_end()
                    .gap(metrics::SPACE_2)
                    .py(metrics::SPACE_1)
                    .child(
                        Button::new(
                            SharedString::from(format!("update-selected-{id}")),
                            "Update selected",
                        )
                        .disabled(chosen.is_empty())
                        .on_click(move |_, window, cx| {
                            let update = RunCommand::with_arguments(
                                "library.update",
                                json!({ "library": id, "assets": chosen }),
                            );
                            dispatch(update, window, cx)
                        }),
                    )
                    .child(
                        Button::new(SharedString::from(format!("update-all-{id}")), "Update all")
                            .on_click(move |_, window, cx| {
                                let update = RunCommand::with_arguments(
                                    "library.update",
                                    json!({ "library": id }),
                                );
                                dispatch(update, window, cx)
                            }),
                    )
                    .into_any_element(),
            );
        }
        div().flex().flex_col().children(rows).into_any_element()
    }
}
