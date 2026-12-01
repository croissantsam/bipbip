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

/// A media query condition (M5 subset: min-width / max-width in px).
#[derive(Debug, Clone)]
pub struct MediaQuery {
    pub min_width: Option<f32>,
    pub max_width: Option<f32>,
}

impl MediaQuery {
    /// Does this query match the given viewport width?
    pub fn matches(&self, viewport_width: f32) -> bool {
        if let Some(min) = self.min_width {
            if viewport_width < min {
                return false;
            }
        }
        if let Some(max) = self.max_width {
            if viewport_width > max {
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
    /// If set, the rule only applies when the media query matches.
    pub media: Option<MediaQuery>,
    /// Cascade layer index (higher = later layer = wins). 0 = unlayered.
    pub layer: u32,
}

/// A parsed stylesheet: an ordered list of rules.
#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    /// @keyframes: name -> (offset%, declarations). Final (100%/to) state applied statically.
    pub keyframes: std::collections::HashMap<String, Vec<(f32, Vec<Declaration>)>>,
}