//! Stylesheet data model.

use crate::selector::Selector;
use crate::value::Value;
use std::collections::HashMap;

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
    /// `(prefers-contrast: no-preference)` = 1, `more` = 2, `less` = 3,
    /// `custom` = 4.
    pub prefers_contrast: Option<u8>,
    /// `(forced-colors: active)` = true, `none` = false.
    pub forced_colors: Option<bool>,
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
    /// The contrast the host asks for: 1 no-preference (the default), 2 more,
    /// 3 less, 4 custom. A host that sets nothing gets the default.
    pub prefers_contrast: u8,
    /// Whether the host paints in forced colours (`forced-colors: active`).
    pub forced_colors: bool,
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
            prefers_contrast: 1,
            forced_colors: false,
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
        if let Some(contrast) = self.prefers_contrast {
            if contrast != ctx.prefers_contrast {
                return false;
            }
        }
        if let Some(forced) = self.forced_colors {
            if forced != ctx.forced_colors {
                return false;
            }
        }
        true
    }
}

/// A `@container` condition: an optional container name and the width range it
/// must satisfy.
///
/// The width is the **container's own**, never the viewport — that is the whole
/// point of a container query. The cascade has no container sizes yet, so it
/// skips the block; `matches` is the hook the layout stage calls once it knows
/// each element's containing box (`docs/standards/css.md`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContainerQuery {
    /// `@container sidebar (min-width: 30em)` names its container; `None`
    /// means the nearest ancestor with `container-type`.
    pub name: Option<String>,
    pub min_width: Option<f32>,
    pub max_width: Option<f32>,
}

impl ContainerQuery {
    /// Does this condition hold for a container `container_width` px wide?
    pub fn matches(&self, container_width: f32) -> bool {
        if let Some(min) = self.min_width {
            if container_width < min {
                return false;
            }
        }
        if let Some(max) = self.max_width {
            if container_width > max {
                return false;
            }
        }
        true
    }
}

/// A container size the layout stage measured, so a `@container` query can be
/// answered against it.
///
/// The cascade never measures boxes itself: it reads the map the caller passes
/// to [`crate::cascade_with_container`]. An element with no entry is not a
/// container, so a query skips it and keeps walking up.
/// A container size the layout stage measured, so a `@container` query can be
/// answered against it.
///
/// The cascade never measures boxes itself: it reads the map the caller passes
/// to [`crate::cascade_with_container`]. An element with no entry is not a
/// container, so a query skips it and keeps walking up.
#[derive(Debug, Clone)]
pub struct ContainerSize {
    /// The element's `container-name` values. Empty for an unnamed container,
    /// which only answers a query that names no container.
    pub names: Vec<String>,
    /// The container's own content-box width, in px.
    pub width: f32,
}

impl ContainerSize {
    /// A container with no `container-name`.
    pub fn new(width: f32) -> Self {
        ContainerSize { names: Vec::new(), width }
    }

    /// Name this container, as `container-name: <name>` does.
    pub fn named(mut self, name: &str) -> Self {
        self.names.push(name.to_string());
        self
    }

    /// Does this container answer a query that names `name`?
    pub fn is_named(&self, name: &str) -> bool {
        self.names.iter().any(|n| n.eq_ignore_ascii_case(name))
    }
}

/// A custom property registered by `@property`.
#[derive(Debug, Clone, PartialEq)]
pub struct RegisteredProperty {
    /// The `syntax` descriptor as written. Parsed, not enforced: a value that
    /// does not fit the syntax is accepted (see `docs/standards/css.md`).
    pub syntax: Option<String>,
    /// `inherits` defaults to true. False starts the property fresh on every
    /// element instead of taking the parent's value.
    pub inherits: bool,
    /// The value used where nothing sets the property. Without one, the
    /// property stays unset, so `var()` falls back or the declaration is
    /// invalid at computed-value time.
    pub initial_value: Option<String>,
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
    /// The enclosing `@container` blocks, outermost first. Every query must
    /// hold against the subject's nearest container for the rule to apply. An
    /// empty list (or `None`) means the rule is not inside one.
    pub container: Option<Vec<ContainerQuery>>,
    /// The enclosing `@scope` root, if any. The rule applies only where one of
    /// the root selectors matches a strict ancestor of the subject — the scope
    /// root itself is not in scope, which is what the implicit `:where(:scope)`
    /// descendant prefix in the spec does.
    pub scope: Option<Vec<Selector>>,
}

/// One `@font-face`: the family it declares and the source it names.
///
/// A `data:` source is decoded and registered before the cascade runs, and its
/// family then stays in `font-family`. A source that did not load (an `http(s)`
/// URL, which the engine does not fetch yet) is dropped by the cascade, and the
/// next family in the list takes over (see `docs/standards/css.md`).
#[derive(Debug, Clone, PartialEq)]
pub struct FontFace {
    /// The `font-family` descriptor as written, without its quotes.
    pub family: String,
    /// The `src` descriptor, unparsed: nothing loads it yet.
    pub src: String,
}

/// A parsed stylesheet: an ordered list of rules.
#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    /// `@font-face` faces, keyed by the lowercased family they declare.
    pub fonts: HashMap<String, FontFace>,
    /// @keyframes: name -> (offset%, declarations). Final (100%/to) state applied statically.
    pub keyframes: HashMap<String, Vec<(f32, Vec<Declaration>)>>,
    /// `@property` registrations, keyed by the property name (`--brand`).
    pub properties: HashMap<String, RegisteredProperty>,
}
