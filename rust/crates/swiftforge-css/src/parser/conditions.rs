//! At-rule condition preludes: `@container` and `@media`.
//!
//! Both parse a prelude into a condition the cascade can ask about later. The
//! functions live apart from the rule parser because they are pure text
//! readers: no stylesheet state, no cursor.

use crate::stylesheet::{ContainerQuery, MediaContext, MediaQuery};

/// Parse the prelude of an `@container` block, e.g. `sidebar (min-width: 30em)`
/// or `(width >= 20rem)`.
///
/// `None` when no width feature this engine reads appears, so the caller skips
/// the block instead of applying its rules unconditionally. The width a query is
/// tested against is the container's own, so only the layout stage can measure
/// it; `ContainerQuery::matches` is the hook it calls.
pub fn parse_container_query(prelude: &str) -> Option<ContainerQuery> {
    let normalized: String = prelude.chars().filter(|c| !c.is_whitespace()).collect();
    let lower = normalized.to_ascii_lowercase();
    let body_at = lower.find('(')?;
    let name = normalized[..body_at].trim();

    let mut query = ContainerQuery::default();
    if !name.is_empty() {
        query.name = Some(name.to_string());
    }
    query.min_width = feature_length(&normalized, &lower, "min-width")
        .or_else(|| range_length(&normalized, &lower, "width", ">="))
        .or_else(|| range_length(&normalized, &lower, "width", ">"));
    query.max_width = feature_length(&normalized, &lower, "max-width")
        .or_else(|| range_length(&normalized, &lower, "width", "<="))
        .or_else(|| range_length(&normalized, &lower, "width", "<"));
    if query.min_width.is_none() && query.max_width.is_none() {
        return None;
    }
    Some(query)
}

/// Parse a media query prelude like `@media (min-width: 600px)`.
pub(crate) fn parse_media_query(prelude: &str) -> MediaQuery {
    let mut mq = MediaQuery::default();
    let normalized: String = prelude.chars().filter(|c| !c.is_whitespace()).collect();
    let lower = normalized.to_ascii_lowercase();

    // The medium: the first word of the query, before `and` or a feature.
    let head = lower.strip_prefix("media").unwrap_or(&lower).trim();
    let head_end = head.find(|c: char| c == '(' || c == ':').unwrap_or(head.len());
    let medium = head[..head_end]
        .split("and")
        .next()
        .unwrap_or("")
        .trim();
    if matches!(medium, "screen" | "print" | "all") {
        mq.media_type = Some(medium.to_string());
    }

    // Legacy syntax: (min-width: 600px) / (max-height: 40em).
    mq.min_width = feature_length(&normalized, &lower, "min-width");
    mq.max_width = feature_length(&normalized, &lower, "max-width");
    mq.min_height = feature_length(&normalized, &lower, "min-height");
    mq.max_height = feature_length(&normalized, &lower, "max-height");

    // Media Queries Level 4 range syntax, emitted by Tailwind v4:
    // (width >= 48rem) / (height < 40rem).
    for (op, feature) in [(">=", "width"), (">", "width")] {
        if mq.min_width.is_none() {
            mq.min_width = range_length(&normalized, &lower, feature, op);
        }
    }
    for (op, feature) in [("<=", "width"), ("<", "width")] {
        if mq.max_width.is_none() {
            mq.max_width = range_length(&normalized, &lower, feature, op);
        }
    }
    for (op, feature) in [(">=", "height"), (">", "height")] {
        if mq.min_height.is_none() {
            mq.min_height = range_length(&normalized, &lower, feature, op);
        }
    }
    for (op, feature) in [("<=", "height"), ("<", "height")] {
        if mq.max_height.is_none() {
            mq.max_height = range_length(&normalized, &lower, feature, op);
        }
    }

    mq.orientation = if lower.contains("(orientation:landscape)") {
        Some(1)
    } else if lower.contains("(orientation:portrait)") {
        Some(2)
    } else {
        None
    };
    mq.prefers_color_scheme = if lower.contains("(prefers-color-scheme:dark)") {
        Some(2)
    } else if lower.contains("(prefers-color-scheme:light)") {
        Some(1)
    } else {
        None
    };
    mq.prefers_reduced_motion = if lower.contains("(prefers-reduced-motion:reduce)") {
        Some(1)
    } else if lower.contains("(prefers-reduced-motion:no-preference)") {
        Some(2)
    } else {
        None
    };
    mq.prefers_contrast = if lower.contains("(prefers-contrast:more)") {
        Some(2)
    } else if lower.contains("(prefers-contrast:less)") {
        Some(3)
    } else if lower.contains("(prefers-contrast:custom)") {
        Some(4)
    } else if lower.contains("(prefers-contrast:no-preference)") {
        Some(1)
    } else {
        None
    };
    mq.forced_colors = if lower.contains("(forced-colors:active)") {
        Some(true)
    } else if lower.contains("(forced-colors:none)") {
        Some(false)
    } else {
        None
    };
    mq
}

/// Whether a `matchMedia` query list matches a device context.
///
/// This is the same parse the stylesheet cascade uses, so a page gets one
/// answer from `@media` and from `matchMedia`. A query whose features this
/// parser does not know never matches, as an unknown feature does not in a
/// browser; a comma-separated list matches when any one query does.
pub fn media_query_matches(query: &str, ctx: &MediaContext) -> bool {
    query.split(',').any(|part| {
        let parsed = parse_media_query(part);
        let known = parsed.media_type.is_some()
            || parsed.min_width.is_some()
            || parsed.max_width.is_some()
            || parsed.min_height.is_some()
            || parsed.max_height.is_some()
            || parsed.orientation.is_some()
            || parsed.prefers_color_scheme.is_some()
            || parsed.prefers_reduced_motion.is_some()
            || parsed.prefers_contrast.is_some()
            || parsed.forced_colors.is_some();
        known && parsed.matches_media(ctx)
    })
}

/// Read `(feature: value)` from a whitespace-stripped media query.
fn feature_length(normalized: &str, lower: &str, feature: &str) -> Option<f32> {
    let needle = format!("({feature}:");
    let idx = lower.find(&needle)?;
    let rest = &normalized[idx + needle.len()..];
    parse_px(rest.split(')').next().unwrap_or(rest))
}

/// Read `(feature>=value)` / `(feature<value)` (Media Queries Level 4).
fn range_length(normalized: &str, lower: &str, feature: &str, op: &str) -> Option<f32> {
    let needle = format!("({feature}{op}");
    let idx = lower.find(&needle)?;
    let rest = &normalized[idx + needle.len()..];
    parse_px(rest.split(')').next().unwrap_or(rest))
}

fn parse_px(s: &str) -> Option<f32> {
    let s = s.trim();
    if let Some(v) = s.strip_suffix("px") {
        return v.trim().parse().ok();
    }
    // Root font size is 16px (rem) in this engine.
    if let Some(v) = s.strip_suffix("rem").or_else(|| s.strip_suffix("em")) {
        return v.trim().parse::<f32>().ok().map(|n| n * 16.0);
    }
    s.parse().ok()
}
