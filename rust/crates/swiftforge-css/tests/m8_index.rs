//! M8: correctness of the rule-index optimization. The indexed cascade must
//! produce identical computed styles to a full scan. We assert specific
//! outcomes that exercise tag bucketing, wildcard rules, and media filtering.

use swiftforge_css::{cascade_with_viewport, parse_stylesheet};
use swiftforge_html::parse;

fn color_of(styles: &std::collections::HashMap<swiftforge_dom::NodeId, swiftforge_css::ComputedStyle>, doc: &swiftforge_dom::Document, tag: &str) -> Option<(u8,u8,u8)> {
    let id = doc.descendants(doc.root()).into_iter().find(|&i| doc.node(i).tag()==Some(tag))?;
    styles[&id].get("color").and_then(|v| v.to_rgb())
}

#[test]
fn index_preserves_tag_rules() {
    let doc = parse("<div><p>a</p><span>b</span></div>");
    let sheet = parse_stylesheet("p { color: red; } span { color: blue; } div { color: green; }");
    let styles = cascade_with_viewport(&doc, &sheet, 1000.0);
    assert_eq!(color_of(&styles, &doc, "p"), Some((255,0,0)));
    assert_eq!(color_of(&styles, &doc, "span"), Some((0,0,255)));
}

#[test]
fn index_preserves_wildcard_and_class() {
    let doc = parse("<div><p class='x'>a</p></div>");
    let sheet = parse_stylesheet(".x { color: red; } * { color: blue; }");
    let styles = cascade_with_viewport(&doc, &sheet, 1000.0);
    // .x (0,1,0) beats * (0,0,0).
    assert_eq!(color_of(&styles, &doc, "p"), Some((255,0,0)));
}

#[test]
fn index_preserves_media_filtering() {
    let doc = parse("<p>a</p>");
    let sheet = parse_stylesheet("p{color:blue} @media (min-width: 600px){ p{color:red} }");
    let wide = cascade_with_viewport(&doc, &sheet, 1000.0);
    assert_eq!(color_of(&wide, &doc, "p"), Some((255,0,0)));
    let narrow = cascade_with_viewport(&doc, &sheet, 400.0);
    assert_eq!(color_of(&narrow, &doc, "p"), Some((0,0,255)));
}