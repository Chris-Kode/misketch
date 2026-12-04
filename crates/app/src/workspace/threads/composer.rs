//! The composer (DESIGN.md §8, *Composer*, *Layer tag*, *Selection tags*,
//! *Reference image*): one box with what goes with the next message, used at
//! the bottom of the Agent tab and in the comment popover.
//!
//! The composer knows what a message carries: the text with its layer tags
//! (your selection offered as tags while nothing else is written, layers
//! named after `@`, layers clicked in pick mode) and reference images. It
//! hands the finished [`Request`] to its owner and never talks to the agent
//! itself, so the same composer starts a thread, continues one and answers
//! at a pin.

use std::{ops::Range, path::PathBuf, rc::Rc, sync::Arc};

use gpui::{
    App, Context, ElementId, Entity, EventEmitter, Focusable, ImageFormat, ImageSource,
    IntoElement, KeyBinding, ObjectFit, PathPromptOptions, SharedString, Subscription, Window,
    actions, div, img, prelude::*,
};
use misketch_agent::{Model, Thinking};
use misketch_core::NodeId;
use misketch_editor::Editor;

use super::picker::LayerPicker;
use crate::{
    agent::{Choice, Request, tags},
    app::FocusNext,
    components::{
        IconButton, Select, TextArea, TextAreaEvent, Token, button::focus_handle_for,
        select::SelectEvent, text_area, text_input, tooltip::Tooltip,
    },
    icons::Icon,
    session::{Session, SessionEvent},
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion, radius},
};

/// Files a drop takes as reference images, by extension; their contents
/// are checked when they are attached.
const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// The key context of a composer whose layer picker is open.
const PICKER_CONTEXT: &str = "LayerPicker";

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
pub(crate) enum ComposerEvent {
    /// The person sent this request (never empty).
    Send(Request),
    /// The person chose a model or thinking level.
    Chose(Choice),
    /// The person pressed Stop.
    Stop,
    /// Escape was pressed with nothing of the composer's own to close.
    Cancelled,
    /// Something could not be attached; the text says what to do (a toast).
    Notice(SharedString),
}

/// The composer. See the module documentation.
pub(crate) struct Composer {
    session: Entity<Session>,
    text: Entity<TextArea>,
    model: Entity<Select>,
    thinking: Entity<Select>,
    placeholder: &'static str,
    /// The placeholder the field shows now (the drop state's, or
    /// `placeholder`).
    shown_placeholder: &'static str,
    choice: Choice,
    /// Whether the thread this writes to is working: Send becomes Stop.
    busy: bool,
    /// The attached images (the request's text stays empty until sending).
    attached: Request,
    /// One thumbnail per attached image, made once so it is decoded once.
    thumbnails: Vec<Arc<gpui::Image>>,
    /// The layers each tag in the field stands for, by the tag's key.
    tagged: Vec<Vec<NodeId>>,
    /// The keys of the tags offered from your selection.
    offered: Range<usize>,
    /// The selection those were offered for; it is not offered again until
    /// it changes, so a removed tag stays removed.
    offered_for: Option<Vec<NodeId>>,
    picker: Option<LayerPicker>,
    /// Image files that fit are dragged over the composer or its tab.
    drop_ready: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    /// A composer for `session`'s project, choosing `choice` until told
    /// otherwise, with your selection offered as tags.
    pub(crate) fn new(
        session: Entity<Session>,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = cx.new(|cx| {
            let mut text = TextArea::new(window, cx);
            text.set_lines(metrics::COMPOSER_LINES_MIN, metrics::COMPOSER_LINES_MAX);
            text
        });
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
            .quiet("Thinking")
            .opens_upward()
        });
        let typing = cx.subscribe(&text, Self::on_text_event);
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
        let layers = cx.subscribe(&session, |this, session, event, cx| match event {
            SessionEvent::Selection(actor) if *actor == session.read(cx).editor().you() => {
                this.offer_selection(cx)
            }
            SessionEvent::Picked(layer) => {
                if session.read(cx).picking_for() == Some(cx.entity_id()) {
                    this.insert_tag(None, *layer, cx);
                }
            }
            SessionEvent::PickMode => cx.notify(),
            _ => {}
        });
        let mut composer = Self {
            session,
            text,
            model,
            thinking,
            placeholder: "",
            shown_placeholder: "",
            choice,
            busy: false,
            attached: Request::default(),
            thumbnails: Vec::new(),
            tagged: Vec::new(),
            offered: 0..0,
            offered_for: None,
            picker: None,
            drop_ready: false,
            _subscriptions: vec![typing, chose_model, chose_thinking, layers],
        };
        composer.offer_selection(cx);
        composer
    }

    /// Shows `placeholder` while the field is empty, `choice` in the
    /// selects and, while `busy`, Stop in place of Send. Cheap when nothing
    /// changed, so the owner calls it whenever it draws.
    pub(crate) fn set_context(
        &mut self,
        placeholder: &'static str,
        choice: Choice,
        busy: bool,
        cx: &mut Context<Self>,
    ) {
        if self.placeholder != placeholder || self.busy != busy {
            self.placeholder = placeholder;
            self.busy = busy;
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
    pub(crate) fn set_reported_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        let tooltip = match model {
            Some(model) => format!("Model · {model}"),
            None => "Model".to_owned(),
        };
        self.model
            .update(cx, |select, cx| select.set_tooltip(tooltip, cx));
    }

    /// Moves the keyboard into the field.
    pub(crate) fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.text.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Offers your selection as tags again, even the removed ones, if
    /// nothing else is written.
    /// Writes an example request in the field, to change before sending,
    /// in place of nothing or of another example; words of yours stay.
    pub(crate) fn suggest(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let written = self.text.read(cx).text().to_owned();
        let example = crate::commands::example_requests().any(|(other, _)| other == written);
        if example || self.only_offered(cx) {
            self.tagged.clear();
            self.offered = 0..0;
            self.offered_for = None;
            self.text.update(cx, |text, cx| text.set_text(words, cx));
            cx.notify();
        }
        self.focus(window, cx);
    }

    pub(crate) fn show_selection(&mut self, cx: &mut Context<Self>) {
        self.offered_for = None;
        self.offer_selection(cx);
    }

    /// Files are dragged at the composer or its tab: `over` it or not. The
    /// drop state shows only for image files the message has room for.
    pub(crate) fn drag_moved(&mut self, paths: &[PathBuf], over: bool, cx: &mut Context<Self>) {
        let ready = over
            && self.attached.images().len() < metrics::REFERENCE_IMAGES_MAX
            && !paths.is_empty()
            && paths.iter().all(|path| looks_like_image(path));
        if ready != self.drop_ready {
            self.drop_ready = ready;
            cx.notify();
        }
    }

    /// Files were dropped or chosen: each image is attached after the ones
    /// there, and the first problem is reported.
    pub(crate) fn drop_files(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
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

    fn on_text_event(
        &mut self,
        _: Entity<TextArea>,
        event: &TextAreaEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextAreaEvent::Submitted => self.send(cx),
            TextAreaEvent::PastedImage(bytes) => {
                let result = self.attached.attach_pasted(bytes.clone());
                self.attached_or_report(result, cx);
            }
            TextAreaEvent::Changed => {
                self.picker =
                    LayerPicker::at_caret(self.session.read(cx).editor(), self.text.read(cx));
                cx.notify();
            }
            TextAreaEvent::Cancelled => {
                if self.is_picking(cx) {
                    self.session
                        .update(cx, |session, cx| session.stop_picking(cx));
                } else {
                    cx.emit(ComposerEvent::Cancelled);
                }
            }
        }
    }

    /// Whether the field holds nothing but tags offered from the selection.
    fn only_offered(&self, cx: &App) -> bool {
        let area = self.text.read(cx);
        let mut at = 0;
        for token in area.tokens() {
            if !self.offered.contains(&token.key)
                || !area.text()[at..token.range.start].trim().is_empty()
            {
                return false;
            }
            at = token.range.end;
        }
        area.text()[at..].trim().is_empty()
    }

    /// Puts your selection in the field as tags, while nothing else is
    /// written there and it is not the selection offered already.
    fn offer_selection(&mut self, cx: &mut Context<Self>) {
        let editor = self.session.read(cx).editor();
        let selection = your_selection(editor);
        if self.offered_for.as_ref() == Some(&selection) || !self.only_offered(cx) {
            return;
        }
        let mut text = String::new();
        let mut tokens = Vec::new();
        let first = self.tagged.len();
        for layers in tags::offered(&selection) {
            if let Some(words) = tags::words_for(editor, &layers) {
                tokens.push(Token {
                    range: text.len()..text.len() + words.len(),
                    key: self.tagged.len(),
                });
                text.push_str(&words);
                text.push(' ');
                self.tagged.push(layers);
            }
        }
        self.offered = first..self.tagged.len();
        self.offered_for = Some(selection);
        self.text
            .update(cx, |area, cx| area.set_tokenized_text(text, tokens, cx));
        self.picker = None;
        cx.notify();
    }

    /// Puts a tag naming `layer` over `range` of the text (at the caret for
    /// `None`).
    fn insert_tag(&mut self, range: Option<Range<usize>>, layer: NodeId, cx: &mut Context<Self>) {
        let Some(words) = tags::words_for(self.session.read(cx).editor(), &[layer]) else {
            return;
        };
        let key = self.tagged.len();
        self.tagged.push(vec![layer]);
        self.picker = None;
        self.text
            .update(cx, |area, cx| area.insert_token(range, &words, key, cx));
    }

    /// Tags the layer the picker has highlighted, or `layer`.
    fn choose(&mut self, layer: Option<NodeId>, cx: &mut Context<Self>) {
        if let Some(picker) = &self.picker {
            let layer = layer.unwrap_or_else(|| picker.highlighted());
            self.insert_tag(Some(picker.replaces()), layer, cx);
        }
    }

    fn move_highlight(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.picker {
            picker.move_by(step);
            cx.notify();
        }
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        if self.picker.take().is_some() {
            cx.notify();
        }
    }

    fn is_picking(&self, cx: &mut Context<Self>) -> bool {
        self.session.read(cx).picking_for() == Some(cx.entity_id())
    }

    /// Starts pick mode for this composer, or ends it.
    fn toggle_picking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = cx.entity_id();
        let picking = self.is_picking(cx);
        self.session.update(cx, |session, cx| {
            if picking {
                session.stop_picking(cx)
            } else {
                session.start_picking(picker, cx)
            }
        });
        self.focus(window, cx);
    }

    /// Asks for image files to attach.
    fn choose_images(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |composer, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let _ = composer.update(cx, |this, cx| this.drop_files(&paths, cx));
        })
        .detach();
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

    /// Whether there is nothing to send: tags offered from the selection
    /// alone say nothing.
    fn is_empty(&self, cx: &App) -> bool {
        self.only_offered(cx) && self.attached.images().is_empty()
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.is_empty(cx) {
            return;
        }
        let area = self.text.read(cx);
        let mut request = std::mem::take(&mut self.attached);
        request.text = area.text().to_owned();
        request.tags = area
            .tokens()
            .iter()
            .map(|token| tags::LayerTag {
                start: token.range.start,
                end: token.range.end,
                layers: self.tagged[token.key].clone(),
            })
            .collect();
        self.thumbnails.clear();
        self.tagged.clear();
        self.offered = 0..0;
        self.offered_for = None;
        self.picker = None;
        self.text.update(cx, |text, cx| text.set_text("", cx));
        if self.is_picking(cx) {
            self.session
                .update(cx, |session, cx| session.stop_picking(cx));
        }
        self.offer_selection(cx);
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
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(metrics::SPACE_1)
                .px(metrics::SPACE_2)
                .pt(metrics::SPACE_2)
                .children(thumbnails),
        )
    }

    /// The row inside the box: attach, tag and the selects at the left,
    /// Send (Stop while the thread works) at the right.
    fn render_bottom_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let picking = self.is_picking(cx);
        let action = if self.busy {
            IconButton::new("stop", Icon::Stop, "Stop")
                .primary()
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ComposerEvent::Stop)))
        } else {
            IconButton::new("send", Icon::Send, "Send")
                .primary()
                .shortcut("enter")
                .disabled(self.is_empty(cx))
                .on_click(cx.listener(|this, _, _, cx| this.send(cx)))
        };
        div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_1)
            .px(metrics::SPACE_1)
            .pb(metrics::SPACE_1)
            .child(
                IconButton::new("attach", Icon::Image, "Attach image")
                    .on_click(cx.listener(|this, _, _, cx| this.choose_images(cx))),
            )
            .child(
                IconButton::new("tag", Icon::Target, "Tag layers")
                    .active(picking)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_picking(window, cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .gap(metrics::SPACE_1)
                    .child(self.model.clone())
                    .child(self.thinking.clone()),
            )
            .child(action)
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let focused = self.text.read(cx).is_focused(window);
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
        // The picker goes when the caret leaves its `@` or focus the field.
        if self
            .picker
            .as_ref()
            .is_some_and(|picker| !focused || !picker.is_current(self.text.read(cx)))
        {
            self.picker = None;
        }
        let picker = self.picker.as_ref().and_then(|picker| {
            let composer = cx.weak_entity();
            picker.render(
                self.text.read(cx),
                move |layer, _, cx| {
                    let _ = composer.update(cx, |this, cx| this.choose(Some(layer), cx));
                },
                cx,
            )
        });
        let attachments = self.render_attachments(cx);
        let picking_by_name = self.picker.is_some();
        div()
            .flex()
            .flex_col()
            .rounded(radius::R2)
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.rule)
            .when(focused, |this| this.focus_ring(Theme::of(cx)))
            .when(dropping, |this| {
                this.border_color(colors.accent).bg(colors.accent_wash)
            })
            // While the picker is open the field's keys move through it;
            // they are taken on the way down to the field.
            .when(picking_by_name, |this| {
                this.key_context(PICKER_CONTEXT)
                    .capture_action(cx.listener(|this, _: &text_area::Up, _, cx| {
                        cx.stop_propagation();
                        this.move_highlight(-1, cx)
                    }))
                    .capture_action(cx.listener(|this, _: &text_area::Down, _, cx| {
                        cx.stop_propagation();
                        this.move_highlight(1, cx)
                    }))
                    .capture_action(cx.listener(|this, _: &text_input::Submit, _, cx| {
                        cx.stop_propagation();
                        this.choose(None, cx)
                    }))
                    .capture_action(cx.listener(|this, _: &FocusNext, _, cx| {
                        cx.stop_propagation();
                        this.choose(None, cx)
                    }))
                    .capture_action(cx.listener(|this, _: &text_input::Cancel, _, cx| {
                        cx.stop_propagation();
                        this.close_picker(cx)
                    }))
            })
            .children(attachments)
            .child(
                div()
                    .p(metrics::SPACE_2)
                    .type_style(TypeStyle::Body)
                    .text_color(colors.text)
                    .child(self.text.clone()),
            )
            .child(self.render_bottom_row(cx))
            .children(picker)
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
