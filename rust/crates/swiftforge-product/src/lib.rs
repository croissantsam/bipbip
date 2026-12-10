//! Browser product features that sit on the page API: zoom, find in page,
//! print, reader mode and the dev tools DOM snapshot.
//!
//! These are things a reader asks for, not steps of the rendering pipeline:
//! each one calls into `swiftforge-page` and returns its own answer. They live
//! here so that crate stays the pipeline (parse, style, layout, paint) and does
//! not grow shell features. Nothing in this crate parses, lays out or paints on
//! its own; the page does that.

pub mod devtools;
pub mod find;
pub mod print;
pub mod reader;
pub mod zoom;
