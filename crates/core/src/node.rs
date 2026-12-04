use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::LazyLock;

use kurbo::{Affine, Point, Rect, Size, Vec2};
use schemars::JsonSchema;
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::library::{BoundProperty, CollectionId, ModeId, StyleId, VariableId};
use crate::{
    AutoLayout, BlendMode, Constraints, Effect, Guide, LayoutGrid, LayoutItem, Paint, StrokeStyle,
    TextData, VectorData,
};

/// Identifies a node within one document. Ids are never reused.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct NodeId(pub u64);

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// What a node is. The kind decides which of a node's properties have an
/// effect; all nodes carry the same set of properties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    /// The root of a document. Its children are the pages.
    Document,
    /// A page: an infinite canvas holding top-level layers.
    Page,
    /// A container with its own box, fills, clipping and optional auto layout.
    #[default]
    Frame,
    /// A container whose box always fits its children.
    Group,
    /// A labeled region for organizing top-level frames.
    Section,
    /// A rectangle, optionally with rounded corners.
    Rectangle,
    /// An ellipse, arc or ring.
    Ellipse,
    /// A straight line along the node's local x axis.
    Line,
    /// A regular polygon.
    Polygon,
    /// A star.
    Star,
    /// Free-form paths.
    Vector,
    /// Text.
    Text,
    /// A shape made by combining its children.
    Boolean,
    /// A reusable component definition.
    Component,
    /// A set of component variants.
    ComponentSet,
    /// A copy of a component that follows its definition.
    Instance,
    /// An export region that draws nothing.
    Slice,
}

impl NodeKind {
    /// Whether nodes of this kind can have children.
    pub fn is_container(self) -> bool {
        matches!(
            self,
            NodeKind::Document
                | NodeKind::Page
                | NodeKind::Frame
                | NodeKind::Group
                | NodeKind::Section
                | NodeKind::Boolean
                | NodeKind::Component
                | NodeKind::ComponentSet
                | NodeKind::Instance
        )
    }

    /// The name a new node of this kind gets, such as `Rectangle`.
    pub fn label(self) -> &'static str {
        match self {
            NodeKind::Document => "Document",
            NodeKind::Page => "Page",
            NodeKind::Frame => "Frame",
            NodeKind::Group => "Group",
            NodeKind::Section => "Section",
            NodeKind::Rectangle => "Rectangle",
            NodeKind::Ellipse => "Ellipse",
            NodeKind::Line => "Line",
            NodeKind::Polygon => "Polygon",
            NodeKind::Star => "Star",
            NodeKind::Vector => "Vector",
            NodeKind::Text => "Text",
            NodeKind::Boolean => "Boolean",
            NodeKind::Component => "Component",
            NodeKind::ComponentSet => "Component set",
            NodeKind::Instance => "Instance",
            NodeKind::Slice => "Slice",
        }
    }
}

/// The part of an ellipse that is drawn. Angles are in degrees, clockwise,
/// starting at the positive x axis.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ArcData {
    /// Where the arc starts.
    pub start: f64,
    /// How far the arc extends from `start`; 360.0 is the whole ellipse.
    pub sweep: f64,
    /// Radius of the hole as a fraction of the outer radius, 0.0 to 1.0.
    pub inner_radius: f64,
}

impl Default for ArcData {
    fn default() -> Self {
        Self {
            start: 0.0,
            sweep: 360.0,
            inner_radius: 0.0,
        }
    }
}

/// How a boolean node combines its children.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum BooleanOp {
    #[default]
    Union,
    Subtract,
    Intersect,
    Exclude,
}

/// What part of a mask layer decides the visibility of the siblings above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaskKind {
    /// The mask's opacity.
    Alpha,
    /// The mask's outline, ignoring its fills.
    Vector,
    /// The mask's brightness.
    Luminance,
}

/// File format of an export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum ExportFormat {
    #[default]
    Png,
    Jpg,
    Webp,
    Svg,
    Pdf,
}

/// The size of an export.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum ExportConstraint {
    /// A multiple of the layer's size; 2.0 exports at 2x.
    Scale(f64),
    /// A fixed width in pixels, keeping the aspect ratio.
    Width(f64),
    /// A fixed height in pixels, keeping the aspect ratio.
    Height(f64),
}

impl Default for ExportConstraint {
    fn default() -> Self {
        ExportConstraint::Scale(1.0)
    }
}

/// One export preset saved on a layer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ExportSetting {
    /// File format.
    pub format: ExportFormat,
    /// Output size.
    pub constraint: ExportConstraint,
    /// Text appended to the file name, such as `@2x`.
    pub suffix: String,
}

/// Reads one property of a patch: a property that is written is assigned,
/// whatever it holds, so `null` clears one that can be absent.
fn assigned<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Declares every property a node has, once. From that single list it
/// generates [`Node`], [`NodePatch`], compact serialization (default values
/// are omitted) and field-by-field diffing, so adding a property is one line.
macro_rules! node_fields {
    ($( $(#[$meta:meta])* $field:ident : $ty:ty = $default:expr ),* $(,)?) => {
        /// A layer, page or document root: one element of the document tree.
        ///
        /// Properties are public and edited through [`crate::Edit::update`].
        /// The tree structure (`id`, `parent`, `children`) is read-only here
        /// and changes only through [`crate::Edit`].
        #[derive(Clone, Debug, PartialEq, Deserialize)]
        #[serde(default)]
        pub struct Node {
            pub(crate) id: NodeId,
            #[serde(skip)]
            pub(crate) parent: Option<NodeId>,
            pub(crate) children: Vec<NodeId>,
            $( $(#[$meta])* pub $field: $ty, )*
        }

        impl Default for Node {
            fn default() -> Self {
                Self {
                    id: NodeId(0),
                    parent: None,
                    children: Vec::new(),
                    $( $field: $default, )*
                }
            }
        }

        impl Serialize for Node {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                static DEFAULTS: LazyLock<Node> = LazyLock::new(Node::default);
                let mut map = serializer.serialize_map(None)?;
                map.serialize_entry("id", &self.id)?;
                $(
                    if self.$field != DEFAULTS.$field {
                        map.serialize_entry(stringify!($field), &self.$field)?;
                    }
                )*
                if !self.children.is_empty() {
                    map.serialize_entry("children", &self.children)?;
                }
                map.end()
            }
        }

        /// A set of property values to assign to a node. `None` leaves the
        /// property as it is.
        #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct NodePatch {
            $(
                $(#[$meta])*
                #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "assigned")]
                pub $field: Option<$ty>,
            )*
        }

        impl NodePatch {
            /// Whether the patch assigns nothing.
            pub fn is_empty(&self) -> bool {
                $( self.$field.is_none() )&&*
            }

            /// The names of the properties this patch assigns.
            pub fn fields(&self) -> Vec<&'static str> {
                let mut fields = Vec::new();
                $( if self.$field.is_some() { fields.push(stringify!($field)); } )*
                fields
            }

            /// Adds `later`'s assignments on top of this patch's; where both
            /// assign a property, `later`'s value wins. Applying the result
            /// equals applying this patch and then `later`.
            pub fn merge(&mut self, later: NodePatch) {
                $( if later.$field.is_some() { self.$field = later.$field; } )*
            }

            /// Whether this patch assigns every property `other` assigns, so
            /// that merging this patch over `other` gives this patch.
            pub(crate) fn assigns_all_of(&self, other: &NodePatch) -> bool {
                $( (self.$field.is_some() || other.$field.is_none()) )&&*
            }

            /// Drops every property whose name `keep` rejects.
            pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
                $( if !keep(stringify!($field)) { self.$field = None; } )*
            }
        }

        impl Node {
            /// The patch that turns `self` into `newer`: every property whose
            /// value differs, with `newer`'s value. Structure is not compared.
            pub fn diff(&self, newer: &Node) -> NodePatch {
                NodePatch {
                    $(
                        $field: (self.$field != newer.$field).then(|| newer.$field.clone()),
                    )*
                }
            }

            /// Assigns every property present in `patch`.
            pub fn apply(&mut self, patch: &NodePatch) {
                $(
                    if let Some(value) = &patch.$field {
                        self.$field = value.clone();
                    }
                )*
            }

            /// What applying `patch` would change: the patch with only the
            /// values that differ from `self` (`None` when that is all of
            /// `patch`, which the caller can then keep), and the patch that
            /// restores them. Looks only at the properties `patch` assigns,
            /// so it is cheap for small patches (a drag patches one).
            pub(crate) fn changes(&self, patch: &NodePatch) -> (Option<NodePatch>, NodePatch) {
                let mut backward = NodePatch::default();
                let mut same = false;
                $(
                    if let Some(value) = &patch.$field {
                        if self.$field != *value {
                            backward.$field = Some(self.$field.clone());
                        } else {
                            same = true;
                        }
                    }
                )*
                if !same {
                    return (None, backward);
                }
                let mut forward = NodePatch::default();
                $(
                    if backward.$field.is_some() {
                        forward.$field = patch.$field.clone();
                    }
                )*
                (Some(forward), backward)
            }
        }
    };
}

node_fields! {
    /// What the node is.
    kind: NodeKind = NodeKind::Frame,
    /// The layer name shown in the layer list.
    name: String = String::new(),
    /// Hidden layers are not drawn or exported.
    visible: bool = true,
    /// Locked layers cannot be selected on the canvas.
    locked: bool = false,

    /// Maps the node's local coordinates into its parent's. The node's box is
    /// `(0, 0)`–`size` in local coordinates.
    transform: Affine = Affine::IDENTITY,
    /// Width and height of the node's box, in pixels.
    size: Size = Size::ZERO,

    /// Opacity of the whole layer, 0.0 to 1.0.
    opacity: f64 = 1.0,
    /// How the layer blends with what is beneath it.
    blend_mode: BlendMode = BlendMode::PassThrough,
    /// Fill paints, bottom first. On a page, the first fill is the canvas color.
    fills: Vec<Paint> = Vec::new(),
    /// Stroke paints, bottom first.
    strokes: Vec<Paint> = Vec::new(),
    /// Stroke weight, alignment, caps, joins and dashes.
    stroke: StrokeStyle = StrokeStyle::default(),
    /// Corner radii in pixels: top-left, top-right, bottom-right, bottom-left.
    corner_radii: [f64; 4] = [0.0; 4],
    /// Corner smoothing from 0.0 (circular arcs) to 1.0 (fully smoothed).
    corner_smoothing: f64 = 0.0,
    /// Shadows and blurs, applied in order.
    effects: Vec<Effect> = Vec::new(),
    /// Containers only: hide whatever extends outside the node's box.
    clips_content: bool = false,
    /// Makes this layer a mask for the siblings above it.
    mask: Option<MaskKind> = None,

    /// Behavior when the parent frame is resized.
    constraints: Constraints = Constraints::default(),
    /// Containers only: auto layout settings.
    layout: AutoLayout = AutoLayout::default(),
    /// Containers with grid auto layout only: the column and row tracks.
    grid: crate::GridLayout = crate::GridLayout::default(),
    /// Children of a grid auto layout: the cell (and span) this layer
    /// occupies; `None` places it in the first free cell, row by row.
    grid_cell: Option<crate::GridCell> = None,
    /// Sizing, and participation in the parent's auto layout.
    layout_item: LayoutItem = LayoutItem::default(),
    /// Frames only: design grids overlaid on the frame.
    layout_grids: Vec<LayoutGrid> = Vec::new(),
    /// Pages and frames only: ruler guides.
    guides: Vec<Guide> = Vec::new(),

    /// What the layer does in a prototype when it is clicked, hovered and
    /// so on.
    interactions: Vec<crate::prototype::Interaction> = Vec::new(),
    /// Frames only: which way content larger than the frame scrolls in a
    /// prototype.
    overflow: crate::prototype::Overflow = crate::prototype::Overflow::None,
    /// How the layer behaves when the frame it is in scrolls.
    scroll_position: crate::prototype::ScrollPosition = crate::prototype::ScrollPosition::Scrolls,
    /// Pages only: the prototype's flows, device and presentation
    /// background.
    prototype: crate::prototype::PrototypeSettings = crate::prototype::PrototypeSettings::default(),

    /// Top-level frames, components, component sets and sections only:
    /// where the design stands for developers.
    dev_status: crate::DevStatus = crate::DevStatus::None,
    /// Notes for developers pinned to the layer, in order. Never drawn or
    /// exported.
    annotations: Vec<crate::Annotation> = Vec::new(),

    /// Ellipses only: the arc that is drawn.
    arc: ArcData = ArcData::default(),
    /// Polygons and stars only: number of corners or points.
    point_count: u32 = 5,
    /// Stars only: inner radius as a fraction of the outer radius.
    star_ratio: f64 = 0.382,
    /// Boolean nodes only: how the children combine.
    boolean_op: BooleanOp = BooleanOp::Union,
    /// Vector nodes only: the paths.
    vector: VectorData = VectorData::default(),
    /// Text nodes only: content and typography.
    text: TextData = TextData::default(),

    /// Instances only: the component this instance follows.
    component: Option<NodeId> = None,
    /// Layers inside an instance: the matching layer in the component.
    source: Option<NodeId> = None,
    /// Layers inside an instance: names of the properties changed on this
    /// instance, which keep their value when the component changes.
    overrides: BTreeSet<String> = BTreeSet::new(),
    /// Components only: documentation shown wherever the component is used.
    description: String = String::new(),
    /// Components and component sets only: the properties instances can
    /// set (on a set, they apply to every variant).
    component_properties: Vec<crate::ComponentProperty> = Vec::new(),
    /// Layers inside a component: which component property controls which
    /// of this layer's properties, by property name.
    property_refs: BTreeMap<crate::PropertyTarget, String> = BTreeMap::new(),
    /// Instances only: the values set for the component's properties; the
    /// others take their defaults.
    property_values: BTreeMap<String, crate::PropertyValue> = BTreeMap::new(),
    /// Instances nested in a component: their properties are offered on the
    /// component's instances.
    exposed: bool = false,
    /// Instances nested in an instance and swapped to another component: the
    /// layer of the main component they stand in for.
    swapped: Option<NodeId> = None,

    /// Saved export presets.
    export_settings: Vec<crate::ExportSetting> = Vec::new(),

    /// The paint style `fills` follows.
    fill_style: Option<StyleId> = None,
    /// The paint style `strokes` follows.
    stroke_style: Option<StyleId> = None,
    /// The text style every character of `text` follows.
    text_style: Option<StyleId> = None,
    /// The effect style `effects` follows.
    effect_style: Option<StyleId> = None,
    /// The grid style `layout_grids` follows.
    grid_style: Option<StyleId> = None,
    /// Properties that take their value from a variable.
    bindings: BTreeMap<BoundProperty, VariableId> = BTreeMap::new(),
    /// The mode this node (and everything below it, unless overridden) uses
    /// for each variable collection.
    variable_modes: BTreeMap<CollectionId, ModeId> = BTreeMap::new(),

    /// The document root only: the projects linked as libraries.
    linked_libraries: Vec<crate::LinkedLibrary> = Vec::new(),
    /// The document root only: which local styles, variables and variable
    /// collections are copies of library assets.
    library_imports: crate::LibraryImports = crate::LibraryImports::default(),
    /// Layers copied from a library: the library and the layer they copy.
    library_key: Option<crate::LibraryKey> = None,
    /// A component or component set copied from a library: the version of
    /// the library asset it was copied at.
    library_version: String = String::new(),
    /// Pages only: the hidden page holding components copied from
    /// libraries.
    library_page: bool = false,
}

impl Node {
    /// A node of the given kind, named after it, with default properties.
    pub fn new(kind: NodeKind) -> Self {
        Self {
            kind,
            name: kind.label().to_owned(),
            ..Self::default()
        }
    }

    /// The node's id.
    pub fn id(&self) -> NodeId {
        self.id
    }

    /// The node's parent; `None` for the document root.
    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    /// The node's children, bottom of the stacking order first.
    pub fn children(&self) -> &[NodeId] {
        &self.children
    }

    /// The node's box in its own coordinates: `(0, 0)`–`size`.
    pub fn local_bounds(&self) -> Rect {
        self.size.to_rect()
    }

    /// Where the node's local origin sits in its parent, in pixels. For an
    /// unrotated node this is its top-left corner.
    pub fn position(&self) -> Point {
        self.transform.translation().to_point()
    }

    /// Moves the node so its local origin sits at `position` in its parent.
    pub fn set_position(&mut self, position: Point) {
        self.transform = self.transform.with_translation(position.to_vec2());
    }

    /// The node's rotation in degrees. Positive is counterclockwise on screen.
    ///
    /// A mirrored node is read as rotated and then flipped horizontally
    /// within its own box, as Figma reports it: flipping an unrotated layer
    /// either way leaves its rotation at 0 (a vertical flip reads as 180),
    /// and flipping a layer rotated by 30 shows -30.
    pub fn rotation(&self) -> f64 {
        let [mut a, mut b, c, d, ..] = self.transform.as_coeffs();
        if a * d - b * c < 0.0 {
            // Undo the horizontal flip: negate the image of the x axis.
            (a, b) = (-a, -b);
        }
        let degrees = -b.atan2(a).to_degrees();
        // Avoid reporting -0.0 for unrotated nodes.
        if degrees == 0.0 { 0.0 } else { degrees }
    }

    /// Rotates the node to `degrees` (positive is counterclockwise on screen)
    /// around the center of its box, which stays where it is. A mirrored
    /// node stays mirrored; `degrees` is read as [`Node::rotation`] reports.
    pub fn set_rotation(&mut self, degrees: f64) {
        let center = Point::new(self.size.width / 2.0, self.size.height / 2.0);
        let center_in_parent = self.transform * center;
        let delta = (self.rotation() - degrees).to_radians();
        let linear = Affine::rotate(delta) * self.transform.with_translation(Vec2::ZERO);
        let offset = center_in_parent - (linear * center).to_vec2();
        self.transform = linear.with_translation(offset.to_vec2());
    }
}
