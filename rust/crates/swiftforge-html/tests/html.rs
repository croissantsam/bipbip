//! HTML tokenizer and parser tests.

use swiftforge_dom::NodeKind;
use swiftforge_html::{parse, tokenize, TokenKind};

fn tags(doc: &swiftforge_dom::Document) -> Vec<String> {
    doc.descendants(doc.root())
        .into_iter()
        .filter_map(|id| doc.node(id).tag().map(|t| t.to_string()))
        .collect()
}

#[test]
fn tokenizes_basic_tags() {
    let toks = tokenize("<div class='x'>hi</div>");
    assert!(matches!(toks[0].kind, TokenKind::StartTag { .. }));
    assert!(matches!(toks[1].kind, TokenKind::Text(ref t) if t == "hi"));
    assert!(matches!(toks[2].kind, TokenKind::EndTag { .. }));
}

#[test]
fn decodes_entities_in_text() {
    let toks = tokenize("<p>a &amp; b &lt; c</p>");
    let text = toks
        .iter()
        .find_map(|t| match &t.kind {
            TokenKind::Text(s) => Some(s.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(text, "a & b < c");
}

#[test]
fn parses_implied_skeleton() {
    let doc = parse("<p>hello</p>");
    let t = tags(&doc);
    assert_eq!(t, vec!["html", "head", "body", "p"]);
    assert_eq!(doc.text_content(doc.root()), "hello");
}

#[test]
fn nested_elements_and_attributes() {
    let doc = parse("<div id='main'><span>hi</span></div>");
    let body = doc.get_element_by_id(doc.root(), "main").unwrap();
    assert_eq!(doc.node(body).tag(), Some("div"));
    let span = doc.node(body).children()[0];
    assert_eq!(doc.node(span).tag(), Some("span"));
}

#[test]
fn void_elements_have_no_children() {
    let doc = parse("<div><br><img src='x.png'></div>");
    let div = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("div"))
        .unwrap();
    for child in doc.node(div).children() {
        assert_eq!(doc.node(*child).children().len(), 0);
    }
}

#[test]
fn comments_are_preserved() {
    let doc = parse("<!-- hi --><p>x</p>");
    let has_comment = doc
        .descendants(doc.root())
        .into_iter()
        .any(|id| doc.node(id).kind() == NodeKind::Comment);
    assert!(has_comment);
}

#[test]
fn rawtext_script_is_text() {
    let doc = parse("<script>if (a < b) {}</script>");
    let script = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("script"))
        .unwrap();
    let text = doc.text_content(script);
    assert_eq!(text, "if (a < b) {}");
}

#[test]
fn end_tag_mismatch_recovers() {
    // Unmatched </span> should be ignored, not crash.
    let doc = parse("<div><p>x</span></div>");
    assert!(tags(&doc).contains(&"p".to_string()));
}