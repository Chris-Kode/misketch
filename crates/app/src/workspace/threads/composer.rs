//! The composer at the bottom of the Agent tab (DESIGN.md §8,
//! *Composer*, *Selection chip*, *Reference image*): the field with what
//! goes with the next message, the send button, and the model and thinking
//! selects under it.
//!
//! The composer knows what a message carries: your canvas selection as a
//! chip that follows it (removable until the selection changes), reference
//! images dropped on the region or pasted into the field, and the text. It
//! hands the finished [`Request`] to its owner and never talks to the agent
//! itself, so the same composer serves the list (a new thread) and an open
//! thread.

use std::{path::PathBuf, rc::Rc, sync::Arc};

use gpui::{
    App, ClickEvent, Context, ElementId, Entity, EventEmitter, Focusable, ImageFormat, ImageSource,
    IntoElement, KeyBinding, ObjectFit, SharedString, Subscription, Window, actions, div, img,
    prelude::*,
};
use misketch_agent::{Model, Thinking};
use misketch_core::NodeId;
use misketch_editor::Editor;

use super::super::layers::{icon_for, icon_for_kind};
use crate::{
    agent::{Choice, Request, SelectionChip},
    components::{
        Handler, IconButton, Select, TextArea, TextAreaEvent, button::focus_handle_for,
        select::SelectEvent, tooltip::Tooltip,
    },
    icons::Icon,
    session::{Session, SessionEvent},
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion, radius},
};

/// Files a drop takes as reference images, by extension; their contents
/// are checked when they are attached.
const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

actions!(thumbnail, [RemoveImage]);

/// The key context of a removable thumbnail.
const THUMBNAIL_KEY_CONTEXT: &str = "Thumbnail";

/// Binds a focused thumbnail's keys: Delete and Backspace remove it. Call
/// once at startup.
pub(super) fn bind_keys(cx: &mut App) {
    let context = Some(THUMBNAIL_KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", RemoveImage, context),
        KeyBinding::new("delete", RemoveImage, context),
    ]);
}

/// What the composer tells its owner.
pub(super) enum ComposerEvent {
    /// The person sent this request (never empty).
    Send(Request),
    /// The person chose a model or thinking level.
    Chose(Choice),
    /// Something could not be attached; the text says what to do (a toast).
    Notice(SharedString),
}

/// The Agent tab's composer. See the module documentation.
pub(super) struct Composer {
    session: Entity<Session>,
    text: Entity<TextArea>,
    model: Entity<Select>,
    thinking: Entity<Select>,
    placeholder: &'static str,
    /// The placeholder the field shows now (the drop state's, or
    /// `placeholder`).
    shown_placeholder: &'static str,
    choice: Choice,
    /// The attached images (the request's text stays empty until sending).
    attached: Request,
    /// One thumbnail per attached image, made once so it is decoded once.
    thumbnails: Vec<Arc<gpui::Image>>,
    /// The selection whose chip the person removed; the chip comes back
    /// when the selection changes.
    removed_selection: Option<Vec<NodeId>>,
    /// Image files that fit are dragged over the region.
    drop_ready: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    /// A composer for `session`'s project, choosing `choice` until told
    /// otherwise.
    pub(super) fn new(
        session: Entity<Session>,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = cx.new(|cx| TextArea::new(window, cx));
        let model = cx.new(|cx| {
            Select::new(Model::ALL.map(Model::label), model_index(choice.model), cx)
                .quiet("Model")
                .opens_upward()
        });
        let thinking = cx.new(|cx| {
            Select::new(
                Thinking::ALL.map(Thinking::label),
                thinking_index(choice.thinking),
                cx,
            )
            .trigger_labels(Thinking::ALL.map(|thinking| format!("{} thinking", thinking.label())))
            .quiet("Thinking")
            .opens_upward()
        });
        let typing = cx.subscribe_in(&text, window, |this, _, event, _, cx| match event {
            TextAreaEvent::Submitted => this.send(cx),
            TextAreaEvent::BackspaceWhenEmpty => this.remove_selection(cx),
            TextAreaEvent::PastedImage(bytes) => {
                let result = this.attached.attach_pasted(bytes.clone());
                this.attached_or_report(result, cx);
            }
            TextAreaEvent::Changed | TextAreaEvent::Cancelled => cx.notify(),
        });
        let chose_model = cx.subscribe(&model, |this, _, event: &SelectEvent, cx| {
            let SelectEvent::Changed(index) = *event;
            if let Some(model) = Model::ALL.get(index) {
                this.choice.model = *model;
                cx.emit(ComposerEvent::Chose(this.choice));
            }
        });
        let chose_thinking = cx.subscribe(&thinking, |this, _, event: &SelectEvent, cx| {
            let SelectEvent::Changed(index) = *event;
            if let Some(thinking) = Thinking::ALL.get(index) {
                this.choice.thinking = *thinking;
                cx.emit(ComposerEvent::Chose(this.choice));
            }
        });
        let selection = cx.subscribe(&session, |this, session, event, cx| {
            if let SessionEvent::Selection(actor) = event
                && *actor == session.read(cx).editor().you()
            {
                let selection = your_selection(session.read(cx).editor());
                if this.removed_selection.as_ref() != Some(&selection) {
                    this.removed_selection = None;
                }
                cx.notify();
            }
        });
        Self {
            session,
            text,
            model,
            thinking,
            placeholder: "",
            shown_placeholder: "",
            choice,
            attached: Request::default(),
            thumbnails: Vec::new(),
            removed_selection: None,
            drop_ready: false,
            _subscriptions: vec![typing, chose_model, chose_thinking, selection],
        }
    }

    /// Shows `placeholder` while the field is empty and `choice` in the
    /// selects. Cheap when nothing changed, so the owner calls it whenever it
    /// draws.
    pub(super) fn set_context(
        &mut self,
        placeholder: &'static str,
        choice: Choice,
        cx: &mut Context<Self>,
    ) {
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            cx.notify();
        }
        if self.choice != choice {
            self.choice = choice;
            self.model.update(cx, |select, cx| {
                select.set_selected(model_index(choice.model), cx)
            });
            self.thinking.update(cx, |select, cx| {
                select.set_selected(thinking_index(choice.thinking), cx)
            });
        }
    }

    /// Names the model id Claude Code reported for the thread's last run in
    /// the model select's tooltip.
    pub(super) fn set_reported_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        let tooltip = match model {
            Some(model) => format!("Model · {model}"),
            None => "Model".to_owned(),
        };
        self.model
            .update(cx, |select, cx| select.set_tooltip(tooltip, cx));
    }

    /// Moves the keyboard into the field.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.text.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Whether the keyboard is in the field.
    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.text.read(cx).is_focused(window)
    }

    /// Brings back the selection chip the person removed (asking about the
    /// selection shows it again).
    pub(super) fn show_selection(&mut self, cx: &mut Context<Self>) {
        if self.removed_selection.take().is_some() {
            cx.notify();
        }
    }

    /// Files are dragged at the region: `over` it or not. The drop state
    /// shows only for image files the message has room for.
    pub(super) fn drag_moved(&mut self, paths: &[PathBuf], over: bool, cx: &mut Context<Self>) {
        let ready = over
            && self.attached.images().len() < metrics::REFERENCE_IMAGES_MAX
            && !paths.is_empty()
            && paths.iter().all(|path| looks_like_image(path));
        if ready != self.drop_ready {
            self.drop_ready = ready;
            cx.notify();
        }
    }

    /// Files were dropped on the region: each image is attached after the
    /// ones there, and the first problem is reported.
    pub(super) fn drop_files(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        self.drop_ready = false;
        let mut problem = None;
        for path in paths {
            if let Err(error) = self.attached.attach_file(path) {
                let full = matches!(error, crate::agent::AttachError::TooMany);
                problem.get_or_insert(error);
                if full {
                    break;
                }
            } else {
                self.thumbnails
                    .push(thumbnail(self.attached.images().len() - 1, &self.attached));
            }
        }
        if let Some(problem) = problem {
            cx.emit(ComposerEvent::Notice(problem.to_string().into()));
        }
        cx.notify();
    }

    /// The selection the chip stands for, unless the person removed it.
    fn chip_layers(&self, cx: &App) -> Vec<NodeId> {
        let selection = your_selection(self.session.read(cx).editor());
        if self.removed_selection.as_ref() == Some(&selection) {
            return Vec::new();
        }
        selection
    }

    fn remove_selection(&mut self, cx: &mut Context<Self>) {
        let selection = your_selection(self.session.read(cx).editor());
        if !selection.is_empty() {
            self.removed_selection = Some(selection);
            cx.notify();
        }
    }

    fn remove_image(&mut self, index: usize, cx: &mut Context<Self>) {
        self.attached.remove_image(index);
        if index < self.thumbnails.len() {
            self.thumbnails.remove(index);
        }
        cx.notify();
    }

    fn attached_or_report(
        &mut self,
        result: Result<(), crate::agent::AttachError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) => {
                let index = self.attached.images().len() - 1;
                self.thumbnails.push(thumbnail(index, &self.attached));
            }
            Err(error) => cx.emit(ComposerEvent::Notice(error.to_string().into())),
        }
        cx.notify();
    }

    fn is_empty(&self, cx: &App) -> bool {
        self.text.read(cx).text().trim().is_empty() && self.attached.images().is_empty()
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.is_empty(cx) {
            return;
        }
        let selection = self.chip_layers(cx);
        let mut request = std::mem::take(&mut self.attached).with_selection(selection);
        request.text = self.text.read(cx).text().trim().to_owned();
        self.thumbnails.clear();
        self.text.update(cx, |text, cx| text.set_text("", cx));
        cx.emit(ComposerEvent::Send(request));
        cx.notify();
    }

    fn render_attachments(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.thumbnails.is_empty() {
            return None;
        }
        let thumbnails = self
            .attached
            .images()
            .iter()
            .zip(&self.thumbnails)
            .enumerate()
            .map(|(index, (image, thumbnail))| {
                let size = imagesize::blob_size(image.bytes())
                    .ok()
                    .map(|size| (size.width as u32, size.height as u32));
                Thumbnail::new(
                    ("composer-image", index),
                    ImageSource::from(thumbnail.clone()),
                    image_tooltip(image.name(), size),
                )
                .on_remove({
                    let composer = cx.weak_entity();
                    move |window, cx| {
                        let _ = composer.update(cx, |this, cx| {
                            this.remove_image(index, cx);
                            this.focus(window, cx);
                        });
                    }
                })
            });
        Some(div().flex().gap(metrics::SPACE_1).children(thumbnails))
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let focused = self.is_focused(window, cx);
        let empty = self.is_empty(cx);
        let dropping = self.drop_ready && cx.has_active_drag();
        let placeholder = if dropping {
            "Drop to add an image"
        } else {
            self.placeholder
        };
        if self.shown_placeholder != placeholder {
            self.shown_placeholder = placeholder;
            self.text.update(cx, |text, cx| {
                text.set_placeholder(placeholder);
                cx.notify();
            });
        }
        let chip = {
            let editor = self.session.read(cx).editor();
            SelectionChip::of(editor, &self.chip_layers(cx))
                .map(|chip| ChipView::new(&chip, editor))
        }
        .map(|chip| {
            chip.on_remove(cx.listener(|this, _, window, cx| {
                this.remove_selection(cx);
                this.focus(window, cx);
            }))
        });
        let attachments = self.render_attachments(cx);
        let field = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(metrics::SPACE_1)
            .py(metrics::SPACE_1 - metrics::HAIRLINE)
            .pl(metrics::SPACE_1 - metrics::HAIRLINE)
            // In a row, so the chip is as wide as its name.
            .children(chip.map(|chip| div().flex().min_w_0().child(chip)))
            .children(attachments)
            .child(
                div()
                    .pl(metrics::SPACE_1)
                    .type_style(TypeStyle::Body)
                    .text_color(colors.text)
                    .child(self.text.clone()),
            );
        let send = div().py(metrics::HAIRLINE).pr(metrics::HAIRLINE).child(
            IconButton::new("send", Icon::Send, "Send")
                .shortcut("enter")
                .disabled(empty)
                .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
        );
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(metrics::SPACE_1)
            .px(metrics::PANEL_PADDING)
            .pb(metrics::SPACE_3)
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(metrics::SPACE_1)
                    .min_h(metrics::CONTROL_HEIGHT_DIALOG)
                    .rounded(radius::R2)
                    .bg(colors.surface_raised)
                    .border_1()
                    .border_color(colors.rule)
                    .when(focused, |this| this.focus_ring(Theme::of(cx)))
                    .when(dropping, |this| {
                        this.border_color(colors.accent).bg(colors.accent_wash)
                    })
                    .child(field)
                    .child(send),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_1)
                    .h(metrics::CONTROL_HEIGHT)
                    .child(self.model.clone())
                    .child(self.thinking.clone()),
            )
    }
}

/// Your selection in `editor`, in selection order.
fn your_selection(editor: &Editor) -> Vec<NodeId> {
    editor
        .actor(editor.you())
        .map(|you| you.selection.clone())
        .unwrap_or_default()
}

fn model_index(model: Model) -> Option<usize> {
    Model::ALL.iter().position(|candidate| *candidate == model)
}

fn thinking_index(thinking: Thinking) -> Option<usize> {
    Thinking::ALL
        .iter()
        .position(|candidate| *candidate == thinking)
}

/// Whether a dragged file is one a message takes, by its extension.
fn looks_like_image(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            IMAGE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        })
}

/// The thumbnail of `request`'s image at `index`, decoded from its bytes.
fn thumbnail(index: usize, request: &Request) -> Arc<gpui::Image> {
    let bytes = request.images()[index].bytes().to_vec();
    let format = match imagesize::image_type(&bytes) {
        Ok(imagesize::ImageType::Jpeg) => ImageFormat::Jpeg,
        Ok(imagesize::ImageType::Gif) => ImageFormat::Gif,
        Ok(imagesize::ImageType::Webp) => ImageFormat::Webp,
        _ => ImageFormat::Png,
    };
    Arc::new(gpui::Image::from_bytes(format, bytes))
}

/// A thumbnail's tooltip and name: `moodboard.png · 1200 × 800px`.
pub(super) fn image_tooltip(name: &str, size: Option<(u32, u32)>) -> SharedString {
    match size {
        Some((width, height)) => format!("{name} · {width} × {height}px").into(),
        None => name.to_owned().into(),
    }
}

/// A selection chip (DESIGN.md §8): the layer's type icon and name, or `N
/// layers`, on a 24px `--surface-active` box. In the composer it ends in a
/// remove button; on a sent message, pressing it selects the layers again.
#[derive(IntoElement)]
pub(super) struct ChipView {
    icon: Option<Icon>,
    label: SharedString,
    on_remove: Option<Handler<ClickEvent>>,
    on_press: Option<Handler<ClickEvent>>,
}

impl ChipView {
    /// The chip for `chip`, with the type icon of the layer as it is in
    /// `editor` (or as it was, if it is gone).
    pub(super) fn new(chip: &SelectionChip, editor: &Editor) -> Self {
        let icon = match chip {
            SelectionChip::Layer {
                layer, node_kind, ..
            } => Some(
                editor
                    .document()
                    .node(*layer)
                    .map_or_else(|| icon_for_kind(*node_kind), icon_for),
            ),
            SelectionChip::Layers { .. } => None,
        };
        Self {
            icon,
            label: chip.label().into(),
            on_remove: None,
            on_press: None,
        }
    }

    /// Ends the chip in a remove button running `handler`.
    pub(super) fn on_remove(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_remove = Some(Rc::new(handler));
        self
    }

    /// Runs `handler` when the chip is pressed.
    pub(super) fn on_press(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_press = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ChipView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let label = match self.icon {
            Some(_) => div()
                .min_w_0()
                .truncate()
                .type_style(TypeStyle::Ui)
                .text_color(colors.text)
                .child(self.label.clone()),
            None => div()
                .min_w_0()
                .truncate()
                .type_style(TypeStyle::Label)
                .text_color(colors.text)
                .child(self.label.clone()),
        };
        div()
            .id(ElementId::Name(format!("chip-{}", self.label).into()))
            .flex()
            .flex_none()
            .items_center()
            .gap(metrics::SPACE_1)
            .max_w_full()
            .min_w_0()
            .h(metrics::CONTROL_HEIGHT)
            .pl(metrics::SPACE_1)
            .when(self.on_remove.is_none(), |this| this.pr(metrics::SPACE_1))
            .rounded(radius::R2)
            .bg(colors.surface_active)
            .when_some(self.icon, |this, icon| {
                this.child(icon.element().text_color(colors.text_2))
            })
            .child(label)
            .when_some(self.on_press, |this, handler| {
                this.cursor_pointer()
                    .on_click(move |event, window, cx| handler(event, window, cx))
            })
            .when_some(self.on_remove, |this, handler| {
                this.child(
                    IconButton::new("remove-selection", Icon::Close, "Remove selection")
                        .on_click(move |event, window, cx| handler(event, window, cx)),
                )
            })
    }
}

/// What removing a thumbnail runs.
type RemoveHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A reference image's 48px thumbnail (DESIGN.md §8), the image cropped to
/// fill, its file name and size in the tooltip. With a remove handler it
/// takes focus and shows its remove control on hover or focus; Delete or
/// Backspace removes it.
#[derive(IntoElement)]
pub(super) struct Thumbnail {
    id: ElementId,
    source: ImageSource,
    tooltip: SharedString,
    on_remove: Option<RemoveHandler>,
}

impl Thumbnail {
    /// The thumbnail of `source`, named `tooltip`.
    pub(super) fn new(
        id: impl Into<ElementId>,
        source: ImageSource,
        tooltip: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            source,
            tooltip: tooltip.into(),
            on_remove: None,
        }
    }

    /// Offers the remove control, running `handler`.
    pub(super) fn on_remove(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_remove = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Thumbnail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = self
            .on_remove
            .is_some()
            .then(|| focus_handle_for(&self.id, window, cx));
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let group: SharedString = format!("thumbnail-{:?}", self.id).into();
        let picture = div()
            .size_full()
            .rounded(radius::R2)
            .border_1()
            .border_color(colors.rule)
            .overflow_hidden()
            .child(img(self.source).size_full().object_fit(ObjectFit::Cover));
        let thumbnail = div()
            .id(self.id.clone())
            .group(group.clone())
            .relative()
            .flex_none()
            .size(metrics::REFERENCE_THUMBNAIL)
            .rounded(radius::R2)
            .tooltip(Tooltip::builder(self.tooltip, None))
            .tooltip_show_delay(motion::TOOLTIP_DELAY)
            .child(picture);
        let (Some(remove), Some(focus)) = (self.on_remove, focus) else {
            return thumbnail;
        };
        let focused = focus.is_focused(window);
        let on_key = remove.clone();
        // The badge is drawn 16px, 2px inside the corner; its hit target
        // keeps the 24px minimum around it.
        let reach =
            metrics::REMOVE_BADGE_INSET - (metrics::HIT_TARGET - metrics::REMOVE_BADGE) / 2.;
        thumbnail
            .track_focus(&focus)
            .focus_visible(|style| style.focus_ring(theme))
            // A binding, so it wins over the canvas's Delete layer.
            .key_context(THUMBNAIL_KEY_CONTEXT)
            .on_action(move |_: &RemoveImage, window, cx| on_key(window, cx))
            .child(
                div()
                    .id("remove-image")
                    .absolute()
                    .top(reach)
                    .right(reach)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(metrics::HIT_TARGET)
                    .cursor_pointer()
                    .when(!focused, |this| {
                        this.opacity(0.)
                            .group_hover(group, |style| style.opacity(1.))
                    })
                    .tooltip(Tooltip::builder("Remove image", None))
                    .tooltip_show_delay(motion::TOOLTIP_DELAY)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        remove(window, cx)
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(metrics::REMOVE_BADGE)
                            .rounded(radius::R1)
                            .bg(colors.surface_raised)
                            .border_1()
                            .border_color(colors.rule_strong)
                            .text_color(colors.text)
                            .child(Icon::Close.element()),
                    ),
            )
    }
}
