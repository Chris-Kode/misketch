//! The client's one icon set (DESIGN.md §8): drawn on a 16px grid with a 1.5px
//! stroke, square caps, no fill and `currentColor`, so every icon takes the
//! color of the text around it.
//!
//! Outer edges sit on whole pixels (strokes centered on `n.75` / `n.25`) so the
//! glyphs stay crisp at 1x. The SVG documents are generated from the path data
//! below and served from the binary by [`crate::assets::Assets`].

use gpui::{
    App, IntoElement, RenderOnce, StyleRefinement, Styled, Svg, Transformation, Window, svg,
};

use crate::theme::metrics;

macro_rules! icons {
    ($($variant:ident => $name:literal, $doc:literal, $body:literal;)*) => {
        /// Every icon in the set.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon {
            $(#[doc = $doc] $variant,)*
        }

        impl Icon {
            /// Every icon, in declaration order (the gallery shows them all).
            pub const ALL: &[Icon] = &[$(Icon::$variant,)*];

            /// The icon's stable name, as used in its asset path.
            pub fn name(self) -> &'static str {
                match self { $(Icon::$variant => $name,)* }
            }

            fn body(self) -> &'static str {
                match self { $(Icon::$variant => $body,)* }
            }
        }
    };
}

icons! {
    // Tools.
    Move => "move", "The move tool: a pointer arrow.",
        r#"<path d="M3.75 2.75V12.5L6.5 10.25L8.25 13.5L9.75 12.75L8.25 9.5H11.75Z"/>"#;
    Frame => "frame", "The frame tool and frame layers.",
        r#"<path d="M5.25 2.25V13.75M10.75 2.25V13.75M2.25 5.25H13.75M2.25 10.75H13.75"/>"#;
    Section => "section", "The section tool and section layers.",
        r#"<path d="M2.75 6.25V13.25H13.25V6.25ZM2.75 6.25V2.75H7.25V6.25"/>"#;
    Rectangle => "rectangle", "Rectangle shapes.",
        r#"<path d="M2.75 3.75H13.25V12.25H2.75Z"/>"#;
    Ellipse => "ellipse", "Ellipse shapes.",
        r#"<circle cx="8" cy="8" r="5.25"/>"#;
    Line => "line", "Line shapes.",
        r#"<path d="M3.5 12.5L12.5 3.5"/>"#;
    Arrow => "arrow", "Arrow shapes.",
        r#"<path d="M3.5 12.5L12.5 3.5M7.25 3.5H12.5V8.75"/>"#;
    ArrowRight => "arrow-right", "Toward something out of view (turned to point at it).",
        r#"<path d="M2.75 8H13.25M9 3.75L13.25 8L9 12.25"/>"#;
    Polygon => "polygon", "Polygon shapes.",
        r#"<path d="M8 2.75L13.25 12.75H2.75Z"/>"#;
    Star => "star", "Star shapes.",
        r#"<path d="M8 2.75L9.41 6.56L13.47 6.72L10.28 9.24L11.38 13.15L8 10.9L4.62 13.15L5.72 9.24L2.53 6.72L6.59 6.56Z"/>"#;
    Pen => "pen", "The pen tool.",
        r#"<path d="M5.75 2.75H10.25L12.25 8L8 13.25L3.75 8ZM8 13.25V9.25"/>"#;
    Pencil => "pencil", "The pencil tool.",
        r#"<path d="M3 13L3.75 10.25L10.75 3.25L12.75 5.25L5.75 12.25ZM9.25 4.75L11.25 6.75"/>"#;
    Text => "text", "The text tool and text layers.",
        r#"<path d="M3.25 5V3.25H12.75V5M8 3.25V12.75M6 12.75H10"/>"#;
    Pin => "pin", "A thread pinned to the canvas.",
        r#"<path d="M5.75 2.75H10.25M6.25 2.75V7.25L4.25 9.75H11.75L9.75 7.25V2.75M8 9.75V13.25"/>"#;
    Target => "target", "Tagging layers by clicking them.",
        r#"<circle cx="8" cy="8" r="4.25"/><path d="M8 1.75V4.75M8 11.25V14.25M1.75 8H4.75M11.25 8H14.25"/>"#;
    Comment => "comment", "The comment tool and comments.",
        r#"<path d="M2.75 3.25H13.25V10.75H7.25L4.75 13V10.75H2.75Z"/>"#;
    Hand => "hand", "The hand tool.",
        r#"<path d="M4.75 9.75V4.25M7.75 7.75V2.75M10.75 8.25V4.75M4.75 7.75V10.25C4.75 12.1 6.05 13.25 7.75 13.25C9.45 13.25 10.75 12.1 10.75 10.25V7.75M4.75 10.25L2.75 8.25"/>"#;
    Scale => "scale", "The scale tool.",
        r#"<path d="M2.75 8.75H7.25V13.25H2.75ZM7.25 8.75L12.75 3.25M9 3.25H12.75V7"/>"#;

    // Layer kinds not covered by a tool.
    Group => "group", "Group layers.",
        r#"<path d="M2.75 5.75V2.75H5.75M10.25 2.75H13.25V5.75M13.25 10.25V13.25H10.25M5.75 13.25H2.75V10.25"/>"#;
    Component => "component", "Main component layers.",
        r#"<path d="M8 2.25L9.75 4L8 5.75L6.25 4ZM12 6.25L13.75 8L12 9.75L10.25 8ZM8 10.25L9.75 12L8 13.75L6.25 12ZM4 6.25L5.75 8L4 9.75L2.25 8Z"/>"#;
    Instance => "instance", "Instance layers.",
        r#"<path d="M8 2.5L13.5 8L8 13.5L2.5 8Z"/>"#;
    Image => "image", "Image layers and image fills.",
        r#"<path d="M2.75 2.75H13.25V13.25H2.75ZM2.75 10.75L6 7.5L10.75 12.25M9.25 10.75L10.75 9.25L13.25 11.75"/><circle cx="10.25" cy="5.75" r="1"/>"#;
    Vector => "vector", "Vector layers.",
        r#"<path d="M2.75 11.25H4.75V13.25H2.75ZM11.25 2.75H13.25V4.75H11.25ZM4.75 11.25C5.75 6.25 10.25 9.75 11.25 4.75"/>"#;
    Boolean => "boolean", "Boolean group layers.",
        r#"<path d="M2.75 2.75H9.75V9.75H2.75ZM6.25 6.25H13.25V13.25H6.25Z"/>"#;

    // Layer state.
    Visible => "visible", "A visible layer.",
        r#"<path d="M1.75 8C3.5 5 5.5 3.75 8 3.75C10.5 3.75 12.5 5 14.25 8C12.5 11 10.5 12.25 8 12.25C5.5 12.25 3.5 11 1.75 8Z"/><circle cx="8" cy="8" r="2"/>"#;
    Hidden => "hidden", "A hidden layer.",
        r#"<path d="M1.75 6.5C3.5 9 5.5 10.25 8 10.25C10.5 10.25 12.5 9 14.25 6.5M8 10.25V12.75M4.75 9.5L3.5 11.25M11.25 9.5L12.5 11.25"/>"#;
    Lock => "lock", "A locked layer.",
        r#"<path d="M3.75 7.25H12.25V13.25H3.75ZM5.75 7.25V5.25C5.75 2.25 10.25 2.25 10.25 5.25V7.25"/>"#;
    Unlock => "unlock", "An unlocked layer.",
        r#"<path d="M3.75 7.25H12.25V13.25H3.75ZM5.75 7.25V5.25C5.75 2.25 10.25 2.25 10.25 4.75"/>"#;

    // Navigation and common actions.
    ChevronDown => "chevron-down", "Opens downward; an expanded tree row.",
        r#"<path d="M4.75 6.25L8 9.5L11.25 6.25"/>"#;
    ChevronRight => "chevron-right", "A collapsed tree row; a submenu.",
        r#"<path d="M6.25 4.75L9.5 8L6.25 11.25"/>"#;
    ChevronUp => "chevron-up", "Opens upward.",
        r#"<path d="M4.75 9.75L8 6.5L11.25 9.75"/>"#;
    ChevronLeft => "chevron-left", "Back.",
        r#"<path d="M9.75 4.75L6.5 8L9.75 11.25"/>"#;
    Plus => "plus", "Add.",
        r#"<path d="M8 3.5V12.5M3.5 8H12.5"/>"#;
    Minus => "minus", "Remove.",
        r#"<path d="M3.5 8H12.5"/>"#;
    Close => "close", "Close or dismiss.",
        r#"<path d="M4.5 4.5L11.5 11.5M11.5 4.5L4.5 11.5"/>"#;
    Check => "check", "Checked; done.",
        r#"<path d="M3.25 8.25L6.5 11.5L12.75 5.25"/>"#;
    Search => "search", "Search.",
        r#"<circle cx="7" cy="7" r="4.25"/><path d="M10.25 10.25L13.25 13.25"/>"#;
    More => "more", "More actions.",
        r#"<circle cx="3.75" cy="8" r=".25"/><circle cx="8" cy="8" r=".25"/><circle cx="12.25" cy="8" r=".25"/>"#;

    // Arrangement.
    AlignLeft => "align-left", "Align left edges.",
        r#"<path d="M2.75 2.25V13.75M5.75 5.25H13.25M5.75 10.75H10.25"/>"#;
    AlignCenterHorizontal => "align-center-horizontal", "Align horizontal centers.",
        r#"<path d="M8 2.25V13.75M3.25 5.25H12.75M5.25 10.75H10.75"/>"#;
    AlignRight => "align-right", "Align right edges.",
        r#"<path d="M13.25 2.25V13.75M2.75 5.25H10.25M5.75 10.75H10.25"/>"#;
    AlignTop => "align-top", "Align top edges.",
        r#"<path d="M2.25 2.75H13.75M5.25 5.75V13.25M10.75 5.75V10.25"/>"#;
    AlignCenterVertical => "align-center-vertical", "Align vertical centers.",
        r#"<path d="M2.25 8H13.75M5.25 3.25V12.75M10.75 5.25V10.75"/>"#;
    AlignBottom => "align-bottom", "Align bottom edges.",
        r#"<path d="M2.25 13.25H13.75M5.25 2.75V10.25M10.75 5.75V10.25"/>"#;
    DistributeHorizontal => "distribute-horizontal", "Distribute horizontal spacing.",
        r#"<path d="M2.75 2.25V13.75M13.25 2.25V13.75M8 5.25V10.75"/>"#;
    DistributeVertical => "distribute-vertical", "Distribute vertical spacing.",
        r#"<path d="M2.25 2.75H13.75M2.25 13.25H13.75M5.25 8H10.75"/>"#;
    AutoLayoutHorizontal => "auto-layout-horizontal", "Auto layout, left to right.",
        r#"<path d="M2.75 4.75H6.25V11.25H2.75ZM9.75 4.75H13.25V11.25H9.75Z"/>"#;
    AutoLayoutVertical => "auto-layout-vertical", "Auto layout, top to bottom.",
        r#"<path d="M4.75 2.75H11.25V6.25H4.75ZM4.75 9.75H11.25V13.25H4.75Z"/>"#;
    AutoLayoutWrap => "auto-layout-wrap", "Auto layout with wrapping.",
        r#"<path d="M2.75 3.75H10.5C13.25 3.75 13.25 8.25 10.5 8.25H5.75M7.75 6.25L5.75 8.25L7.75 10.25M2.75 12.25H9.25"/>"#;
    Constraints => "constraints", "Constraints.",
        r#"<path d="M2.75 2.75H13.25V13.25H2.75ZM8 5.25V7M8 9V10.75M5.25 8H7M9 8H10.75"/>"#;
    CornerRadius => "corner-radius", "Corner radius.",
        r#"<path d="M2.75 13.25V8.25C2.75 5.25 5.25 2.75 8.25 2.75H13.25"/>"#;
    Rotation => "rotation", "Rotation.",
        r#"<path d="M12.75 8.75A4.75 4.75 0 1 1 10.5 4.25M10.75 1.75V4.5H13.5"/>"#;
    FlipHorizontal => "flip-horizontal", "Flip horizontally.",
        r#"<path d="M8 1.75V3.25M8 5.25V6.75M8 8.75V10.25M8 12.25V13.75M6 4.25L2.75 11.75H6ZM10 4.25L13.25 11.75H10Z"/>"#;
    FlipVertical => "flip-vertical", "Flip vertically.",
        r#"<path d="M1.75 8H3.25M5.25 8H6.75M8.75 8H10.25M12.25 8H13.75M4.25 6L11.75 2.75V6ZM4.25 10L11.75 13.25V10Z"/>"#;
    Link => "link", "Linked values.",
        r#"<path d="M7.25 4.75L8.75 3.25C9.85 2.15 11.65 2.15 12.75 3.25C13.85 4.35 13.85 6.15 12.75 7.25L11.25 8.75M8.75 11.25L7.25 12.75C6.15 13.85 4.35 13.85 3.25 12.75C2.15 11.65 2.15 9.85 3.25 8.75L4.75 7.25M6.25 9.75L9.75 6.25"/>"#;
    Unlink => "unlink", "Unlinked values.",
        r#"<path d="M7.25 4.75L8.75 3.25C9.85 2.15 11.65 2.15 12.75 3.25C13.85 4.35 13.85 6.15 12.75 7.25L11.25 8.75M8.75 11.25L7.25 12.75C6.15 13.85 4.35 13.85 3.25 12.75C2.15 11.65 2.15 9.85 3.25 8.75L4.75 7.25M5.25 1.75V3.25M1.75 5.25H3.25M10.75 14.25V12.75M14.25 10.75H12.75"/>"#;
    Mask => "mask", "Masks.",
        r#"<path d="M2.75 2.75H13.25V13.25H2.75Z"/><circle cx="8" cy="8" r="3.25"/>"#;
    Effects => "effects", "Effects (shadows and blurs).",
        r#"<path d="M2.75 2.75H10.25V10.25H2.75ZM13.25 5.75V13.25H5.75"/>"#;
    Export => "export", "Export.",
        r#"<path d="M2.75 9.75V13.25H13.25V9.75M8 3V10.25M5.25 5.5L8 2.75L10.75 5.5"/>"#;
    Undo => "undo", "Undo.",
        r#"<path d="M5.5 3.75L2.75 6.5L5.5 9.25M2.75 6.5H10C12 6.5 13.25 7.75 13.25 9.75C13.25 11.75 12 13 10 13H7.25"/>"#;
    Redo => "redo", "Redo.",
        r#"<path d="M10.5 3.75L13.25 6.5L10.5 9.25M13.25 6.5H6C4 6.5 2.75 7.75 2.75 9.75C2.75 11.75 4 13 6 13H8.75"/>"#;
    Settings => "settings", "Settings.",
        r#"<path d="M2.25 5H5.75M10.25 5H13.75M2.25 11H3.75M8.25 11H13.75"/><circle cx="8" cy="5" r="2.25"/><circle cx="6" cy="11" r="2.25"/>"#;
    Panels => "panels", "Show or hide the side panels.",
        r#"<path d="M2.75 2.75H13.25V13.25H2.75ZM6.25 2.75V13.25"/>"#;
    Play => "play", "Play.",
        r#"<path d="M4.75 3L12.75 8L4.75 13Z"/>"#;
    Restart => "restart", "Restart the prototype.",
        r#"<path d="M3.25 8A4.75 4.75 0 1 0 4.65 4.65M2.75 2.75V5.25H5.25"/>"#;
    Stop => "stop", "Stop an agent run.",
        r#"<path d="M3.75 3.75H12.25V12.25H3.75Z"/>"#;
    Follow => "follow", "Follow an actor's viewport.",
        r#"<path d="M2.75 5.75V2.75H5.75M10.25 2.75H13.25V5.75M13.25 10.25V13.25H10.25M5.75 13.25H2.75V10.25M6.25 5.75V10.75L7.5 9.5L8.5 11.25L9.5 10.75L8.5 9H10.25Z"/>"#;
    History => "history", "History.",
        r#"<circle cx="8" cy="8" r="5.25"/><path d="M8 5V8.25L10.25 9.5"/>"#;
    Page => "page", "Pages.",
        r#"<path d="M3.75 2.75H9.25L12.25 5.75V13.25H3.75ZM9.25 2.75V5.75H12.25"/>"#;
    Send => "send", "Send a message.",
        r#"<path d="M8 13V3.5M3.75 7.75L8 3.5L12.25 7.75"/>"#;
    Warning => "warning", "A warning status.",
        r#"<path d="M8 2.75L13.75 13H2.25ZM8 6.5V9"/><circle cx="8" cy="11" r=".25"/>"#;
    Error => "error", "An error status.",
        r#"<circle cx="8" cy="8" r="5.25"/><path d="M8 5.25V8.5"/><circle cx="8" cy="10.75" r=".25"/>"#;

    // Inspector.
    TidyUp => "tidy-up", "Tidy up: arrange in an even grid.",
        r#"<path d="M2.75 2.75H6.25V6.25H2.75ZM9.75 2.75H13.25V6.25H9.75ZM2.75 9.75H6.25V13.25H2.75ZM9.75 9.75H13.25V13.25H9.75Z"/>"#;
    TextAlignLeft => "text-align-left", "Align text left.",
        r#"<path d="M2.75 3.75H13.25M2.75 7H9.25M2.75 10.25H13.25M2.75 13.5H9.25"/>"#;
    TextAlignCenter => "text-align-center", "Align text center.",
        r#"<path d="M2.75 3.75H13.25M4.75 7H11.25M2.75 10.25H13.25M4.75 13.5H11.25"/>"#;
    TextAlignRight => "text-align-right", "Align text right.",
        r#"<path d="M2.75 3.75H13.25M6.75 7H13.25M2.75 10.25H13.25M6.75 13.5H13.25"/>"#;
    TextAlignJustified => "text-align-justified", "Justify text.",
        r#"<path d="M2.75 3.75H13.25M2.75 7H13.25M2.75 10.25H13.25M2.75 13.5H13.25"/>"#;
    TextAlignTop => "text-align-top", "Align text to the top.",
        r#"<path d="M2.25 2.75H13.75M8 13.25V5.75M5.25 8.5L8 5.75L10.75 8.5"/>"#;
    TextAlignMiddle => "text-align-middle", "Align text to the middle.",
        r#"<path d="M2.25 8H13.75M8 1.75V5.25M8 10.75V14.25M6 3.5L8 5.25L10 3.5M6 12.5L8 10.75L10 12.5"/>"#;
    TextAlignBottom => "text-align-bottom", "Align text to the bottom.",
        r#"<path d="M2.25 13.25H13.75M8 2.75V10.25M5.25 7.5L8 10.25L10.75 7.5"/>"#;
    Style => "style", "Styles: apply, create or detach a shared style.",
        r#"<circle cx="5" cy="5" r="1.75"/><circle cx="11" cy="5" r="1.75"/><circle cx="5" cy="11" r="1.75"/><circle cx="11" cy="11" r="1.75"/>"#;
    Variable => "variable", "Variables: bind a value to a variable.",
        r#"<path d="M5.25 2.75C3.75 2.75 3.75 4.25 3.75 5.5S2.75 8 2.25 8C2.75 8 3.75 9.25 3.75 10.5S3.75 13.25 5.25 13.25M10.75 2.75C12.25 2.75 12.25 4.25 12.25 5.5S13.25 8 13.75 8C13.25 8 12.25 9.25 12.25 10.5S12.25 13.25 10.75 13.25"/>"#;
    Eyedropper => "eyedropper", "Pick a color from the canvas.",
        r#"<path d="M9.75 3.75L12.25 6.25M11 2.5C11.75 1.75 13.25 1.75 13.75 2.25S14.25 4.25 13.5 5L11.5 7L9 4.5ZM9.75 5.75L3.5 12V13.75H5.25L11.5 7.5"/>"#;
    Grid => "grid", "Layout grids.",
        r#"<path d="M2.75 2.75H13.25V13.25H2.75ZM6.25 2.75V13.25M9.75 2.75V13.25"/>"#;
}

impl Icon {
    /// The asset path the icon is served at.
    pub fn path(self) -> String {
        format!("{ICON_DIRECTORY}{}.svg", self.name())
    }

    /// A 16px element drawing this icon in the inherited text color. Set
    /// another color or size with `.text_color(...)` / `.size(...)`.
    pub fn element(self) -> IconElement {
        IconElement {
            svg: svg().path(self.path()).size(metrics::ICON).flex_none(),
        }
    }
}

impl IntoElement for Icon {
    type Element = <IconElement as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        self.element().into_element()
    }
}

/// An icon placed in a layout. Unlike a bare `svg`, it takes the text color
/// of its parent unless it is given one.
#[derive(IntoElement)]
pub struct IconElement {
    svg: Svg,
}

impl IconElement {
    /// Turns the glyph clockwise by `radians` about its center.
    pub fn rotated(mut self, radians: f32) -> Self {
        self.svg = self
            .svg
            .with_transformation(Transformation::rotate(gpui::radians(radians)));
        self
    }
}

impl Styled for IconElement {
    fn style(&mut self) -> &mut StyleRefinement {
        self.svg.style()
    }
}

impl RenderOnce for IconElement {
    fn render(mut self, window: &mut Window, _: &mut App) -> impl IntoElement {
        if self.svg.style().text.color.is_none() {
            let inherited = window.text_style().color;
            self.svg = self.svg.text_color(inherited);
        }
        self.svg
    }
}

/// The directory icons are served from.
pub(crate) const ICON_DIRECTORY: &str = "icons/";

/// The full SVG document of the icon named `name`, if there is one.
pub(crate) fn svg_document(name: &str) -> Option<String> {
    let icon = Icon::ALL.iter().find(|icon| icon.name() == name)?;
    Some(format!(
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" "#,
            r#"fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square" "#,
            r#"stroke-linejoin="miter" stroke-miterlimit="1.5">{}</svg>"#
        ),
        icon.body()
    ))
}
