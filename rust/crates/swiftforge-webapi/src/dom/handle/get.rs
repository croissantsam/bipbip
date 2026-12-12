//! Property reads on a DOM node wrapper, routed to a document.
//!
//! The `get` entry point only decides the order in which the families answer;
//! each family (a node's own facets, its children, its siblings, the attributes
//! it mirrors, the document's own members, the method tables) lives in its own
//! function below.

use super::*;

use swiftforge_dom::Node;

impl DOMHandle {
    /// Get a property on a DOM node wrapper. Routes to `doc_key`.
    pub fn get(&self, doc_key: usize, node: NodeId, key: &str) -> Option<Value> {
        let dom = self.doc(doc_key);
        // A `<video>`/`<audio>` element answers its own properties and methods
        // (`currentTime`, `duration`, `play`, …). Asked before the document is
        // borrowed, because loading a source needs the document handle.
        if let Some(value) = media_property(&dom, node, key) {
            return Some(value);
        }
        let d = dom.borrow();
        let n = d.node(node);
        let is_doc = n.kind() == NodeKind::Document;
        let is_element = n.kind() == NodeKind::Element;
        let methods = MethodTable {
            docs: &self.docs,
            canvases: &self.canvases,
            dom: &dom,
            doc_key,
            node,
        };

        if let Some(v) = node_facet(&d, node, n, key, is_doc) {
            return Some(v);
        }
        if let Some(v) = child_facet(&d, &dom, doc_key, n, key) {
            return Some(v);
        }
        if let Some(v) = sibling_facet(&d, &dom, doc_key, node, n, key) {
            return Some(v);
        }
        if let Some(v) = mirror_facet(&d, &dom, doc_key, node, key, is_doc) {
            return Some(v);
        }
        if is_doc {
            if let Some(v) = document_facet(&d, &dom, &self.docs, doc_key, node, key) {
                return Some(v);
            }
        }
        if is_element {
            if let Some(name) = find_method(ELEMENT_METHODS, key) {
                return Some(methods.value(name));
            }
        }
        if is_doc {
            if let Some(name) = find_method(DOCUMENT_METHODS, key) {
                return Some(methods.value(name));
            }
        }
        None
    }
}

/// The methods a node wrapper answers by calling back into the document. The
/// closure is built once per name, and the table below names the ones a browser
/// puts on `Element.prototype` and on `Document.prototype`.
struct MethodTable<'a> {
    docs: &'a DocRegistry,
    canvases: &'a SharedCanvases,
    dom: &'a SharedDom,
    doc_key: usize,
    node: NodeId,
}

impl MethodTable<'_> {
    fn value(&self, method: &str) -> Value {
        let dom2 = self.dom.clone();
        let docs = self.docs.clone();
        let canvases = self.canvases.clone();
        let key = self.doc_key;
        let node_id = self.node;
        let method = method.to_string();
        Value::Function(Rc::new(Function::Native(Box::new(
            move |interp, _this, args| {
                DOMHandle::call_static(
                    &docs, &canvases, &dom2, key, node_id, &method, args, interp,
                )
            },
        ))))
    }
}

const DOCUMENT_METHODS: &[&str] = &[
    "querySelector",
    "querySelectorAll",
    "getElementById",
    "getElementsByTagName",
    "getElementsByClassName",
    "createElement",
    "createTextNode",
    "createDocumentFragment",
    "createComment",
    "createElementNS",
    "hasFocus",
    "execCommand",
];

const ELEMENT_METHODS: &[&str] = &[
    "setSelectionRange",
    "querySelector",
    "querySelectorAll",
    "getElementsByTagName",
    "getElementsByClassName",
    "matches",
    "closest",
    "contains",
    "compareDocumentPosition",
    "focus",
    "blur",
    "click",
    "showModal",
    "show",
    "close",
    "getBoundingClientRect",
    "getContext",
    "toDataURL",
    "setAttribute",
    "getAttribute",
    "hasAttribute",
    "hasAttributes",
    "getAttributeNames",
    "removeAttribute",
    "insertBefore",
    "insertAdjacentHTML",
    "appendChild",
    "removeChild",
    "replaceChild",
    "append",
    "prepend",
    "replaceChildren",
    "replaceWith",
    "cloneNode",
    "remove",
];

/// String IDL attributes that reflect their content attribute and default to
/// `""` per the HTML spec, rather than `undefined`: React's hydration reads
/// e.g. `link.rel.toLowerCase()`.
const REFLECTED_ATTRIBUTES: &[(&str, &str)] = &[
    ("rel", "rel"),
    ("media", "media"),
    ("as", "as"),
    ("type", "type"),
    ("charset", "charset"),
    ("crossOrigin", "crossorigin"),
    ("integrity", "integrity"),
    ("referrerPolicy", "referrerpolicy"),
    ("target", "target"),
    ("alt", "alt"),
    ("id", "id"),
    ("className", "class"),
    ("value", "value"),
    ("src", "src"),
    ("href", "href"),
];

fn find_method<'a>(table: &[&'a str], key: &str) -> Option<&'a str> {
    table.iter().copied().find(|m| *m == key)
}

fn media_property(dom: &SharedDom, node: NodeId, key: &str) -> Option<Value> {
    if swiftforge_media::is_media_key(key) {
        if let Some(value) = swiftforge_media::element_property(dom, node, key) {
            return Some(value);
        }
        if let Some(value) = swiftforge_media::method_fn(dom, node, key) {
            return Some(value);
        }
    }
    // `captureStream()` is the capture family: the stream takes the element's
    // picture, and the element never learns that it was captured. Only a
    // `<video>` has a picture to give; an `<audio>` keeps the name absent.
    if key == "captureStream" && dom.borrow().node(node).tag() == Some("video") {
        return Some(crate::capture::capture_stream_method(dom, node));
    }
    None
}

/// What a node is: its type, names and its own text.
fn node_facet(d: &Document, node: NodeId, n: &Node, key: &str, is_doc: bool) -> Option<Value> {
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
        // `localName` is the tag in its own case, without a namespace prefix:
        // custom-element upgrades match it against their registry.
        "localName" => n.tag().map(|t| Value::string(t.to_ascii_lowercase())),
        "nodeValue" => n
            .text()
            .or_else(|| n.comment_text())
            .map(|t| Value::string(t))
            .or(if is_doc { Some(Value::Null) } else { None })
            .or(Some(Value::Null)),
        // A comment keeps its text in the comment slot; lit-html reads
        // `node.data` to match its marker comments.
        "data" if matches!(n.kind(), NodeKind::Text | NodeKind::Comment) => Some(Value::string(
            n.text().or_else(|| n.comment_text()).unwrap_or(""),
        )),
        _ => None,
    }
}

fn child_facet(d: &Document, dom: &SharedDom, doc_key: usize, n: &Node, key: &str) -> Option<Value> {
    let wrap = |id: NodeId| wrap_node_keyed(dom, doc_key, id);
    match key {
        "children" => {
            let arr: Vec<Value> = n
                .children()
                .iter()
                .filter(|&&c| d.node(c).kind() == NodeKind::Element)
                .map(|&c| wrap(c))
                .collect();
            Some(Value::array(arr))
        }
        "childNodes" => {
            let arr: Vec<Value> = n.children().iter().map(|&c| wrap(c)).collect();
            Some(Value::array(arr))
        }
        "firstChild" => Some(match n.children().first() {
            Some(&c) => wrap(c),
            None => Value::Null,
        }),
        "lastChild" => Some(match n.children().last() {
            Some(&c) => wrap(c),
            None => Value::Null,
        }),
        "firstElementChild" => Some(
            n.children()
                .iter()
                .find(|&&c| d.node(c).kind() == NodeKind::Element)
                .map(|&c| wrap(c))
                .unwrap_or(Value::Null),
        ),
        "lastElementChild" => Some(
            n.children()
                .iter()
                .rev()
                .find(|&&c| d.node(c).kind() == NodeKind::Element)
                .map(|&c| wrap(c))
                .unwrap_or(Value::Null),
        ),
        _ => None,
    }
}

fn sibling_facet(
    d: &Document,
    dom: &SharedDom,
    doc_key: usize,
    node: NodeId,
    n: &Node,
    key: &str,
) -> Option<Value> {
    let wrap = |id: NodeId| wrap_node_keyed(dom, doc_key, id);
    let sibs = || {
        n.parent()
            .map(|p| d.node(p).children().to_vec())
            .unwrap_or_default()
    };
    match key {
        "parentNode" => Some(n.parent().map(wrap).unwrap_or(Value::Null)),
        "parentElement" => Some(
            n.parent()
                .filter(|&p| d.node(p).kind() == NodeKind::Element)
                .map(wrap)
                .unwrap_or(Value::Null),
        ),
        "nextSibling" => {
            let list = sibs();
            let pos = list.iter().position(|&c| c == node);
            Some(
                pos.and_then(|i| list.get(i + 1))
                    .map(|&c| wrap(c))
                    .unwrap_or(Value::Null),
            )
        }
        "previousSibling" => {
            let list = sibs();
            let pos = list.iter().position(|&c| c == node);
            Some(
                pos.and_then(|i| i.checked_sub(1))
                    .and_then(|i| list.get(i))
                    .map(|&c| wrap(c))
                    .unwrap_or(Value::Null),
            )
        }
        "nextElementSibling" => {
            let list = sibs();
            let pos = list.iter().position(|&c| c == node);
            Some(
                pos.and_then(|i| list.get(i + 1..))
                    .and_then(|rest| {
                        rest.iter()
                            .copied()
                            .find(|&c| d.node(c).kind() == NodeKind::Element)
                    })
                    .map(wrap)
                    .unwrap_or(Value::Null),
            )
        }
        "previousElementSibling" => {
            let list = sibs();
            let pos = list.iter().position(|&c| c == node);
            Some(
                pos.and_then(|i| list.get(..i))
                    .and_then(|prev| {
                        prev.iter()
                            .copied()
                            .rev()
                            .find(|&c| d.node(c).kind() == NodeKind::Element)
                    })
                    .map(wrap)
                    .unwrap_or(Value::Null),
            )
        }
        _ => None,
    }
}

/// The attributes a node mirrors as properties, and the maps it answers as
/// objects (`classList`, `style`, `dataset`, `attributes`).
fn mirror_facet(
    d: &Document,
    dom: &SharedDom,
    doc_key: usize,
    node: NodeId,
    key: &str,
    is_doc: bool,
) -> Option<Value> {
    // A text control answers its own value and its own selection, which is the
    // selection of its text, not the document's `Selection`.
    if swiftforge_editing::is_text_control(d, node) {
        let value = swiftforge_editing::control_value(d, node);
        let len = swiftforge_editing::utf16_len(&value);
        let (start, end, direction) = swiftforge_editing::control_selection(doc_key, node, len);
        match key {
            "value" => return Some(Value::string(value)),
            "selectionStart" => return Some(Value::Number(start as f64)),
            "selectionEnd" => return Some(Value::Number(end as f64)),
            "selectionDirection" => return Some(Value::string(direction)),
            _ => {}
        }
    }
    // `contenteditable` is inherited through the tree; the property reports the
    // attribute, `isContentEditable` the computed answer.
    if key == "contentEditable" && d.node(node).kind() == NodeKind::Element {
        return Some(Value::string(swiftforge_editing::contenteditable_value(
            d, node,
        )));
    }
    if key == "isContentEditable" && d.node(node).kind() == NodeKind::Element {
        return Some(Value::Bool(
            swiftforge_editing::editable_root(d, node).is_some(),
        ));
    }
    match key {
        "classList" => Some(class_list_value(dom, doc_key, node)),
        // `NamedNodeMap`: `.length` plus indexed `Attr` entries
        // (`{name, value}`), which is how a custom-element upgrade copies an
        // element's attributes onto its replacement element.
        "attributes" if d.node(node).kind() == NodeKind::Element => {
            Some(attr_node::attributes_map(d, node))
        }
        "style" => Some(style_value(dom, doc_key, node)),
        "dataset" => Some(dataset_value(d, node)),
        // The document's title is its `<title>` element's text; an element's
        // title is its `title` attribute.
        "title" if is_doc => Some(Value::string(d.title())),
        "title" => Some(Value::string(attr(d, node, "title"))),
        // `popover` reflects its attribute: absent answers `null`, and an
        // empty value the `auto` keyword the parser defaults to.
        "popover" if d.node(node).kind() == NodeKind::Element => {
            Some(match d.node(node).attributes().get("popover") {
                None => Value::Null,
                Some("") => Value::string("auto"),
                Some(v) => Value::string(v),
            })
        }
        // A `<dialog>` is open while its `open` attribute is there.
        "open" if d.node(node).tag() == Some("dialog") => {
            Some(Value::Bool(d.node(node).attributes().get("open").is_some()))
        }
        "checked" => Some(Value::Bool(
            attr(d, node, "checked") == "true"
                || d.node(node).attributes().get("checked").is_some()
                    && attr(d, node, "checked") != "false",
        )),
        "innerHTML" => Some(Value::string(inner_html(d, node))),
        "outerHTML" => Some(Value::string(outer_html(d, node))),
        "length" => Some(Value::Number(d.node(node).children().len() as f64)),
        _ => REFLECTED_ATTRIBUTES
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, attribute)| Value::string(attr(d, node, attribute))),
    }
}

/// `data-*` attributes as camel-cased properties.
fn dataset_value(d: &Document, node: NodeId) -> Value {
    let o = Value::object();
    for (k, v) in d.node(node).attributes().iter() {
        if let Some(rest) = k.strip_prefix("data-") {
            let camel = camelize(rest);
            o.as_object()
                .borrow_mut()
                .set(&camel, Value::string(v.to_string()));
        }
    }
    o
}

/// The members only a document answers.
fn document_facet(
    d: &Document,
    dom: &SharedDom,
    docs: &DocRegistry,
    doc_key: usize,
    node: NodeId,
    key: &str,
) -> Option<Value> {
    match key {
        "implementation" => Some(implementation_value(docs)),
        "cookie" => Some(Value::string(cookie(d, node))),
        "document" => Some(wrap_node_keyed(dom, doc_key, d.root())),
        "fonts" => Some(fonts_value()),
        // `document.activeElement`: the focused element, else the body, as a
        // browser answers. A frame reads its own document's focus.
        "activeElement" => Some(match focus::focused_in(doc_key)
            .filter(|&id| id != node && (id.0 as usize) < d.node_count())
        {
            Some(id) => wrap_node_keyed(dom, doc_key, id),
            _ => d
                .descendants(d.root())
                .into_iter()
                .find(|&id| d.node(id).tag() == Some("body"))
                .map(|id| wrap_node_keyed(dom, doc_key, id))
                .unwrap_or(Value::Null),
        }),
        _ => None,
    }
}

/// The inert `document.implementation` object jQuery asks for.
fn implementation_value(docs: &DocRegistry) -> Value {
    let docs = docs.clone();
    let implementation = Value::object();
    set_method(
        &implementation,
        "createHTMLDocument",
        move |_i, _t, args| {
            let title = args.first().map(|v| v.to_string()).unwrap_or_default();
            Ok(create_html_document(&docs, &title))
        },
    );
    implementation
}
