//! The MCP servers dialog (FEATURES.md §11): the servers Claude Code gets in
//! this project (the project's `.mcp.json`) and in every project (the app's
//! list), with their status in the current conversation, and a form to add,
//! edit or remove stdio and HTTP servers.

use std::collections::BTreeMap;
use std::path::PathBuf;

use gpui::{
    App, AppContext, Context, Entity, IntoElement, SharedString, Subscription, Window, div,
    prelude::*,
};
use misketch_agent::{McpConfigFile, McpServerConfig};

use super::Agent;
use crate::components::select::SelectEvent;
use crate::components::{Button, ButtonKind, Dialog, Select, TextInput};
use crate::keymap::RunCommand;
use crate::session::Session;
use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics, radius};

/// The dialog for `session`'s project, ready for the workspace to open.
pub fn dialog(session: &Entity<Session>, window: &mut Window, cx: &mut App) -> Entity<Dialog> {
    let agent = Agent::for_session(session, cx);
    let project = session.read(cx).folder().to_owned();
    let content = cx.new(|cx| McpSettings::new(agent, project, window, cx));
    cx.new(|cx| {
        Dialog::new("MCP servers", cx).content(content).action(
            "Done",
            ButtonKind::Primary,
            |_, _| {},
            cx,
        )
    })
}

/// Which list a server is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    /// The project's `.mcp.json`.
    Project,
    /// The app's list, for every project.
    App,
}

impl Scope {
    const ALL: [Scope; 2] = [Scope::Project, Scope::App];

    fn label(self) -> &'static str {
        match self {
            Scope::Project => "This project",
            Scope::App => "Every project",
        }
    }
}

const KINDS: [&str; 2] = ["Local command (stdio)", "Remote (HTTP)"];

struct McpSettings {
    agent: Entity<Agent>,
    project: PathBuf,
    form: Option<Form>,
    problem: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// Adding or editing one server.
struct Form {
    /// The server being edited, to replace it if its name or scope changes.
    editing: Option<(Scope, String)>,
    scope: Entity<Select>,
    scope_choice: Scope,
    kind: Entity<Select>,
    is_http: bool,
    name: Entity<TextInput>,
    /// Command, or URL.
    target: Entity<TextInput>,
    /// Arguments, or headers.
    details: Entity<TextInput>,
    /// Environment variables (stdio only).
    env: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
}

impl McpSettings {
    fn new(agent: Entity<Agent>, project: PathBuf, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let refresh = cx.observe(&agent, |_, _, cx| cx.notify());
        Self {
            agent,
            project,
            form: None,
            problem: None,
            _subscriptions: vec![refresh],
        }
    }

    fn file(&self, scope: Scope) -> McpConfigFile {
        match scope {
            Scope::Project => McpConfigFile::project(&self.project),
            Scope::App => McpConfigFile::app(),
        }
    }

    fn open_form(
        &mut self,
        existing: Option<(Scope, String, McpServerConfig)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = |text: String,
                     placeholder: &'static str,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut input = TextInput::new(window, cx);
                input.set_placeholder(placeholder);
                input.set_text(text, cx);
                input
            })
        };
        let (scope_choice, name, config) = match existing.clone() {
            Some((scope, name, config)) => (scope, name, Some(config)),
            None => (Scope::Project, String::new(), None),
        };
        let (is_http, target, details, env) = match &config {
            Some(McpServerConfig::Http { url, headers }) => (
                true,
                url.clone(),
                join_pairs(headers, ": ", "; "),
                String::new(),
            ),
            Some(McpServerConfig::Stdio { command, args, env }) => (
                false,
                command.clone(),
                join_arguments(args),
                join_pairs(env, "=", " "),
            ),
            _ => (false, String::new(), String::new(), String::new()),
        };
        let scope_index = Scope::ALL.iter().position(|scope| *scope == scope_choice);
        let scope = cx.new(|cx| Select::new(Scope::ALL.map(Scope::label), scope_index, cx));
        let kind = cx.new(|cx| Select::new(KINDS, Some(usize::from(is_http)), cx));
        let scope_changed = cx.subscribe(&scope, |this, _, event: &SelectEvent, cx| {
            let SelectEvent::Changed(index) = *event;
            if let Some(form) = this.form.as_mut() {
                form.scope_choice = Scope::ALL[index];
            }
            cx.notify();
        });
        let kind_changed = cx.subscribe(&kind, |this, _, event: &SelectEvent, cx| {
            let SelectEvent::Changed(index) = *event;
            if let Some(form) = this.form.as_mut() {
                form.is_http = index == 1;
            }
            cx.notify();
        });
        self.form = Some(Form {
            editing: existing.map(|(scope, name, _)| (scope, name)),
            scope,
            scope_choice,
            kind,
            is_http,
            name: input(name, "Name, such as figma", window, cx),
            target: input(target, "", window, cx),
            details: input(details, "", window, cx),
            env: input(env, "KEY=value", window, cx),
            _subscriptions: vec![scope_changed, kind_changed],
        });
        self.problem = None;
        cx.notify();
    }

    fn save_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let read = |input: &Entity<TextInput>| input.read(cx).text().trim().to_owned();
        let name = read(&form.name);
        let target = read(&form.target);
        if target.is_empty() {
            self.problem = Some(if form.is_http {
                "Give the server's URL.".to_owned()
            } else {
                "Give the command that starts the server.".to_owned()
            });
            cx.notify();
            return;
        }
        let config = if form.is_http {
            McpServerConfig::Http {
                url: target,
                headers: split_pairs(&read(&form.details), ':', ';'),
            }
        } else {
            McpServerConfig::Stdio {
                command: target,
                args: split_arguments(&read(&form.details)),
                env: split_pairs(&read(&form.env), '=', ' '),
            }
        };
        let scope = form.scope_choice;
        let replaced = form.editing.clone();
        let saved = name.clone();
        let result = self
            .file(scope)
            .set(&name, &config)
            .and_then(|()| match replaced {
                Some((old_scope, old_name)) if old_scope != scope || old_name != name => {
                    self.file(old_scope).remove(&old_name)
                }
                _ => Ok(()),
            });
        match result {
            Ok(()) => {
                self.form = None;
                self.problem = None;
                if scope == Scope::Project {
                    self.allow_own(&saved, cx);
                } else {
                    self.agent
                        .update(cx, |agent, cx| agent.check_project_commands(cx));
                }
            }
            Err(error) => self.problem = Some(error.to_string()),
        }
        cx.notify();
    }

    /// Allows the project server `name` you just wrote here: you have seen
    /// all of it.
    fn allow_own(&mut self, name: &str, cx: &mut Context<Self>) {
        let allowed = self.agent.update(cx, |agent, cx| {
            agent.check_project_commands(cx);
            let own: Vec<_> = agent
                .waiting_commands()
                .iter()
                .filter(|item| item.name == name)
                .cloned()
                .collect();
            agent.allow_project_commands(&own, cx)
        });
        self.problem = allowed.err();
    }

    fn remove(&mut self, scope: Scope, name: &str, cx: &mut Context<Self>) {
        self.problem = self
            .file(scope)
            .remove(name)
            .err()
            .map(|error| error.to_string());
        self.agent
            .update(cx, |agent, cx| agent.check_project_commands(cx));
        cx.notify();
    }

    fn add_misketch(&mut self, cx: &mut Context<Self>) {
        let misketch = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("misketch"));
        self.problem = McpConfigFile::project(&self.project)
            .add_misketch(&misketch)
            .err()
            .map(|error| error.to_string());
        cx.notify();
    }

    fn render_scope(&self, scope: Scope, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let servers = self.file(scope).servers();
        let statuses = self.agent.read(cx).mcp_servers().to_vec();
        let waiting: Vec<String> = self
            .agent
            .read(cx)
            .waiting_commands()
            .iter()
            .map(|item| item.name.clone())
            .collect();
        let heading = match scope {
            Scope::Project => "This project · .mcp.json",
            Scope::App => "Every project",
        };
        let mut section = div().flex().flex_col().child(
            div()
                .type_style(TypeStyle::UiStrong)
                .text_color(colors.text)
                .h(metrics::ROW_HEIGHT)
                .flex()
                .items_center()
                .child(heading),
        );
        let servers = match servers {
            Ok(servers) => servers,
            Err(error) => {
                return section.child(
                    div()
                        .type_style(TypeStyle::Body)
                        .text_color(colors.danger)
                        .child(error.to_string()),
                );
            }
        };
        if servers.is_empty() {
            section = section.child(
                div()
                    .type_style(TypeStyle::Body)
                    .text_color(colors.text_2)
                    .child("No servers"),
            );
        }
        for (index, (name, config)) in servers.into_iter().enumerate() {
            let kind = match &config {
                McpServerConfig::Stdio { .. } => "stdio".to_owned(),
                McpServerConfig::Http { .. } => "http".to_owned(),
                McpServerConfig::Other(value) => value
                    .get("type")
                    .and_then(|kind| kind.as_str())
                    .unwrap_or("other")
                    .to_owned(),
            };
            // The project's own misketch entry is for Claude Code started by
            // hand; in this window, Claude reaches the window instead.
            let off = scope == Scope::Project && waiting.contains(&name);
            let status = if scope == Scope::Project && name == misketch_agent::MISKETCH_SERVER {
                "this window instead".to_owned()
            } else if off {
                "not allowed".to_owned()
            } else {
                statuses
                    .iter()
                    .find(|status| status.name == name)
                    .map(|status| status.status.clone())
                    .unwrap_or_else(|| "not started".to_owned())
            };
            let failed = status == "failed";
            let editable = !matches!(config, McpServerConfig::Other(_));
            let edit_name = name.clone();
            let remove_name = name.clone();
            let id = SharedString::from(format!("{scope:?}-{index}"));
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .h(metrics::ROW_HEIGHT)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .type_style(TypeStyle::Ui)
                            .text_color(colors.text)
                            .child(name),
                    )
                    .child(
                        div()
                            .type_style(TypeStyle::Label)
                            .text_color(colors.text_3)
                            .child(kind),
                    )
                    .child(
                        div()
                            .type_style(TypeStyle::Label)
                            .text_color(if failed { colors.danger } else { colors.text_2 })
                            .child(status),
                    )
                    .when(off, |this| {
                        this.child(
                            Button::new(SharedString::from(format!("{id}-review")), "Review…")
                                .kind(ButtonKind::Quiet)
                                .on_click(|_, window, cx| {
                                    let review = RunCommand::new("mcp.review");
                                    window.dispatch_action(Box::new(review), cx);
                                }),
                        )
                    })
                    .when(editable, |this| {
                        this.child(
                            Button::new(SharedString::from(format!("{id}-edit")), "Edit")
                                .kind(ButtonKind::Quiet)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let found =
                                        this.file(scope).servers().ok().and_then(|servers| {
                                            servers.into_iter().find(|(name, _)| *name == edit_name)
                                        });
                                    if let Some((name, config)) = found {
                                        this.open_form(Some((scope, name, config)), window, cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        Button::new(SharedString::from(format!("{id}-remove")), "Remove")
                            .kind(ButtonKind::Quiet)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove(scope, &remove_name, cx)
                            })),
                    ),
            );
        }
        section
    }

    fn render_form(&self, form: &Form, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let (target_label, details_label) = if form.is_http {
            ("URL", "Headers")
        } else {
            ("Command", "Arguments")
        };
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_2)
            .pt(metrics::SPACE_3)
            .border_t_1()
            .border_color(colors.rule)
            .child(labelled("Name", input_box(&form.name, cx), cx))
            .child(labelled("Kind", div().child(form.kind.clone()), cx))
            .child(labelled("Used in", div().child(form.scope.clone()), cx))
            .child(labelled(target_label, input_box(&form.target, cx), cx))
            .child(labelled(details_label, input_box(&form.details, cx), cx))
            .when(!form.is_http, |this| {
                this.child(labelled("Environment", input_box(&form.env, cx), cx))
            })
            .child(
                div()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_3)
                    .child(if form.is_http {
                        "Headers as Name: value, separated by ;"
                    } else {
                        "Arguments separated by spaces; quote one that has spaces"
                    }),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(metrics::SPACE_1)
                    .child(Button::new("mcp-cancel", "Cancel").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.form = None;
                            this.problem = None;
                            cx.notify();
                        },
                    )))
                    .child(
                        Button::new(
                            "mcp-save",
                            if form.editing.is_some() {
                                "Save server"
                            } else {
                                "Add server"
                            },
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.save_form(cx))),
                    ),
            )
    }
}

impl Render for McpSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let has_misketch = McpConfigFile::project(&self.project)
            .servers()
            .is_ok_and(|servers| {
                servers
                    .iter()
                    .any(|(name, _)| name == misketch_agent::MISKETCH_SERVER)
            });
        let form = self
            .form
            .as_ref()
            .map(|form| self.render_form(form, cx).into_any_element());
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_3)
            .child(
                div()
                    .type_style(TypeStyle::Body)
                    .text_color(colors.text_2)
                    .child("Claude Code uses these servers' tools alongside misketch's. Changes apply to the next conversation."),
            )
            .child(self.render_scope(Scope::Project, cx))
            .child(self.render_scope(Scope::App, cx))
            .children(self.problem.clone().map(|problem| {
                div().type_style(TypeStyle::Body).text_color(colors.danger).child(problem)
            }))
            .map(|this| match form {
                Some(form) => this.child(form),
                None => this.child(
                    div()
                        .flex()
                        .gap(metrics::SPACE_1)
                        .child(
                            Button::new("mcp-add", "Add server")
                                .on_click(cx.listener(|this, _, window, cx| this.open_form(None, window, cx))),
                        )
                        .when(!has_misketch, |this| {
                            this.child(
                                Button::new("mcp-add-misketch", "Add misketch to .mcp.json")
                                    .kind(ButtonKind::Quiet)
                                    .on_click(cx.listener(|this, _, _, cx| this.add_misketch(cx))),
                            )
                        }),
                ),
            })
    }
}

/// A label at the left and a control filling the rest of the row.
fn labelled(label: &'static str, control: impl IntoElement, cx: &App) -> impl IntoElement {
    let colors = Theme::of(cx).colors();
    div()
        .flex()
        .items_center()
        .gap(metrics::SPACE_2)
        .child(
            div()
                .w(metrics::SPACE_7 * 2.)
                .flex_none()
                .type_style(TypeStyle::Ui)
                .text_color(colors.text_2)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(control))
}

/// A text input drawn as a field (DESIGN.md §8).
fn input_box(input: &Entity<TextInput>, cx: &App) -> impl IntoElement {
    let colors = Theme::of(cx).colors();
    div()
        .h(metrics::CONTROL_HEIGHT)
        .px(metrics::SPACE_2)
        .flex()
        .items_center()
        .rounded(radius::R2)
        .bg(colors.surface_raised)
        .border_1()
        .border_color(colors.rule)
        .type_style(TypeStyle::Value)
        .text_color(colors.text)
        .child(input.clone())
}

/// Splits arguments at spaces, keeping quoted parts together.
fn split_arguments(text: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for character in text.chars() {
        match (quote, character) {
            (Some(open), close) if close == open => quote = None,
            (None, '"' | '\'') => {
                quote = Some(character);
                started = true;
            }
            (None, space) if space.is_whitespace() => {
                if started {
                    arguments.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (_, other) => {
                current.push(other);
                started = true;
            }
        }
    }
    if started {
        arguments.push(current);
    }
    arguments
}

fn join_arguments(arguments: &[String]) -> String {
    arguments
        .iter()
        .map(|argument| {
            if argument.is_empty() || argument.contains(char::is_whitespace) {
                format!("\"{argument}\"")
            } else {
                argument.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parses `KEY=value KEY2=value` or `Name: value; Name2: value`.
fn split_pairs(text: &str, separator: char, between: char) -> BTreeMap<String, String> {
    let pieces: Vec<String> = if between == ' ' {
        split_arguments(text)
    } else {
        text.split(between).map(str::to_owned).collect()
    };
    pieces
        .iter()
        .filter_map(|piece| {
            let (key, value) = piece.split_once(separator)?;
            let key = key.trim();
            (!key.is_empty()).then(|| (key.to_owned(), value.trim().to_owned()))
        })
        .collect()
}

fn join_pairs(pairs: &BTreeMap<String, String>, separator: &str, between: &str) -> String {
    pairs
        .iter()
        .map(|(key, value)| {
            if between == " " && value.contains(char::is_whitespace) {
                format!("{key}{separator}\"{value}\"")
            } else {
                format!("{key}{separator}{value}")
            }
        })
        .collect::<Vec<_>>()
        .join(between)
}
