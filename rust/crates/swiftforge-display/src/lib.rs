//! Display list generation from layout boxes.
//!
//! The display list is a flat, ordered list of paint commands. It is the stable
//! boundary between layout and rendering (software now, Metal later).

mod builder;
mod layers;

pub use builder::{build_display_list, build_display_list_with};
pub use builder::{Clip, DisplayItem, DisplayList, FramePaint, Paint, Rect, Rot};
pub use swiftforge_layout::{Corner, Corners};
pub use layers::{item_rect, Layer, LayerKind};