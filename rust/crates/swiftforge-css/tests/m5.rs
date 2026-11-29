//! M5 modern CSS tests: variables, flexbox, media queries, pseudo-classes.

use std::collections::HashMap;

use swiftforge_css::{cascade, cascade_with_viewport, parse_stylesheet};
use swiftforge_dom::NodeId;
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind};

fn styled(html: &str, css: &str) -> (swiftforge_dom::Document, HashMap<NodeId, swiftforge_css::ComputedStyle>) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles = cascade(&doc, &sheet);
    (doc, styles)
}

fn find<'a>(b: &'a swiftforge_layout::LayoutBox, tag: &str, doc: &swiftforge_dom::Document) -> Option<&'a swiftforge_layout::LayoutBox> {
    if doc.node(b.node).tag() == Some(tag) {
        return Some(b);
    }
    for c in &b.children {
        if let Some(f) = find(c, tag, doc) {
            return Some(f);
        }
    }
    None
}

#[test]
fn css_variable_basic() {
    let (doc, styles) = styled(
        "<p>x</p>",
        ":root { --c: #ff0000; } p { color: var(--c); }",
    );
    let p = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).tag() == Some("p")).unwrap();
    assert_eq!(styles[&p].get("color").and_then(|v| v.to_rgb()), Some((255, 0, 0)));
}

#[test]
fn css_variable_fallback() {
    let (doc, styles) = styled("<p>x</p>", "p { color: var(--missing, blue); }");
    let p = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).tag() == Some("p")).unwrap();
    assert_eq!(styles[&p].get("color").and_then(|v| v.to_rgb()), Some((0, 0, 255)));
}

#[test]
fn css_variable_inherits() {
    let (doc, styles) = styled(
        "<div><span>x</span></div>",
        "div { --c: green; } span { color: var(--c); }",
    );
    let span = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).tag() == Some("span")).unwrap();
    assert_eq!(styles[&span].get("color").and_then(|v| v.to_rgb()), Some((0, 128, 0)));
}

#[test]
fn flex_row_places_children_side_by_side() {
    let doc = parse("<div><span>a</span><span>b</span></div>");
    let sheet = parse_stylesheet("div { display: flex; } span { width: 50px; height: 10px; }");
    let styles = swiftforge_css::cascade_with_viewport(&doc, &sheet, 800.0);
    let root = layout_document(&doc, &styles, 800.0);
    let div = find(&root, "div", &doc).unwrap();
    assert_eq!(div.kind, BoxKind::Flex);
    assert_eq!(div.children.len(), 2);
    // Side by side: second child's x > first child's x, same y.
    let a = &div.children[0];
    let b = &div.children[1];
    assert!(b.rect.x > a.rect.x, "flex row: second to the right");
    assert!((a.rect.y - b.rect.y).abs() < 0.5, "flex row: same y");
}

#[test]
fn flex_column_stacks_vertically() {
    let doc = parse("<div><span>a</span><span>b</span></div>");
    let sheet = parse_stylesheet("div { display: flex; flex-direction: column; } span { height: 20px; }");
    let styles = swiftforge_css::cascade_with_viewport(&doc, &sheet, 800.0);
    let root = layout_document(&doc, &styles, 800.0);
    let div = find(&root, "div", &doc).unwrap();
    let a = &div.children[0];
    let b = &div.children[1];
    assert!(b.rect.y > a.rect.y, "flex column: second below");
}

#[test]
fn media_query_min_width_applies() {
    let doc = parse("<p>x</p>");
    let sheet = parse_stylesheet("@media (min-width: 600px) { p { color: red; } }");
    // Wide viewport: applies.
    let wide = cascade_with_viewport(&doc, &sheet, 1000.0);
    let p = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).tag() == Some("p")).unwrap();
    assert_eq!(wide[&p].get("color").and_then(|v| v.to_rgb()), Some((255, 0, 0)));
    // Narrow viewport: does not apply.
    let narrow = cascade_with_viewport(&doc, &sheet, 400.0);
    assert!(narrow[&p].get("color").map(|v| v.to_rgb() != Some((255,0,0))).unwrap_or(true));
}

#[test]
fn pseudo_first_child() {
    let (doc, styles) = styled(
        "<ul><li>a</li><li>b</li></ul>",
        "li:first-child { color: red; }",
    );
    let lis: Vec<_> = doc.descendants(doc.root()).into_iter().filter(|&id| doc.node(id).tag() == Some("li")).collect();
    assert_eq!(styles[&lis[0]].get("color").and_then(|v| v.to_rgb()), Some((255, 0, 0)));
    // Second li is not first-child; color falls back to default black.
    assert_ne!(styles[&lis[1]].get("color").and_then(|v| v.to_rgb()), Some((255, 0, 0)));
}

#[test]
fn unsupported_pseudo_does_not_match() {
    let (doc, styles) = styled("<p>x</p>", "p:hover { color: red; }");
    let p = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).tag() == Some("p")).unwrap();
    assert_ne!(styles[&p].get("color").and_then(|v| v.to_rgb()), Some((255, 0, 0)));
}