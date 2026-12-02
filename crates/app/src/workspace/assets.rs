//! The Assets panel (FEATURES.md §8, DESIGN.md §8 "Asset tile"): the file's
//! main components from `component.list`, grouped by page and by the `/`
//! folders in their names, with thumbnails rendered off the UI thread.
//! Clicking a tile places an instance in the middle of the view; dragging it
//! onto the canvas places one where it is dropped.
//!
//! Linked libraries follow the file's own components, one group each
//! (DESIGN.md §8 "Libraries"), read through [`Libraries`].

use std::{collections::HashMap, sync::Arc, time::Duration};

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, MouseButton, MouseDownEvent,
    RenderImage, SharedString, Subscription, Task, Window, div, img, prelude::*,
};
use image::{Frame as ImageFrame, ImageBuffer};
use misketch_core::{LibraryAsset, LibrarySnapshot, LinkedLibraryId, NodeId, geometry};
use misketch_editor::commands::ComponentList;
use serde_json::{Value, json};

use super::libraries::Libraries;
use crate::{
    components::{Button, ButtonKind, IconButton},
    components::{EmptyState, Menu, MenuSlot, ScrollArea, TextInput, TextInputEvent},
    icons::Icon,
    keymap::RunCommand,
    session::{Session, SessionEvent},
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// How long the document must stay still before thumbnails are redrawn.
const REDRAW_DELAY: Duration = Duration::from_millis(300);
/// How long edits must pause before the components are listed again.
const RELOAD_DELAY: Duration = Duration::from_millis(150);

/// Device pixels per page pixel at most in a thumbnail, so tiny components
/// are not blown up past a sharp 2x.
const MAX_THUMBNAIL_SCALE: f64 = 2.;

/// Where a thumbnail comes from: the file itself or a linked library.
type ThumbnailKey = (Option<LinkedLibraryId>, NodeId);

/// One main component (or component set) as a tile.
#[derive(Clone)]
struct Asset {
    id: NodeId,
    /// The library publishing it; `None` for the file's own components.
    library: Option<LinkedLibraryId>,
    size: geometry::Size,
    /// The last segment of the name.
    name: SharedString,
    /// The page name, then each folder of the name, joined by ` / `.
    group: SharedString,
    /// The whole name, for search.
    full_name: String,
}

/// A component being dragged from the Assets panel. The canvas places an
/// instance where it is dropped.
#[derive(Clone)]
pub struct DraggedComponent {
    /// The main component: in this file, or in `library`.
    pub component: NodeId,
    /// The linked library publishing it, if it is not the file's own.
    pub library: Option<LinkedLibraryId>,
    /// Its size, to center it on the pointer.
    pub size: geometry::Size,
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
    libraries: Entity<Libraries>,
    focus_handle: FocusHandle,
    search: Entity<TextInput>,
    assets: Vec<Asset>,
    thumbnails: HashMap<ThumbnailKey, Arc<RenderImage>>,
    redraw: Option<Task<()>>,
    /// Lists the components again once edits pause.
    pending_reload: Option<Task<()>>,
    menu: MenuSlot,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for AssetsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AssetsPanel {
    /// The components of `session`'s file and of its linked `libraries`,
    /// kept up to date.
    pub fn new(
        session: Entity<Session>,
        libraries: Entity<Libraries>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_placeholder("Search assets");
            input
        });
        let subscriptions = vec![
            cx.subscribe(&session, |this, _, event, cx| {
                if matches!(event, SessionEvent::Document) {
                    this.reload_soon(cx);
                }
            }),
            cx.observe(&libraries, |this, _, cx| this.reload(cx)),
            cx.subscribe(&search, |_, _, event: &TextInputEvent, cx| {
                if matches!(event, TextInputEvent::Changed) {
                    cx.notify();
                }
            }),
        ];
        let mut panel = Self {
            session,
            libraries,
            focus_handle: cx.focus_handle(),
            search,
            assets: Vec::new(),
            thumbnails: HashMap::new(),
            redraw: None,
            pending_reload: None,
            menu: MenuSlot::default(),
            _subscriptions: subscriptions,
        };
        panel.reload(cx);
        panel
    }

    /// After an edit, lists the components again once edits pause for
    /// [`RELOAD_DELAY`]: listing reads the whole document, too much to do
    /// on every frame of a drag.
    fn reload_soon(&mut self, cx: &mut Context<Self>) {
        self.pending_reload = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RELOAD_DELAY).await;
            let _ = this.update(cx, |this, cx| this.reload(cx));
        }));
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
        let pages = document.canvas_pages();
        // Components copied from libraries live on a hidden page: they are
        // the library's, listed under it below.
        let library_page = document.library_page();
        let page_order = |page: NodeId| pages.iter().position(|p| *p == page);
        let mut assets: Vec<(Option<usize>, Asset)> = listed
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let id: NodeId = serde_json::from_value(entry.get("id")?.clone()).ok()?;
                let page: Option<NodeId> = entry
                    .get("page")
                    .and_then(|page| serde_json::from_value(page.clone()).ok());
                if page.is_some() && page == library_page {
                    return None;
                }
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
                        library: None,
                        size: document.node(id).map(|node| node.size).unwrap_or_default(),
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
        let libraries = self.libraries.read(cx).libraries().to_vec();
        for library in libraries {
            let Ok(snapshot) = &library.snapshot else {
                continue;
            };
            let mut published: Vec<Asset> = snapshot
                .assets()
                .into_iter()
                .filter_map(|published| {
                    let LibraryAsset::Component(id) = published.asset else {
                        return None;
                    };
                    let mut segments: Vec<&str> =
                        published.name.split('/').map(str::trim).collect();
                    let leaf = segments.pop().unwrap_or_default().to_string();
                    let group = std::iter::once(library.linked.name.as_str())
                        .chain(segments)
                        .filter(|segment| !segment.is_empty())
                        .collect::<Vec<_>>()
                        .join(" / ");
                    Some(Asset {
                        id,
                        library: Some(library.linked.id),
                        size: published.size.unwrap_or_default(),
                        name: leaf.into(),
                        group: group.into(),
                        full_name: published.name.clone(),
                    })
                })
                .collect();
            published.sort_by(|a, b| (&a.group, &a.name).cmp(&(&b.group, &b.name)));
            self.assets.extend(published);
        }
        self.schedule_thumbnails(cx);
        cx.notify();
    }

    fn schedule_thumbnails(&mut self, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let document = session.editor().document().clone();
        let renderer = session.renderer().clone();
        let snapshots: HashMap<LinkedLibraryId, Arc<LibrarySnapshot>> = self
            .libraries
            .read(cx)
            .libraries()
            .iter()
            .filter_map(|library| Some((library.linked.id, library.snapshot.clone().ok()?)))
            .collect();
        let keys: Vec<ThumbnailKey> = self
            .assets
            .iter()
            .map(|asset| (asset.library, asset.id))
            .collect();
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
                    keys.into_iter()
                        .filter_map(|(library, id)| {
                            // A library's components draw from its own
                            // document (images from this project's assets
                            // may be missing; the shapes still show).
                            let source = match library {
                                Some(library) => snapshots.get(&library)?.document(),
                                None => &document,
                            };
                            let bounds = source.world_bounds(id);
                            let scale = (fit.0 / bounds.width())
                                .min(fit.1 / bounds.height())
                                .min(1.)
                                * MAX_THUMBNAIL_SCALE;
                            let image = renderer.render_node(source, id, scale);
                            Some((
                                (library, id),
                                (!image.is_empty()).then(|| Arc::new(upload(&image))),
                            ))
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
        library: Option<LinkedLibraryId>,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.session.read(cx).editor().document().page_of(component);
        let menu = Menu::build(window, cx, move |menu| {
            let menu = menu.item("Insert instance", move |window, cx| {
                dispatch(insert_instance(component, library), window, cx)
            });
            // A library's main component lives in the library's project.
            if library.is_some() {
                return menu;
            }
            menu.item("Go to main component", move |window, cx| {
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
        let library = asset.library;
        let thumbnail = self.thumbnails.get(&(library, id)).cloned();
        let dragged = DraggedComponent {
            component: id,
            library,
            size: asset.size,
            name: asset.name.clone(),
            thumbnail: thumbnail.clone(),
        };
        div()
            .id(SharedString::from(format!("asset-{library:?}-{id}")))
            .group("asset")
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .min_w_0()
            .cursor_pointer()
            .on_click(move |_, window, cx| dispatch(insert_instance(id, library), window, cx))
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    this.open_menu(id, library, event, window, cx)
                }),
            )
            .child(
                div()
                    .id(SharedString::from(format!("asset-well-{library:?}-{id}")))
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
            .ml(metrics::PANEL_PADDING)
            .mr(metrics::SPACE_1)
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
        let search = div()
            .flex()
            .flex_none()
            .items_center()
            .mr(metrics::PANEL_PADDING - metrics::SPACE_1)
            .child(div().flex_1().min_w_0().child(search))
            .child(div().mb(metrics::SPACE_2).child(
                IconButton::new("libraries", Icon::Link, "Libraries").on_click(|_, window, cx| {
                    dispatch(RunCommand::new("library.manage"), window, cx)
                }),
            ));
        let updates = self.libraries.read(cx).update_count();
        let updates_row = (updates > 0).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .h(metrics::ROW_HEIGHT)
                .px(metrics::PANEL_PADDING)
                .type_style(TypeStyle::Ui)
                .text_color(colors.text_2)
                .child(if updates == 1 {
                    "1 library update".to_string()
                } else {
                    format!("{updates} library updates")
                })
                .child(
                    Button::new("review-library-updates", "Review")
                        .kind(ButtonKind::Quiet)
                        .on_click(|_, window, cx| {
                            dispatch(RunCommand::new("library.manage"), window, cx)
                        }),
                )
        });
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
            .children(updates_row)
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

/// `instance.create` for `component` (of `library`, if given), in the
/// middle of the view.
fn insert_instance(component: NodeId, library: Option<LinkedLibraryId>) -> RunCommand {
    let arguments = match library {
        Some(library) => json!({ "component": component, "library": library }),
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
