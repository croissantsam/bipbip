//! Block-flow layout with inline text line breaking.
//!
//! M1 scope: block and inline boxes, margins/padding/border (content-box),
//! text wrapping on word boundaries, and basic width/height resolution.
//! Flexbox, grid, floats and positioning are out of scope and documented in
//! docs/standards/layout.md.

mod geometry;
mod layout_box;
mod tree;

pub use geometry::Rect;
pub use layout_box::{BoxKind, LayoutBox, Origin, Shadow, TextPiece, TextRunSpec};
pub use tree::{background_color, layout_document, layout_document_in_viewport};