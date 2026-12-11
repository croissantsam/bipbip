use super::super::*;
use super::pump::schedule_hashchange;

/// A property write on a DOM node wrapper (or on the `location` object).
///
/// A write can be a navigation, a listener registration, or a DOM change that
/// must be described to a `MutationObserver`; each family has its own helper,
/// in the order a browser resolves them.
pub(super) fn set_prop(ctx: &WebContext, object: &Value, key: &str, value: Value) -> bool {
    if ctx.is_location(object) {
        if let Some(done) = set_location(ctx, object, key, &value) {
            return done;
        }
    }
    let node = match unwrap_node(object) {
        Some(n) => n,
        None => return false,
    };
    let doc_key = unwrap_doc_key(object);
    let tag = ctx
        .dom_handle
        .doc(doc_key)
        .borrow()
        .node(node)
        .tag()
        .unwrap_or("")
        .to_string();

    if tag == "iframe" && key == "src" {
        set_frame_src(ctx, object, doc_key, node, &value.to_string());
        return true;
    }

    // Event handler IDL attributes (`el.onclick = fn`) are listeners a browser
    // keeps for the element itself. The wrapper the page wrote on can be built
    // again later, so the handler goes in the host's list; `null` removes it.
    if key.len() > 2 && key.starts_with("on") {
        set_handler_prop(ctx, doc_key, node, key, value);
        return true;
    }

    set_dom_property(ctx, object, doc_key, node, key, value)
}

/// `location.href` and `location.hash` are accessors in a browser, so these
/// writes are URL changes, not plain property writes. `None` means the key is
/// not a location accessor.
fn set_location(ctx: &WebContext, object: &Value, key: &str, value: &Value) -> Option<bool> {
    // The current URL is the location's own: a frame document resolves against
    // the document it displays, not against the page.
    let current_href = match object {
        Value::Object(o) => o
            .borrow()
            .get("href")
            .map(|v| v.to_string())
            .unwrap_or_default(),
        _ => String::new(),
    };
    match key {
        "href" => Some(set_location_href(ctx, object, &current_href, value)),
        "hash" => Some(set_location_hash(ctx, object, &current_href, value)),
        _ => None,
    }
}

fn set_location_href(
    ctx: &WebContext,
    object: &Value,
    current_href: &str,
    value: &Value,
) -> bool {
    if std::env::var("SF_DEBUG_URL").is_ok() {
        eprintln!("LOC-HREF-SET cur={current_href} value={}", value.to_string());
    }
    let base = if current_href.is_empty() {
        ctx.state.page_url.borrow().clone()
    } else {
        current_href.to_string()
    };
    let resolved = crate::context::absolute_document_url(&resolve_against(
        &base,
        &value.to_string(),
    ));
    // A browser shows the new URL straight away; the document itself moves
    // when the embedder loads it.
    if let Value::Object(obj) = object {
        obj.borrow_mut()
            .set("href", Value::string(resolved.clone()));
    }
    *ctx.state.pending_navigation.borrow_mut() = Some(NavigationRequest::get(resolved));
    true
}

/// `location.hash = …` keeps the same document: the fragment moves and a
/// `hashchange` task is queued. Hash routers (director, Backbone.history)
/// learn their first route only from that event.
fn set_location_hash(
    ctx: &WebContext,
    object: &Value,
    current_href: &str,
    value: &Value,
) -> bool {
    let mut fragment = value.to_string();
    if !fragment.is_empty() && !fragment.starts_with('#') {
        fragment.insert(0, '#');
    }
    let base = match current_href.find('#') {
        Some(i) => &current_href[..i],
        None => current_href,
    };
    let new_href = format!("{base}{fragment}");
    if new_href != current_href {
        if let Value::Object(obj) = object {
            let mut b = obj.borrow_mut();
            b.set("hash", Value::string(fragment));
            b.set("href", Value::string(new_href.clone()));
        }
        if let Value::Object(obj) = object {
            let window = obj.borrow().get("__window").cloned();
            if let Some(window) = window {
                schedule_hashchange(&ctx.state, window, current_href.to_string(), new_href);
            }
        }
    }
    true
}

/// `iframe.src` reflects the attribute, and layout reads the attribute to find
/// the frame's document. A property on the wrapper alone is lost when the
/// wrapper is built again, and the frame then paints an empty box
/// (Speedometer 3.1 sets its test frame this way).
fn set_frame_src(ctx: &WebContext, object: &Value, doc_key: usize, node: NodeId, src: &str) {
    ctx.dom_handle
        .doc(doc_key)
        .borrow_mut()
        .node_mut(node)
        .attributes_mut()
        .set("src".into(), src.to_string());
    object
        .as_object()
        .borrow_mut()
        .set("src", Value::string(src.to_string()));
    // Schedule the frame load as a 0 timer; nested scripts run in the frame's
    // context, and `onload` fires after the nested scripts complete.
    let state = ctx.state.clone();
    let obj = object.clone();
    let src = src.to_string();
    let f = Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
        load_frame(it, &state, &obj, doc_key, node, &src)?;
        Ok(Value::Undefined)
    }))));
    ctx.state.timers.borrow_mut().schedule(0.0, None, f);
}

fn set_handler_prop(
    ctx: &WebContext,
    doc_key: usize,
    node: NodeId,
    key: &str,
    value: Value,
) {
    let event_type = key[2..].to_string();
    let mut props = ctx.state.handler_props.borrow_mut();
    props.retain(|h| {
        !(h.doc_key == doc_key && h.node == node && h.event_type == event_type)
    });
    if matches!(value, Value::Function(_)) {
        props.push(crate::event::HandlerProp {
            id: crate::event::next_listener_id(),
            doc_key,
            node,
            event_type,
            callback: value,
        });
    }
}

/// The node state a content write must describe to a `MutationObserver`, taken
/// before the write.
struct ContentBefore {
    kind: swiftforge_dom::NodeKind,
    text: String,
    kids: Vec<swiftforge_dom::NodeId>,
    parent: Option<swiftforge_dom::NodeId>,
}

fn capture_content(ctx: &WebContext, doc_key: usize, node: NodeId) -> ContentBefore {
    let dom = ctx.dom_handle.doc(doc_key);
    let d = dom.borrow();
    ContentBefore {
        kind: d.node(node).kind(),
        text: d.text_content(node),
        kids: d.node(node).children().to_vec(),
        parent: d.node(node).parent(),
    }
}

fn set_dom_property(
    ctx: &WebContext,
    object: &Value,
    doc_key: usize,
    node: NodeId,
    key: &str,
    value: Value,
) -> bool {
    let content_key = matches!(
        key,
        "textContent" | "nodeValue" | "data" | "innerHTML" | "innerText"
    );
    let before = if content_key {
        Some(capture_content(ctx, doc_key, node))
    } else {
        None
    };

    let result = ctx.dom_handle.set(doc_key, node, key, value.clone());

    if let Some(before) = before {
        notify_content_write(ctx, object, doc_key, node, before);
    }
    result
}

/// Content writes are "replace all": they surface as a `childList` record on
/// elements and a `characterData` record on text nodes.
fn notify_content_write(
    ctx: &WebContext,
    object: &Value,
    doc_key: usize,
    node: NodeId,
    before: ContentBefore,
) {
    let (new_text, new_kids) = {
        let dom = ctx.dom_handle.doc(doc_key);
        let d = dom.borrow();
        (d.text_content(node), d.node(node).children().to_vec())
    };
    if before.text == new_text && before.kids == new_kids {
        return;
    }
    let is_text_like = matches!(
        before.kind,
        swiftforge_dom::NodeKind::Text | swiftforge_dom::NodeKind::Comment
    );
    let rec = if is_text_like {
        character_data_record(ctx, doc_key, node, &before)
    } else {
        child_list_record(ctx, doc_key, &before, &new_kids)
    };
    rec.as_object()
        .borrow_mut()
        .set("target", object.clone());
    rec.as_object()
        .borrow_mut()
        .set("ancestors", ancestors_of(ctx, doc_key, node));
    swiftforge_js::notify_mutation(ctx.state.page_id as usize, rec);
}

fn character_data_record(
    ctx: &WebContext,
    doc_key: usize,
    node: NodeId,
    before: &ContentBefore,
) -> Value {
    let rec = Value::object();
    rec.as_object()
        .borrow_mut()
        .set("attributeName", Value::Null);
    rec.as_object()
        .borrow_mut()
        .set("attributeNamespace", Value::Null);
    let siblings = before
        .parent
        .map(|p| {
            let dom = ctx.dom_handle.doc(doc_key);
            let d = dom.borrow();
            d.node(p).children().to_vec()
        })
        .unwrap_or_default();
    let pos = siblings.iter().position(|k| *k == node);
    let (prev, next) = neighbours(&siblings, pos);
    {
        let mut b = rec.as_object().borrow_mut();
        b.set("type", Value::string("characterData"));
        b.set("oldValue", Value::string(before.text.clone()));
        b.set("addedNodes", Value::array(Vec::new()));
        b.set("removedNodes", Value::array(Vec::new()));
        b.set("previousSibling", wrap_or_null(ctx, doc_key, prev));
        b.set("nextSibling", wrap_or_null(ctx, doc_key, next));
    }
    rec
}

/// Siblings of the first inserted node (post-mutation), or — when nothing was
/// inserted — of the first removed one.
fn child_list_record(
    ctx: &WebContext,
    doc_key: usize,
    before: &ContentBefore,
    new_kids: &[swiftforge_dom::NodeId],
) -> Value {
    let rec = Value::object();
    rec.as_object()
        .borrow_mut()
        .set("attributeName", Value::Null);
    rec.as_object()
        .borrow_mut()
        .set("attributeNamespace", Value::Null);
    let (probe, _post) = if new_kids.is_empty() {
        (before.kids.as_slice(), false)
    } else {
        (new_kids, true)
    };
    let pos = probe.first().and_then(|id| probe.iter().position(|k| k == id));
    let (prev, next) = neighbours(probe, pos);
    {
        let mut b = rec.as_object().borrow_mut();
        b.set("type", Value::string("childList"));
        b.set("oldValue", Value::Null);
        b.set("removedNodes", Value::array(wrap_all(ctx, doc_key, &before.kids)));
        b.set("addedNodes", Value::array(wrap_all(ctx, doc_key, new_kids)));
        b.set("previousSibling", wrap_or_null(ctx, doc_key, prev));
        b.set("nextSibling", wrap_or_null(ctx, doc_key, next));
    }
    rec
}

fn neighbours(
    list: &[swiftforge_dom::NodeId],
    pos: Option<usize>,
) -> (
    Option<swiftforge_dom::NodeId>,
    Option<swiftforge_dom::NodeId>,
) {
    match pos {
        Some(p) => (
            if p > 0 { Some(list[p - 1]) } else { None },
            if p + 1 < list.len() {
                Some(list[p + 1])
            } else {
                None
            },
        ),
        None => (None, None),
    }
}

fn wrap_all(
    ctx: &WebContext,
    doc_key: usize,
    ids: &[swiftforge_dom::NodeId],
) -> Vec<Value> {
    ids.iter()
        .map(|k| wrap_node_keyed(&ctx.dom_handle.doc(doc_key), doc_key, *k))
        .collect()
}

fn wrap_or_null(
    ctx: &WebContext,
    doc_key: usize,
    id: Option<swiftforge_dom::NodeId>,
) -> Value {
    id.map(|k| wrap_node_keyed(&ctx.dom_handle.doc(doc_key), doc_key, k))
        .unwrap_or(Value::Null)
}

/// Ancestors of the record target, for `subtree` matching.
fn ancestors_of(ctx: &WebContext, doc_key: usize, node: NodeId) -> Value {
    let mut anc: Vec<Value> = Vec::new();
    {
        let dom = ctx.dom_handle.doc(doc_key);
        let d = dom.borrow();
        let mut cur = d.node(node).parent();
        while let Some(p) = cur {
            anc.push(Value::Number(p.0 as f64));
            cur = d.node(p).parent();
        }
    }
    Value::array(anc)
}
