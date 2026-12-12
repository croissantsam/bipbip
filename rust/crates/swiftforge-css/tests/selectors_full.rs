//! Full selector coverage: attribute operators and flags, structural
//! pseudo-classes with `An+B`, the logical pseudo-classes (`:is`, `:where`,
//! `:not`, `:has`), form states and the interaction states the page sets.
//!
//! Every test asserts the computed style of a specific element, so a passing
//! test proves both that the selector matched the right node and that the
//! declaration reached it.

use std::collections::HashMap;

use swiftforge_css::{cascade, parse_stylesheet, ComputedStyle};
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

const DEFAULT_BLACK: Option<(u8, u8, u8)> = Some((0, 0, 0));
const RED: Option<(u8, u8, u8)> = Some((255, 0, 0));
const BLUE: Option<(u8, u8, u8)> = Some((0, 0, 255));
const GREEN: Option<(u8, u8, u8)> = Some((0, 128, 0));

fn color(styles: &HashMap<NodeId, ComputedStyle>, id: NodeId) -> Option<(u8, u8, u8)> {
    styles
        .get(&id)
        .and_then(|s| s.get("color"))
        .and_then(|v| v.to_rgb())
}

// ---------------------------------------------------------------- attributes

#[test]
fn includes_matches_one_word_of_a_list() {
    let (doc, styles) = styled(
        "<p class='a' data-tags='alpha beta'>x</p><p class='b' data-tags='alphabet'>y</p>",
        "[data-tags~='beta'] { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("a"))), RED);
    assert_eq!(color(&styles, element(&doc, "p", Some("b"))), DEFAULT_BLACK);
}

#[test]
fn dash_match_takes_the_value_and_its_language_subtags() {
    let (doc, styles) = styled(
        "<p class='fr' lang='fr-CA'>a</p><p class='de' lang='de'>b</p>",
        "[lang|='fr'] { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("fr"))), RED);
    assert_eq!(color(&styles, element(&doc, "p", Some("de"))), DEFAULT_BLACK);
}

#[test]
fn prefix_suffix_and_substring_match_the_edges_of_the_value() {
    let (doc, styles) = styled(
        "<a class='one' href='https://example.com/x.html'>a</a>\
         <a class='two' href='mailto:me@example.com'>b</a>\
         <a class='three' href='http://other.org/y.css'>c</a>",
        "[href^='https://'] { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "a", Some("one"))), RED);
    assert_eq!(color(&styles, element(&doc, "a", Some("two"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "a", Some("three"))), DEFAULT_BLACK);

    let (doc, styles) = styled(
        "<a class='html' href='/x.html'>a</a><a class='css' href='/y.css'>b</a>",
        "[href$='.css'] { color: blue; }",
    );
    assert_eq!(color(&styles, element(&doc, "a", Some("html"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "a", Some("css"))), BLUE);

    let (doc, styles) = styled(
        "<a class='hit' href='/docs/page'>a</a><a class='miss' href='/other'>b</a>",
        "[href*='docs'] { color: green; }",
    );
    assert_eq!(color(&styles, element(&doc, "a", Some("hit"))), GREEN);
    assert_eq!(color(&styles, element(&doc, "a", Some("miss"))), DEFAULT_BLACK);
}

#[test]
fn an_empty_includes_or_substring_value_never_matches() {
    // `[a~='']` and `[a^='']` match nothing in CSS, not every element.
    let (doc, styles) = styled(
        "<p data-x='anything'>x</p>",
        "[data-x~=''] { color: red; } [data-x^=''] { color: blue; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", None)), DEFAULT_BLACK);
}

#[test]
fn the_i_flag_makes_the_comparison_case_insensitive() {
    let (doc, styles) = styled(
        "<p class='a' data-kind='NOTE'>x</p>",
        "[data-kind='note' i] { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("a"))), RED);

    // Without the flag the same comparison is case-sensitive.
    let (doc, styles) = styled(
        "<p class='a' data-kind='NOTE'>x</p>",
        "[data-kind='note'] { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("a"))), DEFAULT_BLACK);
}

#[test]
fn an_attribute_operator_still_counts_in_specificity() {
    let (doc, styles) = styled(
        "<p data-x='a b'>x</p>",
        "p { color: blue; } [data-x~='b'] { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", None)), RED);
}

// ----------------------------------------------------------------- structure

#[test]
fn an_b_odd_and_even_pick_alternating_siblings() {
    let (doc, styles) = styled(
        "<ul><li class='l1'>1</li><li class='l2'>2</li><li class='l3'>3</li></ul>",
        "li:nth-child(odd) { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "li", Some("l1"))), RED);
    assert_eq!(color(&styles, element(&doc, "li", Some("l2"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "li", Some("l3"))), RED);

    let (doc, styles) = styled(
        "<ul><li class='l1'>1</li><li class='l2'>2</li><li class='l3'>3</li></ul>",
        "li:nth-child(even) { color: blue; }",
    );
    assert_eq!(color(&styles, element(&doc, "li", Some("l1"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "li", Some("l2"))), BLUE);
}

#[test]
fn an_b_with_a_step_and_an_offset_matches_the_right_positions() {
    // 2n+1 -> 1, 3, 5; 3n -> 3, 6; -n+2 -> 1, 2.
    let html = "<ul><li class='l1'>1</li><li class='l2'>2</li><li class='l3'>3</li><li class='l4'>4</li></ul>";
    let (doc, styles) = styled(html, "li:nth-child(3n) { color: green; }");
    assert_eq!(color(&styles, element(&doc, "li", Some("l3"))), GREEN);
    assert_eq!(color(&styles, element(&doc, "li", Some("l2"))), DEFAULT_BLACK);

    let (doc, styles) = styled(html, "li:nth-child(-n+2) { color: red; }");
    assert_eq!(color(&styles, element(&doc, "li", Some("l1"))), RED);
    assert_eq!(color(&styles, element(&doc, "li", Some("l2"))), RED);
    assert_eq!(color(&styles, element(&doc, "li", Some("l3"))), DEFAULT_BLACK);
}

#[test]
fn nth_last_child_counts_from_the_end() {
    let (doc, styles) = styled(
        "<ul><li class='l1'>1</li><li class='l2'>2</li><li class='l3'>3</li></ul>",
        "li:nth-last-child(1) { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "li", Some("l1"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "li", Some("l3"))), RED);
}

#[test]
fn of_type_pseudo_classes_ignore_other_tags() {
    let html = "<div><p class='p1'>1</p><span class='s1'>s</span><p class='p2'>2</p></div>";
    let (doc, styles) = styled(html, "p:first-of-type { color: red; }");
    assert_eq!(color(&styles, element(&doc, "p", Some("p1"))), RED);
    assert_eq!(color(&styles, element(&doc, "p", Some("p2"))), DEFAULT_BLACK);

    let (doc, styles) = styled(html, "p:nth-of-type(2) { color: blue; }");
    assert_eq!(color(&styles, element(&doc, "p", Some("p1"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "p", Some("p2"))), BLUE);

    let (doc, styles) = styled(html, "span:only-of-type { color: green; }");
    assert_eq!(color(&styles, element(&doc, "span", Some("s1"))), GREEN);
    assert_eq!(color(&styles, element(&doc, "p", Some("p1"))), DEFAULT_BLACK);
}

#[test]
fn only_child_requires_a_single_element_sibling() {
    let (doc, styles) = styled(
        "<div><p class='only'>a</p></div><div><p class='a'>b</p><em>c</em></div>",
        "p:only-child { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("only"))), RED);
    assert_eq!(color(&styles, element(&doc, "p", Some("a"))), DEFAULT_BLACK);
}

#[test]
fn empty_means_no_children_and_no_text() {
    let (doc, styles) = styled(
        "<div><p class='blank'></p><p class='space'> </p><p class='full'>x</p></div>",
        "p:empty { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("blank"))), RED);
    // A whitespace text node is content: `:empty` does not match it.
    assert_eq!(color(&styles, element(&doc, "p", Some("space"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "p", Some("full"))), DEFAULT_BLACK);
}

// ------------------------------------------------------------------- logical

#[test]
fn is_matches_any_selector_of_its_list() {
    let (doc, styles) = styled(
        "<div><p class='x'>a</p><span class='y'>b</span><em class='z'>c</em></div>",
        ":is(p, span) { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
    assert_eq!(color(&styles, element(&doc, "span", Some("y"))), RED);
    assert_eq!(color(&styles, element(&doc, "em", Some("z"))), DEFAULT_BLACK);
}

#[test]
fn is_keeps_a_space_inside_its_argument() {
    // The selector parser must not split `:is(.a .b)` on its space.
    let (doc, styles) = styled(
        "<div class='a'><p class='b'>x</p></div>",
        ":is(.a .b) { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("b"))), RED);
}

#[test]
fn not_takes_a_full_selector_list() {
    // The selector is scoped to the wrapper's children: the wrapper itself must
    // not match, or its red would be inherited by the elements under test.
    let (doc, styles) = styled(
        "<div class='wrap'><p class='a'>a</p><span class='b'>b</span><em class='c'>c</em></div>",
        ".wrap > :not(p, span) { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("a"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "span", Some("b"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "em", Some("c"))), RED);
}

#[test]
fn not_with_an_attribute_argument_now_works() {
    // This used to be outside the supported forms; it is a real negation now.
    let (doc, styles) = styled(
        "<p class='hit' data-role='note'>a</p><p class='miss'>b</p>",
        "p:not([data-role]) { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("hit"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "p", Some("miss"))), RED);
}

#[test]
fn where_contributes_no_specificity_but_is_does() {
    // `.x` (0,1,0) beats `:where(p)` (0,0,0) even when the where-rule is later.
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        ".x { color: blue; } :where(p) { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), BLUE);

    // `:is(#y)` carries the id's specificity (1,0,0), so it beats `.x`.
    let (doc, styles) = styled(
        "<p class='x' id='y'>a</p>",
        ".x { color: blue; } :is(#y) { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
}

#[test]
fn has_checks_descendants_and_children() {
    let (doc, styles) = styled(
        "<div class='with'><p><em>deep</em></p></div><div class='without'><p>text</p></div>",
        "div:has(em) { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "div", Some("with"))), RED);
    assert_eq!(color(&styles, element(&doc, "div", Some("without"))), DEFAULT_BLACK);

    // `:has(> p)` only looks at direct children.
    let (doc, styles) = styled(
        "<div class='with'><p>x</p></div><div class='deep'><span><p>y</p></span></div>",
        "div:has(> p) { color: blue; }",
    );
    assert_eq!(color(&styles, element(&doc, "div", Some("with"))), BLUE);
    assert_eq!(color(&styles, element(&doc, "div", Some("deep"))), DEFAULT_BLACK);
}

#[test]
fn has_checks_the_next_sibling() {
    let (doc, styles) = styled(
        "<h2 class='h'>title</h2><p class='p'>x</p>",
        "h2:has(+ p) { color: green; }",
    );
    assert_eq!(color(&styles, element(&doc, "h2", Some("h"))), GREEN);
}

// ---------------------------------------------------------------- form state

#[test]
fn checked_matches_a_checked_input_and_a_selected_option() {
    let (doc, styles) = styled(
        "<input class='on' type='checkbox' checked><input class='off' type='checkbox'>\
         <select><option class='sel' selected>a</option><option class='no'>b</option></select>",
        ":checked { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "input", Some("on"))), RED);
    assert_eq!(color(&styles, element(&doc, "input", Some("off"))), DEFAULT_BLACK);
    assert_eq!(color(&styles, element(&doc, "option", Some("sel"))), RED);
    assert_eq!(color(&styles, element(&doc, "option", Some("no"))), DEFAULT_BLACK);
}

#[test]
fn disabled_and_enabled_split_on_the_attribute() {
    let (doc, styles) = styled(
        "<button class='off' disabled>a</button><button class='on'>b</button><p class='para'>c</p>",
        ":disabled { color: red; } :enabled { color: blue; }",
    );
    assert_eq!(color(&styles, element(&doc, "button", Some("off"))), RED);
    assert_eq!(color(&styles, element(&doc, "button", Some("on"))), BLUE);
    // A paragraph is neither a form control nor disabled.
    assert_eq!(color(&styles, element(&doc, "p", Some("para"))), DEFAULT_BLACK);
}

// ------------------------------------------------------------ interaction

#[test]
fn focus_matches_the_set_focus_chain() {
    let (doc, styles) = styled(
        "<div><input class='field'><input class='other'></div>",
        "input:focus { color: red; }",
    );
    let field = element(&doc, "input", Some("field"));
    swiftforge_css::set_focus_chain(Some(vec![field]));
    let focused = cascade(&doc, &parse_stylesheet("input:focus { color: red; }"));
    assert_eq!(color(&focused, field), RED);
    assert_eq!(color(&focused, element(&doc, "input", Some("other"))), DEFAULT_BLACK);
    swiftforge_css::set_focus_chain(None);
    // With no focus, the same rule matches nothing.
    assert_eq!(color(&styles, field), DEFAULT_BLACK);
}

#[test]
fn focus_within_matches_an_ancestor_of_the_focused_element() {
    let doc = parse("<div class='wrap'><input class='field'></div>");
    let sheet = parse_stylesheet(".wrap:focus-within { color: green; }");
    let field = element(&doc, "input", Some("field"));
    let wrap = element(&doc, "div", Some("wrap"));
    swiftforge_css::set_focus_chain(Some(vec![field, wrap]));
    let styles = cascade(&doc, &sheet);
    assert_eq!(color(&styles, wrap), GREEN);
    swiftforge_css::set_focus_chain(None);
}

#[test]
fn target_matches_the_element_the_fragment_points_at() {
    let doc = parse("<div><p class='a' id='one'>1</p><p class='b' id='two'>2</p></div>");
    let sheet = parse_stylesheet("p:target { color: blue; }");
    let one = element(&doc, "p", Some("a"));
    swiftforge_css::set_target(Some(one));
    let styles = cascade(&doc, &sheet);
    assert_eq!(color(&styles, one), BLUE);
    assert_eq!(color(&styles, element(&doc, "p", Some("b"))), DEFAULT_BLACK);
    swiftforge_css::set_target(None);
}

#[test]
fn a_visited_link_takes_the_visited_colour() {
    let doc = parse(
        "<a class='seen' href='/seen'>x</a><a class='other' href='/other'>y</a>\
         <a class='absolute' href='https://example.com/seen'>z</a>",
    );
    let sheet = parse_stylesheet("a:visited { color: red; }");
    // The session visited `/seen` at this document's origin: a relative href
    // resolves against the page URL, and an absolute href matches as it is.
    swiftforge_css::set_visited_links(
        "https://example.com/page".to_string(),
        std::rc::Rc::new(vec!["https://example.com/seen".to_string()]),
    );
    let styles = cascade(&doc, &sheet);
    assert_eq!(color(&styles, element(&doc, "a", Some("seen"))), RED);
    assert_eq!(color(&styles, element(&doc, "a", Some("absolute"))), RED);
    assert_eq!(
        color(&styles, element(&doc, "a", Some("other"))),
        DEFAULT_BLACK,
        "a link the session never visited keeps its own colour"
    );
    swiftforge_css::clear_visited_links();
    assert_eq!(
        color(&cascade(&doc, &sheet), element(&doc, "a", Some("seen"))),
        DEFAULT_BLACK,
        "with no history nothing is visited"
    );
}

#[test]
fn hover_and_active_read_their_own_chains() {
    let doc = parse("<a class='a' href='/'>x</a>");
    let sheet = parse_stylesheet("a:hover { color: red; } a:active { color: blue; }");
    let a = element(&doc, "a", Some("a"));
    swiftforge_css::set_hover_chain(Some(vec![a]));
    assert_eq!(color(&cascade(&doc, &sheet), a), RED);
    swiftforge_css::set_hover_chain(None);
    swiftforge_css::set_active_chain(Some(vec![a]));
    assert_eq!(color(&cascade(&doc, &sheet), a), BLUE);
    swiftforge_css::set_active_chain(None);
    assert_eq!(color(&cascade(&doc, &sheet), a), DEFAULT_BLACK);
}
