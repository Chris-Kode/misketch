//! The Assets panel (FEATURES.md §8, DESIGN.md §8 "Asset tile"): the file's
//! main components from `component.list`, grouped by page and by the `/`
//! folders in their names, with thumbnails rendered off the UI thread.
//! Clicking a tile places an instance in the middle of the view; dragging it
//! onto the canvas places one where it is dropped.

use std::{collections::HashMap, sync::Arc, time::Duration};

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, MouseButton, MouseDownEvent,
    RenderImage, SharedString, Subscription, Task, Window, div, img, prelude::*,
};
use image::{Frame as ImageFrame, ImageBuffer};
use misketch_core::NodeId;
use misketch_editor::commands::ComponentList;
use serde_json::{Value, json};

use crate::{
    components::{EmptyState, Menu, MenuSlot, ScrollArea, TextInput, TextInputEvent},
    icons::Icon,
    keymap::RunCommand,
    session::{Session, SessionEvent},
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// How long the document must stay still before thumbnails are redrawn.
const REDRAW_DELAY: Duration = Duration::from_millis(300);

/// Device pixels per page pixel at most in a thumbnail, so tiny components
/// are not blown up past a sharp 2x.
const MAX_THUMBNAIL_SCALE: f64 = 2.;

/// One main component as a tile.
#[derive(Clone)]
struct Asset {
    id: NodeId,
    /// The last segment of the name.
    name: SharedString,
    /// The page name, then each folder of the name, joined by ` / `.
    group: SharedString,
    /// The whole name, for search.
    full_name: String,
}

/// A component being dragged from the Assets panel. The workspace places an
/// instance where it is dropped on the canvas.
#[derive(Clone)]
pub struct DraggedComponent {
    /// The main component.
    pub component: NodeId,
    name: SharedString,
    thumbnail: Option<Arc<RenderImage>>,
}

impl Render for DraggedComponent {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .px(metrics::SPACE_2)
            .py(metrics::SPACE_1)
            .floating(theme)
            .type_style(TypeStyle::Ui)
            .text_color(theme.colors().text)
            .children(self.thumbnail.clone().map(|thumbnail| {
                img(thumbnail)
                    .size(metrics::ICON)
                    .object_fit(gpui::ObjectFit::Contain)
            }))
            .child(self.name.clone())
    }
}

/// The Assets mode of the left panel's upper region.
pub struct AssetsPanel {
    session: Entity<Session>,
    focus_handle: FocusHandle,
    search: Entity<TextInput>,
    assets: Vec<Asset>,
    thumbnails: HashMap<NodeId, Arc<RenderImage>>,
    redraw: Option<Task<()>>,
    menu: MenuSlot,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for AssetsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AssetsPanel {
    /// The components of `session`'s file, kept up to date.
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_placeholder("Search assets");
            input
        });
        let subscriptions = vec![
            cx.subscribe(&session, |this, _, event, cx| {
                if matches!(event, SessionEvent::Document) {
                    this.reload(cx);
                }
            }),
            cx.subscribe(&search, |_, _, event: &TextInputEvent, cx| {
                if matches!(event, TextInputEvent::Changed) {
                    cx.notify();
                }
            }),
        ];
        let mut panel = Self {
            session,
            focus_handle: cx.focus_handle(),
            search,
            assets: Vec::new(),
            thumbnails: HashMap::new(),
            redraw: None,
            menu: MenuSlot::default(),
            _subscriptions: subscriptions,
        };
        panel.reload(cx);
        panel
    }

    /// Lists the components again and redraws their thumbnails once the
    /// document has been still for a moment.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let listed = self
            .session
            .update(cx, |session, cx| session.run(ComponentList::default(), cx))
            .unwrap_or_default();
        let session = self.session.read(cx);
        let document = session.editor().document();
        let page_order = |page: NodeId| document.pages().iter().position(|p| *p == page);
        let mut assets: Vec<(Option<usize>, Asset)> = listed
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let id: NodeId = serde_json::from_value(entry.get("id")?.clone()).ok()?;
                let page: Option<NodeId> = entry
                    .get("page")
                    .and_then(|page| serde_json::from_value(page.clone()).ok());
                let page_name = page
                    .and_then(|page| document.node(page))
                    .map(|page| page.name.clone())
                    .unwrap_or_default();
                let name = entry.get("name")?.as_str()?.to_string();
                let full_name = match entry.get("set_name").and_then(Value::as_str) {
                    Some(set) => format!("{set}/{name}"),
                    None => name,
                };
                let mut segments: Vec<&str> = full_name.split('/').map(str::trim).collect();
                let leaf = segments.pop().unwrap_or_default().to_string();
                let group = std::iter::once(page_name.as_str())
                    .chain(segments)
                    .filter(|segment| !segment.is_empty())
                    .collect::<Vec<_>>()
                    .join(" / ");
                Some((
                    page.and_then(page_order),
                    Asset {
                        id,
                        name: leaf.into(),
                        group: group.into(),
                        full_name,
                    },
                ))
            })
            .collect();
        assets.sort_by(|(page_a, a), (page_b, b)| {
            (page_a, &a.group, &a.name).cmp(&(page_b, &b.group, &b.name))
        });
        self.assets = assets.into_iter().map(|(_, asset)| asset).collect();
        self.schedule_thumbnails(cx);
        cx.notify();
    }

    fn schedule_thumbnails(&mut self, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let document = session.editor().document().clone();
        let renderer = session.renderer().clone();
        let ids: Vec<NodeId> = self.assets.iter().map(|asset| asset.id).collect();
        // The well is 64px tall and about as wide as half the panel; the
        // drawing keeps an 8px inset on every side.
        let fit = (
            f64::from(metrics::LEFT_PANEL_WIDTH / 2. - metrics::SPACE_6),
            f64::from(metrics::ASSET_THUMBNAIL - metrics::SPACE_4),
        );
        self.redraw = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REDRAW_DELAY).await;
            let drawn = cx
                .background_executor()
                .spawn(async move {
                    ids.into_iter()
                        .map(|id| {
                            let bounds = document.world_bounds(id);
                            let scale = (fit.0 / bounds.width())
                                .min(fit.1 / bounds.height())
                                .min(1.)
                                * MAX_THUMBNAIL_SCALE;
                            let image = renderer.render_node(&document, id, scale);
                            (id, (!image.is_empty()).then(|| Arc::new(upload(&image))))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| {
                this.thumbnails = drawn
                    .into_iter()
                    .filter_map(|(id, image)| Some((id, image?)))
                    .collect();
                cx.notify();
            })
            .ok();
        }));
    }

    fn visible_assets(&self, cx: &App) -> Vec<&Asset> {
        let query = self.search.read(cx).text().trim().to_lowercase();
        self.assets
            .iter()
            .filter(|asset| query.is_empty() || asset.full_name.to_lowercase().contains(&query))
            .collect()
    }

    fn open_menu(
        &mut self,
        component: NodeId,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.session.read(cx).editor().document().page_of(component);
        let menu = Menu::build(window, cx, move |menu| {
            menu.item("Insert instance", move |window, cx| {
                dispatch(insert_instance(component, None), window, cx)
            })
            .item("Go to main component", move |window, cx| {
                if let Some(page) = page {
                    dispatch(
                        RunCommand::with_arguments("page.switch", json!({ "page": page })),
                        window,
                        cx,
                    );
                }
                dispatch(
                    RunCommand::with_arguments("selection.set", json!({ "layers": [component] })),
                    window,
                    cx,
                );
                dispatch(RunCommand::new("view.zoom_to_selection"), window, cx);
            })
        });
        self.menu.open(
            menu,
            Some(event.position),
            window,
            cx,
            |panel: &mut AssetsPanel| &mut panel.menu,
        );
    }

    fn render_tile(&self, asset: &Asset, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let id = asset.id;
        let thumbnail = self.thumbnails.get(&id).cloned();
        let dragged = DraggedComponent {
            component: id,
            name: asset.name.clone(),
            thumbnail: thumbnail.clone(),
        };
        div()
            .id(("asset", id.0))
            .group("asset")
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .min_w_0()
            .cursor_pointer()
            .on_click(move |_, window, cx| dispatch(insert_instance(id, None), window, cx))
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    this.open_menu(id, event, window, cx)
                }),
            )
            .child(
                div()
                    .id(("asset-well", id.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(metrics::ASSET_THUMBNAIL)
                    .p(metrics::SPACE_2)
                    .rounded(radius::R2)
                    .bg(colors.canvas)
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .group_hover("asset", |style| style.border_color(colors.rule_strong))
                    .active(|style| style.border_color(colors.accent))
                    .children(thumbnail.map(|thumbnail| {
                        img(thumbnail)
                            .size_full()
                            .object_fit(gpui::ObjectFit::ScaleDown)
                    })),
            )
            .child(
                div()
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text_2)
                    .truncate()
                    .child(asset.name.clone()),
            )
    }
}

impl Render for AssetsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let searching = self.search.read(cx).is_focused(window);
        let visible: Vec<Asset> = self.visible_assets(cx).into_iter().cloned().collect();
        let mut groups: Vec<(SharedString, Vec<Asset>)> = Vec::new();
        for asset in visible {
            match groups.last_mut() {
                Some((group, assets)) if *group == asset.group => assets.push(asset),
                _ => groups.push((asset.group.clone(), vec![asset])),
            }
        }
        let empty = if self.assets.is_empty() {
            Some("No components yet. Select layers and press ⌥⌘K to make one.")
        } else if groups.is_empty() {
            Some("No components match")
        } else {
            None
        };
        let search = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(metrics::SPACE_1)
            .mx(metrics::PANEL_PADDING)
            .mb(metrics::SPACE_2)
            .h(metrics::CONTROL_HEIGHT)
            .px(metrics::SPACE_2)
            .rounded(radius::R2)
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.rule)
            .when(searching, |this| this.focus_ring(theme))
            .type_style(TypeStyle::Ui)
            .text_color(colors.text)
            .child(
                div()
                    .flex_none()
                    .text_color(colors.text_3)
                    .child(Icon::Search.element()),
            )
            .child(div().flex_1().min_w_0().child(self.search.clone()));
        let groups: Vec<(SharedString, Vec<gpui::AnyElement>)> = groups
            .into_iter()
            .map(|(group, assets)| {
                let tiles = assets
                    .iter()
                    .map(|asset| self.render_tile(asset, cx).into_any_element())
                    .collect();
                (group, tiles)
            })
            .collect();
        let tiles = groups.into_iter().map(|(group, tiles)| {
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(metrics::ROW_HEIGHT)
                        .type_style(TypeStyle::Label)
                        .text_color(colors.text_2)
                        .truncate()
                        .child(group),
                )
                .child(
                    div()
                        .grid()
                        .grid_cols(2)
                        .gap(metrics::SPACE_2)
                        .children(tiles),
                )
        });
        div()
            .id("assets")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .child(search)
            .child(match empty {
                Some(text) => EmptyState::new(text).into_any_element(),
                None => ScrollArea::new("assets-scroll")
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .px(metrics::PANEL_PADDING)
                            .pb(metrics::SPACE_3)
                            .children(tiles),
                    )
                    .into_any_element(),
            })
            .children(
                self.menu
                    .render(cx, |panel: &mut AssetsPanel| &mut panel.menu),
            )
    }
}

/// `instance.create` for `component`, at `position` in page coordinates or
/// in the middle of the view.
pub fn insert_instance(component: NodeId, position: Option<(f64, f64)>) -> RunCommand {
    let arguments = match position {
        Some((x, y)) => json!({ "component": component, "x": x, "y": y }),
        None => json!({ "component": component }),
    };
    RunCommand::with_arguments("instance.create", arguments)
}

fn dispatch(command: RunCommand, window: &mut Window, cx: &mut App) {
    window.dispatch_action(Box::new(command), cx)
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
