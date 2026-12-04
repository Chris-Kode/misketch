//! The misketch document model.
//!
//! A [`Document`] is a tree of [`Node`]s: a root, its pages, and the layers on
//! each page. Every change goes through [`Document::edit`], which returns a
//! [`Change`] that can be reverted later, so callers never write undo logic.
//!
//! This crate knows nothing about windows, actors or commands. It owns the
//! data and the algorithms that keep the data consistent: geometry, text
//! layout, auto layout and project files.

mod assets;
mod audit;
mod bounds;
mod color;
mod component;
mod derived;
mod document;
mod effect;
mod handoff;
mod hit;
mod layout;
pub mod library;
mod lineage;
mod linked;
mod node;
mod page_index;
mod paint;
mod project;
pub mod prototype;
mod restore;
pub mod shape;
mod stroke;
pub mod text;
mod touch;
mod transform;
mod vector;
mod vector_shape;

pub use assets::Assets;
pub use audit::{Finding, Rule};
pub use color::Color;
pub use component::{
    ComponentProperty, ComponentPropertyKind, InstanceProperty, PropertyTarget, PropertyValue,
};
pub use document::{Change, Document, DocumentError, Edit, Op};
pub use effect::{Blur, BlurRamp, Effect, Glass, Noise, NoiseMode, Shadow, Texture};
pub use handoff::{AnnotatedProperty, Annotation, DevStatus};
pub use hit::{Hit, HitPart, RectHit};
pub use layout::{
    AlignContent, AutoLayout, Constraint, Constraints, CrossAlign, GridCell, GridLayout,
    GridTracks, Guide, GuideAxis, LayoutGrid, LayoutItem, LayoutMode, Padding, PrimaryAlign,
    Sizing, Track,
};
pub use library::{
    BoundProperty, CollectionId, Library, Mode, ModeId, Style, StyleId, StyleKind, StyleSlot,
    StyleValue, Variable, VariableCollection, VariableId, VariableKind, VariableValue,
};
pub use linked::{
    ImportedAsset, ImportedCollection, ImportedLibraryAsset, LibraryAsset, LibraryImports,
    LibraryKey, LibrarySnapshot, LibraryUpdate, LinkedLibrary, LinkedLibraryId, PublishedAsset,
};
pub use node::{
    ArcData, BooleanOp, ExportConstraint, ExportFormat, ExportSetting, MaskKind, Node, NodeId,
    NodeKind, NodePatch,
};
pub use paint::{
    BlendMode, Gradient, GradientKind, GradientStop, ImageFilters, ImagePaint, ImageScaleMode,
    Paint, PaintKind,
};
pub use project::{KeptHistory, Project, ProjectError, Version, Versions};
pub use stroke::{SideWeights, StrokeAlign, StrokeCap, StrokeJoin, StrokeMarker, StrokeStyle};
pub use text::{
    LetterSpacing, LineHeight, TextAlign, TextAutoResize, TextCase, TextData, TextDecoration,
    TextLayout, TextSpan, TextStyle, TextVerticalAlign,
};
pub use vector::{FillRule, RegionFill, VectorData, VectorPath};
pub use vector_shape::{
    Anchor, HandleMode, HandleSide, PointId, Region, ShapePath, Subpath, SubpathId, VectorShape,
    VectorTarget,
};

/// Geometry primitives used throughout the model, re-exported from `kurbo`.
///
/// Coordinates are in pixels with the y axis pointing down. A node's
/// coordinates are relative to its parent.
pub mod geometry {
    pub use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape, Size, Vec2};
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn is_true(value: &bool) -> bool {
    *value
}

fn default_true() -> bool {
    true
}

fn is_one(value: &f64) -> bool {
    *value == 1.0
}

fn default_one() -> f64 {
    1.0
}
