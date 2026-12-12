//! Text shaping and measurement abstraction.
//!
//! Layout asks a [`Shaper`] how wide a string is and how tall its line is. On
//! macOS the platform shaper is CoreText — the very text system the shell draws
//! with — so the widths layout computes are the widths on screen, fallback fonts
//! included. Elsewhere (and for deterministic rendering tests) the built-in
//! fixed-advance shaper keeps the engine headless and reproducible.

mod draw;
mod shaper;
mod webfonts;

#[cfg(target_os = "macos")]
mod coretext;

pub use draw::{draw_runs, RunToDraw, CAN_DRAW_TEXT};
pub use webfonts::{bind_face, has_font_face, is_registered_postscript, registered_face};

pub use shaper::{
    parse_font_family, parse_font_style, parse_font_weight, BuiltInShaper, FontSpec, ShapedText,
    Shaper,
};

/// The shaper layout uses: the platform text system where there is one.
#[cfg(target_os = "macos")]
pub type PlatformShaper = coretext::CoreTextShaper;

/// The shaper layout uses: no platform text system, so the deterministic one.
#[cfg(not(target_os = "macos"))]
pub type PlatformShaper = shaper::BuiltInShaper;

#[cfg(target_os = "macos")]
pub use coretext::CoreTextShaper;
