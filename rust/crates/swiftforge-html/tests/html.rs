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
fn a_self_closing_tag_closes_only_foreign_content() {
    // Regression: `read_attributes` ate the trailing `/`, so the flag was never
    // set and `<stop/>` stayed open around its next sibling.
    let toks = tokenize("<rect/>");
    assert!(
        matches!(
            toks[0].kind,
            TokenKind::StartTag {
                self_closing: true,
                ..
            }
        ),
        "a trailing slash closes the tag: {:?}",
        toks[0].kind
    );

    let doc = parse("<svg><rect width='1'/><rect width='2'/></svg>");
    let svg = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("svg"))
        .unwrap();
    let kids: Vec<&str> = doc
        .node(svg)
        .children()
        .iter()
        .filter_map(|id| doc.node(*id).tag())
        .collect();
    assert_eq!(kids, vec!["rect", "rect"], "the rects are siblings");

    // HTML keeps the browser behaviour: the `/` on a non-void element is
    // ignored, so the div stays open around the paragraph.
    let doc = parse("<div/><p>x</p>");
    let div = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("div"))
        .unwrap();
    let inside = doc
        .node(div)
        .children()
        .iter()
        .filter_map(|id| doc.node(*id).tag())
        .collect::<Vec<_>>();
    assert_eq!(inside, vec!["p"], "`<div/>` is still an open div");
}

#[test]
fn end_tag_mismatch_recovers() {
    // Unmatched </span> should be ignored, not crash.
    let doc = parse("<div><p>x</span></div>");
    assert!(tags(&doc).contains(&"p".to_string()));
}
#[test]
fn source_head_content_lands_in_head_not_body() {
    // Regression: the implied `<head>` was popped before the source's own
    // `<head>` token arrived, so a *second* head was created inside `<body>`
    // and meta/title/link all ended up in the body.
    let doc = parse(
        "<!DOCTYPE html><html lang=\"fr\"><head><meta charset=\"utf-8\">\
         <title>CroissantLabs</title><link rel=\"stylesheet\" href=\"/a.css\">\
         </head><body><p>hi</p></body></html>",
    );
    let html = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("html"))
        .unwrap();
    let head = doc
        .descendants(html)
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("head"))
        .unwrap();
    let body = doc
        .descendants(html)
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("body"))
        .unwrap();

    // Exactly one head, and it must be a child of <html>, not of <body>.
    let heads = doc
        .descendants(doc.root())
        .into_iter()
        .filter(|&id| doc.node(id).tag() == Some("head"))
        .count();
    assert_eq!(heads, 1);

    let head_kids: Vec<String> = doc
        .descendants(head)
        .into_iter()
        .filter_map(|id| doc.node(id).tag().map(|t| t.to_string()))
        .collect();
    assert!(head_kids.contains(&"meta".to_string()), "meta in head: {head_kids:?}");
    assert!(head_kids.contains(&"title".to_string()), "title in head: {head_kids:?}");
    assert!(head_kids.contains(&"link".to_string()), "link in head: {head_kids:?}");

    let body_kids: Vec<String> = doc
        .descendants(body)
        .into_iter()
        .filter_map(|id| doc.node(id).tag().map(|t| t.to_string()))
        .collect();
    assert!(!body_kids.contains(&"head".to_string()), "no nested head: {body_kids:?}");
    assert!(body_kids.contains(&"p".to_string()), "p in body: {body_kids:?}");
    assert_eq!(doc.text_content(body).trim(), "hi");
}

#[test]
fn html_attributes_merge_onto_implied_element() {
    let doc = parse("<html lang=\"fr\"><head><title>t</title></head><body></body></html>");
    let html = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("html"))
        .unwrap();
    assert_eq!(doc.node(html).attributes().get("lang"), Some("fr"));
}

#[test]
fn a_cell_opened_inside_a_paragraph_is_moved_before_the_table() {
    // Two rules browsers share. A table start tag closes an open <p>, so the
    // table is a sibling after the paragraph. And content that appears directly
    // inside a <table> before its first row is "fostered" in front of the table
    // instead of being nested in it, because a table cannot hold a div there.
    let doc = parse(
        "<p>intro<table><div class='stray'>x</div><tr><td>cell</td></tr></table>after",
    );

    let p = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("p"))
        .unwrap();
    let table = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("table"))
        .unwrap();
    let stray = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| {
            doc.node(id).tag() == Some("div")
                && doc.node(id).attributes().get("class") == Some("stray")
        })
        .unwrap();

    assert!(
        !doc.node(p).children().contains(&table),
        "the table is not inside the paragraph"
    );
    assert!(
        !doc.node(table).children().contains(&stray),
        "the stray div is not inside the table"
    );

    // The stray box sits between the paragraph and the table, in that order.
    let body = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("body"))
        .unwrap();
    let order: Vec<&str> = doc
        .node(body)
        .children()
        .iter()
        .filter_map(|id| doc.node(*id).tag())
        .collect();
    let p_at = order.iter().position(|t| *t == "p").unwrap();
    let stray_at = order.iter().position(|t| *t == "div").unwrap();
    let table_at = order.iter().position(|t| *t == "table").unwrap();
    assert!(p_at < stray_at && stray_at < table_at, "order: {order:?}");

    // The cell itself stays in the table.
    let cell = doc
        .descendants(table)
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("td"))
        .unwrap();
    assert_eq!(doc.text_content(cell), "cell");
}

#[test]
fn a_misnested_bold_tag_closes_with_its_ancestor() {
    // Adoption agency: `</b>` closes the bold, and the still-open <i> is
    // reopened after it, so "y" is italic but not bold. Without it the parser
    // pops both and "y" loses its style.
    let doc = parse("<b><i>x</b>y</i>");
    let bold = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("b"))
        .unwrap();
    assert_eq!(doc.text_content(bold), "x", "the bold holds only x");

    let italic_inside = doc
        .descendants(bold)
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("i"))
        .unwrap();
    assert_eq!(doc.text_content(italic_inside), "x");

    let reopened = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("i") && id != italic_inside)
        .expect("the italic is reopened after the bold");
    assert_eq!(doc.text_content(reopened), "y");
    assert!(
        !doc.node(bold).children().contains(&reopened),
        "the reopened italic is a sibling of the bold, not inside it"
    );
}

#[test]
fn a_foreign_element_keeps_its_namespace_and_an_unknown_prefix_is_dropped() {
    // SVG attributes carry prefixes: `xlink:href` is meaningful and must keep
    // its name. A prefix nothing declares (`inkscape:label` without the
    // namespace) cannot be resolved, so the attribute is dropped instead of
    // being written with a prefix that means nothing downstream.
    let doc = parse("<svg><use xlink:href='#a' inkscape:label='b' id='u'/></svg>");
    let use_el = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("use"))
        .unwrap();
    let attrs = doc.node(use_el).attributes();
    assert_eq!(attrs.get("xlink:href"), Some("#a"), "a known prefix is kept");
    assert_eq!(attrs.get("inkscape:label"), None, "an undeclared prefix is dropped");
    assert_eq!(attrs.get("id"), Some("u"), "an unprefixed attribute is kept");

    // The foreign content still closes on `/`, which is the visible half of
    // "keeps its namespace" the tree builder can act on.
    let doc = parse("<svg><rect width='1'/><rect width='2'/></svg>");
    let svg = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("svg"))
        .unwrap();
    let kids: Vec<&str> = doc
        .node(svg)
        .children()
        .iter()
        .filter_map(|id| doc.node(*id).tag())
        .collect();
    assert_eq!(kids, vec!["rect", "rect"]);
}
