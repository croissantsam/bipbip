use super::*;

/// A `DocumentFragment` (`#fragment`) is never inserted as an element: its
/// children move into the target and the fragment is left empty, as the DOM
/// specifies. Returns those children for a fragment node, `None` otherwise.
fn fragment_kids(d: &Document, id: NodeId) -> Option<Vec<NodeId>> {
    if d.node(id).tag() == Some("#fragment") {
        Some(d.node(id).children().to_vec())
    } else {
        None
    }
}

/// Append `child` to `parent`, moving a fragment's children instead of the
/// fragment node. The children are collected before the moves (each `append`
/// detaches its node), so unwrapping a fragment into itself stays finite.
fn append_unwrapped(d: &mut Document, parent: NodeId, child: NodeId) {
    match fragment_kids(d, child) {
        Some(kids) => {
            for k in kids {
                d.append(parent, k);
            }
        }
        None => d.append(parent, child),
    }
}

/// Insert `child` into `parent` before `reference`, moving a fragment's
/// children instead of the fragment node.
fn insert_unwrapped_before(
    d: &mut Document,
    parent: NodeId,
    child: NodeId,
    reference: Option<NodeId>,
) {
    match fragment_kids(d, child) {
        Some(kids) => {
            for k in kids {
                d.insert_before(parent, k, reference);
            }
        }
        None => d.insert_before(parent, child, reference),
    }
}

impl DOMHandle {
    pub fn new(dom: SharedDom) -> Self {
        let docs = Rc::new(RefCell::new(vec![dom.clone()]));
        DOMHandle {
            dom,
            docs,
            canvases: Rc::new(RefCell::new(CanvasRegistry::new())),
        }
    }

    /// Build from a shared registry; `dom` is document 0.
    pub fn with_docs(docs: DocRegistry, dom: SharedDom) -> Self {
        DOMHandle {
            dom,
            docs,
            canvases: Rc::new(RefCell::new(CanvasRegistry::new())),
        }
    }

    /// Build from a shared registry and the canvas registry of the state it
    /// belongs to, so every context over that state shares the surfaces.
    pub fn with_docs_and_canvases(
        docs: DocRegistry,
        dom: SharedDom,
        canvases: SharedCanvases,
    ) -> Self {
        DOMHandle {
            dom,
            docs,
            canvases,
        }
    }

    /// Register a new document, returning its docKey.
    pub fn register_doc(&self, dom: SharedDom) -> usize {
        let mut docs = self.docs.borrow_mut();
        docs.push(dom);
        docs.len() - 1
    }

    /// Fetch the document for `doc_key`.
    pub fn doc(&self, doc_key: usize) -> SharedDom {
        let docs = self.docs.borrow();
        docs.get(doc_key)
            .cloned()
            .unwrap_or_else(|| self.dom.clone())
    }

    /// The docKey of a document.
    pub fn key_of(&self, dom: &SharedDom) -> usize {
        dom.borrow().doc_key
    }

    /// Get a property on a DOM node wrapper. Routes to `doc_key`.
    pub fn get(&self, doc_key: usize, node: NodeId, key: &str) -> Option<Value> {
        let dom = self.doc(doc_key);
        let d = dom.borrow();
        let n = d.node(node);
        let is_doc = n.kind() == NodeKind::Document;
        let is_element = n.kind() == NodeKind::Element;

        // Helper to create a native function Value capturing dom, doc_key, node
        let docs_for_method = self.docs.clone();
        let canvases_for_method = self.canvases.clone();
        let make_method =
            |dom: SharedDom, doc_key: usize, node: NodeId, method_name: String| -> Value {
                let dom2 = dom.clone();
                let key = doc_key;
                let node_id = node;
                let method = method_name;
                let docs = docs_for_method.clone();
                let canvases = canvases_for_method.clone();
                Value::Function(Rc::new(Function::Native(Box::new(
                    move |interp, _this, args| {
                        DOMHandle::call_static(
                            &docs, &canvases, &dom2, key, node_id, &method, args, interp,
                        )
                    },
                ))))
            };

        match key {
            "nodeType" => Some(Value::Number(match n.kind() {
                NodeKind::Element => 1.0,
                NodeKind::Text => 3.0,
                NodeKind::Comment => 8.0,
                NodeKind::Document => 9.0,
            })),
            "nodeName" => Some(Value::string(match n.kind() {
                NodeKind::Document => "#document".to_string(),
                NodeKind::Text => "#text".to_string(),
                NodeKind::Comment => "#comment".to_string(),
                NodeKind::Element => n.tag().unwrap_or("").to_ascii_uppercase(),
            })),
            "textContent" => Some(Value::string(d.text_content(node))),
            "tagName" => n.tag().map(|t| Value::string(t.to_ascii_uppercase())),
            // `localName` is the tag in its own case, without a namespace
            // prefix: custom-element upgrades match it against their registry.
            "localName" => n.tag().map(|t| Value::string(t.to_ascii_lowercase())),
            "nodeValue" => n
                .text()
                .or_else(|| n.comment_text())
                .map(|t| Value::string(t))
                .or(if is_doc { Some(Value::Null) } else { None })
                .or(Some(Value::Null)),
            "data" if matches!(n.kind(), NodeKind::Text | NodeKind::Comment) => Some(Value::string(
                // A comment keeps its text in the comment slot; lit-html reads
                // `node.data` to match its marker comments.
                n.text().or_else(|| n.comment_text()).unwrap_or(""),
            )),
            "children" => {
                let arr: Vec<Value> = n
                    .children()
                    .iter()
                    .filter(|&&c| d.node(c).kind() == NodeKind::Element)
                    .map(|&c| wrap_node_keyed(&dom, doc_key, c))
                    .collect();
                Some(Value::array(arr))
            }
            "childNodes" => {
                let arr: Vec<Value> = n
                    .children()
                    .iter()
                    .map(|&c| wrap_node_keyed(&dom, doc_key, c))
                    .collect();
                Some(Value::array(arr))
            }
            "classList" => Some(class_list_value(&dom, doc_key, node)),
            // `NamedNodeMap`: `.length` plus indexed `Attr` entries
            // (`{name, value}`), which is how a custom-element upgrade copies
            // an element's attributes onto its replacement element.
            "attributes" if is_element => {
                let attrs: Vec<(String, String)> = n
                    .attributes()
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
                let map = Value::object();
                for (i, (k, v)) in attrs.iter().enumerate() {
                    let a = Value::object();
                    {
                        let mut b = a.as_object().borrow_mut();
                        b.set("name", Value::string(k.clone()));
                        b.set("value", Value::string(v.clone()));
                        b.set("nodeName", Value::string(k.clone()));
                        b.set("nodeValue", Value::string(v.clone()));
                    }
                    map.as_object().borrow_mut().set(&i.to_string(), a);
                }
                {
                    let mut b = map.as_object().borrow_mut();
                    b.set("length", Value::Number(attrs.len() as f64));
                }
                let captured = map.clone();
                map.as_object().borrow_mut().set(
                    "item",
                    Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
                        let idx = a.first().map(|v| v.to_number() as usize).unwrap_or(0);
                        Ok(captured
                            .as_object()
                            .borrow()
                            .get(&idx.to_string())
                            .cloned()
                            .unwrap_or(Value::Null))
                    })))),
                );
                Some(map)
            }
            "firstChild" => Some(match n.children().first() {
                Some(&c) => wrap_node_keyed(&dom, doc_key, c),
                None => Value::Null,
            }),
            "lastChild" => Some(match n.children().last() {
                Some(&c) => wrap_node_keyed(&dom, doc_key, c),
                None => Value::Null,
            }),
            "firstElementChild" => Some(
                n.children()
                    .iter()
                    .find(|&&c| d.node(c).kind() == NodeKind::Element)
                    .map(|&c| wrap_node_keyed(&dom, doc_key, c))
                    .unwrap_or(Value::Null),
            ),
            "lastElementChild" => Some(
                n.children()
                    .iter()
                    .rev()
                    .find(|&&c| d.node(c).kind() == NodeKind::Element)
                    .map(|&c| wrap_node_keyed(&dom, doc_key, c))
                    .unwrap_or(Value::Null),
            ),
            "parentNode" => Some(
                n.parent()
                    .map(|p| wrap_node_keyed(&dom, doc_key, p))
                    .unwrap_or(Value::Null),
            ),
            "parentElement" => Some(
                n.parent()
                    .filter(|&p| d.node(p).kind() == NodeKind::Element)
                    .map(|p| wrap_node_keyed(&dom, doc_key, p))
                    .unwrap_or(Value::Null),
            ),
            "nextSibling" => {
                let sibs = n
                    .parent()
                    .map(|p| d.node(p).children().to_vec())
                    .unwrap_or_default();
                let pos = sibs.iter().position(|&c| c == node);
                Some(
                    pos.and_then(|i| sibs.get(i + 1))
                        .map(|&c| wrap_node_keyed(&dom, doc_key, c))
                        .unwrap_or(Value::Null),
                )
            }
            "previousSibling" => {
                let sibs = n
                    .parent()
                    .map(|p| d.node(p).children().to_vec())
                    .unwrap_or_default();
                let pos = sibs.iter().position(|&c| c == node);
                Some(
                    pos.and_then(|i| i.checked_sub(1))
                        .and_then(|i| sibs.get(i))
                        .map(|&c| wrap_node_keyed(&dom, doc_key, c))
                        .unwrap_or(Value::Null),
                )
            }
            "nextElementSibling" => {
                let sibs = n
                    .parent()
                    .map(|p| d.node(p).children().to_vec())
                    .unwrap_or_default();
                let pos = sibs.iter().position(|&c| c == node);
                Some(
                    pos.and_then(|i| sibs.get(i + 1..))
                        .and_then(|rest| {
                            rest.iter()
                                .copied()
                                .find(|&c| d.node(c).kind() == NodeKind::Element)
                        })
                        .map(|c| wrap_node_keyed(&dom, doc_key, c))
                        .unwrap_or(Value::Null),
                )
            }
            "previousElementSibling" => {
                let sibs = n
                    .parent()
                    .map(|p| d.node(p).children().to_vec())
                    .unwrap_or_default();
                let pos = sibs.iter().position(|&c| c == node);
                Some(
                    pos.and_then(|i| sibs.get(..i))
                        .and_then(|prev| {
                            prev.iter()
                                .copied()
                                .rev()
                                .find(|&c| d.node(c).kind() == NodeKind::Element)
                        })
                        .map(|c| wrap_node_keyed(&dom, doc_key, c))
                        .unwrap_or(Value::Null),
                )
            }
            "style" => Some(style_value(&dom, doc_key, node)),
            "dataset" => {
                let o = Value::object();
                for (k, v) in d.node(node).attributes().iter() {
                    if let Some(rest) = k.strip_prefix("data-") {
                        let camel = camelize(rest);
                        o.as_object()
                            .borrow_mut()
                            .set(&camel, Value::string(v.to_string()));
                    }
                }
                Some(o)
            }
            // The document's title is its `<title>` element's text; an element's
            // title is its `title` attribute.
            "title" if is_doc => Some(Value::string(d.title())),
            "title" => Some(Value::string(attr(&d, node, "title"))),
            "value" => Some(Value::string(attr(&d, node, "value"))),
            "src" => Some(Value::string(attr(&d, node, "src"))),
            "href" => Some(Value::string(attr(&d, node, "href"))),
            "checked" => Some(Value::Bool(
                attr(&d, node, "checked") == "true"
                    || d.node(node).attributes().get("checked").is_some()
                        && attr(&d, node, "checked") != "false",
            )),
            "id" => Some(Value::string(attr(&d, node, "id"))),
            "className" => Some(Value::string(attr(&d, node, "class"))),
            // String IDL attributes: reflect the content attribute, defaulting
            // to "" (per the HTML spec) rather than undefined — React's
            // hydration reads e.g. `link.rel.toLowerCase()`.
            "rel" => Some(Value::string(attr(&d, node, "rel"))),
            "media" => Some(Value::string(attr(&d, node, "media"))),
            "as" => Some(Value::string(attr(&d, node, "as"))),
            "type" => Some(Value::string(attr(&d, node, "type"))),
            "charset" => Some(Value::string(attr(&d, node, "charset"))),
            "crossOrigin" => Some(Value::string(attr(&d, node, "crossorigin"))),
            "integrity" => Some(Value::string(attr(&d, node, "integrity"))),
            "referrerPolicy" => Some(Value::string(attr(&d, node, "referrerpolicy"))),
            "target" => Some(Value::string(attr(&d, node, "target"))),
            "alt" => Some(Value::string(attr(&d, node, "alt"))),
            "innerHTML" => Some(Value::string(inner_html(&d, node))),
            "outerHTML" => Some(Value::string(outer_html(&d, node))),
            "cookie" if is_doc => Some(Value::string(cookie(&d, node))),
            "length" => Some(Value::Number(n.children().len() as f64)),
            "document" if is_doc => Some(wrap_node_keyed(&dom, doc_key, d.root())),
            "fonts" if is_doc => Some(fonts_value()),
            // Document methods
            "querySelector" if is_doc => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "querySelector".to_string(),
            )),
            "querySelectorAll" if is_doc => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "querySelectorAll".to_string(),
            )),
            "getElementById" if is_doc => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "getElementById".to_string(),
            )),
            "getElementsByTagName" if is_doc => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "getElementsByTagName".to_string(),
            )),
            "getElementsByClassName" if is_doc => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "getElementsByClassName".to_string(),
            )),
            "createElement" if is_doc => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "createElement".to_string(),
            )),
            "createTextNode" if is_doc => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "createTextNode".to_string(),
            )),
            "createDocumentFragment" if is_doc => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "createDocumentFragment".to_string(),
            )),
            "createComment" if is_doc => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "createComment".to_string(),
            )),
            "createElementNS" if is_doc => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "createElementNS".to_string(),
            )),
            // `document.implementation.createHTMLDocument(title)`: the inert
            // document jQuery parses HTML strings in. It is a real document in
            // the shared registry (`<html><head>[<title>]</head><body>`), so
            // `body.innerHTML = …` and `childNodes` work on it like any other.
            "implementation" if is_doc => {
                let docs = self.docs.clone();
                let implementation = Value::object();
                set_method(
                    &implementation,
                    "createHTMLDocument",
                    move |_i, _t, args| {
                        let title = args.first().map(|v| v.to_string()).unwrap_or_default();
                        let key = docs.borrow().len();
                        let doc =
                            Rc::new(RefCell::new(swiftforge_dom::Document::with_key(key)));
                        docs.borrow_mut().push(doc.clone());
                        {
                            let mut d = doc.borrow_mut();
                            let root = d.root();
                            let html = d.create_element("html");
                            let head = d.create_element("head");
                            let body = d.create_element("body");
                            d.append(root, html);
                            d.append(html, head);
                            d.append(html, body);
                            if !title.is_empty() {
                                let title_el = d.create_element("title");
                                let text = d.create_text(&title);
                                d.append(title_el, text);
                                d.append(head, title_el);
                            }
                        }
                        let root = doc.borrow().root();
                        Ok(wrap_node_keyed(&doc, key, root))
                    },
                );
                Some(implementation)
            }
            // Element methods (also available on document for querySelector*)
            "querySelector" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "querySelector".to_string(),
            )),
            "querySelectorAll" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "querySelectorAll".to_string(),
            )),
            "getElementsByTagName" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "getElementsByTagName".to_string(),
            )),
            "getElementsByClassName" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "getElementsByClassName".to_string(),
            )),
            "matches" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "matches".to_string(),
            )),
            "closest" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "closest".to_string(),
            )),
            "contains" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "contains".to_string(),
            )),
            "compareDocumentPosition" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "compareDocumentPosition".to_string(),
            )),
            "focus" if is_element => {
                Some(make_method(dom.clone(), doc_key, node, "focus".to_string()))
            }
            "blur" if is_element => {
                Some(make_method(dom.clone(), doc_key, node, "blur".to_string()))
            }
            "click" if is_element => {
                Some(make_method(dom.clone(), doc_key, node, "click".to_string()))
            }
            "getBoundingClientRect" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "getBoundingClientRect".to_string(),
            )),
            "getContext" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "getContext".to_string(),
            )),
            "toDataURL" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "toDataURL".to_string(),
            )),
            "setAttribute" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "setAttribute".to_string(),
            )),
            "getAttribute" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "getAttribute".to_string(),
            )),
            "hasAttribute" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "hasAttribute".to_string(),
            )),
            "hasAttributes" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "hasAttributes".to_string(),
            )),
            "getAttributeNames" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "getAttributeNames".to_string(),
            )),
            "removeAttribute" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "removeAttribute".to_string(),
            )),
            "insertBefore" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "insertBefore".to_string(),
            )),
            "insertAdjacentHTML" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "insertAdjacentHTML".to_string(),
            )),
            "appendChild" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "appendChild".to_string(),
            )),
            "removeChild" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "removeChild".to_string(),
            )),
            "replaceChild" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "replaceChild".to_string(),
            )),
            "append" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "append".to_string(),
            )),
            "prepend" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "prepend".to_string(),
            )),
            "replaceChildren" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "replaceChildren".to_string(),
            )),
            "replaceWith" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "replaceWith".to_string(),
            )),
            "cloneNode" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "cloneNode".to_string(),
            )),
            "remove" if is_element => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "remove".to_string(),
            )),
            _ => None,
        }
    }

    /// Set a property on a DOM node wrapper. Routes to `doc_key`.
    pub fn set(&self, doc_key: usize, node: NodeId, key: &str, value: Value) -> bool {
        let dom = self.doc(doc_key);
        let mut d = dom.borrow_mut();
        match key {
            // Character data writes apply to the node itself when it *is* a
            // text/comment node (elements fall through to "replace all" below).
            "nodeValue" | "data" | "innerText" | "textContent"
                if matches!(d.node(node).kind(), NodeKind::Text | NodeKind::Comment) =>
            {
                d.node_mut(node).set_text(value.to_string());
                true
            }
            "textContent" | "innerText" => {
                let children: Vec<NodeId> = d.node(node).children().to_vec();
                for c in children {
                    d.remove(c);
                }
                let t = d.create_text(&value.to_string());
                d.append(node, t);
                true
            }
            "id" => {
                d.node_mut(node)
                    .attributes_mut()
                    .set("id".into(), value.to_string());
                true
            }
            "className" => {
                d.node_mut(node)
                    .attributes_mut()
                    .set("class".into(), value.to_string());
                true
            }
            "value" => {
                d.node_mut(node)
                    .attributes_mut()
                    .set("value".into(), value.to_string());
                true
            }
            "checked" => {
                d.node_mut(node).attributes_mut().set(
                    "checked".into(),
                    if value.is_truthy() {
                        "true".into()
                    } else {
                        "false".into()
                    },
                );
                true
            }
            "innerHTML" => {
                let html = value.to_string();
                let children: Vec<NodeId> = d.node(node).children().to_vec();
                for c in children {
                    d.remove(c);
                }
                set_inner_html(&mut d, node, &html);
                true
            }
            // Replacing an element rewrites the tree around it: the parsed nodes
            // take its place and the element itself is dropped. A parentless
            // node (the document element) cannot be replaced.
            "outerHTML" => {
                let html = value.to_string();
                if let Some(parent) = d.node(node).parent() {
                    let parsed = swiftforge_html::parse_fragment(&html);
                    let roots: Vec<NodeId> = find_by_tag_doc(&parsed, "body")
                        .map(|b| parsed.node(b).children().to_vec())
                        .unwrap_or_default();
                    let copies: Vec<NodeId> = roots
                        .iter()
                        .map(|&r| copy_node_to(&parsed, r, &mut d))
                        .collect();
                    for copy in copies {
                        d.insert_before(parent, copy, Some(node));
                    }
                    d.remove(node);
                }
                true
            }
            "cookie" => {
                d.node_mut(node)
                    .attributes_mut()
                    .set("cookie".into(), value.to_string());
                true
            }
            // `document.title = …` rewrites the `<title>` element (creating it
            // when the document has none).
            "title" if d.node(node).kind() == NodeKind::Document => {
                d.set_title(&value.to_string());
                true
            }
            _ => false,
        }
    }

    /// Static call helper for use in native function closures.
    pub fn call_static(
        docs: &DocRegistry,
        canvases: &SharedCanvases,
        dom: &SharedDom,
        doc_key: usize,
        node: NodeId,
        method: &str,
        args: Vec<Value>,
        interp: &mut swiftforge_js::Interpreter,
    ) -> swiftforge_js::Result<Value> {
        // The legacy mutation event WebKit's components listen for: a node
        // inserted into a document fires it on itself, without bubbling
        // (Element.prototype/DOMNodeInsertedIntoDocument). Components render
        // lazily, so an insertion listener is what starts their first render.
        let insertion = matches!(
            method,
            "appendChild" | "insertBefore" | "append" | "prepend" | "replaceChildren"
        );
        // Only a same-document node becomes a child as-is; a foreign node is
        // deep-copied under a new id, so dispatching on its original id would
        // hand JS a wrapper that points into the wrong document.
        let inserted: Vec<NodeId> = if insertion {
            args.iter()
                .filter(|a| unwrap_doc_key(a) == doc_key)
                .filter_map(unwrap_node)
                .collect()
        } else {
            Vec::new()
        };
        // Take ownership of the RefMut so we can drop it before wrapping nodes
        let d = dom.borrow_mut();
        let result = Self::call_impl(d, docs, canvases, doc_key, node, method, args, dom.clone());
        if insertion {
            let is_connected = |nid: NodeId| {
                let d = dom.borrow();
                let mut cur = nid;
                for _ in 0..10_000 {
                    if d.node(cur).kind() == NodeKind::Document {
                        return true;
                    }
                    match d.node(cur).parent() {
                        Some(p) => cur = p,
                        None => return false,
                    }
                }
                false
            };
            for nid in inserted {
                if !is_connected(nid) {
                    continue;
                }
                let ev = Value::object();
                {
                    let mut b = ev.as_object().borrow_mut();
                    b.set("type", Value::string("DOMNodeInsertedIntoDocument"));
                    b.set("bubbles", Value::Bool(false));
                    b.set("cancelable", Value::Bool(false));
                }
                let target = wrap_node_keyed(dom, doc_key, nid);
                let _ = interp.dispatch_event(target, ev);
            }
        }
        result
    }

    /// Call a method on a DOM node wrapper. Routes to `doc_key`.
    pub fn call(
        &self,
        doc_key: usize,
        node: NodeId,
        method: &str,
        args: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        let dom = self.doc(doc_key);
        let dom_for_call = dom.clone();
        let d = dom.borrow_mut();
        let result = Self::call_impl(
            d,
            &self.docs,
            &self.canvases,
            doc_key,
            node,
            method,
            args,
            dom_for_call,
        );
        Some(result)
    }

    /// Internal call implementation shared by call and call_static.
    pub(crate) fn call_impl(
        mut d: std::cell::RefMut<'_, Document>,
        docs: &DocRegistry,
        canvases: &SharedCanvases,
        doc_key: usize,
        node: NodeId,
        method: &str,
        args: Vec<Value>,
        dom: SharedDom,
    ) -> swiftforge_js::Result<Value> {
        match method {
            "appendChild" => match args.first() {
                Some(a) => match adopt_opt(docs, doc_key, &mut *d, a) {
                    Some(c) => {
                        append_unwrapped(&mut d, node, c);
                        Ok(args.first().cloned().unwrap_or(Value::Null))
                    }
                    None => Ok(Value::Null),
                },
                None => Ok(Value::Null),
            },
            "insertBefore" => {
                let reference = args.get(1).and_then(unwrap_node);
                match args.first() {
                    Some(a) => match adopt_opt(docs, doc_key, &mut *d, a) {
                        Some(c) => {
                            insert_unwrapped_before(&mut d, node, c, reference);
                            Ok(args.first().cloned().unwrap_or(Value::Null))
                        }
                        None => Ok(Value::Null),
                    },
                    None => Ok(Value::Null),
                }
            }
            "removeChild" => {
                let child = args.first().and_then(unwrap_node);
                if let Some(c) = child {
                    d.remove(c);
                }
                Ok(args.first().cloned().unwrap_or(Value::Null))
            }
            "insertAdjacentHTML" => {
                let position = args.first().map(|v| v.to_string()).unwrap_or_default();
                let html = args.get(1).map(|v| v.to_string()).unwrap_or_default();
                let frag = swiftforge_html::parse_fragment(&html);
                let kids: Vec<NodeId> = match find_by_tag_doc(&frag, "body") {
                    Some(body) => frag.node(body).children().to_vec(),
                    None => frag.node(frag.root()).children().to_vec(),
                };
                match position.as_str() {
                    "beforebegin" => {
                        if let Some(parent) = d.node(node).parent() {
                            for k in kids {
                                let c = copy_node_to(&frag, k, &mut d);
                                d.insert_before(parent, c, Some(node));
                            }
                        }
                    }
                    "afterbegin" => {
                        let first = d.node(node).children().first().copied();
                        for k in kids {
                            let c = copy_node_to(&frag, k, &mut d);
                            d.insert_before(node, c, first);
                        }
                    }
                    "beforeend" => {
                        for k in kids {
                            let c = copy_node_to(&frag, k, &mut d);
                            d.append(node, c);
                        }
                    }
                    "afterend" => {
                        if let Some(parent) = d.node(node).parent() {
                            let sibs = d.node(parent).children().to_vec();
                            let next = sibs
                                .iter()
                                .position(|&c| c == node)
                                .and_then(|i| sibs.get(i + 1).copied());
                            for k in kids {
                                let c = copy_node_to(&frag, k, &mut d);
                                d.insert_before(parent, c, next);
                            }
                        }
                    }
                    _ => {}
                }
                Ok(Value::Undefined)
            }
            "remove" => {
                d.remove(node);
                Ok(Value::Undefined)
            }
            "append" => {
                for a in &args {
                    let id = adopt_node(docs, doc_key, &mut *d, a);
                    append_unwrapped(&mut d, node, id);
                }
                Ok(Value::Undefined)
            }
            "prepend" => {
                let first = d.node(node).children().first().copied();
                for a in &args {
                    let id = adopt_node(docs, doc_key, &mut *d, a);
                    insert_unwrapped_before(&mut d, node, id, first);
                }
                Ok(Value::Undefined)
            }
            "setAttribute" => {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                let val = args.get(1).map(|v| v.to_string()).unwrap_or_default();
                d.node_mut(node).attributes_mut().set(name, val);
                Ok(Value::Undefined)
            }
            "getAttribute" => {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(match d.node(node).attributes().get(&name) {
                    Some(v) => Value::string(v),
                    None => Value::Null,
                })
            }
            "hasAttribute" => {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(Value::Bool(d.node(node).attributes().get(&name).is_some()))
            }
            // lit-html's template parser asks both before it walks attributes.
            "hasAttributes" => Ok(Value::Bool(!d.node(node).attributes().is_empty())),
            "getAttributeNames" => {
                let names: Vec<Value> = d
                    .node(node)
                    .attributes()
                    .iter()
                    .map(|(k, _)| Value::string(k.clone()))
                    .collect();
                Ok(Value::array(names))
            }
            "removeAttribute" => {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                d.node_mut(node).attributes_mut().remove(&name);
                Ok(Value::Undefined)
            }
            "replaceChildren" => {
                let children: Vec<NodeId> = d.node(node).children().to_vec();
                for c in children {
                    d.remove(c);
                }
                for a in &args {
                    let id = adopt_node(docs, doc_key, &mut *d, a);
                    append_unwrapped(&mut d, node, id);
                }
                Ok(Value::Undefined)
            }
            "replaceWith" => {
                if let Some(parent) = d.node(node).parent() {
                    let pos = d.node(parent).children().iter().position(|&c| c == node);
                    let refchild = pos.and_then(|p| d.node(parent).children().get(p).copied());
                    for a in &args {
                        let id = adopt_node(docs, doc_key, &mut *d, a);
                        insert_unwrapped_before(&mut d, parent, id, refchild);
                    }
                    d.remove(node);
                }
                Ok(Value::Undefined)
            }
            "cloneNode" => {
                let deep = args.first().map(|v| v.is_truthy()).unwrap_or(false);
                let kind = d.node(node).kind();
                let cloned = match kind {
                    NodeKind::Element => {
                        let t = d.node(node).tag().unwrap_or("div").to_string();
                        let c = d.create_element(&t);
                        copy_attrs(&mut *d, node, c);
                        c
                    }
                    NodeKind::Text => {
                        let t = d.node(node).text().unwrap_or("").to_string();
                        d.create_text(&t)
                    }
                    NodeKind::Comment => {
                        let t = d
                            .node(node)
                            .comment_text()
                            .unwrap_or("")
                            .to_string();
                        d.create_comment(&t)
                    }
                    NodeKind::Document => d.root(),
                };
                if deep {
                    clone_children(&mut *d, node, cloned);
                }
                let key = doc_key;
                let dom2 = dom.clone();
                // can't wrap while borrowed; defer
                drop(d);
                return Ok(wrap_node_keyed(&dom2, key, cloned));
            }
            // document methods
            "getElementById" => {
                let id = args.first().map(|v| v.to_string()).unwrap_or_default();
                // A shadow root (and any element) looks up its own subtree. Only
                // the document searches from the document root; searching there
                // for a shadow root's id missed every part inside a shadow tree.
                let root = if d.node(node).kind() == NodeKind::Document {
                    d.root()
                } else {
                    node
                };
                let found = d.get_element_by_id(root, &id);
                let dom2 = dom.clone();
                drop(d);
                return Ok(match found {
                    Some(nid) => wrap_node_keyed(&dom2, doc_key, nid),
                    None => Value::Null,
                });
            }
            "querySelector" => {
                let sel = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document {
                    d.root()
                } else {
                    node
                };
                let m = query_all(&d, scope, &sel);
                let dom2 = dom.clone();
                drop(d);
                return Ok(m
                    .first()
                    .map(|&n| wrap_node_keyed(&dom2, doc_key, n))
                    .unwrap_or(Value::Null));
            }
            "querySelectorAll" => {
                let sel = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document {
                    d.root()
                } else {
                    node
                };
                let m = query_all(&d, scope, &sel);
                let dom2 = dom.clone();
                drop(d);
                if std::env::var("SF_DEBUG_QSA").is_ok() {
                    eprintln!("QSA sel={:?} matches={}", sel, m.len());
                }
                return Ok(Value::array(
                    m.into_iter()
                        .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                        .collect(),
                ));
            }
            "getElementsByTagName" => {
                let tag = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document {
                    d.root()
                } else {
                    node
                };
                let m: Vec<NodeId> = d
                    .descendants(scope)
                    .into_iter()
                    .filter(|&id| tag == "*" || d.node(id).tag() == Some(tag.as_str()))
                    .collect();
                let dom2 = dom.clone();
                drop(d);
                return Ok(Value::array(
                    m.into_iter()
                        .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                        .collect(),
                ));
            }
            "createElement" => {
                let tag = args.first().map(|v| v.to_string()).unwrap_or_default();
                let nid = d.create_element(&tag);
                let dom2 = dom.clone();
                drop(d);
                return Ok(wrap_node_keyed(&dom2, doc_key, nid));
            }
            "createTextNode" => {
                let text = args.first().map(|v| v.to_string()).unwrap_or_default();
                let nid = d.create_text(&text);
                let dom2 = dom.clone();
                drop(d);
                return Ok(wrap_node_keyed(&dom2, doc_key, nid));
            }
            "createDocumentFragment" => {
                let nid = d.create_element("#fragment");
                let dom2 = dom.clone();
                drop(d);
                return Ok(wrap_node_keyed(&dom2, doc_key, nid));
            }
            "createComment" => {
                let text = args.first().map(|v| v.to_string()).unwrap_or_default();
                let nid = d.create_comment(&text);
                let dom2 = dom.clone();
                drop(d);
                return Ok(wrap_node_keyed(&dom2, doc_key, nid));
            }
            "getContext" => {
                // Only a `<canvas>` has a context. "2d" is the full drawing
                // surface; "webgl" is the clear path in `dom::webgl`. Any other
                // type answers `null`, as a browser does for one it lacks.
                let tag = d.node(node).tag().unwrap_or("").to_string();
                if tag != "canvas" {
                    return Ok(Value::Null);
                }
                let kind = args.first().map(|v| v.to_string()).unwrap_or_default();
                if kind != "2d" && kind != "webgl" && kind != "experimental-webgl" {
                    return Ok(Value::Null);
                }
                let canvas = wrap_node_keyed(&dom, doc_key, node);
                let slot = if kind == "2d" { "__ctx2d" } else { "__ctxwebgl" };
                // One context per element: a second `getContext("2d")` answers
                // the same object, as a browser does.
                if let Some(existing) = canvas.as_object().borrow().get(slot) {
                    return Ok(existing.clone());
                }
                let attr = |name: &str| {
                    d.node(node)
                        .attributes()
                        .get(name)
                        .and_then(|v| v.parse::<f32>().ok())
                        .filter(|v| *v > 0.0)
                };
                let w = attr("width").unwrap_or(300.0) as u32;
                let h = attr("height").unwrap_or(150.0) as u32;
                let surface = canvases.borrow_mut().surface(doc_key, node, w, h);
                let ctx = if kind == "2d" {
                    crate::dom::canvas::context_2d(
                        canvas.clone(),
                        surface,
                        canvases.clone(),
                        docs.clone(),
                    )
                } else {
                    crate::dom::webgl::context_webgl(canvas.clone(), surface)
                };
                canvas.as_object().borrow_mut().set(slot, ctx.clone());
                Ok(ctx)
            }
            "toDataURL" => {
                // The caller holds the document, so the size is read here and
                // passed in rather than borrowing `Document` a second time.
                let attr = |name: &str| {
                    d.node(node)
                        .attributes()
                        .get(name)
                        .and_then(|v| v.parse::<f32>().ok())
                        .filter(|v| *v > 0.0)
                };
                let w = attr("width").unwrap_or(300.0) as u32;
                let h = attr("height").unwrap_or(150.0) as u32;
                let kind = args.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(Value::string(crate::dom::canvas::data_url(
                    canvases, doc_key, node, w, h, &kind,
                )))
            }
            "getBoundingClientRect" => {
                let rect = Value::object();
                for (k, v) in [
                    ("x", 0.0),
                    ("y", 0.0),
                    ("top", 0.0),
                    ("left", 0.0),
                    ("right", 0.0),
                    ("bottom", 0.0),
                    ("width", 0.0),
                    ("height", 0.0),
                ] {
                    rect.as_object().borrow_mut().set(k, Value::Number(v));
                }
                Ok(rect)
            }
            "focus" => Ok(Value::Undefined),
            "blur" => Ok(Value::Undefined),
            "click" => Ok(Value::Undefined),
            "getElementsByClassName" => {
                let class = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document {
                    d.root()
                } else {
                    node
                };
                let m: Vec<NodeId> = d
                    .descendants(scope)
                    .into_iter()
                    .filter(|&id| {
                        let cls = d.node(id).attributes().get("class").unwrap_or("");
                        cls.split_ascii_whitespace().any(|c| c == class)
                    })
                    .collect();
                let dom2 = dom.clone();
                drop(d);
                return Ok(Value::array(
                    m.into_iter()
                        .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                        .collect(),
                ));
            }
            "matches" => {
                let sel = args.first().map(|v| v.to_string()).unwrap_or_default();
                let parsed = swiftforge_css::parse_selector(sel.trim());
                let matches = parsed
                    .map(|s| swiftforge_css::matches_selector(&d, &s, node))
                    .unwrap_or(false);
                Ok(Value::Bool(matches))
            }
            "closest" => {
                let sel = args.first().map(|v| v.to_string()).unwrap_or_default();
                let parsed = swiftforge_css::parse_selector(sel.trim());
                let mut current = Some(node);
                let mut result: Option<NodeId> = None;
                while let Some(cur) = current {
                    if let Some(ref s) = parsed {
                        if swiftforge_css::matches_selector(&d, s, cur) {
                            result = Some(cur);
                            break;
                        }
                    }
                    current = d.node(cur).parent();
                }
                let dom2 = dom.clone();
                drop(d);
                return Ok(result
                    .map(|n| wrap_node_keyed(&dom2, doc_key, n))
                    .unwrap_or(Value::Null));
            }
            "contains" => {
                // A node of another document (or one left over from an earlier
                // page) is not in this tree.
                if args
                    .first()
                    .map(|a| unwrap_doc_key(a) != doc_key)
                    .unwrap_or(false)
                {
                    return Ok(Value::Bool(false));
                }
                let other = args.first().and_then(unwrap_node);
                if other.map(|o| (o.0 as usize) >= d.node_count()).unwrap_or(false) {
                    return Ok(Value::Bool(false));
                }
                let mut current = other;
                let mut result = false;
                while let Some(cur) = current {
                    if cur == node {
                        result = true;
                        break;
                    }
                    current = d.node(cur).parent();
                }
                Ok(Value::Bool(result))
            }
            "compareDocumentPosition" => {
                let other = args.first().and_then(unwrap_node);
                let mut position = 0u16;
                if let Some(other_node) = other {
                    if other_node == node {
                        position = 0;
                    } else {
                        // Check if other is ancestor of node
                        let mut current = Some(node);
                        let mut node_contains_other = false;
                        while let Some(cur) = current {
                            if cur == other_node {
                                node_contains_other = true;
                                break;
                            }
                            current = d.node(cur).parent();
                        }
                        if node_contains_other {
                            position |= 0x10; // DOCUMENT_POSITION_CONTAINED_BY
                            position |= 0x02; // DOCUMENT_POSITION_PRECEDING
                        } else {
                            // Check if node is ancestor of other
                            let mut current = Some(other_node);
                            let mut other_contains_node = false;
                            while let Some(cur) = current {
                                if cur == node {
                                    other_contains_node = true;
                                    break;
                                }
                                current = d.node(cur).parent();
                            }
                            if other_contains_node {
                                position |= 0x08; // DOCUMENT_POSITION_CONTAINS
                                position |= 0x04; // DOCUMENT_POSITION_FOLLOWING
                            } else {
                                // Disconnected or siblings - determine order
                                // For simplicity, assume disconnected
                                position |= 0x01; // DOCUMENT_POSITION_DISCONNECTED
                                                  // Try to determine preceding/following by tree order
                                let node_ancestors: Vec<NodeId> = {
                                    let mut v = Vec::new();
                                    let mut cur = Some(node);
                                    while let Some(c) = cur {
                                        v.push(c);
                                        cur = d.node(c).parent();
                                    }
                                    v
                                };
                                let other_ancestors: Vec<NodeId> = {
                                    let mut v = Vec::new();
                                    let mut cur = Some(other_node);
                                    while let Some(c) = cur {
                                        v.push(c);
                                        cur = d.node(c).parent();
                                    }
                                    v
                                };
                                // Find common ancestor
                                let mut common = None;
                                for &n in &node_ancestors {
                                    if other_ancestors.contains(&n) {
                                        common = Some(n);
                                        break;
                                    }
                                }
                                if let Some(common_ancestor) = common {
                                    // Get children of common ancestor in order
                                    let children = d.node(common_ancestor).children();
                                    let node_idx =
                                        children.iter().position(|&c| node_ancestors.contains(&c));
                                    let other_idx =
                                        children.iter().position(|&c| other_ancestors.contains(&c));
                                    if let (Some(ni), Some(oi)) = (node_idx, other_idx) {
                                        if ni < oi {
                                            position |= 0x02; // PRECEDING
                                        } else {
                                            position |= 0x04; // FOLLOWING
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    position |= 0x01; // DISCONNECTED
                }
                Ok(Value::Number(position as f64))
            }
            "createElementNS" => {
                let _ns = args.first().map(|v| v.to_string()).unwrap_or_default();
                let tag = args.get(1).map(|v| v.to_string()).unwrap_or_default();
                let nid = d.create_element(&tag);
                let dom2 = dom.clone();
                drop(d);
                return Ok(wrap_node_keyed(&dom2, doc_key, nid));
            }
            "replaceChild" => {
                let old_child = args.get(1).and_then(unwrap_node);
                if let Some(old_c) = old_child {
                    if let Some(parent) = d.node(old_c).parent() {
                        if let Some(new_c) = args
                            .first()
                            .and_then(|a| adopt_opt(docs, doc_key, &mut *d, a))
                        {
                            d.insert_before(parent, new_c, Some(old_c));
                            d.remove(old_c);
                        }
                    }
                }
                Ok(Value::Undefined)
            }
            // Not a DOM method the host serves: a marker, so the interpreter
            // can try the node's JS member with the same name.
            _ => Err(swiftforge_js::Error::missing_member(format!(
                "Method '{}' not implemented",
                method
            ))),
        }
    }
}
