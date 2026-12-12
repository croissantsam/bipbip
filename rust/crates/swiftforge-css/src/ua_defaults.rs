//! The user agent's presentation: what a tag looks like before any author rule.
//!
//! Split out of `cascade.rs`, which is at its line limit and needs room for the
//! setup counters. Nothing here reads a stylesheet: these are the defaults a
//! document gets for free, and an author declaration overrides every one of them
//! because the cascade applies them first.

use crate::cascade::ComputedStyle;
use crate::value::Value;
use swiftforge_dom::{Document, NodeId};

/// Apply the tag defaults to a style that author rules may then override.
pub(crate) fn apply_tag_defaults(doc: &Document, id: NodeId, style: &mut ComputedStyle) {
    let tag = match doc.node(id).tag() {
        Some(t) => t,
        None => return,
    };
    // A `dialog` is out of flow, and paints only while its `open` attribute is
    // there: `show()`/`showModal()` set it, `close()` removes it. A modal one is
    // lifted to the top layer by the page, not by this default.
    if tag == "dialog" {
        if style.get("display").is_none() {
            let open = doc.node(id).attributes().get("open").is_some();
            style.set(
                "display",
                Value::Ident(if open { "block" } else { "none" }.to_string()),
            );
        }
        if style.get("position").is_none() {
            style.set("position", Value::Ident("absolute".to_string()));
        }
        return;
    }
    // A `popover` element paints nothing until it opens: `showPopover()` (or a
    // click on its `popovertarget` control) records it, and the page tells the
    // cascade before every render, exactly as it sets the focus chain. An open
    // one keeps the display its tag would have had.
    if doc.node(id).attributes().get("popover").is_some()
        && style.get("display").is_none()
        && !crate::selector_state::popover_open::is(id)
    {
        style.set("display", Value::Ident("none".to_string()));
        return;
    }
    let default_display = match tag {
        // The table model: rows of cells, with header/footer groups as
        // transparent containers. `col`/`colgroup` paint nothing.
        "table" => "table",
        "thead" | "tbody" | "tfoot" => "table-row-group",
        "tr" => "table-row",
        "td" | "th" => "table-cell",
        "caption" => "table-caption",
        "colgroup" | "col" => "none",
        "html" | "body" | "div" | "p" | "section" | "article" | "header" | "footer" | "nav"
        | "main" | "aside" | "ul" | "ol" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
        | "blockquote" | "pre" | "form" | "fieldset" | "figure" | "figcaption" => "block",
        "span" | "a" | "em" | "strong" | "b" | "i" => "inline",
        _ => "inline",
    };
    if style.get("display").is_none() {
        style.set("display", Value::Ident(default_display.to_string()));
    }
    // Heading sizes, as a multiple of the 16px root the engine resolves `em`
    // against: 32px for an `h1` down to 10.72px for an `h6`.
    let default_font = match tag {
        "h1" => Some(2.0),
        "h2" => Some(1.5),
        "h3" => Some(1.17),
        "h4" => Some(1.0),
        "h5" => Some(0.83),
        "h6" => Some(0.67),
        _ => None,
    };
    if let Some(scale) = default_font {
        if style.get("font-size").is_none() {
            style.set(
                "font-size",
                Value::Length(scale, crate::value::LengthUnit::Em),
            );
        }
    }
    apply_ua_margins(tag, style);
}

fn apply_ua_margins(tag: &str, style: &mut ComputedStyle) {
    let em = |v: f32| Value::Length(v, crate::value::LengthUnit::Em);
    let px = |v: f32| Value::Length(v, crate::value::LengthUnit::Px);
    let auto = || Value::Ident("auto".to_string());
    let (top, right, bottom, left) = match tag {
        // The gutter a viewport keeps around the page.
        "body" => (px(8.0), px(8.0), px(8.0), px(8.0)),
        // One line of space above and below.
        "p" | "dl" | "pre" | "figure" | "blockquote" | "fieldset" => {
            (em(1.0), em(0.0), em(1.0), em(0.0))
        }
        // A heading's margin is a fraction of its own, larger font size.
        "h1" => (em(0.67), em(0.0), em(0.67), em(0.0)),
        "h2" => (em(0.83), em(0.0), em(0.83), em(0.0)),
        "h3" => (em(1.0), em(0.0), em(1.0), em(0.0)),
        "h4" => (em(1.33), em(0.0), em(1.33), em(0.0)),
        "h5" => (em(1.67), em(0.0), em(1.67), em(0.0)),
        "h6" => (em(2.33), em(0.0), em(2.33), em(0.0)),
        // A list indents its markers with padding, and carries one line above
        // and below like a paragraph.
        "ul" | "ol" | "menu" => (em(1.0), em(0.0), em(1.0), em(0.0)),
        // A description's value sits under its term.
        "dd" => (em(0.0), em(0.0), em(0.0), px(40.0)),
        // A rule is centred and takes half a line on each side.
        "hr" => (em(0.5), auto(), em(0.5), auto()),
        _ => return,
    };
    for (side, value) in [
        ("top", top),
        ("right", right),
        ("bottom", bottom),
        ("left", left),
    ] {
        style.set(&format!("margin-{side}"), value);
    }
    if matches!(tag, "ul" | "ol" | "menu")
        && style.get("padding").is_none()
        && style.get("padding-left").is_none()
        && style.get("padding-inline").is_none()
        && style.get("padding-inline-start").is_none()
    {
        style.set("padding-left", px(40.0));
    }
}
