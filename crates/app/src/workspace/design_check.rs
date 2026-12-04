//! The design check panel (`design.review`, DESIGN.md §8, *Design check*):
//! what the check finds on your page, each problem a row that shows its
//! layer, with a way to ask Claude to fix one or all of them. The list
//! follows the file, so a fixed problem leaves it.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Role, SharedString,
    Subscription, Window, div, prelude::*,
};
use misketch_core::{Finding, NodeId};
use serde_json::json;

use crate::{
    agent::Request,
    components::{
        Button, ButtonKind, IconButton,
        drag::{CancelGesture, ESCAPE_CONTEXT},
    },
    icons::Icon,
    keymap::RunCommand,
    session::{Session, SessionEvent},
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// The most problems one request to Claude spells out; it can run the check
/// for the rest.
const SPELLED_OUT: usize = 30;

/// What the panel asks the workspace to do.
pub enum CheckEvent {
    /// Close the panel and return focus to the canvas.
    Closed,
    /// Start a thread with this request.
    Ask(Request),
}

/// The design check panel of one project window.
pub struct DesignCheck {
    session: Entity<Session>,
    focus_handle: FocusHandle,
    findings: Vec<Finding>,
    chosen: Option<usize>,
    _subscription: Subscription,
}

impl EventEmitter<CheckEvent> for DesignCheck {}

impl Focusable for DesignCheck {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl DesignCheck {
    /// The check of `session`'s current page.
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, session, event, cx| {
            // Not on every step of a drag; its end catches up.
            let changed = matches!(
                event,
                SessionEvent::Document | SessionEvent::Actor(_) | SessionEvent::GestureEnded
            );
            if changed && !session.read(cx).in_gesture() {
                this.check(cx);
            }
        });
        let mut panel = Self {
            session,
            focus_handle: cx.focus_handle().tab_stop(true),
            findings: Vec::new(),
            chosen: None,
            _subscription: subscription,
        };
        panel.check(cx);
        panel
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        let editor = self.session.read(cx).editor();
        let findings = editor
            .actor(editor.you())
            .map(|you| editor.document().check_design(you.page, &[]))
            .unwrap_or_default();
        if findings != self.findings {
            self.chosen = None;
            self.findings = findings;
            cx.notify();
        }
    }

    /// Selects the layer of finding `index` and brings it to the middle of
    /// the view.
    fn show(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(finding) = self.findings.get(index) else {
            return;
        };
        let layer = finding.layer;
        let select = RunCommand::with_arguments("selection.set", json!({ "layers": [layer] }));
        window.dispatch_action(Box::new(select), cx);
        let editor = self.session.read(cx).editor();
        if let Some(you) = editor.actor(editor.you()) {
            let bounds = editor.document().world_bounds(layer);
            let view = you.viewport;
            // Never closer than 100%, so a small layer is seen where it is;
            // farther for one that would not fit.
            let zoom = (view.size.width / (2. * bounds.width().max(1.)))
                .min(view.size.height / (2. * bounds.height().max(1.)))
                .min(1.);
            let middle = bounds.center();
            let look = RunCommand::with_arguments(
                "view.set",
                json!({ "x": middle.x, "y": middle.y, "zoom": zoom }),
            );
            window.dispatch_action(Box::new(look), cx);
        }
        self.chosen = Some(index);
        cx.notify();
    }

    fn name_of(&self, layer: NodeId, cx: &App) -> String {
        let document = self.session.read(cx).editor().document();
        document
            .node(layer)
            .map(|node| node.name.clone())
            .unwrap_or_default()
    }

    /// Asks Claude to fix the findings at `indices`.
    fn ask(&mut self, indices: Vec<usize>, cx: &mut Context<Self>) {
        let findings: Vec<&Finding> = indices
            .iter()
            .filter_map(|index| self.findings.get(*index))
            .collect();
        if findings.is_empty() {
            return;
        }
        let mut layers: Vec<NodeId> = Vec::new();
        let mut words = String::from("Fix these design check problems:");
        for finding in findings.iter().take(SPELLED_OUT) {
            if !layers.contains(&finding.layer) {
                layers.push(finding.layer);
            }
            let name = self.name_of(finding.layer, cx);
            words.push_str(&format!("\n- {name}: {}", finding.message));
        }
        if findings.len() > SPELLED_OUT {
            words.push_str(&format!("\n…and {} more.", findings.len() - SPELLED_OUT));
        }
        words.push_str("\nRun design.check afterwards to confirm.");
        let editor = self.session.read(cx).editor();
        cx.emit(CheckEvent::Ask(Request::about(editor, &layers, &words)));
    }

    fn render_finding(
        &self,
        index: usize,
        finding: &Finding,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = *Theme::of(cx).colors();
        let name = self.name_of(finding.layer, cx);
        let group = SharedString::from(format!("finding-{index}"));
        div()
            .id(("finding", index))
            .role(Role::Button)
            .aria_label(format!("{name}: {}", finding.message))
            .tab_index(0)
            .group(group.clone())
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .min_h(metrics::THREAD_ROW_HEIGHT)
            .px(metrics::SPACE_2)
            .py(metrics::SPACE_1)
            .rounded(radius::R2)
            .cursor_pointer()
            .when(self.chosen == Some(index), |this| {
                this.bg(colors.accent_wash)
            })
            .when(self.chosen != Some(index), |this| {
                this.hover(|style| style.bg(colors.surface_hover))
            })
            .on_click(cx.listener(move |this, _, window, cx| this.show(index, window, cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .type_style(TypeStyle::Ui)
                            .text_color(colors.text)
                            .child(name),
                    )
                    .child(
                        div()
                            .type_style(TypeStyle::Label)
                            .text_color(colors.text_2)
                            .child(finding.message.clone()),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .opacity(0.)
                    .group_hover(group, |style| style.opacity(1.))
                    .child(
                        Button::new(("fix", index), "Ask Claude")
                            .kind(ButtonKind::Quiet)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.ask(vec![index], cx)
                            })),
                    ),
            )
    }
}

impl Render for DesignCheck {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = match self.findings.len() {
            0 => String::new(),
            1 => "1 problem".to_owned(),
            count => format!("{count} problems"),
        };
        let findings = self.findings.clone();
        let rows: Vec<gpui::AnyElement> = findings
            .iter()
            .enumerate()
            .map(|(index, finding)| self.render_finding(index, finding, cx).into_any_element())
            .collect();
        let claude_can_run = crate::agent::claude_problem(cx).is_none();
        let every = (0..self.findings.len()).collect::<Vec<_>>();
        let fix_all = Button::new("fix-all", "Ask Claude to fix all")
            .disabled(!claude_can_run)
            .on_click(cx.listener(move |this, _, _, cx| this.ask(every.clone(), cx)));
        let close = IconButton::new("check-close", Icon::Close, "Close")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(CheckEvent::Closed)));
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        div()
            .id("design-check")
            .role(Role::Dialog)
            .aria_label("Design check")
            // Esc closes it, as it closes the find bar.
            .key_context(ESCAPE_CONTEXT)
            .on_action(cx.listener(|_, _: &CancelGesture, _, cx| cx.emit(CheckEvent::Closed)))
            .track_focus(&self.focus_handle)
            .occlude()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .w(metrics::FIND_BAR_WIDTH)
            .p(metrics::SPACE_2)
            .floating(theme)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .pl(metrics::SPACE_2)
                    .child(
                        div()
                            .flex_1()
                            .type_style(TypeStyle::UiStrong)
                            .text_color(colors.text)
                            .child("Design check"),
                    )
                    .child(
                        div()
                            .type_style(TypeStyle::Label)
                            .text_color(colors.text_2)
                            .child(count),
                    )
                    .child(close),
            )
            .map(|this| {
                if rows.is_empty() {
                    this.child(
                        div()
                            .px(metrics::SPACE_2)
                            .pb(metrics::SPACE_1)
                            .type_style(TypeStyle::Body)
                            .text_color(colors.text_2)
                            .child("Nothing to fix on this page"),
                    )
                } else {
                    this.child(
                        div()
                            .id("findings")
                            .flex()
                            .flex_col()
                            .max_h(metrics::DIALOG_LIST_MAX)
                            .overflow_y_scroll()
                            .children(rows),
                    )
                    .child(div().flex().justify_end().child(fix_all))
                }
            })
    }
}
