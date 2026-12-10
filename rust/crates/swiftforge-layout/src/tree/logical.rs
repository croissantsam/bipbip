//! Logical properties (CSS Logical Properties 1, CSS Writing Modes 1 §6):
//! `inline-size`, `inset-inline-start`, `margin-block-end` and friends name a
//! side by its meaning in the writing mode, not by its physical name.
//!
//! The cascade keeps every declaration under the name the author wrote, so the
//! engine's one place to resolve them is here: an element that names a logical
//! property gets its physical twin filled in before any layout code reads the
//! style. Everything downstream (`width`, `margin-left`, `top`, …) then works
//! unchanged, and a box cannot be sized by one name and positioned by the other.
//!
//! A physical declaration wins over its logical twin: the cascade stores no
//! order between the two names, and a box that was given `width` explicitly
//! must not silently lose it to an `inline-size` in a later rule.

use swiftforge_css::ComputedStyle;
use swiftforge_css::Value;

/// Which way the inline axis runs. A horizontal writing mode sets text along the
/// x axis; a vertical one stacks characters down the y axis, so the inline and
/// block axes swap.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Inline {
    Horizontal,
    Vertical,
}

/// The inline axis for a `writing-mode` value. `horizontal-tb` is the default;
/// `vertical-rl`/`vertical-lr`/`sideways-*` turn the inline axis vertical.
fn inline_axis(style: &ComputedStyle) -> Inline {
    match style.get_ident("writing-mode").unwrap_or("horizontal-tb").trim() {
        "vertical-rl" | "vertical-lr" | "sideways-rl" | "sideways-lr" => Inline::Vertical,
        _ => Inline::Horizontal,
    }
}

/// Whether the block axis runs right-to-left (`vertical-rl`, `sideways-rl`) or
/// left-to-right (`vertical-lr`, `sideways-lr`). It decides `inset-block-start`
/// and `padding-block-start` in a vertical writing mode, and means nothing in a
/// horizontal one, where the block axis is the y axis.
fn block_axis_reversed(style: &ComputedStyle) -> bool {
    matches!(
        style.get_ident("writing-mode").unwrap_or("horizontal-tb").trim(),
        "vertical-rl" | "sideways-rl"
    )
}

/// The physical name a logical property resolves to, or `None` when the name is
/// not logical.
fn physical_name(name: &str, axis: Inline, block_reversed: bool) -> Option<&'static str> {
    // `(physical name in a horizontal mode, physical name in a vertical one)`.
    // `block_start`/`block_end` are filled in by the caller for vertical modes,
    // where the block axis runs along x.
    let pair: (&'static str, &'static str) = match name {
        "inline-size" => ("width", "height"),
        "block-size" => ("height", "width"),
        "min-inline-size" => ("min-width", "min-height"),
        "max-inline-size" => ("max-width", "max-height"),
        "min-block-size" => ("min-height", "min-width"),
        "max-block-size" => ("max-height", "max-width"),
        "inset-inline-start" => ("left", "top"),
        "inset-inline-end" => ("right", "bottom"),
        "inset-block-start" => ("top", if block_reversed { "right" } else { "left" }),
        "inset-block-end" => ("bottom", if block_reversed { "left" } else { "right" }),
        "margin-inline-start" => ("margin-left", "margin-top"),
        "margin-inline-end" => ("margin-right", "margin-bottom"),
        "margin-block-start" => ("margin-top", if block_reversed { "margin-right" } else { "margin-left" }),
        "margin-block-end" => ("margin-bottom", if block_reversed { "margin-left" } else { "margin-right" }),
        "padding-inline-start" => ("padding-left", "padding-top"),
        "padding-inline-end" => ("padding-right", "padding-bottom"),
        "padding-block-start" => ("padding-top", if block_reversed { "padding-right" } else { "padding-left" }),
        "padding-block-end" => ("padding-bottom", if block_reversed { "padding-left" } else { "padding-right" }),
        _ => return None,
    };
    Some(match axis {
        Inline::Horizontal => pair.0,
        Inline::Vertical => pair.1,
    })
}

/// Every logical property this module resolves. Kept in one list so
/// `with_physical_aliases` walks a fixed set of names (a handful of map lookups
/// per element) instead of cloning a style for the many boxes that have none.
const LOGICAL: &[&str] = &[
    "inline-size",
    "block-size",
    "min-inline-size",
    "max-inline-size",
    "min-block-size",
    "max-block-size",
    "inset-inline-start",
    "inset-inline-end",
    "inset-block-start",
    "inset-block-end",
    "margin-inline-start",
    "margin-inline-end",
    "margin-block-start",
    "margin-block-end",
    "padding-inline-start",
    "padding-inline-end",
    "padding-block-start",
    "padding-block-end",
];

/// Fill in the physical twin of every logical property the style carries.
///
/// A style with no logical property is returned untouched: layout reads a
/// released style for every box, and cloning one per element would cost more
/// than the feature is worth.
pub(crate) fn with_physical_aliases(style: ComputedStyle) -> ComputedStyle {
    if !LOGICAL.iter().any(|name| style.get(name).is_some()) {
        return style;
    }
    let mut out = style;
    let axis = inline_axis(&out);
    let reversed = block_axis_reversed(&out);
    // Read every logical value first: `set` borrows `out` mutably while `get`
    // borrows it immutably.
    let resolved: Vec<(&'static str, Value)> = LOGICAL
        .iter()
        .filter_map(|name| {
            let value = out.get(name)?.clone();
            let physical = physical_name(name, axis, reversed)?;
            Some((physical, value))
        })
        .collect();
    for (physical, value) in resolved {
        // A physical declaration was written by the author: it wins.
        if out.get(physical).is_none() {
            out.set(physical, value);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use swiftforge_css::parse_stylesheet;

    fn style(css: &str) -> ComputedStyle {
        let sheet = parse_stylesheet(&format!("div {{ {} }}", css));
        let mut found = ComputedStyle::default();
        for rule in &sheet.rules {
            for declaration in &rule.declarations {
                found.set(&declaration.name, declaration.value.clone());
            }
        }
        found
    }

    #[test]
    fn inline_size_becomes_the_width_in_a_horizontal_mode() {
        let s = with_physical_aliases(style("inline-size: 120px"));
        assert_eq!(s.get("width").map(|v| v.to_px(16.0, 400.0)), Some(120.0));
    }

    #[test]
    fn an_authored_width_beats_the_logical_twin() {
        let s = with_physical_aliases(style("width: 40px; inline-size: 120px"));
        assert_eq!(s.get("width").map(|v| v.to_px(16.0, 400.0)), Some(40.0));
    }

    #[test]
    fn a_vertical_mode_puts_inline_size_on_the_height() {
        let s = with_physical_aliases(style("writing-mode: vertical-rl; inline-size: 90px"));
        assert!(s.get("width").is_none(), "no width in a vertical mode");
        assert_eq!(s.get("height").map(|v| v.to_px(16.0, 400.0)), Some(90.0));
    }
}
