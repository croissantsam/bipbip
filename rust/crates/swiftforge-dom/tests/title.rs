//! The document's title: the `<title>` element's text, read and written.

use swiftforge_dom::{Document, NodeId};

fn element_named(d: &Document, tag: &str) -> Option<NodeId> {
    d.descendants(d.root())
        .into_iter()
        .find(|&id| d.node(id).tag() == Some(tag))
}

#[test]
fn the_title_is_the_title_elements_text() {
    let mut d = Document::new();
    let html = d.create_element("html");
    let head = d.create_element("head");
    let title = d.create_element("title");
    let text = d.create_text("Hello, page");
    d.append(d.root(), html);
    d.append(html, head);
    d.append(head, title);
    d.append(title, text);

    assert_eq!(d.title(), "Hello, page");
}

#[test]
fn a_document_without_a_title_element_has_no_title() {
    let mut d = Document::new();
    let body = d.create_element("body");
    d.append(d.root(), body);
    assert_eq!(d.title(), "", "a document without a title element reports none");
}

#[test]
fn setting_the_title_rewrites_the_existing_element() {
    let mut d = Document::new();
    let html = d.create_element("html");
    let head = d.create_element("head");
    let title = d.create_element("title");
    let old = d.create_text("Old");
    d.append(d.root(), html);
    d.append(html, head);
    d.append(head, title);
    d.append(title, old);

    d.set_title("New");

    assert_eq!(d.title(), "New");
    let titles = d
        .descendants(d.root())
        .into_iter()
        .filter(|&id| d.node(id).tag() == Some("title"))
        .count();
    assert_eq!(titles, 1, "the existing element is rewritten, not duplicated");
}

#[test]
fn setting_the_title_creates_the_element_its_head_and_its_html() {
    let mut d = Document::new();

    d.set_title("Fresh");

    assert_eq!(d.title(), "Fresh");
    let title = element_named(&d, "title").expect("a title element exists");
    let head = d.node(title).parent().expect("the title has a parent");
    assert_eq!(d.node(head).tag(), Some("head"), "the title sits in the head");
    let html = d.node(head).parent().expect("the head has a parent");
    assert_eq!(d.node(html).tag(), Some("html"));
}

#[test]
fn setting_the_title_uses_the_existing_head() {
    let mut d = Document::new();
    let html = d.create_element("html");
    let head = d.create_element("head");
    let body = d.create_element("body");
    d.append(d.root(), html);
    d.append(html, head);
    d.append(html, body);

    d.set_title("Kept");

    let title = element_named(&d, "title").expect("a title element exists");
    assert_eq!(d.node(title).parent(), Some(head));
    assert_eq!(
        d.descendants(d.root())
            .into_iter()
            .filter(|&id| d.node(id).tag() == Some("head"))
            .count(),
        1,
        "the existing head is reused"
    );
}
