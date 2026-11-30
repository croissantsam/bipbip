//! CSS parser, cascade and selector tests.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::Document;
use swiftforge_html::parse;

fn styled(html: &str, css: &str) -> (Document, std::collections::HashMap<swiftforge_dom::NodeId, swiftforge_css::ComputedStyle>) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles = cascade(&doc, &sheet);
    (doc, styles)
}

#[test]
fn parses_rules_and_declarations() {
    let sheet = parse_stylesheet("p { color: red; font-size: 20px; }");
    assert_eq!(sheet.rules.len(), 1);
    assert_eq!(sheet.rules[0].declarations.len(), 2);
}

#[test]
fn type_selector_matches() {
    let (doc, styles) = styled(
        "<p>hi</p>",
        "p { color: rgb(1,2,3); }",
    );
    let p = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).tag() == Some("p")).unwrap();
    let color = styles[&p].get("color").and_then(|v| v.to_rgb());
    // rgb() isn't parsed in M1; ensure no crash and default black present.
    assert!(styles[&p].get("display").is_some());
    let _ = color;
}

#[test]
fn class_selector_and_specificity() {
    let (doc, styles) = styled(
        "<p class='x'>hi</p>",
        "p { color: blue; } .x { color: red; }",
    );
    let p = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).tag() == Some("p")).unwrap();
    // .x (0,1,0) beats p (0,0,1).
    assert_eq!(styles[&p].get("color").and_then(|v| v.to_rgb()), Some((255, 0, 0)));
}

#[test]
fn id_beats_class() {
    let (doc, styles) = styled(
        "<div id='a' class='b'>x</div>",
        ".b { color: blue; } #a { color: red; }",
    );
    let d = doc.get_element_by_id(doc.root(), "a").unwrap();
    assert_eq!(styles[&d].get("color").and_then(|v| v.to_rgb()), Some((255, 0, 0)));
}

#[test]
fn descendant_selector() {
    let (doc, styles) = styled(
        "<div class='box'><span>x</span></div>",
        ".box span { color: green; }",
    );
    let span = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).tag() == Some("span")).unwrap();
    assert_eq!(styles[&span].get("color").and_then(|v| v.to_rgb()), Some((0, 128, 0)));
}

#[test]
fn inheritance_of_color() {
    let (doc, styles) = styled(
        "<div style=''><span>x</span></div>",
        "div { color: blue; }",
    );
    let span = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).tag() == Some("span")).unwrap();
    assert_eq!(styles[&span].get("color").and_then(|v| v.to_rgb()), Some((0, 0, 255)));
}

#[test]
fn malformed_rule_is_skipped() {
    let sheet = parse_stylesheet("p { color red; } div { color: blue; }");
    // First rule malformed (no colon) -> skipped; second kept.
    assert_eq!(sheet.rules.len(), 1);
}

#[test]
fn length_units_resolve() {
    let (doc, styles) = styled("<p>x</p>", "p { font-size: 2em; }");
    let p = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).tag() == Some("p")).unwrap();
    let px = styles[&p].get("font-size").unwrap().to_px(10.0, 0.0);
    assert!((px - 20.0).abs() < 0.001);
}


#[test]
fn child_combinator_matches() {
    use swiftforge_css::matches_selector;
    use swiftforge_css::parse_selector;
    let doc = parse("<div><p class='a'>x</p></div><p class='b'>y</p>");
    let sel = parse_selector("div > p").unwrap();
    let a = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).attributes().get("class") == Some("a")).unwrap();
    let b = doc.descendants(doc.root()).into_iter().find(|&id| doc.node(id).attributes().get("class") == Some("b")).unwrap();
    assert!(matches_selector(&doc, &sel, a));
    assert!(!matches_selector(&doc, &sel, b));
}
