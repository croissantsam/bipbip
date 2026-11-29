//! Display list generation from layout boxes.
//!
//! The display list is a flat, ordered list of paint commands. It is the stable
//! boundary between layout and rendering (software now, Metal later).

mod builder;

pub use builder::build_display_list;
pub use builder::{DisplayItem, DisplayList, Paint, Rect};