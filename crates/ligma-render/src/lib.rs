//! Everything needed to describe and draw a Ligma document: the node model,
//! geometry, boolean operations, text layout, the drawing pass, and SVG
//! import and export. It holds no editing state and calls no platform API; each platform
//! implements [`Painter`] and the same drawing code runs on all of them.

pub mod artwork;
pub mod clip;
pub mod effects;
pub mod geometry;
pub mod model;
pub mod painter;
pub mod render;
pub mod svg;
pub mod svg_import;
pub mod text;
pub mod tree;
#[cfg(feature = "typeset")]
pub mod typeset;

pub use model::*;
pub use painter::*;
