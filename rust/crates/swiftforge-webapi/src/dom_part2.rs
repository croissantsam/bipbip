/// A detached copy of a node subtree. Used to move nodes across documents:
/// `NodeId`s are arena indices, so they are only meaningful inside the
/// document that allocated them.
#[derive(Clone)]
pub(crate) struct NodeSnapshot {
    tag: Option<String>,
    text: Option<String>,
    comment: Option<String>,
    attrs: Vec<(String, String)>,
    children: Vec<NodeSnapshot>,
}

/// Capture `id`'s subtree (and attributes) for replay into another document.
pub(crate) fn snapshot_node(d: &Document, id: NodeId) -> NodeSnapshot {
    let n = d.node(id);
    let attrs = n.attributes().iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let children = n.children().iter().map(|&c| snapshot_node(d, c)).collect();
    NodeSnapshot {
        tag: n.tag().map(|t| t.to_string()),
        text: n.text().map(|t| t.to_string()),
        comment: if n.kind() == NodeKind::Comment { n.text().map(|t| t.to_string()) } else { None },
        attrs,
        children,
    }
}

/// Materialise `s` into `d` as a detached subtree rooted at a new node.
fn build_detached(d: &mut Document, s: NodeSnapshot) -> NodeId {
    let id = if let Some(tag) = s.tag {
        let id = d.create_element(&tag);
        for (k, v) in s.attrs { d.node_mut(id).attributes_mut().set(k, v); }
        id
    } else if let Some(text) = s.text {
        d.create_text(&text)
    } else if let Some(text) = s.comment {
        d.create_comment(&text)
    } else {
        d.create_element("#fragment")
    };
    for c in s.children { let child = build_detached(d, c); d.append(id, child); }
    id
}

/// Materialise `s` into `d` under `parent`.
pub(crate) fn build_snapshot(d: &mut Document, s: NodeSnapshot, parent: NodeId) {
    let id = build_detached(d, s);
    d.append(parent, id);
}

/// Adopt `a` into the document `target_key` as a node, if it is a node.
///
/// Same-document nodes are returned as-is (the caller inserts them);
/// cross-document nodes are deep-copied out of their source document, because
/// `NodeId`s cannot be reused across arena documents. Returns `None` for
/// non-node arguments.
fn adopt_opt(docs: &DocRegistry, target_key: usize, d: &mut Document, a: &Value) -> Option<NodeId> {
    let c = unwrap_node(a)?;
    if unwrap_doc_key(a) == target_key {
        return Some(c);
    }
    let src = docs.borrow().get(unwrap_doc_key(a)).cloned();
    if let Some(src) = src {
        if src.borrow().doc_key == target_key {
            return Some(c);
        }
        let snap = snapshot_node(&src.borrow(), c);
        src.borrow_mut().remove(c);
        return Some(build_detached(d, snap));
    }
    None
}

/// Like [`adopt_opt`], but turns non-node arguments into text nodes (used by
/// the `append`/`prepend`/`replaceChildren`/`replaceWith` family, which
/// accept strings).
fn adopt_node(docs: &DocRegistry, target_key: usize, d: &mut Document, a: &Value) -> NodeId {
    match adopt_opt(docs, target_key, d, a) {
        Some(id) => id,
        None => d.create_text(&a.to_string()),
    }
}

fn camelize(s: &str) -> String { let mut out=String::new(); let mut up=false; for c in s.chars(){ if c=='-'{up=true;}else if up{out.extend(c.to_uppercase());up=false;}else{out.push(c);} } out }

fn attr(d: &Document, node: NodeId, name: &str) -> String {
    d.node(node).attributes().get(name).unwrap_or("").to_string()
}

fn copy_attrs(d: &mut Document, from: NodeId, to: NodeId) {
    let attrs: Vec<(String, String)> = d.node(from).attributes().iter().map(|(k,v)|(k.to_string(),v.to_string())).collect();
    for (k, v) in attrs { d.node_mut(to).attributes_mut().set(k, v); }
}

fn clone_children(d: &mut Document, from: NodeId, to: NodeId) {
    let children: Vec<NodeId> = d.node(from).children().to_vec();
    for c in children {
        let kind = d.node(c).kind();
        let newc = match kind {
            NodeKind::Element => { let t = d.node(c).tag().unwrap_or("div").to_string(); let nc = d.create_element(&t); copy_attrs(d, c, nc); nc }
            NodeKind::Text => { let t = d.node(c).text().unwrap_or("").to_string(); d.create_text(&t) },
            NodeKind::Comment => { let t = d.node(c).text().unwrap_or("").to_string(); d.create_comment(&t) },
            NodeKind::Document => continue,
        };
        d.append(to, newc);
        clone_children(d, c, newc);
    }
}

/// Set innerHTML: parse `html` as a fragment and rebuild children in `d`.
pub fn set_inner_html(d: &mut Document, node: NodeId, html: &str) {
    let frag = swiftforge_html::parse(html);
    if let Some(body) = find_by_tag_doc(&frag, "body") {
        let kids: Vec<NodeId> = frag.node(body).children().to_vec();
        for k in kids { copy_node(&frag, k, d, node); }
    }
}

/// Deep-copy `src_id` from `src` into `dst` appended to `dst_parent`.
pub fn copy_node(src: &Document, src_id: NodeId, dst: &mut Document, dst_parent: NodeId) {
    if matches!(src.node(src_id).kind(), NodeKind::Document) {
        let kids: Vec<NodeId> = src.node(src_id).children().to_vec();
        for k in kids { copy_node(src, k, dst, dst_parent); }
        return;
    }
    let n = copy_node_to(src, src_id, dst);
    dst.append(dst_parent, n);
}

/// Deep-copy `src_id` from `src` into `dst`, returning the new root node
/// (not attached to any parent). Used by `insertAdjacentHTML`.
pub fn copy_node_to(src: &Document, src_id: NodeId, dst: &mut Document) -> NodeId {
    match src.node(src_id).kind() {
        NodeKind::Text => {
            let t = src.node(src_id).text().unwrap_or("").to_string();
            dst.create_text(&t)
        }
        NodeKind::Comment => {
            let t = src.node(src_id).text().unwrap_or("").to_string();
            dst.create_comment(&t)
        }
        NodeKind::Document => {
            let n = dst.create_element("div");
            let kids: Vec<NodeId> = src.node(src_id).children().to_vec();
            for k in kids { let c = copy_node_to(src, k, dst); dst.append(n, c); }
            n
        }
        NodeKind::Element => {
            let tag = src.node(src_id).tag().unwrap_or("div").to_string();
            let n = dst.create_element(&tag);
            let attrs: Vec<(String, String)> = src.node(src_id).attributes().iter().map(|(k,v)|(k.to_string(),v.to_string())).collect();
            for (k, v) in attrs { dst.node_mut(n).attributes_mut().set(k, v); }
            let kids: Vec<NodeId> = src.node(src_id).children().to_vec();
            for k in kids { let c = copy_node_to(src, k, dst); dst.append(n, c); }
            n
        }
    }
}

fn find_by_tag_doc(d: &Document, tag: &str) -> Option<NodeId> {
    d.descendants(d.root()).into_iter().find(|&id| d.node(id).tag() == Some(tag))
}

/// Serialize element children to HTML (simple).
fn inner_html(d: &Document, node: NodeId) -> String {
    let mut s = String::new();
    for &c in d.node(node).children() { serialize(d, c, &mut s); }
    s
}
/// document.cookie — stored per document node as a `cookie` attribute.
fn cookie(_d: &Document, node: NodeId) -> String {
    _d.node(node).attributes().get("cookie").map(|v| v.to_string()).unwrap_or_default()
}
fn outer_html(d: &Document, node: NodeId) -> String {
    let mut s = String::new(); serialize(d, node, &mut s); s
}
fn serialize(d: &Document, node: NodeId, out: &mut String) {
    match d.node(node).kind() {
        NodeKind::Text => out.push_str(d.node(node).text().unwrap_or("")),
        NodeKind::Comment => { out.push_str("<!--"); out.push_str(d.node(node).text().unwrap_or("")); out.push_str("-->"); }
        NodeKind::Document => { for &c in d.node(node).children() { serialize(d, c, out); } }
        NodeKind::Element => {
            let tag = d.node(node).tag().unwrap_or("");
            out.push('<'); out.push_str(tag);
            for (k, v) in d.node(node).attributes().iter().map(|(k,v)|(k.to_string(),v.to_string())) { out.push(' '); out.push_str(&k); out.push_str("=\""); out.push_str(&v); out.push('"'); }
            out.push('>');
            for &c in d.node(node).children() { serialize(d, c, out); }
            out.push_str("</"); out.push_str(tag); out.push('>');
        }
    }
}

/// Bind the `document` object and element methods into the global scope.
pub fn bind_dom(dom: &SharedDom, global: &swiftforge_js::runtime::Env) -> Value {
    let doc_key = dom.borrow().doc_key;
    let document = wrap_node_keyed(dom, doc_key, dom.borrow().root());

    // document.location (hash/path/href) — a simple mutable object.
    let location = Value::object();
    location.as_object().borrow_mut().set("hash", Value::string(""));
    location.as_object().borrow_mut().set("href", Value::string(""));
    location.as_object().borrow_mut().set("pathname", Value::string("/"));
    location.as_object().borrow_mut().set("search", Value::string(""));
    document.as_object().borrow_mut().set("location", location);
    document.as_object().borrow_mut().set("readyState", Value::string("loading"));
    document.as_object().borrow_mut().set("URL", Value::string(""));
    document.as_object().borrow_mut().set("document", document.clone());

    global.borrow_mut().define("document".to_string(), document.clone());
    document
}

/// Read the node's `style` attribute as ordered `(name, value)` pairs.
fn read_style_props(dom: &SharedDom, node: NodeId) -> Vec<(String, String)> {
    let text = dom
        .borrow()
        .node(node)
        .attributes()
        .get("style")
        .unwrap_or("")
        .to_string();
    text.split(';')
        .filter_map(|part| {
            let (k, v) = part.split_once(':')?;
            let k = k.trim();
            if k.is_empty() {
                None
            } else {
                Some((k.to_string(), v.trim().to_string()))
            }
        })
        .collect()
}

fn write_style_props(dom: &SharedDom, node: NodeId, props: &[(String, String)]) {
    let text = props
        .iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join(";");
    let mut d = dom.borrow_mut();
    if text.is_empty() {
        d.node_mut(node).attributes_mut().remove("style");
    } else {
        d.node_mut(node).attributes_mut().set("style".into(), text);
    }
}

fn set_inline_style(dom: &SharedDom, node: NodeId, name: &str, value: &str) {
    if name.is_empty() {
        return;
    }
    let mut props = read_style_props(dom, node);
    if let Some(pos) = props.iter().position(|(k, _)| k.eq_ignore_ascii_case(name)) {
        if value.is_empty() {
            props.remove(pos);
        } else {
            props[pos].1 = value.to_string();
        }
    } else if !value.is_empty() {
        props.push((name.to_string(), value.to_string()));
    }
    write_style_props(dom, node, &props);
}

fn remove_inline_style(dom: &SharedDom, node: NodeId, name: &str) -> String {
    let mut props = read_style_props(dom, node);
    let old = props
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    props.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
    write_style_props(dom, node, &props);
    old
}

/// Map an IDL style property name (`backgroundColor`) to its CSS name
/// (`background-color`), preserving custom properties verbatim.
fn css_property_name(key: &str) -> String {
    if key.starts_with("--") || key == "cssText" {
        return key.to_string();
    }
    if key == "cssFloat" {
        return "float".to_string();
    }
    let mut out = String::new();
    for (i, c) in key.chars().enumerate() {
        if c.is_ascii_uppercase() {
            let vendor = i == 0 && (key.starts_with("Webkit") || key.starts_with("Moz") || key.starts_with("ms"));
            if vendor {
                out.push('-');
            } else if !out.ends_with('-') {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn style_value(dom: &SharedDom, _doc_key: usize, node: NodeId) -> Value {
    let obj = Value::Object(Rc::new(RefCell::new(Object::new("CSSStyleDeclaration"))));
    let d = dom.clone();
    set_method(&obj, "setProperty", move |_i, _t, args| {
        let name = args.first().map(|v| v.to_string()).unwrap_or_default();
        let value = args.get(1).map(|v| v.to_string()).unwrap_or_default();
        set_inline_style(&d, node, &name, &value);
        Ok(Value::Undefined)
    });
    let d = dom.clone();
    set_method(&obj, "removeProperty", move |_i, _t, args| {
        let name = args.first().map(|v| v.to_string()).unwrap_or_default();
        Ok(Value::string(remove_inline_style(&d, node, &name)))
    });
    let d = dom.clone();
    set_method(&obj, "getPropertyValue", move |_i, _t, args| {
        let name = args.first().map(|v| v.to_string()).unwrap_or_default();
        let props = read_style_props(&d, node);
        Ok(props
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&name))
            .map(|(_, v)| Value::string(v.clone()))
            .unwrap_or_else(|| Value::string("")))
    });
    // Reflect property assignment (`el.style.width = "10px"`, used by React)
    // into the real style attribute so the cascade sees it.
    let d = dom.clone();
    obj.as_object().borrow_mut().set_assign_hook(Rc::new(move |key, v| {
        let value = v.to_string();
        if key == "cssText" {
            let mut props = Vec::new();
            for part in value.split(';') {
                if let Some((k, val)) = part.split_once(':') {
                    if !k.trim().is_empty() {
                        props.push((k.trim().to_string(), val.trim().to_string()));
                    }
                }
            }
            write_style_props(&d, node, &props);
            return;
        }
        let name = css_property_name(key);
        set_inline_style(&d, node, &name, &value);
    }));
    obj
}

fn class_list_value(dom: &SharedDom, doc_key: usize, node: NodeId) -> Value {
    let obj = Value::Object(Rc::new(RefCell::new(Object::new("DOMTokenList"))));
    let _ = (dom, doc_key);
    let dom2 = dom.clone();
    set_method(&obj, "add", move |_i, _t, args| {
        let class = args.first().map(|v| v.to_string()).unwrap_or_default();
        let mut d = dom2.borrow_mut();
        let existing = d.node(node).attributes().get("class").unwrap_or("").to_string();
        let mut classes: Vec<String> = existing.split_ascii_whitespace().map(|s| s.to_string()).collect();
        if !classes.contains(&class) { classes.push(class); }
        d.node_mut(node).attributes_mut().set("class".into(), classes.join(" "));
        Ok(Value::Undefined)
    });
    let dom2 = dom.clone();
    set_method(&obj, "remove", move |_i, _t, args| {
        let class = args.first().map(|v| v.to_string()).unwrap_or_default();
        let mut d = dom2.borrow_mut();
        let existing = d.node(node).attributes().get("class").unwrap_or("").to_string();
        let classes: Vec<String> = existing.split_ascii_whitespace().filter(|c| *c != class).map(|s| s.to_string()).collect();
        d.node_mut(node).attributes_mut().set("class".into(), classes.join(" "));
        Ok(Value::Undefined)
    });
    let dom2 = dom.clone();
    set_method(&obj, "contains", move |_i, _t, args| {
        let class = args.first().map(|v| v.to_string()).unwrap_or_default();
        let d = dom2.borrow();
        let has = d.node(node).attributes().classes().contains(&class.as_str());
        Ok(Value::Bool(has))
    });
    let dom2 = dom.clone();
    set_method(&obj, "toggle", move |_i, _t, args| {
        let class = args.first().map(|v| v.to_string()).unwrap_or_default();
        let force = args.get(1).map(|v| v.is_truthy());
        let mut d = dom2.borrow_mut();
        let existing = d.node(node).attributes().get("class").unwrap_or("").to_string();
        let mut classes: Vec<String> = existing.split_ascii_whitespace().map(|s| s.to_string()).collect();
        let has = classes.contains(&class);
        let result = match force {
            Some(true) => { if !has { classes.push(class); } true }
            Some(false) => { classes.retain(|c| c != &class); false }
            None => { if has { classes.retain(|c| c != &class); false } else { classes.push(class); true } }
        };
        d.node_mut(node).attributes_mut().set("class".into(), classes.join(" "));
        Ok(Value::Bool(result))
    });
    obj
}

/// Match all element descendants against a selector string, within `scope`.
pub fn query_all(d: &Document, scope: NodeId, selector: &str) -> Vec<NodeId> {
    let sel = match swiftforge_css::parse_selector(selector.trim()) { Some(s) => s, None => return Vec::new() };
    d.descendants(scope).into_iter().filter(|&id| swiftforge_css::matches_selector(d, &sel, id)).collect()
}

/// A minimal `FontFaceSet` (`document.fonts`): `load()` returns a resolved
/// Promise (no web fonts are actually fetched yet), `check()` is always true.
fn fonts_value() -> Value {
    let fonts = Value::object();
    fonts.as_object().borrow_mut().set(
        "load",
        Value::Function(Rc::new(Function::Native(Box::new(|it, _t, _a| {
            let p = it.new_promise();
            it.resolve_promise(p.clone(), Value::array(Vec::new()))?;
            Ok(Value::Promise(p))
        })))),
    );
    fonts.as_object().borrow_mut().set(
        "check",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Bool(true)))))),
    );
    fonts.as_object().borrow_mut().set(
        "add",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))),
    );
    fonts.as_object().borrow_mut().set(
        "delete",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Bool(false)))))),
    );
    fonts.as_object().borrow_mut().set(
        "clear",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))),
    );
    fonts
}
