//! Each actor's own view of the page: zoom, scroll and follow.

use kurbo::{Point, Size};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::registry::Registry;
use crate::{ActorId, Category, Command, CommandError, CommandKind, Context, Shortcut, Viewport};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<ViewSet>();
    registry.add::<ViewZoomIn>();
    registry.add::<ViewZoomOut>();
    registry.add::<ViewZoomToFit>();
    registry.add::<ViewZoomToSelection>();
    registry.add::<ViewZoomTo100>();
    registry.add::<ViewFollow>();
    registry.add::<ViewSetOption>();
}

/// Replaces the actor's viewport, which stops following anyone.
fn set_viewport(context: &mut Context, viewport: Viewport) {
    let actor = context.actor_mut();
    actor.viewport = Viewport {
        zoom: viewport.zoom.clamp(Viewport::MIN_ZOOM, Viewport::MAX_ZOOM),
        ..viewport
    };
    actor.following = None;
}

/// Changes the zoom by `factor`, keeping the center.
fn zoom_by(context: &mut Context, factor: f64) {
    let mut viewport = context.actor().viewport;
    viewport.zoom *= factor;
    set_viewport(context, viewport);
}

/// Scrolls and zooms the view.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ViewSet {
    /// The page x at the center of the view. Omit to keep.
    pub x: Option<f64>,
    /// The page y at the center of the view. Omit to keep.
    pub y: Option<f64>,
    /// Zoom level: 1 is 100%, 2 is 200%. Omit to keep.
    pub zoom: Option<f64>,
    /// The view's width in screen pixels, reported by the window. Omit to
    /// keep.
    pub screen_width: Option<f64>,
    /// The view's height in screen pixels. Omit to keep.
    pub screen_height: Option<f64>,
}

impl Command for ViewSet {
    type Output = ();
    const ID: &'static str = "view.set";
    const LABEL: &'static str = "Set view";
    const DESCRIPTION: &'static str = "Moves your view to center on a page point and/or sets the zoom level (and, for the window, the view size). Returns nothing.";
    const CATEGORY: Category = Category::View;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let current = context.actor().viewport;
        let viewport = Viewport {
            center: Point::new(
                self.x.unwrap_or(current.center.x),
                self.y.unwrap_or(current.center.y),
            ),
            zoom: self.zoom.unwrap_or(current.zoom),
            size: Size::new(
                self.screen_width.unwrap_or(current.size.width).max(1.0),
                self.screen_height.unwrap_or(current.size.height).max(1.0),
            ),
        };
        set_viewport(context, viewport);
        Ok(())
    }
}

/// Zooms in.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ViewZoomIn {}

impl Command for ViewZoomIn {
    type Output = ();
    const ID: &'static str = "view.zoom_in";
    const LABEL: &'static str = "Zoom in";
    const DESCRIPTION: &'static str =
        "Doubles your zoom level around the view's center. Returns nothing.";
    const CATEGORY: Category = Category::View;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("="), Shortcut::new("cmd-=")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        zoom_by(context, 2.0);
        Ok(())
    }
}

/// Zooms out.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ViewZoomOut {}

impl Command for ViewZoomOut {
    type Output = ();
    const ID: &'static str = "view.zoom_out";
    const LABEL: &'static str = "Zoom out";
    const DESCRIPTION: &'static str =
        "Halves your zoom level around the view's center. Returns nothing.";
    const CATEGORY: Category = Category::View;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("minus"), Shortcut::new("cmd-minus")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        zoom_by(context, 0.5);
        Ok(())
    }
}

/// Zooms to show everything on the page.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ViewZoomToFit {}

impl Command for ViewZoomToFit {
    type Output = ();
    const ID: &'static str = "view.zoom_to_fit";
    const LABEL: &'static str = "Zoom to fit";
    const DESCRIPTION: &'static str =
        "Zooms your view to show every layer on the current page. Returns nothing.";
    const CATEGORY: Category = Category::View;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("shift-1")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let viewport = crate::editor::framed_page(
            context.document(),
            context.actor().page,
            context.actor().viewport,
        );
        set_viewport(context, viewport);
        Ok(())
    }
}

/// Zooms to the selection.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ViewZoomToSelection {}

impl Command for ViewZoomToSelection {
    type Output = ();
    const ID: &'static str = "view.zoom_to_selection";
    const LABEL: &'static str = "Zoom to selection";
    const DESCRIPTION: &'static str =
        "Zooms your view to fit the selected layers. Returns nothing.";
    const CATEGORY: Category = Category::View;
    const KIND: CommandKind = CommandKind::View;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("shift-2")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&crate::Targets::selection())?;
        let bounds = context
            .document()
            .bounds_of(layers)
            .expect("targets are never empty");
        let viewport = context.actor().viewport.framing(bounds, Viewport::MAX_ZOOM);
        set_viewport(context, viewport);
        Ok(())
    }
}

/// Zooms to 100%.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ViewZoomTo100 {}

impl Command for ViewZoomTo100 {
    type Output = ();
    const ID: &'static str = "view.zoom_to_100";
    const LABEL: &'static str = "Zoom to 100%";
    const DESCRIPTION: &'static str =
        "Sets your zoom level to 100%, keeping the view's center. Returns nothing.";
    const CATEGORY: Category = Category::View;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("shift-0"), Shortcut::new("cmd-0")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let mut viewport = context.actor().viewport;
        viewport.zoom = 1.0;
        set_viewport(context, viewport);
        Ok(())
    }
}

/// Follows another actor's view.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ViewFollow {
    /// The actor to follow. Omit to stop following.
    pub actor: Option<ActorId>,
}

impl Command for ViewFollow {
    type Output = ();
    const ID: &'static str = "view.follow";
    const LABEL: &'static str = "Follow";
    const DESCRIPTION: &'static str = "Makes your view follow another actor's page and viewport until you move your own view; omit `actor` to stop. Returns nothing.";
    const CATEGORY: Category = Category::View;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        if let Some(leader) = self.actor {
            if leader == context.actor().id {
                return Err(CommandError::failed(
                    "You cannot follow yourself. Pick another actor.",
                ));
            }
            if !context.actors().any(|actor| actor.id == leader) {
                return Err(CommandError::failed(format!(
                    "Actor {leader} is not in this file. Read document.summary for who is here."
                )));
            }
        }
        context.actor_mut().following = self.actor;
        Ok(())
    }
}

/// A canvas aid an actor can show or hide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ViewOption {
    /// Rulers along the canvas edges.
    Rulers,
    /// Frames' layout grids.
    LayoutGrids,
    /// The pixel grid at high zoom.
    PixelGrid,
    /// Outlines instead of rendered content.
    Outlines,
    /// Pins of resolved comments.
    ResolvedComments,
}

/// Shows or hides a canvas aid.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ViewSetOption {
    /// The aid.
    pub option: ViewOption,
    /// `true` shows it, `false` hides it. Omit to toggle.
    pub enabled: Option<bool>,
}

impl Command for ViewSetOption {
    type Output = ();
    const ID: &'static str = "view.set_option";
    const LABEL: &'static str = "Show/hide canvas aid";
    const DESCRIPTION: &'static str = "Shows or hides rulers, layout grids, the pixel grid, outline mode or resolved comments in your own view; without `enabled` it toggles. Returns nothing.";
    const CATEGORY: Category = Category::View;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[
        Shortcut::with("shift-r", r#"{"option":"rulers"}"#),
        Shortcut::with("ctrl-g", r#"{"option":"layout_grids"}"#),
        Shortcut::with("shift-'", r#"{"option":"pixel_grid"}"#),
        Shortcut::with("cmd-y", r#"{"option":"outlines"}"#),
    ];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let view = &mut context.actor_mut().view;
        let flag = match self.option {
            ViewOption::Rulers => &mut view.rulers,
            ViewOption::LayoutGrids => &mut view.layout_grids,
            ViewOption::PixelGrid => &mut view.pixel_grid,
            ViewOption::Outlines => &mut view.outlines,
            ViewOption::ResolvedComments => &mut view.resolved_comments,
        };
        *flag = self.enabled.unwrap_or(!*flag);
        Ok(())
    }
}
