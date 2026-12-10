//! `::marker`, `::placeholder`, `::first-line`, `::first-letter` and
//! `::selection` at the parser and cascade level, plus the two selector states
//! the cascade is told about (`:scope`, `:target`), `@font-face`'s fallback, and
//! the two contrast media features.
//!
//! The paint stages (layout, display) own the visible result. What is checked
//! here is which element a rule lands on, and that a rule for a pseudo-element
//! never overwrites the element's own property.

use std::collections::HashMap;

use swiftforge_css::{
    cascade, cascade_with_media, parse_stylesheet, set_scope, set_target, ComputedStyle,
    MediaContext, Value,
};
use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;

const RED: Option<(u8, u8, u8)> = Some((255, 0, 0));
const BLACK: Option<(u8, u8, u8)> = Some((0, 0, 0));

fn element(doc: &Document, tag: &str, class: &str) -> NodeId {
    doc.descendants(doc.root())
        .into_iter()
        .find(|&id| {
            let node = doc.node(id);
            node.tag() == Some(tag)
                && node
                    .attributes()
                    .get("class")
                    .map(|c| c.split_ascii_whitespace().any(|c| c == class))
                    .unwrap_or(false)
        })
        .unwrap_or_else(|| panic!("no <{tag}> element with class {class}"))
}

fn rgb(styles: &HashMap<NodeId, ComputedStyle>, id: NodeId, name: &str) -> Option<(u8, u8, u8)> {
    styles
        .get(&id)
        .and_then(|s| s.get(name))
        .and_then(Value::to_rgb)
}

/// A property value as CSS text, for the properties this file reads as a string.
fn text(styles: &HashMap<NodeId, ComputedStyle>, id: NodeId, name: &str) -> Option<String> {
    styles.get(&id).and_then(|s| s.get(name)).map(|v| match v {
        Value::Ident(s) | Value::Raw(s) => s.clone(),
        other => format!("{other:?}"),
    })
}

#[test]
fn a_marker_rule_reaches_the_list_item_and_not_the_paragraph_next_to_it() {
    // `::marker` exists on a list item only. The paragraph's own `::marker`
    // rule must reach nothing, and neither rule may repaint the element's text.
    let doc = parse("<ul><li class='item'>one</li></ul><p class='bare'>two</p>");
    let sheet = parse_stylesheet("li::marker { color: red } p::marker { color: blue }");
    let styles = cascade(&doc, &sheet);
    let item = element(&doc, "li", "item");
    let bare = element(&doc, "p", "bare");

    assert_eq!(
        rgb(&styles, item, "__marker:color"),
        RED,
        "the list item's marker is styled"
    );
    assert_eq!(
        rgb(&styles, item, "color"),
        BLACK,
        "the item's own text colour is not the marker's"
    );
    assert!(
        styles[&bare].get("__marker:color").is_none(),
        "a paragraph has no marker box, so nothing is stored for it"
    );
    assert_eq!(rgb(&styles, bare, "color"), BLACK);
}

#[test]
fn a_placeholder_rule_reaches_the_control_and_leaves_its_own_text_colour_alone() {
    let doc = parse("<input class='f'><p class='bare'>x</p>");
    let sheet =
        parse_stylesheet("input::placeholder { color: red } p::placeholder { color: blue }");
    let styles = cascade(&doc, &sheet);
    let field = element(&doc, "input", "f");
    let bare = element(&doc, "p", "bare");

    assert_eq!(
        rgb(&styles, field, "__placeholder:color"),
        RED,
        "the control's placeholder is styled"
    );
    assert_eq!(
        rgb(&styles, field, "color"),
        BLACK,
        "the control's own text colour is not the placeholder's"
    );
    assert!(
        styles[&bare].get("__placeholder:color").is_none(),
        "a paragraph has no placeholder, so nothing is stored for it"
    );
    assert_eq!(rgb(&styles, bare, "color"), BLACK);
}

#[test]
fn a_first_line_rule_reaches_the_block_and_not_an_inline_span() {
    // `::first-line` exists on a block container. An inline box has no first
    // line of its own, so its rule must reach nothing, and neither rule may
    // repaint the element's whole text.
    let doc = parse("<div><p class='para'>one</p><span class='inline'>two</span></div>");
    let sheet = parse_stylesheet("p::first-line { color: red } span::first-line { color: blue }");
    let styles = cascade(&doc, &sheet);
    let para = element(&doc, "p", "para");
    let inline = element(&doc, "span", "inline");

    assert_eq!(
        rgb(&styles, para, "__first-line:color"),
        RED,
        "the paragraph's first line is styled"
    );
    assert_eq!(
        rgb(&styles, para, "color"),
        BLACK,
        "the paragraph's whole text is not the first line's colour"
    );
    assert!(
        styles[&inline].get("__first-line:color").is_none(),
        "an inline span has no first line, so nothing is stored for it"
    );
    assert_eq!(rgb(&styles, inline, "color"), BLACK);
}

#[test]
fn a_first_letter_rule_reaches_the_block_and_leaves_its_text_colour_alone() {
    let doc = parse("<p class='para'>word</p><div class='box'>other</div>");
    let sheet = parse_stylesheet("p::first-letter { color: red }");
    let styles = cascade(&doc, &sheet);
    let para = element(&doc, "p", "para");
    let boxed = element(&doc, "div", "box");

    assert_eq!(
        rgb(&styles, para, "__first-letter:color"),
        RED,
        "the paragraph's first letter is styled"
    );
    assert_eq!(
        rgb(&styles, para, "color"),
        BLACK,
        "the paragraph's text keeps its own colour"
    );
    assert!(
        styles[&boxed].get("__first-letter:color").is_none(),
        "the rule names a paragraph, so the div gets nothing"
    );
}

#[test]
fn a_selection_rule_reaches_a_text_holder_and_not_a_replaced_element() {
    // `::selection` paints an element's highlighted text. An image has no text
    // to highlight, so a rule that names it must not store a selection style.
    let doc = parse("<p class='para'>text</p><img class='pic'>");
    let sheet = parse_stylesheet("p::selection { color: red } img::selection { color: blue }");
    let styles = cascade(&doc, &sheet);
    let para = element(&doc, "p", "para");
    let picture = element(&doc, "img", "pic");

    assert_eq!(
        rgb(&styles, para, "__selection:color"),
        RED,
        "the paragraph's selection is styled"
    );
    assert!(
        styles[&picture].get("__selection:color").is_none(),
        "a replaced element has no selection, so nothing is stored for it"
    );
}

#[test]
fn a_target_rule_matches_only_the_element_the_url_names() {
    let doc = parse("<p class='first' id='one'>a</p><p class='second' id='two'>b</p>");
    let sheet = parse_stylesheet("p:target { color: red }");
    let first = element(&doc, "p", "first");
    let second = element(&doc, "p", "second");

    set_target(Some(first));
    let styles = cascade(&doc, &sheet);
    assert_eq!(
        rgb(&styles, first, "color"),
        RED,
        "the element the URL names is the target"
    );
    assert_eq!(rgb(&styles, second, "color"), BLACK, "the other is not");

    set_target(Some(second));
    let styles = cascade(&doc, &sheet);
    assert_eq!(rgb(&styles, first, "color"), BLACK, "the target moved");
    assert_eq!(rgb(&styles, second, "color"), RED);

    set_target(None);
    let styles = cascade(&doc, &sheet);
    assert_eq!(
        rgb(&styles, first, "color"),
        BLACK,
        "with no fragment there is no target"
    );
    assert_eq!(rgb(&styles, second, "color"), BLACK);
}

#[test]
fn a_scope_rule_matches_the_element_the_caller_named() {
    // `background-color` is not inherited, so a descendant cannot pass for the
    // scope root through its parent's value.
    let doc = parse("<div class='outer'><p class='in'>x</p></div><p class='out'>y</p>");
    let sheet = parse_stylesheet(":scope { background-color: red }");
    let outer = element(&doc, "div", "outer");
    let inside = element(&doc, "p", "in");
    let outside = element(&doc, "p", "out");

    set_scope(Some(outer));
    let styles = cascade(&doc, &sheet);
    assert_eq!(
        rgb(&styles, outer, "background-color"),
        RED,
        "the scope root is the element the caller named"
    );
    assert!(
        styles[&inside].get("background-color").is_none(),
        "a descendant is not the scope root"
    );
    assert!(styles[&outside].get("background-color").is_none());

    // With no scope named, `:scope` is the document's root element, as in the
    // spec's default.
    set_scope(None);
    let styles = cascade(&doc, &sheet);
    assert_eq!(
        styles[&outer].get("background-color"),
        None,
        "the scope root is forgotten once it is cleared"
    );
    let html = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("html"))
        .expect("the document has a root element");
    assert_eq!(
        rgb(&styles, html, "background-color"),
        RED,
        "with no scope named, :scope is the document's root element"
    );
}

#[test]
fn a_font_face_that_never_loads_falls_back_to_the_next_family() {
    // No web font is fetched yet, so a family an `@font-face` declares is never
    // the one used. Leaving it in the list would claim a font the page did not
    // get; the next family must take over.
    let doc = parse("<p class='para'>text</p>");
    let sheet = parse_stylesheet(
        "@font-face { font-family: \"Brand Sans\"; src: url(brand.woff2) }\
         p { font-family: \"Brand Sans\", sans-serif }",
    );
    let styles = cascade(&doc, &sheet);
    let para = element(&doc, "p", "para");

    let family = text(&styles, para, "font-family").unwrap_or_default();
    assert!(
        !family.contains("Brand Sans"),
        "a face that never loaded is still in the list: {family}"
    );
    assert!(
        family.contains("sans-serif"),
        "the next family must take over: {family}"
    );
}

#[test]
fn a_family_no_font_face_declares_is_left_alone() {
    let doc = parse("<p class='para'>text</p>");
    let sheet = parse_stylesheet(
        "@font-face { font-family: Brand; src: url(brand.woff2) }\
         p { font-family: Georgia, serif }",
    );
    let styles = cascade(&doc, &sheet);
    let para = element(&doc, "p", "para");

    let family = text(&styles, para, "font-family").unwrap_or_default();
    assert_eq!(
        family, "Georgia, serif",
        "a list with no declared face is unchanged"
    );
}

#[test]
fn a_prefers_contrast_query_follows_the_host_preference() {
    let doc = parse("<p class='para'>text</p>");
    let sheet = parse_stylesheet("@media (prefers-contrast: more) { p { color: red } }");
    let para = element(&doc, "p", "para");

    let plain = MediaContext::screen(800.0, 600.0);
    let styles = cascade_with_media(&doc, &sheet, &plain);
    assert_eq!(
        rgb(&styles, para, "color"),
        BLACK,
        "a host with no preference does not get the more-contrast rule"
    );

    let more = MediaContext {
        prefers_contrast: 2,
        ..MediaContext::screen(800.0, 600.0)
    };
    let styles = cascade_with_media(&doc, &sheet, &more);
    assert_eq!(
        rgb(&styles, para, "color"),
        RED,
        "a host that asks for more contrast gets the rule"
    );
}

#[test]
fn a_forced_colors_query_follows_the_host_flag() {
    let doc = parse("<p class='para'>text</p>");
    let sheet = parse_stylesheet("@media (forced-colors: active) { p { color: red } }");
    let para = element(&doc, "p", "para");

    let plain = MediaContext::screen(800.0, 600.0);
    let styles = cascade_with_media(&doc, &sheet, &plain);
    assert_eq!(rgb(&styles, para, "color"), BLACK, "no forced colours");

    let forced = MediaContext {
        forced_colors: true,
        ..MediaContext::screen(800.0, 600.0)
    };
    let styles = cascade_with_media(&doc, &sheet, &forced);
    assert_eq!(
        rgb(&styles, para, "color"),
        RED,
        "a host in forced-colours mode gets the rule"
    );
}
