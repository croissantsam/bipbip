//! The computed `font-family`, filtered to the families a page can paint.
//!
//! `@font-face` is parsed into [`crate::Stylesheet::fonts`]. A face the engine
//! loaded (a `data:` source registered with the platform text system) is real
//! and stays in the list; a declared face that never loaded must not stay,
//! because leaving it there claims a font the page did not get. The next family
//! is the one a browser would show. This module holds that one rule so the
//! cascade stays readable (`cascade.rs` was at its size limit, `AGENTS.md`
//! rule 6).

use crate::computed::{value_to_css, ComputedStyle};
use crate::stylesheet::Stylesheet;
use crate::value::{parse_value, Value};

/// Drop from `font-family` every family an `@font-face` in this sheet declares
/// and the engine did not load.
///
/// The declaration stays in the stylesheet; only the computed list is filtered.
/// A list left empty is removed, so the tag default applies instead of a family
/// the page did not get.
pub(crate) fn drop_unloaded_font_family(style: &mut ComputedStyle, sheet: &Stylesheet) {
    if sheet.fonts.is_empty() {
        return;
    }
    let Some(value) = style.get("font-family") else {
        return;
    };
    let text = value_to_css(value);
    let families: Vec<&str> = text
        .split(',')
        .map(str::trim)
        .filter(|family| !family.is_empty())
        .collect();
    let kept: Vec<&str> = families
        .iter()
        .copied()
        .filter(|family| {
            let bare = family
                .trim_matches(|c| c == '"' || c == '\'')
                .trim()
                .to_ascii_lowercase();
            // Keep a family the shaper has a face for: a loaded web face or a
            // family the platform text system resolves on its own. Drop only a
            // declared face that never loaded.
            !sheet.fonts.contains_key(&bare) || swiftforge_text::has_font_face(&bare)
        })
        .collect();
    if kept.len() == families.len() {
        return; // every family is one the page can use
    }
    if kept.is_empty() {
        style.remove("font-family");
        return;
    }
    let joined = kept.join(", ");
    let value = parse_value(&joined).unwrap_or(Value::Raw(joined));
    style.set("font-family", value);
}
