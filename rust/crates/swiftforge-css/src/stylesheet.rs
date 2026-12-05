//! Stylesheet data model.

use crate::selector::Selector;
use crate::value::Value;

/// A single `property: value` declaration.
#[derive(Debug, Clone)]
pub struct Declaration {
    pub name: String,
    pub value: Value,
    /// !important — wins over non-important regardless of specificity.
    pub important: bool,
}

/// One media query condition: every field that is set must hold.
///
/// A rule carrying several queries (`@media screen and (min-width: 40em), print`)
/// applies when *any* query matches; the queries of nested `@media` blocks are
/// collected into the same list and all of them must match.
#[derive(Debug, Clone, Default)]
pub struct MediaQuery {
    pub min_width: Option<f32>,
    pub max_width: Option<f32>,
    pub min_height: Option<f32>,
    pub max_height: Option<f32>,
    /// `screen`, `print` or `all`; `None` means no type was written.
    pub media_type: Option<String>,
    /// `(orientation: landscape)` = 1, `portrait` = 2.
    pub orientation: Option<u8>,
    /// `(prefers-color-scheme: light)` = 1, `dark` = 2.
    pub prefers_color_scheme: Option<u8>,
    /// `(prefers-reduced-motion: reduce)` = 1, `no-preference` = 2.
    pub prefers_reduced_motion: Option<u8>,
}

/// What the engine knows about the device a document is being laid out for.
///
/// The engine is single-device (one window, screen output), so this carries the
/// few facts media queries can ask about: the viewport size, whether the output
/// is print, and the two user preferences a page can read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaContext {
    pub width: f32,
    pub height: f32,
    /// True for print output; the shell always renders to a screen today.
    pub print: bool,
    /// `prefers-color-scheme: dark`.
    pub prefers_dark: bool,
    /// `prefers-reduced-motion: reduce`.
    pub prefers_reduced_motion: bool,
}

impl MediaContext {
    /// A screen context of the given viewport size.
    pub fn screen(width: f32, height: f32) -> Self {
        MediaContext {
            width,
            height,
            print: false,
            prefers_dark: false,
            prefers_reduced_motion: false,
        }
    }
}

impl Default for MediaContext {
    fn default() -> Self {
        MediaContext::screen(1280.0, 800.0)
    }
}

impl MediaQuery {
    /// Does this query match a viewport of `viewport_width` px wide? (The
    /// historical entry point, kept for callers that only know the width.)
    pub fn matches(&self, viewport_width: f32) -> bool {
        self.matches_media(&MediaContext::screen(viewport_width, 800.0))
    }

    /// Does this query match the given device context?
    pub fn matches_media(&self, ctx: &MediaContext) -> bool {
        if let Some(kind) = &self.media_type {
            let ok = match kind.as_str() {
                "all" => true,
                // A screen engine has no print medium, and vice versa.
                "print" => ctx.print,
                "screen" => !ctx.print,
                // An unknown medium never matches.
                _ => false,
            };
            if !ok {
                return false;
            }
        }
        if let Some(min) = self.min_width {
            if ctx.width < min {
                return false;
            }
        }
        if let Some(max) = self.max_width {
            if ctx.width > max {
                return false;
            }
        }
        if let Some(min) = self.min_height {
            if ctx.height < min {
                return false;
            }
        }
        if let Some(max) = self.max_height {
            if ctx.height > max {
                return false;
            }
        }
        if let Some(orientation) = self.orientation {
            let landscape = ctx.width >= ctx.height;
            if (orientation == 1) != landscape {
                return false;
            }
        }
        if let Some(scheme) = self.prefers_color_scheme {
            if (scheme == 2) != ctx.prefers_dark {
                return false;
            }
        }
        if let Some(motion) = self.prefers_reduced_motion {
            if (motion == 1) != ctx.prefers_reduced_motion {
                return false;
            }
        }
        true
    }
}

/// A qualified rule: selector list + declarations.
#[derive(Debug, Clone)]
pub struct Rule {
    /// A rule matches if any selector in the list matches.
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    /// If set, every query in the list must match for the rule to apply.
    pub media: Option<Vec<MediaQuery>>,
    /// Cascade layer index. Higher = later layer = wins among normal
    /// declarations; `u32::MAX` marks an unlayered rule, which beats every
    /// layer. Declarations marked `!important` reverse that order.
    pub layer: u32,
}

/// A parsed stylesheet: an ordered list of rules.
#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    /// @keyframes: name -> (offset%, declarations). Final (100%/to) state applied statically.
    pub keyframes: std::collections::HashMap<String, Vec<(f32, Vec<Declaration>)>>,
}
