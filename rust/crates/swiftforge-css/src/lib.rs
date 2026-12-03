//! CSS: tokenizer, parser, selector matching and a small cascade.
//!
//! M1 scope: type/class/id/descendant selectors, a useful subset of properties,
//! and specificity-based cascade. See docs/standards/css.md for the support
//! matrix. Unsupported properties are ignored, never faked.

mod cascade;
pub mod gradient;
mod parser;
mod selector;
mod stylesheet;
mod tokenizer;
mod value;

pub use cascade::{
    cascade, cascade_with_viewport, set_anim_time, set_inline_styles, ComputedStyle,
};
pub use gradient::{Gradient, GradientKind};
pub use parser::{parse_inline_style, parse_stylesheet, parse_selector};
pub use selector::{matches_selector, set_hover_chain, Selector};
pub use stylesheet::{Declaration, Rule, Stylesheet};
pub use tokenizer::tokenize;
pub use value::LengthUnit;
pub use value::Value;
pub use value::parse_value;