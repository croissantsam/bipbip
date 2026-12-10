//! Where the cascade spends its time: setup, matching, writing.
//!
//! The frame-stage test asks a page where its time goes, and the cascade stage
//! was one number. This module splits it in five: the three parts of the work
//! before any rule matches (tag defaults, inheritance of the inherited
//! properties, custom properties and `@property` initial values), the work that
//! decides which rules apply, and the work that writes their declarations.
//!
//! It is **off by default**. A normal frame reads one flag once per cascade and
//! takes no clock read, so the instrumentation costs nothing on the shipping
//! path. A caller that wants the split (the frame-stage test) turns it on for
//! its thread with [`set_enabled`].
//!
//! The five sums can be smaller than the `cascade` stage: collecting the
//! document's CSS and inserting each style into the walk's map happen outside
//! them, and the page measures the collection separately.

use std::cell::Cell;

/// Nanoseconds of `(matching, applying, tag defaults, inheritance, custom
/// properties)`.
type Totals = (u64, u64, u64, u64, u64);

/// How one cascade split its time, in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CascadeSplit {
    /// Deciding which rules apply to an element.
    pub matching: f64,
    /// Writing the winning declarations, inline `style`, keyframes, `var()`.
    pub applying: f64,
    /// The user agent's presentation for the element's tag.
    pub tag_defaults: f64,
    /// Copying the inherited properties from the parent.
    pub inheritance: f64,
    /// Copying the parent's custom properties and applying `@property`
    /// initial values.
    pub custom_properties: f64,
}

thread_local! {
    /// What the cascade running on this thread has accumulated.
    static CASCADE_SPLIT: Cell<Totals> = const { Cell::new((0, 0, 0, 0, 0)) };
    /// Candidate rules visited, and selectors tested against an element, over
    /// the same walk. Counted only when the split is on: they answer whether
    /// the rule index narrows the search or hands over every rule.
    static MATCH_COUNTS: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    static LAST_MATCH: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    /// The totals of the last finished cascade, so a caller reads a stable
    /// number after the walk instead of a running one.
    static LAST_SPLIT: Cell<Totals> = const { Cell::new((0, 0, 0, 0, 0)) };
    /// Time outside the five per-element segments: `(index build, whole walk)`.
    /// The walk minus the five segments is recursion, node lookups and the map
    /// insert; the build is every rule of the sheet visited once.
    static EXTRA: Cell<(u64, u64, u64)> = const { Cell::new((0, 0, 0)) };
    static LAST_EXTRA: Cell<(u64, u64, u64)> = const { Cell::new((0, 0, 0)) };
    /// Whether the walk times itself. Off unless a caller asks.
    static ENABLED: Cell<bool> = const { Cell::new(false) };
}

/// Turn the split on or off for this thread.
///
/// Off is the production state: the cascade then reads this flag once and
/// takes no clock read at all.
pub fn set_enabled(on: bool) {
    ENABLED.with(|c| c.set(on));
}

pub(crate) fn enabled() -> bool {
    ENABLED.with(|c| c.get())
}

/// Start a cascade: the accumulators count this walk only.
pub(crate) fn reset() {
    CASCADE_SPLIT.with(|c| c.set((0, 0, 0, 0, 0)));
    MATCH_COUNTS.with(|c| c.set((0, 0)));
    EXTRA.with(|c| c.set((0, 0, 0)));
}

/// Record the time the cascade spent outside its five per-element segments.
///
/// The two numbers must add up with the split: `build + walk` covers everything
/// from the start of the cascade to the last style written, so a frame whose
/// stage is larger than their sum has time to explain somewhere else.
pub(crate) fn set_extra(build_ns: u64, walk_ns: u64) {
    if enabled() {
        EXTRA.with(|c| c.set((build_ns, walk_ns, 0)));
    }
}

/// Add time the stage spent outside the cascade itself, such as freeing the
/// previous frame's styles when the cache misses.
pub(crate) fn add_spare(ns: u64) {
    if enabled() {
        EXTRA.with(|c| {
            let (b, w, s) = c.get();
            c.set((b, w, s + ns));
        });
    }
}

/// `(index build, whole walk, spare)` of the last cascade, in milliseconds. Zero
/// when the split was not enabled for that walk.
pub fn last_extra_ms() -> (f64, f64, f64) {
    LAST_EXTRA.with(|c| {
        let (b, w, s) = c.get();
        (b as f64 / 1.0e6, w as f64 / 1.0e6, s as f64 / 1.0e6)
    })
}

/// Add one element's candidate rules and selector tests.
pub(crate) fn add_match(rules: u64, tests: u64) {
    MATCH_COUNTS.with(|c| {
        let (r, t) = c.get();
        c.set((r + rules, t + tests));
    });
}

/// Candidate rules and selector tests the last walk counted, as
/// `(rules, selector tests)`. Both zero when the split was not enabled.
pub fn last_match_counts() -> (u64, u64) {
    LAST_MATCH.with(|c| c.get())
}

/// Add one element's five parts, in nanoseconds.
pub(crate) fn add(match_ns: u64, apply_ns: u64, tag_ns: u64, inherit_ns: u64, custom_ns: u64) {
    CASCADE_SPLIT.with(|c| {
        let (m, a, t, i, cu) = c.get();
        c.set((m + match_ns, a + apply_ns, t + tag_ns, i + inherit_ns, cu + custom_ns));
    });
}

/// Publish the totals, so the accessor stops reading a running count. A walk
/// that did not time itself publishes zero, never the previous walk's numbers.
pub(crate) fn finish() {
    let totals = if enabled() {
        CASCADE_SPLIT.with(|c| c.get())
    } else {
        (0, 0, 0, 0, 0)
    };
    LAST_SPLIT.with(|last| last.set(totals));
    let extra = if enabled() {
        EXTRA.with(|c| c.get())
    } else {
        (0, 0, 0)
    };
    LAST_EXTRA.with(|last| last.set(extra));
    let counts = if enabled() {
        MATCH_COUNTS.with(|c| c.get())
    } else {
        (0, 0)
    };
    LAST_MATCH.with(|last| last.set(counts));
}

/// How the last cascade on this thread split its time. All zero when the split
/// was not enabled for that walk.
pub fn last_split_ms() -> CascadeSplit {
    LAST_SPLIT.with(|c| {
        let (m, a, t, i, cu) = c.get();
        CascadeSplit {
            matching: m as f64 / 1.0e6,
            applying: a as f64 / 1.0e6,
            tag_defaults: t as f64 / 1.0e6,
            inheritance: i as f64 / 1.0e6,
            custom_properties: cu as f64 / 1.0e6,
        }
    })
}
