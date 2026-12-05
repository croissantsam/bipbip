//! Selector coverage: attribute selectors, sibling combinators, structural
//! pseudo-classes and `@media (max-width)`.
//!
//! Every test asserts the resulting computed style, so it proves both that the
//! selector matches the right element and that the declaration is applied to
//! it (and not to its siblings).

use std::collections::HashMap;

use swiftforge_css::{
    cascade, cascade_with_viewport, parse_stylesheet, ComputedStyle,
};
use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;

fn styled(html: &str, css: &str) -> (Document, HashMap<NodeId, ComputedStyle>) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles = cascade(&doc, &sheet);
    (doc, styles)
}

/// The first element with `tag`, optionally restricted to `class`.
fn element(doc: &Document, tag: &str, class: Option<&str>) -> NodeId {
    doc.descendants(doc.root())
        .into_iter()
        .find(|&id| {
            let node = doc.node(id);
            node.tag() == Some(tag)
                && match class {
                    Some(want) => node
                        .attributes()
                        .get("class")
                        .map(|c| c.split_ascii_whitespace().any(|c| c == want))
                        .unwrap_or(false),
                    None => true,
                }
        })
        .unwrap_or_else(|| panic!("no <{tag}> element with class {class:?}"))
}

/// `color` when no rule matched: the cascade's default is opaque black, so a
/// non-matching selector shows up as black rather than as `None`.
const DEFAULT_BLACK: Option<(u8, u8, u8)> = Some((0, 0, 0));

fn color(styles: &HashMap<NodeId, ComputedStyle>, id: NodeId) -> Option<(u8, u8, u8)> {
    styles
        .get(&id)
        .and_then(|s| s.get("color"))
        .and_then(|v| v.to_rgb())
}

#[test]
fn attribute_presence_matches_any_value() {
    let (doc, styles) = styled(
        "<p data-role='note'>x</p>",
        "[data-role] { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", None)), Some((255, 0, 0)));
}

#[test]
fn attribute_presence_matches_an_empty_value() {
    let (doc, styles) = styled("<p data-flag>x</p>", "[data-flag] { color: blue; }");
    assert_eq!(color(&styles, element(&doc, "p", None)), Some((0, 0, 255)));
}

#[test]
fn attribute_presence_does_not_match_a_missing_attribute() {
    let (doc, styles) = styled("<p>x</p>", "[data-role] { color: red; }");
    assert_eq!(color(&styles, element(&doc, "p", None)), DEFAULT_BLACK);
}

#[test]
fn attribute_exact_value_matches_quoted() {
    let (doc, styles) = styled(
        "<p data-role='note'>x</p>",
        "[data-role='note'] { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", None)), Some((255, 0, 0)));
}

#[test]
fn attribute_exact_value_matches_unquoted() {
    let (doc, styles) = styled(
        "<p data-role='note'>x</p>",
        "[data-role=note] { color: blue; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", None)), Some((0, 0, 255)));
}

#[test]
fn attribute_value_mismatch_does_not_match() {
    let (doc, styles) = styled(
        "<p data-role='note'>x</p>",
        "[data-role='other'] { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", None)), DEFAULT_BLACK);
}

#[test]
fn adjacent_sibling_matches_only_the_next_element() {
    let (doc, styles) = styled(
        "<h2>title</h2><p class='a'>a</p><p class='b'>b</p>",
        "h2 + p { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("a"))), Some((255, 0, 0)));
    assert_eq!(color(&styles, element(&doc, "p", Some("b"))), DEFAULT_BLACK);
}

#[test]
fn general_sibling_matches_every_later_element() {
    let (doc, styles) = styled(
        "<h2>title</h2><p class='a'>a</p><p class='b'>b</p>",
        "h2 ~ p { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("a"))), Some((255, 0, 0)));
    assert_eq!(color(&styles, element(&doc, "p", Some("b"))), Some((255, 0, 0)));
}

#[test]
fn general_sibling_does_not_match_an_earlier_element() {
    let (doc, styles) = styled(
        "<p class='a'>a</p><h2>title</h2>",
        "h2 ~ p { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("a"))), DEFAULT_BLACK);
}

#[test]
fn last_child_matches_only_the_last_element() {
    let (doc, styles) = styled(
        "<div><span class='a'>1</span><span class='b'>2</span></div>",
        ".a:last-child { color: red; } .b:last-child { color: green; }",
    );
    assert_eq!(color(&styles, element(&doc, "span", Some("a"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "span", Some("b"))), Some((0, 128, 0)));
}

#[test]
fn not_simple_selector_negates_a_class() {
    let (doc, styles) = styled(
        "<div><p class='item active'>a</p><p class='item plain'>b</p></div>",
        ".item:not(.active) { color: blue; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("active"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "p", Some("plain"))), Some((0, 0, 255)));
}

#[test]
fn not_simple_selector_negates_a_type() {
    let (doc, styles) = styled(
        "<div><p class='item'>a</p><span class='item'>b</span></div>",
        ".item:not(span) { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("item"))), Some((255, 0, 0)));
    assert_eq!(color(&styles, element(&doc, "span", Some("item"))), DEFAULT_BLACK);
}

#[test]
fn not_with_an_attribute_argument_is_a_real_negation() {
    // `:not([data-role])` used to be outside the supported forms and made the
    // rule not apply at all. It is a real negation now: an element that carries
    // the attribute does not match, one that does not is matched. The first
    // rule is the control: it proves the sheet parsed and applied.
    let doc = parse("<p data-role='note' class='x'>x</p>");
    let sheet = parse_stylesheet(".x { color: green; } .x:not([data-role]) { color: red; }");
    let styles = cascade(&doc, &sheet);
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), Some((0, 128, 0)));

    let doc = parse("<p class='x'>y</p>");
    let styles = cascade(&doc, &sheet);
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), Some((255, 0, 0)));
}

#[test]
fn attribute_selector_counts_in_specificity() {
    // `[data-x]` is (0,1,0) and must beat the type selector `p` (0,0,1).
    let (doc, styles) = styled(
        "<p data-x='1'>x</p>",
        "p { color: blue; } [data-x] { color: red; } ",
    );
    assert_eq!(color(&styles, element(&doc, "p", None)), Some((255, 0, 0)));
}

#[test]
fn class_and_attribute_are_equal_so_source_order_decides() {
    let (doc, styles) = styled(
        "<p class='x' data-x='1'>x</p>",
        "[data-x] { color: red; } .x { color: blue; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), Some((0, 0, 255)));

    let (doc, styles) = styled(
        "<p class='x' data-x='1'>x</p>",
        ".x { color: blue; } [data-x] { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), Some((255, 0, 0)));
}

#[test]
fn not_carries_the_specificity_of_its_argument() {
    // `p:not(.y)` is (0,1,1) and beats `.x` (0,1,0) even when it comes first.
    let (doc, styles) = styled(
        "<p class='x'>x</p>",
        "p:not(.y) { color: red; } .x { color: blue; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), Some((255, 0, 0)));
}

#[test]
fn attribute_empty_value_matches_only_an_empty_attribute() {
    // `[data-x=""]` is not a presence selector: a non-empty value must not match.
    let (doc, styles) = styled(
        "<p class='nonempty' data-x='1'>a</p><p class='empty' data-x=''>b</p>",
        "[data-x=''] { color: red; }",
    );
    assert_eq!(
        color(&styles, element(&doc, "p", Some("nonempty"))),
        DEFAULT_BLACK
    );
    assert_eq!(
        color(&styles, element(&doc, "p", Some("empty"))),
        Some((255, 0, 0))
    );
}

#[test]
fn media_max_width_applies_only_below_the_threshold() {
    let doc = parse("<p class='x'>x</p>");
    let sheet = parse_stylesheet("@media (max-width: 600px) { .x { color: red; } }");
    let p = element(&doc, "p", Some("x"));

    let narrow = cascade_with_viewport(&doc, &sheet, 400.0);
    assert_eq!(color(&narrow, p), Some((255, 0, 0)));

    let wide = cascade_with_viewport(&doc, &sheet, 800.0);
    assert_eq!(color(&wide, p), DEFAULT_BLACK);

    // The threshold itself still matches (min/max are inclusive).
    let at_threshold = cascade_with_viewport(&doc, &sheet, 600.0);
    assert_eq!(color(&at_threshold, p), Some((255, 0, 0)));
}
