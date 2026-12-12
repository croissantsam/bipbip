//! CSS: tokenizer, parser, selector matching and a cascade.
//!
//! Scope: every selector form in `docs/standards/css.md`, the structural,
//! logical and interaction pseudo-classes, attribute operators, `@media`,
//! `@supports`, `@layer` and `@keyframes`, and the properties the layout and
//! paint stages read. Unsupported syntax is ignored, never faked.

mod animation_override;
mod cache;
mod cascade;
mod computed;
mod fonts;
mod intern;
pub mod gradient;
mod parser;
mod rule_index;
mod selector;
mod selector_state;
mod stylesheet;
pub mod supports;
mod timing;
mod tokenizer;
mod transition;
mod ua_defaults;
mod value;

pub use cache::{context_hash, StyleCache};
pub use cascade::{
    cascade, cascade_with_container, cascade_with_media, cascade_with_viewport, set_anim_time,
    set_inline_styles, ComputedStyle,
};
pub use timing::{
    last_extra_ms as last_cascade_extra_ms, last_match_counts, last_split_ms as last_cascade_split_ms,
    CascadeSplit,
};
pub use timing::set_enabled as set_cascade_timing_enabled;
pub use transition::{
    anim_time_overridden, clear as clear_transitions, has_running_transitions,
    set_anim_time_override,
};
// What a page's Web Animation needs from the style engine: the one clock, the
// value interpolator and the easing curve (ADR 0081).
pub use cascade::ease as easing_curve;
pub use transition::{clock as animation_clock_ms, interpolate};
pub use animation_override::{has_values as has_animation_overrides, set as set_animation_overrides};
pub use gradient::{Gradient, GradientKind};
pub use parser::{
    media_query_matches, parse_container_query, parse_inline_style, parse_selector,
    parse_stylesheet,
};
pub use selector::{
    matches_selector, set_active_chain, set_focus_chain, set_hover_chain, set_popover_open,
    set_scope, set_target,
    clear_visited_links, set_visited_links,
    AnB, AttrOp, AttrSelector, Selector,
};
pub use stylesheet::{
    ContainerQuery, ContainerSize, Declaration, FontFace, MediaContext, MediaQuery,
    RegisteredProperty, Rule, Stylesheet,
};
pub use tokenizer::tokenize;
pub use value::parse_value;
pub use value::LengthUnit;
pub use value::Value;
