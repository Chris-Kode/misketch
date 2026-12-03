//! What the canvas draws over the pixels, at a constant screen size
//! (DESIGN.md §8): hover and selection outlines, handles, the marquee,
//! smart guides, drop highlights, badges and measurements.
//!
//! Tools describe their overlay in page coordinates by filling an
//! [`Overlay`]; [`Overlay::paint`] turns it into GPUI primitives for one
//! projection. Tools never paint.

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Edges, Hsla, PathBuilder, Pixels, SharedString,
    TextAlign, TextRun, Window, fill, point, px, quad, size,
};
use misketch_core::geometry::{BezPath, PathEl, Point, Rect};
use misketch_editor::snap::Segment;

use super::selection_box::SelectionBox;
use super::viewport::Projection;
use crate::theme::{Colors, Theme, TypeStyle, metrics};

/// A label drawn on the canvas in mono `--type-tag`.
#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    /// The text, such as `240 × 120`.
    pub text: SharedString,
    /// The page point the badge hangs from: its top center.
    pub anchor: Point,
}

/// A distance shown while alt is held: a line and its length.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    /// The measured span.
    pub line: Segment,
    /// The length, such as `24`.
    pub label: SharedString,
}

/// A caret and text selection inside a text layer being edited.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextMarks {
    /// Selected ranges, as boxes in the layer's coordinates mapped to the
    /// page (four corners each, clockwise).
    pub selection: Vec<[Point; 4]>,
    /// The caret as a line from its top to its bottom, if no range is
    /// selected.
    pub caret: Option<Segment>,
    /// Underlines under text an input method is composing.
    pub composing: Vec<Segment>,
}

/// A vector layer's points while drawing it with the pen or editing it, in
/// page coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VectorMarks {
    /// The path itself, outlined in `--accent`.
    pub path: BezPath,
    /// Each anchor, and whether it is selected (filled).
    pub anchors: Vec<(Point, bool)>,
    /// Handle lines, from an anchor to the handle's end (drawn with a dot).
    pub handles: Vec<Segment>,
    /// The pen's next segment, from the last point to the pointer.
    pub preview: Option<Segment>,
}

/// The eyedropper's loupe: the screen pixels around the pointer, magnified.
#[derive(Clone, Debug, PartialEq)]
pub struct Loupe {
    /// The page point under the pointer: the center pixel.
    pub at: Point,
    /// [`metrics::LOUPE_CELLS`] rows of as many opaque pixels, top row
    /// first.
    pub pixels: Vec<misketch_core::Color>,
}

/// A prototype connection: a cubic curve in page coordinates from its
/// source to its destination, drawn [`metrics::NOODLE`] wide with an
/// arrowhead at the destination.
#[derive(Clone, Debug, PartialEq)]
pub struct Noodle {
    /// Start, two control points, end.
    pub curve: [Point; 4],
    /// Drawn in `--accent` (connections of your selection, the selected
    /// connection, the one being dragged); others in `--text-3`.
    pub emphasized: bool,
    /// The selected connection: drawn [`metrics::NOODLE_SELECTED`] wide.
    pub selected: bool,
}

impl Noodle {
    /// The shortest window distance from `position` to the curve.
    pub fn distance(&self, projection: &Projection, position: gpui::Point<Pixels>) -> f64 {
        let points = self.window_points(projection);
        let at = (f64::from(position.x), f64::from(position.y));
        points
            .windows(2)
            .map(|pair| distance_to_segment(at, pair[0], pair[1]))
            .fold(f64::INFINITY, f64::min)
    }

    /// The curve flattened into window points.
    fn window_points(&self, projection: &Projection) -> Vec<(f64, f64)> {
        const STEPS: usize = 32;
        let [a, b, c, d] = self.curve.map(|point| {
            let at = projection.to_window(point);
            (f64::from(at.x), f64::from(at.y))
        });
        (0..=STEPS)
            .map(|step| {
                let t = step as f64 / STEPS as f64;
                let u = 1.0 - t;
                let blend = |p: f64, q: f64, r: f64, s: f64| {
                    u * u * u * p + 3.0 * u * u * t * q + 3.0 * u * t * t * r + t * t * t * s
                };
                (blend(a.0, b.0, c.0, d.0), blend(a.1, b.1, c.1, d.1))
            })
            .collect()
    }
}

fn distance_to_segment(at: (f64, f64), from: (f64, f64), to: (f64, f64)) -> f64 {
    let along = (to.0 - from.0, to.1 - from.1);
    let length = along.0 * along.0 + along.1 * along.1;
    let t = if length > 0.0 {
        (((at.0 - from.0) * along.0 + (at.1 - from.1) * along.1) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let near = (from.0 + along.0 * t, from.1 + along.1 * t);
    (at.0 - near.0).hypot(at.1 - near.1)
}

/// Everything a tool wants drawn over the canvas this frame, in page
/// coordinates. Empty by default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overlay {
    /// The layer under the pointer (hairline in `--accent`).
    pub hover: Vec<[Point; 4]>,
    /// Each selected layer's own outline, when several are selected.
    pub members: Vec<[Point; 4]>,
    /// Your selection's box, with handles when `handles` is set.
    pub selection: Option<SelectionBox>,
    /// Whether to draw the selection's handles.
    pub handles: bool,
    /// The dimension badge under the selection.
    pub badge: Option<Badge>,
    /// The marquee being dragged.
    pub marquee: Option<Rect>,
    /// Smart guides (`--danger`).
    pub guides: Vec<Segment>,
    /// Equal-spacing marks (`--danger`).
    pub gaps: Vec<Segment>,
    /// The container a drag would drop into.
    pub drop_target: Option<[Point; 4]>,
    /// Where a dragged layer would land inside an auto layout frame.
    pub insertion: Option<Segment>,
    /// Distances to the hovered layer while alt is held.
    pub measures: Vec<Measure>,
    /// Caret and selection while editing text.
    pub text: Option<TextMarks>,
    /// Points and handles while drawing or editing a vector.
    pub vector: Option<VectorMarks>,
    /// Shape knobs of your selected shape (corner radius, arc, points).
    pub knobs: Vec<Point>,
    /// The eyedropper's loupe.
    pub loupe: Option<Loupe>,
    /// Prototype connections.
    pub noodles: Vec<Noodle>,
    /// The connection handle of a layer, by the middle of its right edge.
    pub connection_handle: Option<Point>,
    /// The track edges of a grid auto layout (`--rule-strong` hairlines).
    pub grid_lines: Vec<Segment>,
    /// The grid cell a drag would place the layers in.
    pub grid_cell: Option<[Point; 4]>,
    /// The selected segment in vector edit mode.
    pub segment: Option<BezPath>,
    /// The region the paint bucket would fill or empty.
    pub region: Option<BezPath>,
}

impl Overlay {
    /// Paints the overlay for `projection`.
    pub fn paint(&self, projection: &Projection, window: &mut Window, cx: &mut App) {
        let colors = *Theme::of(cx).colors();
        let painter = Painter { projection, colors };
        if let Some(text) = &self.text {
            painter.text_marks(text, window);
        }
        for quad in &self.hover {
            painter.polygon(quad, colors.accent, window);
        }
        if let Some(target) = &self.drop_target {
            painter.polygon(target, colors.accent, window);
        }
        for quad in &self.members {
            painter.polygon(quad, colors.accent, window);
        }
        if let Some(rect) = self.marquee {
            let bounds = projection.rect_to_window(rect.abs());
            window.paint_quad(quad(
                bounds,
                Corners::default(),
                colors.accent_wash,
                Edges::all(metrics::HAIRLINE),
                colors.accent,
                BorderStyle::Solid,
            ));
        }
        for line in &self.grid_lines {
            painter.segment(line, colors.rule_strong, window);
        }
        if let Some(cell) = &self.grid_cell {
            painter.area(cell, colors.accent_wash, window);
            painter.polygon(cell, colors.accent, window);
        }
        for segment in self.guides.iter().chain(&self.gaps) {
            painter.segment(segment, colors.danger, window);
        }
        if let Some(line) = &self.insertion {
            painter.segment(line, colors.accent, window);
        }
        for measure in &self.measures {
            painter.segment(&measure.line, colors.danger, window);
            let middle = measure.line.from.midpoint(measure.line.to);
            painter.badge(
                &measure.label,
                middle,
                colors.danger,
                colors.on_accent,
                window,
                cx,
            );
        }
        if let Some(region) = &self.region {
            painter.fill_path(region, colors.accent_wash, window);
            painter.path(region, colors.accent, window);
        }
        if let Some(vector) = &self.vector {
            painter.vector_marks(vector, window);
        }
        if let Some(segment) = &self.segment {
            painter.stroke_path(segment, metrics::SEGMENT_SELECTED, colors.accent, window);
        }
        if let Some(selection) = &self.selection {
            painter.polygon(&selection.corners(), colors.accent, window);
            if self.handles {
                for handle in selection.handles(projection) {
                    painter.handle(selection.handle_point(handle), window);
                }
            }
        }
        for knob in &self.knobs {
            painter.dot(*knob, window);
        }
        for noodle in &self.noodles {
            painter.noodle(noodle, window);
        }
        if let Some(edge) = self.connection_handle {
            painter.connection_handle(edge, window);
        }
        if let Some(badge) = &self.badge {
            painter.badge(
                &badge.text,
                badge.anchor,
                colors.accent,
                colors.on_accent,
                window,
                cx,
            );
        }
        if let Some(loupe) = &self.loupe {
            painter.loupe(loupe, window, cx);
        }
    }
}

/// Paints overlay parts for one projection.
pub struct Painter<'a> {
    projection: &'a Projection,
    colors: Colors,
}

impl<'a> Painter<'a> {
    /// A painter for `projection` in the current theme's colors.
    pub fn new(projection: &'a Projection, cx: &App) -> Self {
        Self {
            projection,
            colors: *Theme::of(cx).colors(),
        }
    }

    /// A closed hairline polygon through page points.
    pub fn polygon(&self, corners: &[Point], color: Hsla, window: &mut Window) {
        let points: Vec<_> = corners
            .iter()
            .map(|corner| self.crisp(self.projection.to_window(*corner)))
            .collect();
        // Upright rectangles (most outlines) as one bordered quad: far
        // cheaper than a path when a hundred layers are selected.
        if let [a, b, c, d] = points[..]
            && ((a.y == b.y && b.x == c.x && c.y == d.y && d.x == a.x)
                || (a.x == b.x && b.y == c.y && c.x == d.x && d.y == a.y))
        {
            let half = metrics::HAIRLINE / 2.;
            let (left, right) = (a.x.min(c.x) - half, a.x.max(c.x) + half);
            let (top, bottom) = (a.y.min(c.y) - half, a.y.max(c.y) + half);
            window.paint_quad(quad(
                Bounds::from_corners(point(left, top), point(right, bottom)),
                Corners::default(),
                gpui::transparent_black(),
                Edges::all(metrics::HAIRLINE),
                color,
                BorderStyle::Solid,
            ));
            return;
        }
        let mut builder = PathBuilder::stroke(metrics::HAIRLINE);
        builder.add_polygon(&points, true);
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
    }

    /// A filled polygon through page points.
    pub fn area(&self, corners: &[Point], color: Hsla, window: &mut Window) {
        let points: Vec<_> = corners
            .iter()
            .map(|corner| self.projection.to_window(*corner))
            .collect();
        let mut builder = PathBuilder::fill();
        builder.add_polygon(&points, true);
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
    }

    /// A hairline between two page points.
    pub fn segment(&self, segment: &Segment, color: Hsla, window: &mut Window) {
        let from = self.crisp(self.projection.to_window(segment.from));
        let to = self.crisp(self.projection.to_window(segment.to));
        if from.x == to.x || from.y == to.y {
            // Axis-aligned lines as quads: exactly one device pixel wide.
            let bounds = Bounds::from_corners(
                point(from.x.min(to.x), from.y.min(to.y)),
                point(from.x.max(to.x), from.y.max(to.y)),
            );
            let half = metrics::HAIRLINE / 2.;
            let bounds = Bounds::from_corners(
                bounds.origin - point(half, half),
                bounds.bottom_right() + point(half, half),
            );
            window.paint_quad(fill(bounds, color));
            return;
        }
        let mut builder = PathBuilder::stroke(metrics::HAIRLINE);
        builder.move_to(from);
        builder.line_to(to);
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
    }

    /// One resize handle centered on a page point.
    pub fn handle(&self, at: Point, window: &mut Window) {
        let center = self.crisp(self.projection.to_window(at));
        let half = metrics::HANDLE / 2.;
        let bounds = Bounds::new(
            center - point(half, half),
            size(metrics::HANDLE, metrics::HANDLE),
        );
        window.paint_quad(quad(
            bounds,
            Corners::default(),
            self.colors.surface_raised,
            Edges::all(metrics::HAIRLINE),
            self.colors.accent,
            BorderStyle::Solid,
        ));
    }

    /// A badge (DESIGN.md §8: mono `--type-tag`, square corners) whose top
    /// center hangs from a page point, offset one spacing step below it.
    pub fn badge(
        &self,
        text: &SharedString,
        anchor: Point,
        background: Hsla,
        ink: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) {
        let at = self.projection.to_window(anchor);
        let line = shape(text, TypeStyle::Tag, ink, window);
        let width = line.width + metrics::TAG_PADDING * 2.;
        let origin = point(
            (at.x - width / 2.).round(),
            (at.y + metrics::SPACE_2).round(),
        );
        let bounds = Bounds::new(origin, size(width, metrics::TAG_HEIGHT));
        window.paint_quad(fill(bounds, background));
        let font = TypeStyle::Tag.font();
        let baseline = (metrics::TAG_HEIGHT - font.line_height) / 2.;
        let _ = line.paint(
            origin + point(metrics::TAG_PADDING, baseline),
            font.line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }

    /// The laid-out line of a frame title (DESIGN.md §8): `--type-ui` in
    /// `--text-2`. Lay a title out once and paint it every frame.
    pub fn title_line(&self, text: &SharedString, window: &mut Window) -> gpui::ShapedLine {
        shape(text, TypeStyle::Ui, self.colors.text_2, window)
    }

    /// Paints a frame title with its top-left at `origin`, cut off at
    /// `width` (the frame's width on screen).
    pub fn frame_title(
        &self,
        line: &gpui::ShapedLine,
        origin: gpui::Point<Pixels>,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        let line_height = TypeStyle::Ui.font().line_height;
        let clip = Bounds::new(origin, size(width, line_height));
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            let _ = line.paint(origin, line_height, TextAlign::Left, None, window, cx);
        });
    }

    /// A Dev Mode status badge (DESIGN.md §8) with its left edge at
    /// `origin` and centered on the title line `line_height` tall: a check
    /// icon and the label in mono `--type-tag`, in `color` with a 1px
    /// `color` outline. A badge wider than `room` is left out, so it never
    /// runs over the next frame's title.
    #[allow(clippy::too_many_arguments)]
    pub fn status_badge(
        &self,
        label: &SharedString,
        color: Hsla,
        origin: gpui::Point<Pixels>,
        line_height: Pixels,
        room: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        let line = shape(label, TypeStyle::Tag, color, window);
        let icon_box = metrics::TAG_HEIGHT;
        let width = icon_box + line.width + metrics::TAG_PADDING;
        if width > room {
            return;
        }
        let top = origin.y + (line_height - metrics::TAG_HEIGHT) / 2.;
        let origin = point(origin.x.round(), top.round());
        window.paint_quad(quad(
            Bounds::new(origin, size(width, metrics::TAG_HEIGHT)),
            Corners::default(),
            self.colors.surface_raised,
            Edges::all(metrics::HAIRLINE),
            color,
            BorderStyle::Solid,
        ));
        let inset = (icon_box - metrics::FLOW_ICON) / 2.;
        let _ = window.paint_svg(
            Bounds::new(
                origin + point(inset, inset),
                size(metrics::FLOW_ICON, metrics::FLOW_ICON),
            ),
            crate::icons::Icon::Check.path().into(),
            None,
            gpui::TransformationMatrix::unit(),
            color,
            cx,
        );
        let font = TypeStyle::Tag.font();
        let _ = line.paint(
            origin + point(icon_box, (metrics::TAG_HEIGHT - font.line_height) / 2.),
            font.line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }

    /// A ruler label (mono `--type-tag` in `--text-2`) with its top-left
    /// at a window position.
    pub fn ruler_label(
        &self,
        text: &SharedString,
        origin: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let style = TypeStyle::Tag;
        let line = shape(text, style, self.colors.text_2, window);
        let _ = line.paint(
            origin,
            style.font().line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }

    /// A hairline along a page-space path.
    pub fn path(&self, path: &BezPath, color: Hsla, window: &mut Window) {
        self.stroke_path(path, metrics::HAIRLINE, color, window);
    }

    /// A page-space path filled (nonzero; region outlines are simple).
    pub fn fill_path(&self, path: &BezPath, color: Hsla, window: &mut Window) {
        self.build_path(path, PathBuilder::fill(), color, window);
    }

    /// A page-space path stroked `width` wide on screen.
    pub fn stroke_path(&self, path: &BezPath, width: Pixels, color: Hsla, window: &mut Window) {
        self.build_path(path, PathBuilder::stroke(width), color, window);
    }

    fn build_path(
        &self,
        path: &BezPath,
        mut builder: PathBuilder,
        color: Hsla,
        window: &mut Window,
    ) {
        let to = |point: Point| self.projection.to_window(point);
        for element in path.elements() {
            match *element {
                PathEl::MoveTo(point) => builder.move_to(to(point)),
                PathEl::LineTo(point) => builder.line_to(to(point)),
                PathEl::QuadTo(control, point) => builder.curve_to(to(point), to(control)),
                PathEl::CurveTo(a, b, point) => builder.cubic_bezier_to(to(point), to(a), to(b)),
                PathEl::ClosePath => builder.close(),
            }
        }
        if let Ok(built) = builder.build() {
            window.paint_path(built, color);
        }
    }

    fn vector_marks(&self, marks: &VectorMarks, window: &mut Window) {
        self.path(&marks.path, self.colors.accent, window);
        if let Some(preview) = &marks.preview {
            self.segment(preview, self.colors.accent, window);
        }
        for handle in &marks.handles {
            self.segment(handle, self.colors.accent, window);
            self.dot(handle.to, window);
        }
        for (anchor, selected) in &marks.anchors {
            self.point(*anchor, *selected, window);
        }
    }

    /// A vector anchor: a small square, filled when selected.
    fn point(&self, at: Point, selected: bool, window: &mut Window) {
        let center = self.crisp(self.projection.to_window(at));
        let side = metrics::VECTOR_ANCHOR;
        let bounds = Bounds::new(center - point(side / 2., side / 2.), size(side, side));
        let fill = if selected {
            self.colors.accent
        } else {
            self.colors.surface_raised
        };
        window.paint_quad(quad(
            bounds,
            Corners::default(),
            fill,
            Edges::all(metrics::HAIRLINE),
            self.colors.accent,
            BorderStyle::Solid,
        ));
    }

    /// A connection noodle and its arrowhead.
    fn noodle(&self, noodle: &Noodle, window: &mut Window) {
        let color = if noodle.emphasized {
            self.colors.accent
        } else {
            self.colors.text_3
        };
        let [from, first, second, to] = noodle.curve.map(|at| self.projection.to_window(at));
        let width = if noodle.selected {
            metrics::NOODLE_SELECTED
        } else {
            metrics::NOODLE
        };
        let mut builder = PathBuilder::stroke(width);
        builder.move_to(from);
        builder.cubic_bezier_to(to, first, second);
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
        // The arrowhead points along the curve's end.
        let toward = if second != to { to - second } else { to - from };
        let length = f32::from(toward.x).hypot(f32::from(toward.y));
        if length <= 0. {
            return;
        }
        let (along_x, along_y) = (f32::from(toward.x) / length, f32::from(toward.y) / length);
        let arrow = f32::from(metrics::NOODLE_ARROW);
        let base = point(to.x - px(along_x * arrow), to.y - px(along_y * arrow));
        let side = point(px(-along_y * arrow / 2.), px(along_x * arrow / 2.));
        let mut head = PathBuilder::fill();
        head.add_polygon(&[to, base + side, base - side], true);
        if let Ok(path) = head.build() {
            window.paint_path(path, color);
        }
    }

    /// The connection handle: an `--accent` circle with a `--surface-raised`
    /// ring, just right of a layer's edge (`edge`, page coordinates).
    fn connection_handle(&self, edge: Point, window: &mut Window) {
        let at = self.projection.to_window(edge);
        let side = metrics::CONNECTION_HANDLE;
        let center = point(at.x + side, at.y);
        let bounds = Bounds::new(center - point(side / 2., side / 2.), size(side, side));
        window.paint_quad(quad(
            bounds,
            Corners::all(side / 2.),
            self.colors.accent,
            Edges::all(metrics::HAIRLINE * 2.),
            self.colors.surface_raised,
            BorderStyle::Solid,
        ));
    }

    /// A flow starting point's tag with its top-left at a window position:
    /// `--accent` fill, a play icon and the name in mono `--type-tag`
    /// `--on-accent`. Returns where it was painted.
    pub fn flow_tag(
        &self,
        name: &SharedString,
        origin: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Bounds<Pixels> {
        let line = shape(name, TypeStyle::Tag, self.colors.on_accent, window);
        let icon_box = metrics::TAG_HEIGHT;
        let width = icon_box + line.width + metrics::TAG_PADDING;
        let origin = point(origin.x.round(), origin.y.round());
        let bounds = Bounds::new(origin, size(width, metrics::TAG_HEIGHT));
        window.paint_quad(fill(bounds, self.colors.accent));
        let inset = (icon_box - metrics::FLOW_ICON) / 2.;
        let icon = Bounds::new(
            origin + point(inset, inset),
            size(metrics::FLOW_ICON, metrics::FLOW_ICON),
        );
        let _ = window.paint_svg(
            icon,
            crate::icons::Icon::Play.path().into(),
            None,
            gpui::TransformationMatrix::unit(),
            self.colors.on_accent,
            cx,
        );
        let font = TypeStyle::Tag.font();
        let baseline = (metrics::TAG_HEIGHT - font.line_height) / 2.;
        let _ = line.paint(
            origin + point(icon_box, baseline),
            font.line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
        bounds
    }

    /// A handle's end or a shape knob: a small round dot.
    fn dot(&self, at: Point, window: &mut Window) {
        let center = self.projection.to_window(at);
        let side = metrics::HANDLE_DOT;
        let bounds = Bounds::new(center - point(side / 2., side / 2.), size(side, side));
        window.paint_quad(quad(
            bounds,
            Corners::all(side / 2.),
            self.colors.surface_raised,
            Edges::all(metrics::HAIRLINE),
            self.colors.accent,
            BorderStyle::Solid,
        ));
    }

    /// The loupe (DESIGN.md §8): magnified pixels in a square hanging below
    /// and right of the pointer (flipped to stay inside the region), the
    /// center pixel outlined, and its hex in a badge underneath.
    fn loupe(&self, loupe: &Loupe, window: &mut Window, cx: &mut App) {
        let cells = metrics::LOUPE_CELLS;
        let cell = metrics::LOUPE_CELL;
        let side = cell * cells as f32;
        let pointer = self.projection.to_window(loupe.at);
        let region = self.projection.region();
        let gap = metrics::SPACE_4;
        let fits_right = pointer.x + gap + side <= region.right();
        let fits_below =
            pointer.y + gap + side + metrics::SPACE_2 + metrics::TAG_HEIGHT <= region.bottom();
        let origin = point(
            if fits_right {
                pointer.x + gap
            } else {
                pointer.x - gap - side
            },
            if fits_below {
                pointer.y + gap
            } else {
                pointer.y - gap - side
            },
        )
        .map(|value| value.round());
        for (index, pixel) in loupe.pixels.iter().enumerate() {
            let (column, row) = ((index % cells) as f32, (index / cells) as f32);
            let bounds = Bounds::new(origin + point(cell * column, cell * row), size(cell, cell));
            window.paint_quad(fill(bounds, super::tiles::color(*pixel)));
        }
        let middle = (cells / 2) as f32;
        let center = Bounds::new(
            origin + point(cell * middle, cell * middle),
            size(cell, cell),
        );
        // Two rings, so the picked pixel stands out on light and dark alike.
        let inner = Bounds::new(
            center.origin + point(metrics::HAIRLINE, metrics::HAIRLINE),
            center.size - size(metrics::HAIRLINE * 2., metrics::HAIRLINE * 2.),
        );
        for (ring, color) in [
            (center, self.colors.text),
            (inner, self.colors.surface_raised),
        ] {
            window.paint_quad(quad(
                ring,
                Corners::default(),
                gpui::transparent_black(),
                Edges::all(metrics::HAIRLINE),
                color,
                BorderStyle::Solid,
            ));
        }
        window.paint_quad(quad(
            Bounds::new(origin, size(side, side)),
            Corners::default(),
            gpui::transparent_black(),
            Edges::all(metrics::HAIRLINE),
            self.colors.rule_strong,
            BorderStyle::Solid,
        ));
        if let Some(picked) = loupe.pixels.get(cells * cells / 2) {
            let anchor = self
                .projection
                .to_page(point(origin.x + side / 2., origin.y + side));
            self.badge(
                &picked.to_string().into(),
                anchor,
                self.colors.accent,
                self.colors.on_accent,
                window,
                cx,
            );
        }
    }

    fn text_marks(&self, marks: &TextMarks, window: &mut Window) {
        for quad in &marks.selection {
            let points: Vec<_> = quad
                .iter()
                .map(|corner| self.projection.to_window(*corner))
                .collect();
            let mut builder = PathBuilder::fill();
            builder.add_polygon(&points, true);
            if let Ok(path) = builder.build() {
                window.paint_path(path, self.colors.accent_wash);
            }
        }
        if let Some(caret) = &marks.caret {
            self.segment(caret, self.colors.accent, window);
        }
        for underline in &marks.composing {
            self.segment(underline, self.colors.accent, window);
        }
    }

    /// Centers a window point on a device pixel, so hairlines stay one
    /// device pixel wide and sharp.
    fn crisp(&self, at: gpui::Point<Pixels>) -> gpui::Point<Pixels> {
        let scale = self.projection.scale_factor() as f32;
        let snap = |value: Pixels| px(((f32::from(value) * scale).floor() + 0.5) / scale);
        point(snap(at.x), snap(at.y))
    }
}

/// A shaped single line of `text` in `style`.
fn shape(
    text: &SharedString,
    style: TypeStyle,
    color: Hsla,
    window: &mut Window,
) -> gpui::ShapedLine {
    let font = style.font();
    let mut gpui_font = gpui::font(font.family.clone());
    gpui_font.weight = font.weight;
    gpui_font.features = font.features.clone();
    let run = TextRun {
        len: text.len(),
        font: gpui_font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text.clone(), font.size, &[run], None)
}
