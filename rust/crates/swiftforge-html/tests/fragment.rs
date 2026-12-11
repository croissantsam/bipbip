//! Fragment parsing in a context element, as `innerHTML` does.

use swiftforge_html::parse_fragment_in_context;

fn body(doc: &swiftforge_dom::Document) -> swiftforge_dom::NodeId {
    doc.descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some("body"))
        .expect("every document has a body")
}

#[test]
fn a_fragment_parsed_in_a_table_context_keeps_its_rows() {
    // `table.innerHTML = "<tr>..."` parses in the table's own context. Without
    // one, the row is a child of the body and no table holds it.
    let doc = parse_fragment_in_context("<tr><td>a</td></tr>", "table");

    let table = doc.node(body(&doc)).children()[0];
    assert_eq!(doc.node(table).tag(), Some("table"), "the context is a table");

    let row = doc.node(table).children()[0];
    assert_eq!(doc.node(row).tag(), Some("tr"), "the row stays in the table");

    let cell = doc.node(row).children()[0];
    assert_eq!(doc.node(cell).tag(), Some("td"));
    assert_eq!(doc.text_content(cell), "a");
}

#[test]
fn the_body_context_still_returns_the_nodes_without_a_wrapper() {
    // `parse_fragment` keeps its shape: the body's children are the fragment,
    // and the context does not add an element of its own.
    let doc = parse_fragment_in_context("<p>x</p>", "body");

    let children = doc.node(body(&doc)).children().to_vec();
    let tags: Vec<&str> = children
        .iter()
        .filter_map(|id| doc.node(*id).tag())
        .collect();
    assert_eq!(tags, vec!["p"]);
}
