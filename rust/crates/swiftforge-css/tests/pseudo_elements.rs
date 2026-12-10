//! `::marker` and `::placeholder` at the parser and cascade level.
//!
//! The paint stages (layout, display) own the visible result. What is checked
//! here is which element a rule lands on, and that a rule for a pseudo-element
//! never overwrites the element's own property.

use std::collections::HashMap;

use swiftforge_css::{cascade, parse_stylesheet, ComputedStyle, Value};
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
