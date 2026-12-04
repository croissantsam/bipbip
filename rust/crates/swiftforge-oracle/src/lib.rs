//! An independent oracle for the software rasterizer.
//!
//! The engine draws its shapes with its own coverage arithmetic, and its tests
//! check that arithmetic against numbers worked out by hand. This crate draws the
//! *same display lists* with `tiny-skia` — already a dependency, used to decode
//! SVG — and diffs the two images pixel by pixel, so a check stops being "I
//! believe the third dash opens at 123.33" and becomes "these two painters
//! disagree on 41 of 2400 painted pixels, by at most 9 levels".
//!
//! It is a measuring instrument, not a backend: nothing in the engine calls it,
//! and it is not linked into the library the shell loads.
//!
//! # What it can compare
//!
//! Shapes `tiny-skia` can express exactly as the engine draws them: a square or
//! rounded fill, at full or partial opacity, an even-odd ring of one width and one
//! color, a hard `box-shadow`, a rounded clip, and several fills blended in order
//! where they overlap. Several ops can be stacked, each under its own clip: the
//! reference builds one layer per op and composites each through its own mask.
//!
//! A fill, a ring and a shadow can each be painted at a partial
//! opacity, clipped or not, and the ring can carry a source alpha on top of the box
//! opacity. Each is built from the engine's own [`swiftforge_display`]
//! types, so the oracle mirrors an input, never a parallel description of one.
//!
//! Opacity is the one place the two painters quantize differently on purpose: the
//! engine blends with the `f32` opacity, `tiny-skia` with the 8-bit alpha it
//! rounds it to. That is worth at most a level of a channel, well inside the
//! budget, and the corpus pins the area so an opacity applied twice — or not at
//! all — cannot pass.
//!
//! # What it deliberately cannot
//!
//! - **Text**: the software backend draws block stand-ins for glyphs, not glyphs.
//! - **Gradients**: the engine samples large layers once per 2x2 block.
//! - **Blurred shadows**: the engine's edge is a linear stand-in for a gaussian.
//! - **Dashes and dots**: a `tiny-skia` dash is a stroked line, the engine's is a
//!   length along the ring's path with gaps fitted to it.
//! - **A ring whose sides differ**: the engine joins the corners by nearest edge,
//!   which no `tiny-skia` path reproduces.
//!
//! The reference painter panics on those, on purpose: a silent comparison of two
//! different shapes would be worse than no comparison. They keep their own tests
//! in `swiftforge-render` and `swiftforge-page`.
//!
//! # A limit the corpus respects
//!
//! The engine measures a straight edge at the pixel centre, so a pixel on it is
//! wholly in or wholly out; `tiny-skia` covers it exactly. On whole-pixel geometry
//! the two agree, and that is what the corpus uses. On a fractional edge they
//! differ by up to half a pixel, which
//! `a_straight_edge_is_binary_so_fractional_rects_are_out_of_reach` pins rather
//! than hides inside a tolerance.

mod diff;
mod path;
mod picture;
mod scene;

pub use diff::{Budget, Diff, Worst};
pub use path::{chords_per_quarter, clamp_radius};
pub use picture::{coverage_sum, ours, reference, Picture};
pub use scene::{
    fill, layers, one, rect, ring, ring_with_alpha, shadow, stack, translucent,
    translucent_shadow, CLAY, INK,
};
