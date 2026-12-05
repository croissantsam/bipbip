use super::*;

/// Bind the `document` object and element methods into the global scope.
pub fn bind_dom(dom: &SharedDom, global: &swiftforge_js::runtime::Env) -> Value {
    let doc_key = dom.borrow().doc_key;
    let document = wrap_node_keyed(dom, doc_key, dom.borrow().root());

    // document.location (hash/path/href) — a simple mutable object.
    let location = Value::object();
    location
        .as_object()
        .borrow_mut()
        .set("hash", Value::string(""));
    location
        .as_object()
        .borrow_mut()
        .set("href", Value::string(""));
    location
        .as_object()
        .borrow_mut()
        .set("pathname", Value::string("/"));
    location
        .as_object()
        .borrow_mut()
        .set("search", Value::string(""));
    document.as_object().borrow_mut().set("location", location);
    document
        .as_object()
        .borrow_mut()
        .set("readyState", Value::string("loading"));
    document
        .as_object()
        .borrow_mut()
        .set("URL", Value::string(""));
    document
        .as_object()
        .borrow_mut()
        .set("document", document.clone());

    global
        .borrow_mut()
        .define("document".to_string(), document.clone());
    document
}
