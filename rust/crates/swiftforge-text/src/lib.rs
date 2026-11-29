//! Text shaping and measurement abstraction.
//!
//! M1 uses a deterministic built-in measurer so the engine is testable
//! headlessly and reproducibly. A CoreText-backed shaper can be plugged in
//! later behind this same interface without changing layout or rendering.

mod shaper;

pub use shaper::{BuiltInShaper, Shaper, ShapedText};