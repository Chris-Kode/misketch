//! The presentation window (DESIGN.md §8, "Presentation window"): plays the
//! prototype in a window of its own through your actor's player in the
//! editor, so the agent's player and yours never meet.
//!
//! The window runs the player on a real clock (`at_ms` is the time since it
//! opened), renders `player.view(now)` with the project's renderer on a
//! background thread, and while a transition or scroll runs draws a new
//! frame as soon as the last one is shown, dropping to the latest time
//! rather than queueing. Pointer, scroll and key events reach the player in
//! screen coordinates through the `prototype.*` commands.
//!
//! ```ignore
//! presentation::present(&session, Start::Default, cx);
//! ```

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, Context, CursorStyle, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage,
    ScrollEvent, SharedString, Subscription, Task, Window, WindowHandle, canvas, div, img,
    prelude::*, px, size,
};
use image::{Frame as ImageFrame, ImageBuffer};
use misketch_core::{NodeId, NodeKind, geometry, prototype::Trigger};
use misketch_editor::{
    Editor, Player,
    commands::{
        PlayerStatus, PointerEvent, PrototypeBack, PrototypeKey, PrototypePlay, PrototypePointer,
        PrototypeRestart, PrototypeScroll, PrototypeStop, PrototypeWait,
    },
};

use crate::{
    components::{Button, ButtonKind, IconButton, Menu, MenuSlot, Select, select::SelectEvent},
    icons::Icon,
    session::{Session, SessionEvent},
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion},
};

/// Where a presentation starts.
#[derive(Clone, Debug, PartialEq)]
pub enum Start {
    /// The page's first flow, else the selected layer's frame, else the
    /// page's first frame (as `prototype.play` decides).
    Default,
    /// A flow of the current page, by name.
    Flow(String),
    /// A top-level frame.
    Screen(NodeId),
}

/// Presents `session`'s prototype from `start`: in its open presentation
/// window if it has one (restarting it there), else in a new window.
pub fn present(session: &Entity, start: Start, cx: &mut App) {
    let existing = cx.windows().into_iter().find_map(|window| {
        let handle = window.downcast::<Presentation>()?;
        let same = handle
            .read(cx)
            .ok()
            .is_some_and(|presentation| presentation.session == *session);
        same.then_some(handle)
    });
    if let Some(handle) = existing {
        handle
            .update(cx, |presentation, window, cx| {
                presentation.restart_from(start, window, cx);
                window.activate_window();
            })
            .ok();
        return;
    }
    let title = format!("{} — Presentation", session.read(cx).name());
    let bounds = crate::window_state::centered(
        size(
            metrics::WINDOW_DEFAULT_WIDTH,
            metrics::WINDOW_DEFAULT_HEIGHT,
        ),
        cx,
    );
    let session = session.clone();
    let opened: anyhow::Result<WindowHandle<Presentation>> = cx
        .open_window(crate::app::window_options(&title, bounds), |window, cx| {
            cx.new(|cx| Presentation::new(session, start, window, cx))
        });
    if let Err(error) = opened {
        eprintln!("misketch: could not open the presentation window: {error}");
    }
}

type Entity = gpui::Entity<Session>;

/// How the screen is scaled into the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scale {
    /// As large as fits.
    Fit,
    /// One page pixel per point.
    Actual,
}

/// The presentation window's root view.
pub struct Presentation {
    session: Entity,
    focus_handle: FocusHandle,
    start: Start,
    opened: Instant,
    /// Time skipped to cut transitions short under Reduce Motion.
    skipped_ms: f64,
    scale: Scale,
    scale_select: gpui::Entity<Select>,
    /// The last rendered frame and the screen size it shows.
    frame: Option<(Arc<RenderImage>, geometry::Size)>,
    rendering: bool,
    render_again: bool,
    /// Where the screen is drawn in the window, measured at paint.
    screen_bounds: Option<Bounds<Pixels>>,
    over_hotspot: bool,
    /// The hotspot hint: when it started, and the hotspots in screen
    /// coordinates.
    hint: Option<(Instant, Vec<geometry::Rect>)>,
    flows_menu: MenuSlot,
    timer: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for Presentation {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Presentation {
    fn new(session: Entity, start: Start, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let scale_select = cx.new(|cx| Select::new(["Fit", "100%"], Some(0), cx));
        let subscriptions = vec![
            cx.subscribe_in(&scale_select, window, |this, _, event, window, cx| {
                let SelectEvent::Changed(index) = *event;
                this.scale = if index == 0 {
                    Scale::Fit
                } else {
                    Scale::Actual
                };
                this.draw(window, cx);
            }),
            // Your player changes through commands, yours or the agent's on
            // your behalf: draw what it shows now.
            cx.subscribe_in(&session, window, |this, session, event, window, cx| {
                let you = session.read(cx).editor().you();
                if matches!(event, SessionEvent::Actor(actor) if *actor == you) {
                    this.draw(window, cx);
                }
            }),
            cx.observe_window_bounds(window, |this, window, cx| this.draw(window, cx)),
        ];
        // Closing the window stops the player.
        cx.on_release(|this: &mut Self, cx| {
            this.session
                .update(cx, |session, cx| session.run(PrototypeStop {}, cx))
                .ok();
        })
        .detach();
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let mut presentation = Self {
            session,
            focus_handle,
            start: start.clone(),
            opened: Instant::now(),
            skipped_ms: 0.,
            scale: Scale::Fit,
            scale_select,
            frame: None,
            rendering: false,
            render_again: false,
            screen_bounds: None,
            over_hotspot: false,
            hint: None,
            flows_menu: MenuSlot::anchored(gpui::Anchor::BottomRight),
            timer: None,
            _subscriptions: subscriptions,
        };
        presentation.restart_from(start, window, cx);
        presentation
    }

    /// The player's clock: milliseconds since the window opened, plus what
    /// Reduce Motion skipped.
    fn now(&self) -> f64 {
        self.opened.elapsed().as_secs_f64() * 1000. + self.skipped_ms
    }

    fn player<'a>(&self, cx: &'a App) -> Option<&'a Player> {
        let editor: &Editor = self.session.read(cx).editor();
        editor.player(editor.you()).map(|(player, _)| player)
    }

    fn restart_from(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        self.start = start;
        self.restart(window, cx);
    }

    /// Plays from the start again, with the file as it is now.
    fn restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (start, flow) = match &self.start {
            Start::Default => (None, None),
            Start::Flow(name) => (None, Some(name.clone())),
            Start::Screen(screen) => (Some(*screen), None),
        };
        let play = PrototypePlay {
            start,
            flow,
            at_ms: Some(self.now()),
        };
        let result = self.session.update(cx, |session, cx| session.run(play, cx));
        match result {
            Ok(status) => self.settle(status, window, cx),
            Err(error) => {
                crate::start_screen::show_error(
                    Some(window.window_handle()),
                    error.to_string(),
                    cx,
                );
                window.remove_window();
            }
        }
    }

    /// Runs a player command at this moment and shows the result.
    fn drive<C>(&mut self, command: C, window: &mut Window, cx: &mut Context<Self>)
    where
        C: misketch_editor::Command<Output = PlayerStatus>,
    {
        if let Ok(status) = self
            .session
            .update(cx, |session, cx| session.run(command, cx))
        {
            self.settle(status, window, cx);
        }
    }

    /// After the player moved: open its links, cut transitions short under
    /// Reduce Motion, wake for its next timer and draw.
    fn settle(&mut self, status: PlayerStatus, window: &mut Window, cx: &mut Context<Self>) {
        for link in &status.opened_links {
            cx.open_url(link);
        }
        if cx.reduce_motion() {
            let now = self.now();
            if let Some(idle) = self.player(cx).map(|player| player.idle_at(now))
                && idle > now
            {
                self.skipped_ms += idle - now;
                let wait = PrototypeWait {
                    ms: None,
                    at_ms: Some(idle),
                };
                self.session
                    .update(cx, |session, cx| session.run(wait, cx))
                    .ok();
            }
        }
        self.schedule_timer(window, cx);
        self.draw(window, cx);
    }

    /// Wakes up when the next after-delay interaction is due.
    fn schedule_timer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(due) = self.player(cx).and_then(Player::next_timer) else {
            self.timer = None;
            return;
        };
        let wait = Duration::from_secs_f64(((due - self.now()) / 1000.).max(0.));
        self.timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update_in(cx, |this, window, cx| {
                let wait = PrototypeWait {
                    ms: None,
                    at_ms: Some(this.now()),
                };
                if let Ok(status) = this.session.update(cx, |session, cx| session.run(wait, cx)) {
                    this.settle(status, window, cx);
                }
            })
            .ok();
        }));
    }

    /// Renders the player's view at this moment off the UI thread. While a
    /// render runs, a new request only marks that another one is needed.
    fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rendering {
            self.render_again = true;
            return;
        }
        let now = self.now();
        let Some(player) = self.player(cx) else {
            return;
        };
        let staged = player.view(now);
        let screen = player.size();
        let animating = player.is_animating(now);
        let scale =
            f64::from(self.display_scale(screen, window)) * f64::from(window.scale_factor());
        let renderer = self.session.read(cx).renderer().clone();
        self.rendering = true;
        self.render_again = false;
        let rendering = cx.background_executor().spawn(async move {
            let image = renderer.render_node(&staged.document, staged.screen, scale);
            upload(&image)
        });
        cx.spawn_in(window, async move |this, cx| {
            let frame = rendering.await;
            this.update_in(cx, |this, window, cx| {
                this.frame = Some((Arc::new(frame), screen));
                this.rendering = false;
                cx.notify();
                if this.render_again || animating {
                    // The next frame shows the newest moment, not a queue.
                    let entity = cx.entity();
                    window.on_next_frame(move |window, cx| {
                        entity.update(cx, |this, cx| this.draw(window, cx));
                    });
                }
            })
            .ok();
        })
        .detach();
    }

    /// Points per screen pixel for the current scale mode and window.
    fn display_scale(&self, screen: geometry::Size, window: &Window) -> f32 {
        if self.scale == Scale::Actual || screen.width <= 0. || screen.height <= 0. {
            return 1.;
        }
        let viewport = window.viewport_size();
        let available = size(
            viewport.width - metrics::SPACE_6 * 2.,
            viewport.height - metrics::TOP_BAR_HEIGHT - metrics::SPACE_6 * 2.,
        );
        (f32::from(available.width) / screen.width as f32)
            .min(f32::from(available.height) / screen.height as f32)
            .max(0.01)
    }

    /// `position` (window coordinates) on the presentation screen.
    fn screen_point(
        &self,
        position: Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Option<geometry::Point> {
        let bounds = self.screen_bounds?;
        let screen = self.player(cx)?.size();
        let scale = f64::from(self.display_scale(screen, window));
        let local = position - bounds.origin;
        Some(geometry::Point::new(
            f64::from(local.x) / scale,
            f64::from(local.y) / scale,
        ))
    }

    fn pointer(
        &mut self,
        event: PointerEvent,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.screen_point(position, window, cx) else {
            return;
        };
        let hot = self.is_hotspot(at, cx);
        if event == PointerEvent::Move && hot != self.over_hotspot {
            self.over_hotspot = hot;
            cx.notify();
        }
        if event == PointerEvent::Up && !hot {
            self.show_hint(cx);
        }
        let command = PrototypePointer {
            event,
            x: at.x,
            y: at.y,
            at_ms: Some(self.now()),
        };
        self.drive(command, window, cx);
    }

    fn scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.screen_point(event.position, window, cx) else {
            return;
        };
        let delta = event.delta.pixel_delta(window.line_height());
        let scale = self
            .player(cx)
            .map_or(1., |player| self.display_scale(player.size(), window));
        let command = PrototypeScroll {
            x: at.x,
            y: at.y,
            dx: -f64::from(delta.x / scale),
            dy: -f64::from(delta.y / scale),
            at_ms: Some(self.now()),
        };
        self.drive(command, window, cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            window.remove_window();
            return;
        }
        if event.is_held {
            return;
        }
        let command = PrototypeKey {
            key: event.keystroke.key.clone(),
            at_ms: Some(self.now()),
        };
        self.drive(command, window, cx);
    }

    /// Whether a layer with a pointer interaction is under `point`.
    fn is_hotspot(&self, point: geometry::Point, cx: &App) -> bool {
        let Some(player) = self.player(cx) else {
            return false;
        };
        let staged = player.view(self.now());
        let document = player.document();
        staged
            .layers_at(point)
            .into_iter()
            .next()
            .is_some_and(|(_, hit)| {
                std::iter::once(hit)
                    .chain(document.ancestors(hit))
                    .any(|id| is_interactive(document, id))
            })
    }

    /// Flashes the outlines of every hotspot on screen once.
    fn show_hint(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.player(cx) else {
            return;
        };
        let staged = player.view(self.now());
        let document = player.document();
        let hotspots = staged
            .document
            .descendants(staged.document.root())
            .filter(|id| {
                staged
                    .source(*id)
                    .is_some_and(|(_, source)| is_interactive(document, source))
            })
            .map(|id| staged.document.world_bounds(id))
            .collect();
        self.hint = Some((Instant::now(), hotspots));
        cx.notify();
    }

    fn open_flows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.session.read(cx).editor();
        let flows: Vec<String> = self
            .player(cx)
            .and_then(|player| player.document().page_of(player.screen()))
            .or_else(|| editor.actor(editor.you()).map(|you| you.page))
            .and_then(|page| editor.document().node(page))
            .map(|page| {
                page.prototype
                    .flows
                    .iter()
                    .map(|flow| flow.name.clone())
                    .collect()
            })
            .unwrap_or_default();
        let current = match &self.start {
            Start::Flow(name) => Some(name.clone()),
            _ => None,
        };
        let entity = cx.entity();
        let menu = Menu::build(window, cx, move |mut menu| {
            if flows.is_empty() {
                return menu.item("No flows on this page", |_, _| {}).disabled(true);
            }
            for flow in &flows {
                let entity = entity.clone();
                let name = flow.clone();
                menu = menu
                    .item(flow.clone(), move |window, cx| {
                        entity.update(cx, |this, cx| {
                            this.restart_from(Start::Flow(name.clone()), window, cx)
                        })
                    })
                    .checked(current.as_deref() == Some(flow.as_str()));
            }
            menu
        });
        self.flows_menu
            .open(menu, None, window, cx, |this: &mut Presentation| {
                &mut this.flows_menu
            });
    }

    fn render_hint(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (started, hotspots) = self.hint.as_ref()?;
        let duration = Theme::of(cx).duration(motion::DURATION_2);
        let elapsed = started.elapsed();
        if elapsed >= duration || duration.is_zero() {
            return None;
        }
        window.request_animation_frame();
        let opacity = 1. - elapsed.as_secs_f32() / duration.as_secs_f32();
        let scale = self
            .player(cx)
            .map_or(1., |player| self.display_scale(player.size(), window));
        let accent = Theme::of(cx).colors().accent.opacity(opacity);
        Some(
            div()
                .absolute()
                .inset_0()
                .children(hotspots.iter().map(|rect| {
                    div()
                        .absolute()
                        .left(px(rect.x0 as f32 * scale))
                        .top(px(rect.y0 as f32 * scale))
                        .w(px(rect.width() as f32 * scale))
                        .h(px(rect.height() as f32 * scale))
                        .border(metrics::HAIRLINE)
                        .border_color(accent)
                }))
                .into_any_element(),
        )
    }

    fn render_bottom_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = *Theme::of(cx).colors();
        let can_go_back = self.player(cx).is_some_and(Player::can_go_back);
        let name: SharedString = self
            .player(cx)
            .and_then(|player| player.document().node(player.screen()))
            .map(|node| node.name.clone().into())
            .unwrap_or_default();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(metrics::TOP_BAR_HEIGHT)
            .px(metrics::PANEL_PADDING)
            .bg(colors.surface)
            .border_t(metrics::HAIRLINE)
            .border_color(colors.rule)
            .type_style(TypeStyle::Ui)
            .child(div().text_color(colors.text_2).truncate().child(name))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .child(
                        IconButton::new("back", Icon::ChevronLeft, "Back")
                            .disabled(!can_go_back)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let back = PrototypeBack {
                                    at_ms: Some(this.now()),
                                };
                                this.drive(back, window, cx)
                            })),
                    )
                    .child(
                        // Starts over from the file as it is now, so edits
                        // made in the main window show.
                        IconButton::new("restart", Icon::Restart, "Restart").on_click(cx.listener(
                            |this, _, window, cx| {
                                let restart = PrototypeRestart {
                                    at_ms: Some(this.now()),
                                };
                                this.drive(restart, window, cx)
                            },
                        )),
                    )
                    .child(
                        div()
                            .relative()
                            .child(
                                Button::new("flows", "Flows")
                                    .kind(ButtonKind::Quiet)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_flows(window, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .right_0()
                                    .bottom_full()
                                    .mb(metrics::SPACE_1)
                                    .children(
                                        self.flows_menu.render(cx, |this: &mut Presentation| {
                                            &mut this.flows_menu
                                        }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w(metrics::SPACE_7 * 2.)
                            .child(self.scale_select.clone()),
                    ),
            )
    }
}

/// Whether layer `id` reacts to the pointer.
fn is_interactive(document: &misketch_core::Document, id: NodeId) -> bool {
    document.node(id).is_some_and(|node| {
        node.kind != NodeKind::Page
            && node.interactions.iter().any(|interaction| {
                matches!(
                    interaction.trigger,
                    Trigger::Click
                        | Trigger::Hover
                        | Trigger::Press
                        | Trigger::Drag
                        | Trigger::MouseEnter
                        | Trigger::MouseLeave
                )
            })
    })
}

/// A rendered image as a GPU image: premultiplied BGRA, as GPUI expects.
fn upload(image: &misketch_render::Image) -> RenderImage {
    let mut bytes = image.premultiplied_rgba().to_vec();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer = ImageBuffer::from_raw(image.width(), image.height(), bytes)
        .unwrap_or_else(|| ImageBuffer::new(0, 0));
    RenderImage::new(vec![ImageFrame::new(buffer)])
}

impl Render for Presentation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = self
            .player(cx)
            .map(|player| crate::canvas::tiles::color(player.background()))
            .unwrap_or(Theme::of(cx).colors().canvas);
        let screen = self.player(cx).map(Player::size).unwrap_or_default();
        let scale = self.display_scale(screen, window);
        let shown = size(
            px(screen.width as f32 * scale),
            px(screen.height as f32 * scale),
        );
        let entity = cx.entity();
        let stage = div()
            .id("presentation-screen")
            .relative()
            .flex_none()
            .w(shown.width)
            .h(shown.height)
            .overflow_hidden()
            .when(self.over_hotspot, |this| {
                this.cursor(CursorStyle::PointingHand)
            })
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.pointer(PointerEvent::Move, event.position, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.pointer(PointerEvent::Down, event.position, window, cx)
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.pointer(PointerEvent::Up, event.position, window, cx)
                }),
            )
            .on_scroll(
                cx.listener(|this, event: &ScrollEvent, window, cx| this.scroll(event, window, cx)),
            )
            .children(
                self.frame
                    .as_ref()
                    .map(|(frame, _)| img(frame.clone()).absolute().inset_0().size_full()),
            )
            .children(self.render_hint(window, cx))
            .child(
                canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |this, _| this.screen_bounds = Some(bounds))
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        div()
            .id("presentation")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(stage),
            )
            .child(self.render_bottom_bar(cx))
    }
}
