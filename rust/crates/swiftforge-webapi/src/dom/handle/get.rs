//! Property reads on a DOM node wrapper, routed to a document.

use super::*;

impl DOMHandle {
    /// Get a property on a DOM node wrapper. Routes to `doc_key`.
    pub fn get(&self, doc_key: usize, node: NodeId, key: &str) -> Option<Value> {
        let dom = self.doc(doc_key);
        // A `<video>`/`<audio>` element answers its own properties and methods
        // (`currentTime`, `duration`, `play`, …). Asked before the document is
        // borrowed, because loading a source needs the document handle.
        if crate::media::element::is_media_key(key) {
            if let Some(value) = crate::media::element::element_property(&dom, node, key) {
                return Some(value);
            }
            if let Some(method) = crate::media::element::method_fn(&dom, node, key) {
                return Some(method);
            }
        }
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
            "attributes" if is_element => Some(attr_node::attributes_map(&d, node)),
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
            // `document.activeElement`: the focused element, else the body, as
            // a browser answers. A frame reads its own document's focus.
            "activeElement" if is_doc => Some(match focus::focused_in(doc_key)
                .filter(|&id| id != node && (id.0 as usize) < d.node_count())
            {
                Some(id) => wrap_node_keyed(&dom, doc_key, id),
                _ => d
                    .descendants(d.root())
                    .into_iter()
                    .find(|&id| d.node(id).tag() == Some("body"))
                    .map(|id| wrap_node_keyed(&dom, doc_key, id))
                    .unwrap_or(Value::Null),
            }),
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
            "hasFocus" if is_doc => Some(make_method(
                dom.clone(),
                doc_key,
                node,
                "hasFocus".to_string(),
            )),
            // The inert document jQuery parses HTML strings in; its body is
            // built in `dom::html_document`.
            "implementation" if is_doc => {
                let docs = self.docs.clone();
                let implementation = Value::object();
                set_method(
                    &implementation,
                    "createHTMLDocument",
                    move |_i, _t, args| {
                        let title = args.first().map(|v| v.to_string()).unwrap_or_default();
                        Ok(create_html_document(&docs, &title))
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
}
