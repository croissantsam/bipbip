//! DOM bindings: represent DOM nodes as tagged JS objects and expose the
//! `document` and element APIs used by M2 workloads.
//!
//! Nodes carry `__nodeId` + `__docKey`. `DOMHandle` routes `get`/`set`/`call`
//! to the correct per-document `SharedDom` in a shared registry keyed by
//! `docKey` (0 = main document, >0 = nested iframe documents).

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_dom::{Document, NodeId, NodeKind};
use swiftforge_js::{Function, Object, Value};

/// The class tag used for DOM node wrapper objects.
pub const DOM_NODE_CLASS: &str = "DOMNode";
/// Property holding the wrapped NodeId (as a number).
pub const NODE_ID_PROP: &str = "__nodeId";
/// Property holding which document (SharedDom) the node belongs to.
pub const DOC_KEY_PROP: &str = "__docKey";

/// A shared, mutable DOM plus the next JS-visible id allocator.
pub type SharedDom = Rc<RefCell<Document>>;
/// Registry of documents keyed by docKey.
pub type DocRegistry = Rc<RefCell<Vec<SharedDom>>>;

/// Wrap a NodeId as a JS object tagged as a DOM node. `doc_key` records which
/// document the node belongs to. `dom` is that document (for tag caching).
pub fn wrap_node(dom: &SharedDom, id: NodeId) -> Value {
    wrap_node_keyed(dom, dom.borrow().doc_key, id)
}

/// Wrap a NodeId with an explicit docKey.
pub fn wrap_node_keyed(dom: &SharedDom, doc_key: usize, id: NodeId) -> Value {
    let obj = Value::Object(Rc::new(RefCell::new(Object::new(DOM_NODE_CLASS))));
    obj.as_object()
        .borrow_mut()
        .set(NODE_ID_PROP, Value::Number(id.0 as f64));
    obj.as_object()
        .borrow_mut()
        .set(DOC_KEY_PROP, Value::Number(doc_key as f64));
    let tag = dom.borrow().node(id).tag().map(|s| s.to_string());
    if let Some(tag) = tag {
        obj.as_object().borrow_mut().set("__tag", Value::string(tag));
    }
    obj
}

/// Extract the NodeId from a wrapped DOM node, if it is one.
pub fn unwrap_node(v: &Value) -> Option<NodeId> {
    let obj = match v {
        Value::Object(o) => o,
        _ => return None,
    };
    let o = obj.borrow();
    if o.class != DOM_NODE_CLASS {
        return None;
    }
    match o.get(NODE_ID_PROP) {
        Some(Value::Number(n)) => Some(NodeId(*n as u32)),
        _ => None,
    }
}

/// Which document key a wrapped node belongs to (0 = main document).
pub fn unwrap_doc_key(v: &Value) -> usize {
    let obj = match v {
        Value::Object(o) => o,
        _ => return 0,
    };
    match obj.borrow().get(DOC_KEY_PROP) {
        Some(Value::Number(n)) => *n as usize,
        _ => 0,
    }
}

/// Define a native method on a DOM wrapper object.
pub fn set_method<F>(obj: &Value, name: &str, f: F)
where
    F: Fn(&mut swiftforge_js::Interpreter, Value, Vec<Value>) -> swiftforge_js::Result<Value>
        + 'static,
{
    obj.as_object().borrow_mut().set(
        name,
        Value::Function(Rc::new(Function::Native(Box::new(f)))),
    );
}

/// Handle type for a DOM node in the web context. Holds the shared document
/// registry keyed by `docKey`.
#[derive(Clone)]
pub struct DOMHandle {
    /// Main document (docKey 0).
    pub dom: SharedDom,
    /// docKey -> document registry.
    pub docs: DocRegistry,
}

impl DOMHandle {
    pub fn new(dom: SharedDom) -> Self {
        let docs = Rc::new(RefCell::new(vec![dom.clone()]));
        DOMHandle { dom, docs }
    }

    /// Build from a shared registry; `dom` is document 0.
    pub fn with_docs(docs: DocRegistry, dom: SharedDom) -> Self {
        DOMHandle { dom, docs }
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
        docs.get(doc_key).cloned().unwrap_or_else(|| self.dom.clone())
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
        let make_method = |dom: SharedDom, doc_key: usize, node: NodeId, method_name: String| -> Value {
            let dom2 = dom.clone();
            let key = doc_key;
            let node_id = node;
            let method = method_name;
            let docs = docs_for_method.clone();
            Value::Function(Rc::new(Function::Native(Box::new(move |interp, _this, args| {
                DOMHandle::call_static(&docs, &dom2, key, node_id, &method, args, interp)
            }))))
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
            "nodeValue" => n.text().map(|t| Value::string(t)).or(if is_doc { Some(Value::Null) } else { None }).or(Some(Value::Null)),
            "data" if matches!(n.kind(), NodeKind::Text | NodeKind::Comment) => {
                Some(Value::string(n.text().unwrap_or("")))
            }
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
            "firstChild" => Some(match n.children().first() { Some(&c) => wrap_node_keyed(&dom, doc_key, c), None => Value::Null }),
            "lastChild" => Some(match n.children().last() { Some(&c) => wrap_node_keyed(&dom, doc_key, c), None => Value::Null }),
            "firstElementChild" => Some(n.children().iter().find(|&&c| d.node(c).kind() == NodeKind::Element).map(|&c| wrap_node_keyed(&dom, doc_key, c)).unwrap_or(Value::Null)),
            "lastElementChild" => Some(n.children().iter().rev().find(|&&c| d.node(c).kind() == NodeKind::Element).map(|&c| wrap_node_keyed(&dom, doc_key, c)).unwrap_or(Value::Null)),
            "parentNode" => Some(n.parent().map(|p| wrap_node_keyed(&dom, doc_key, p)).unwrap_or(Value::Null)),
            "parentElement" => Some(n.parent().filter(|&p| d.node(p).kind() == NodeKind::Element).map(|p| wrap_node_keyed(&dom, doc_key, p)).unwrap_or(Value::Null)),
            "nextSibling" => { let sibs = n.parent().map(|p| d.node(p).children().to_vec()).unwrap_or_default(); let pos = sibs.iter().position(|&c| c == node); Some(pos.and_then(|i| sibs.get(i + 1)).map(|&c| wrap_node_keyed(&dom, doc_key, c)).unwrap_or(Value::Null)) },
            "previousSibling" => { let sibs = n.parent().map(|p| d.node(p).children().to_vec()).unwrap_or_default(); let pos = sibs.iter().position(|&c| c == node); Some(pos.and_then(|i| i.checked_sub(1)).and_then(|i| sibs.get(i)).map(|&c| wrap_node_keyed(&dom, doc_key, c)).unwrap_or(Value::Null)) },
            "nextElementSibling" => {
                let sibs = n.parent().map(|p| d.node(p).children().to_vec()).unwrap_or_default();
                let pos = sibs.iter().position(|&c| c == node);
                Some(pos.and_then(|i| sibs.get(i + 1..)).and_then(|rest| rest.iter().copied().find(|&c| d.node(c).kind() == NodeKind::Element)).map(|c| wrap_node_keyed(&dom, doc_key, c)).unwrap_or(Value::Null))
            }
            "previousElementSibling" => {
                let sibs = n.parent().map(|p| d.node(p).children().to_vec()).unwrap_or_default();
                let pos = sibs.iter().position(|&c| c == node);
                Some(pos.and_then(|i| sibs.get(..i)).and_then(|prev| prev.iter().copied().rev().find(|&c| d.node(c).kind() == NodeKind::Element)).map(|c| wrap_node_keyed(&dom, doc_key, c)).unwrap_or(Value::Null))
            }
            "style" => Some(style_value(&dom, doc_key, node)),
            "dataset" => { let o = Value::object(); for (k, v) in d.node(node).attributes().iter() { if let Some(rest) = k.strip_prefix("data-") { let camel = camelize(rest); o.as_object().borrow_mut().set(&camel, Value::string(v.to_string())); } } Some(o) },
            "title" => Some(Value::string("")),
            "value" => Some(Value::string(attr(&d, node, "value"))),
            "src" => Some(Value::string(attr(&d, node, "src"))),
            "href" => Some(Value::string(attr(&d, node, "href"))),
            "checked" => Some(Value::Bool(attr(&d, node, "checked") == "true" || d.node(node).attributes().get("checked").is_some() && attr(&d, node, "checked") != "false")),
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
            "querySelector" if is_doc => Some(make_method(dom.clone(), doc_key, node, "querySelector".to_string())),
            "querySelectorAll" if is_doc => Some(make_method(dom.clone(), doc_key, node, "querySelectorAll".to_string())),
            "getElementById" if is_doc => Some(make_method(dom.clone(), doc_key, node, "getElementById".to_string())),
            "getElementsByTagName" if is_doc => Some(make_method(dom.clone(), doc_key, node, "getElementsByTagName".to_string())),
            "getElementsByClassName" if is_doc => Some(make_method(dom.clone(), doc_key, node, "getElementsByClassName".to_string())),
            "createElement" if is_doc => Some(make_method(dom.clone(), doc_key, node, "createElement".to_string())),
            "createTextNode" if is_doc => Some(make_method(dom.clone(), doc_key, node, "createTextNode".to_string())),
            "createDocumentFragment" if is_doc => Some(make_method(dom.clone(), doc_key, node, "createDocumentFragment".to_string())),
            "createComment" if is_doc => Some(make_method(dom.clone(), doc_key, node, "createComment".to_string())),
            "createElementNS" if is_doc => Some(make_method(dom.clone(), doc_key, node, "createElementNS".to_string())),
            // Element methods (also available on document for querySelector*)
            "querySelector" if is_element => Some(make_method(dom.clone(), doc_key, node, "querySelector".to_string())),
            "querySelectorAll" if is_element => Some(make_method(dom.clone(), doc_key, node, "querySelectorAll".to_string())),
            "getElementsByTagName" if is_element => Some(make_method(dom.clone(), doc_key, node, "getElementsByTagName".to_string())),
            "getElementsByClassName" if is_element => Some(make_method(dom.clone(), doc_key, node, "getElementsByClassName".to_string())),
            "matches" if is_element => Some(make_method(dom.clone(), doc_key, node, "matches".to_string())),
            "closest" if is_element => Some(make_method(dom.clone(), doc_key, node, "closest".to_string())),
            "contains" if is_element => Some(make_method(dom.clone(), doc_key, node, "contains".to_string())),
            "compareDocumentPosition" if is_element => Some(make_method(dom.clone(), doc_key, node, "compareDocumentPosition".to_string())),
            "focus" if is_element => Some(make_method(dom.clone(), doc_key, node, "focus".to_string())),
            "blur" if is_element => Some(make_method(dom.clone(), doc_key, node, "blur".to_string())),
            "click" if is_element => Some(make_method(dom.clone(), doc_key, node, "click".to_string())),
            "getBoundingClientRect" if is_element => Some(make_method(dom.clone(), doc_key, node, "getBoundingClientRect".to_string())),
            "setAttribute" if is_element => Some(make_method(dom.clone(), doc_key, node, "setAttribute".to_string())),
            "getAttribute" if is_element => Some(make_method(dom.clone(), doc_key, node, "getAttribute".to_string())),
            "hasAttribute" if is_element => Some(make_method(dom.clone(), doc_key, node, "hasAttribute".to_string())),
            "removeAttribute" if is_element => Some(make_method(dom.clone(), doc_key, node, "removeAttribute".to_string())),
            "insertBefore" if is_element => Some(make_method(dom.clone(), doc_key, node, "insertBefore".to_string())),
            "insertAdjacentHTML" if is_element => Some(make_method(dom.clone(), doc_key, node, "insertAdjacentHTML".to_string())),
            "appendChild" if is_element => Some(make_method(dom.clone(), doc_key, node, "appendChild".to_string())),
            "removeChild" if is_element => Some(make_method(dom.clone(), doc_key, node, "removeChild".to_string())),
            "replaceChild" if is_element => Some(make_method(dom.clone(), doc_key, node, "replaceChild".to_string())),
            "append" if is_element => Some(make_method(dom.clone(), doc_key, node, "append".to_string())),
            "prepend" if is_element => Some(make_method(dom.clone(), doc_key, node, "prepend".to_string())),
            "replaceChildren" if is_element => Some(make_method(dom.clone(), doc_key, node, "replaceChildren".to_string())),
            "replaceWith" if is_element => Some(make_method(dom.clone(), doc_key, node, "replaceWith".to_string())),
            "cloneNode" if is_element => Some(make_method(dom.clone(), doc_key, node, "cloneNode".to_string())),
            "remove" if is_element => Some(make_method(dom.clone(), doc_key, node, "remove".to_string())),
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
                for c in children { d.remove(c); }
                let t = d.create_text(&value.to_string());
                d.append(node, t);
                true
            }
            "id" => { d.node_mut(node).attributes_mut().set("id".into(), value.to_string()); true }
            "className" => { d.node_mut(node).attributes_mut().set("class".into(), value.to_string()); true }
            "value" => { d.node_mut(node).attributes_mut().set("value".into(), value.to_string()); true }
            "checked" => { d.node_mut(node).attributes_mut().set("checked".into(), if value.is_truthy() { "true".into() } else { "false".into() }); true }
            "innerHTML" => {
                let html = value.to_string();
                let children: Vec<NodeId> = d.node(node).children().to_vec();
                for c in children { d.remove(c); }
                set_inner_html(&mut d, node, &html);
                true
            }
            "cookie" => { d.node_mut(node).attributes_mut().set("cookie".into(), value.to_string()); true }
            _ => false,
        }
    }

    /// Static call helper for use in native function closures.
    pub fn call_static(
        docs: &DocRegistry,
        dom: &SharedDom,
        doc_key: usize,
        node: NodeId,
        method: &str,
        args: Vec<Value>,
        _interp: &mut swiftforge_js::Interpreter,
    ) -> swiftforge_js::Result<Value> {
        // Take ownership of the RefMut so we can drop it before wrapping nodes
        let d = dom.borrow_mut();
        Self::call_impl(d, docs, doc_key, node, method, args, dom.clone())
    }

    /// Call a method on a DOM node wrapper. Routes to `doc_key`.
    pub fn call(&self, doc_key: usize, node: NodeId, method: &str, args: Vec<Value>) -> Option<swiftforge_js::Result<Value>> {
        let dom = self.doc(doc_key);
        let dom_for_call = dom.clone();
        let d = dom.borrow_mut();
        let result = Self::call_impl(d, &self.docs, doc_key, node, method, args, dom_for_call);
        Some(result)
    }

    /// Internal call implementation shared by call and call_static.
    fn call_impl(
        mut d: std::cell::RefMut<'_, Document>,
        docs: &DocRegistry,
        doc_key: usize,
        node: NodeId,
        method: &str,
        args: Vec<Value>,
        dom: SharedDom,
    ) -> swiftforge_js::Result<Value> {
        match method {
            "appendChild" => {
                match args.first() {
                    Some(a) => match adopt_opt(docs, doc_key, &mut *d, a) {
                        Some(c) => {
                            d.append(node, c);
                            Ok(args.first().cloned().unwrap_or(Value::Null))
                        }
                        None => Ok(Value::Null),
                    },
                    None => Ok(Value::Null),
                }
            }
            "insertBefore" => {
                let reference = args.get(1).and_then(unwrap_node);
                match args.first() {
                    Some(a) => match adopt_opt(docs, doc_key, &mut *d, a) {
                        Some(c) => {
                            d.insert_before(node, c, reference);
                            Ok(args.first().cloned().unwrap_or(Value::Null))
                        }
                        None => Ok(Value::Null),
                    },
                    None => Ok(Value::Null),
                }
            }
            "removeChild" => {
                let child = args.first().and_then(unwrap_node);
                if let Some(c) = child { d.remove(c); }
                Ok(args.first().cloned().unwrap_or(Value::Null))
            }
            "insertAdjacentHTML" => {
                let position = args.first().map(|v| v.to_string()).unwrap_or_default();
                let html = args.get(1).map(|v| v.to_string()).unwrap_or_default();
                let frag = swiftforge_html::parse(&html);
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
                            let next = sibs.iter().position(|&c| c == node).and_then(|i| sibs.get(i + 1).copied());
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
            "remove" => { d.remove(node); Ok(Value::Undefined) }
            "append" => {
                for a in &args {
                    let id = adopt_node(docs, doc_key, &mut *d, a);
                    d.append(node, id);
                }
                Ok(Value::Undefined)
            }
            "prepend" => {
                let first = d.node(node).children().first().copied();
                for a in &args {
                    let id = adopt_node(docs, doc_key, &mut *d, a);
                    d.insert_before(node, id, first);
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
                Ok(match d.node(node).attributes().get(&name) { Some(v) => Value::string(v), None => Value::Null })
            }
            "hasAttribute" => {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(Value::Bool(d.node(node).attributes().get(&name).is_some()))
            }
            "removeAttribute" => {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                d.node_mut(node).attributes_mut().remove(&name);
                Ok(Value::Undefined)
            }
            "replaceChildren" => {
                let children: Vec<NodeId> = d.node(node).children().to_vec();
                for c in children { d.remove(c); }
                for a in &args {
                    let id = adopt_node(docs, doc_key, &mut *d, a);
                    d.append(node, id);
                }
                Ok(Value::Undefined)
            }
            "replaceWith" => {
                if let Some(parent) = d.node(node).parent() {
                    let pos = d.node(parent).children().iter().position(|&c| c == node);
                    let refchild = pos.and_then(|p| d.node(parent).children().get(p).copied());
                    for a in &args {
                        let id = adopt_node(docs, doc_key, &mut *d, a);
                        match refchild { Some(r) => d.insert_before(parent, id, Some(r)), None => d.append(parent, id) }
                    }
                    d.remove(node);
                }
                Ok(Value::Undefined)
            }
            "cloneNode" => {
                let deep = args.first().map(|v| v.is_truthy()).unwrap_or(false);
                let kind = d.node(node).kind();
                let cloned = match kind {
                    NodeKind::Element => { let t = d.node(node).tag().unwrap_or("div").to_string(); let c = d.create_element(&t); copy_attrs(&mut *d, node, c); c }
                    NodeKind::Text => { let t = d.node(node).text().unwrap_or("").to_string(); d.create_text(&t) },
                    NodeKind::Comment => { let t = d.node(node).text().unwrap_or("").to_string(); d.create_comment(&t) },
                    NodeKind::Document => d.root(),
                };
                if deep { clone_children(&mut *d, node, cloned); }
                let key = doc_key;
                let dom2 = dom.clone();
                // can't wrap while borrowed; defer
                drop(d);
                return Ok(wrap_node_keyed(&dom2, key, cloned));
            }
            // document methods
            "getElementById" => {
                let id = args.first().map(|v| v.to_string()).unwrap_or_default();
                let root = d.root();
                let found = d.get_element_by_id(root, &id);
                let dom2 = dom.clone();
                drop(d);
                return Ok(match found { Some(nid) => wrap_node_keyed(&dom2, doc_key, nid), None => Value::Null });
            }
            "querySelector" => {
                let sel = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document { d.root() } else { node };
                let m = query_all(&d, scope, &sel);
                let dom2 = dom.clone();
                drop(d);
                return Ok(m.first().map(|&n| wrap_node_keyed(&dom2, doc_key, n)).unwrap_or(Value::Null));
            }
            "querySelectorAll" => {
                let sel = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document { d.root() } else { node };
                let m = query_all(&d, scope, &sel);
                let dom2 = dom.clone();
                drop(d);
                if std::env::var("SF_DEBUG_QSA").is_ok() {
                    eprintln!("QSA sel={:?} matches={}", sel, m.len());
                }
                return Ok(Value::array(m.into_iter().map(|n| wrap_node_keyed(&dom2, doc_key, n)).collect()));
            }
            "getElementsByTagName" => {
                let tag = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document { d.root() } else { node };
                let m: Vec<NodeId> = d.descendants(scope).into_iter().filter(|&id| tag == "*" || d.node(id).tag() == Some(tag.as_str())).collect();
                let dom2 = dom.clone();
                drop(d);
                return Ok(Value::array(m.into_iter().map(|n| wrap_node_keyed(&dom2, doc_key, n)).collect()));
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
            "getBoundingClientRect" => {
                let rect = Value::object();
                for (k, v) in [("x", 0.0), ("y", 0.0), ("top", 0.0), ("left", 0.0), ("right", 0.0), ("bottom", 0.0), ("width", 0.0), ("height", 0.0)] {
                    rect.as_object().borrow_mut().set(k, Value::Number(v));
                }
                Ok(rect)
            }
            "focus" => { Ok(Value::Undefined) }
            "blur" => { Ok(Value::Undefined) }
            "click" => { Ok(Value::Undefined) }
            "getElementsByClassName" => {
                let class = args.first().map(|v| v.to_string()).unwrap_or_default();
                let scope = if d.node(node).kind() == NodeKind::Document { d.root() } else { node };
                let m: Vec<NodeId> = d.descendants(scope).into_iter().filter(|&id| {
                    let cls = d.node(id).attributes().get("class").unwrap_or("");
                    cls.split_ascii_whitespace().any(|c| c == class)
                }).collect();
                let dom2 = dom.clone();
                drop(d);
                return Ok(Value::array(m.into_iter().map(|n| wrap_node_keyed(&dom2, doc_key, n)).collect()));
            }
            "matches" => {
                let sel = args.first().map(|v| v.to_string()).unwrap_or_default();
                let parsed = swiftforge_css::parse_selector(sel.trim());
                let matches = parsed.map(|s| swiftforge_css::matches_selector(&d, &s, node)).unwrap_or(false);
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
                return Ok(result.map(|n| wrap_node_keyed(&dom2, doc_key, n)).unwrap_or(Value::Null));
            }
            "contains" => {
                let other = args.first().and_then(unwrap_node);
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
                                    let node_idx = children.iter().position(|&c| node_ancestors.contains(&c));
                                    let other_idx = children.iter().position(|&c| other_ancestors.contains(&c));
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
                        if let Some(new_c) = args.first().and_then(|a| adopt_opt(docs, doc_key, &mut *d, a)) {
                            d.insert_before(parent, new_c, Some(old_c));
                            d.remove(old_c);
                        }
                    }
                }
                Ok(Value::Undefined)
            }
            _ => Err(swiftforge_js::Error::new(format!("Method '{}' not implemented", method))),
        }
    }
}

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
