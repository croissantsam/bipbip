//! DOM arena and mutation tests.

use swiftforge_dom::{Document, NodeKind};

#[test]
fn root_is_document() {
    let doc = Document::new();
    assert_eq!(doc.node(doc.root()).kind(), NodeKind::Document);
    assert_eq!(doc.node_count(), 1);
}

#[test]
fn build_simple_tree() {
    let mut doc = Document::new();
    let html = doc.create_element("html");
    let body = doc.create_element("body");
    let p = doc.create_element("p");
    let text = doc.create_text("hello");
    doc.append(doc.root(), html);
    doc.append(html, body);
    doc.append(body, p);
    doc.append(p, text);

    assert_eq!(doc.node(html).parent(), Some(doc.root()));
    assert_eq!(doc.node(text).parent(), Some(p));
    assert_eq!(doc.text_content(doc.root()), "hello");
}

#[test]
fn attributes_set_get_classes() {
    let mut doc = Document::new();
    let div = doc.create_element("div");
    {
        let attrs = doc.node_mut(div).attributes_mut();
        attrs.set("id".into(), "main".into());
        attrs.set("class".into(), "a b  c".into());
    }
    let n = doc.node(div);
    assert_eq!(n.attributes().get("id"), Some("main"));
    assert_eq!(n.attributes().classes(), vec!["a", "b", "c"]);
}

#[test]
fn get_element_by_id_and_remove() {
    let mut doc = Document::new();
    let root = doc.root();
    let div = doc.create_element("div");
    doc.node_mut(div).attributes_mut().set("id".into(), "target".into());
    doc.append(root, div);
    assert_eq!(doc.get_element_by_id(root, "target"), Some(div));
    assert_eq!(doc.get_element_by_id(root, "missing"), None);

    doc.remove(div);
    assert_eq!(doc.node(div).parent(), None);
    assert_eq!(doc.get_element_by_id(root, "target"), None);
}

#[test]
fn insert_before_orders_children() {
    let mut doc = Document::new();
    let root = doc.root();
    let a = doc.create_element("a");
    let b = doc.create_element("b");
    doc.append(root, a);
    doc.append(root, b);
    let c = doc.create_element("c");
    doc.insert_before(root, c, Some(b));
    let tags: Vec<_> = doc
        .node(root)
        .children()
        .iter()
        .map(|&id| doc.node(id).tag().unwrap())
        .collect();
    assert_eq!(tags, vec!["a", "c", "b"]);
}

#[test]
fn descendants_preorder() {
    let mut doc = Document::new();
    let root = doc.root();
    let a = doc.create_element("a");
    let b = doc.create_element("b");
    doc.append(root, a);
    doc.append(a, b);
    let desc = doc.descendants(root);
    assert_eq!(desc, vec![a, b]);
}