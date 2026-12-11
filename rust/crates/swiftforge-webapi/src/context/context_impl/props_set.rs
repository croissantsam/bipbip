use super::super::*;
use super::pump::schedule_hashchange;

pub(super) fn set_prop(ctx: &WebContext, object: &Value, key: &str, value: Value) -> bool {
        // `location.href`/`location.hash` are accessors in a browser, so these
        // writes are URL changes, not plain property writes. The location
        // object is ours, so this is where the request has to start.
        if ctx.is_location(object) {
            // The current URL is the location's own: a frame document resolves
            // against the document it displays, not against the page.
            let current_href = match object {
                Value::Object(o) => o
                    .borrow()
                    .get("href")
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            if key == "href" {
                if std::env::var("SF_DEBUG_URL").is_ok() {
                    eprintln!("LOC-HREF-SET cur={current_href} value={}", value.to_string());
                }
                let base = if current_href.is_empty() {
                    ctx.state.page_url.borrow().clone()
                } else {
                    current_href.clone()
                };
                let resolved = crate::context::absolute_document_url(&resolve_against(
                    &base,
                    &value.to_string(),
                ));
                // A browser shows the new URL straight away; the document itself
                // moves when the embedder loads it.
                if let Value::Object(obj) = object {
                    obj.borrow_mut()
                        .set("href", Value::string(resolved.clone()));
                }
                *ctx.state.pending_navigation.borrow_mut() =
                    Some(NavigationRequest::get(resolved));
                return true;
            }
            // `location.hash = …` keeps the same document: the fragment moves
            // and a `hashchange` task is queued. Hash routers (director,
            // Backbone.history) learn their first route only from that event.
            if key == "hash" {
                let mut fragment = value.to_string();
                if !fragment.is_empty() && !fragment.starts_with('#') {
                    fragment.insert(0, '#');
                }
                let base = match current_href.find('#') {
                    Some(i) => &current_href[..i],
                    None => current_href.as_str(),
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
                            schedule_hashchange(
                                &ctx.state,
                                window,
                                current_href.clone(),
                                new_href,
                            );
                        }
                    }
                }
                return true;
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
        let is_frame = tag == "iframe";

        if is_frame && key == "src" {
            let src = value.to_string();
            // `iframe.src` reflects the attribute, and layout reads the attribute
            // to find the frame's document. A property on the wrapper alone is
            // lost when the wrapper is built again, and the frame then paints an
            // empty box (Speedometer 3.1 sets its test frame this way).
            ctx.dom_handle
                .doc(doc_key)
                .borrow_mut()
                .node_mut(node)
                .attributes_mut()
                .set("src".into(), src.clone());
            object
                .as_object()
                .borrow_mut()
                .set("src", Value::string(src.clone()));
            // schedule frame load as a 0 timer; nested scripts run in frame ctx;
            // onload fires after nested scripts complete.
            let state = ctx.state.clone();
            let obj = object.clone();
            let f = Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
                load_frame(it, &state, &obj, doc_key, node, &src)?;
                Ok(Value::Undefined)
            }))));
            ctx.state.timers.borrow_mut().schedule(0.0, None, f);
            return true;
        }

        // Event handler IDL attributes (`el.onclick = fn`) are listeners a
        // browser keeps for the element itself. The wrapper the page wrote on
        // can be built again later, so the handler goes in the host's list;
        // `null` removes it, as in a browser.
        if key.len() > 2 && key.starts_with("on") {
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
            return true;
        }

        let content_key = matches!(
            key,
            "textContent" | "nodeValue" | "data" | "innerHTML" | "innerText"
        );
        let pre = if content_key {
            let dom = ctx.dom_handle.doc(doc_key);
            let d = dom.borrow();
            Some((
                d.node(node).kind(),
                d.text_content(node),
                d.node(node).children().to_vec(),
                d.node(node).parent(),
            ))
        } else {
            None
        };

        let result = ctx.dom_handle.set(doc_key, node, key, value.clone());

        // Content writes are "replace all": they surface as a `childList`
        // record on elements and a `characterData` record on text nodes.
        if let Some((kind, old_text, old_kids, parent)) = pre {
            let (new_text, new_kids) = {
                let dom = ctx.dom_handle.doc(doc_key);
                let d = dom.borrow();
                (d.text_content(node), d.node(node).children().to_vec())
            };
            if old_text != new_text || old_kids != new_kids {
                let is_text_like = matches!(
                    kind,
                    swiftforge_dom::NodeKind::Text | swiftforge_dom::NodeKind::Comment
                );
                let rec = Value::object();
                rec.as_object()
                    .borrow_mut()
                    .set("attributeName", Value::Null);
                rec.as_object()
                    .borrow_mut()
                    .set("attributeNamespace", Value::Null);

                if is_text_like {
                    let siblings = parent
                        .map(|p| {
                            let dom = ctx.dom_handle.doc(doc_key);
                            let d = dom.borrow();
                            d.node(p).children().to_vec()
                        })
                        .unwrap_or_default();
                    let pos = siblings.iter().position(|k| *k == node);
                    let (prev, next) = match pos {
                        Some(p) => (
                            if p > 0 { Some(siblings[p - 1]) } else { None },
                            if p + 1 < siblings.len() {
                                Some(siblings[p + 1])
                            } else {
                                None
                            },
                        ),
                        None => (None, None),
                    };
                    rec.as_object()
                        .borrow_mut()
                        .set("type", Value::string("characterData"));
                    rec.as_object()
                        .borrow_mut()
                        .set("oldValue", Value::string(old_text));
                    rec.as_object()
                        .borrow_mut()
                        .set("addedNodes", Value::array(Vec::new()));
                    rec.as_object()
                        .borrow_mut()
                        .set("removedNodes", Value::array(Vec::new()));
                    rec.as_object().borrow_mut().set(
                        "previousSibling",
                        prev.map(|k| wrap_node_keyed(&ctx.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                    rec.as_object().borrow_mut().set(
                        "nextSibling",
                        next.map(|k| wrap_node_keyed(&ctx.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                } else {
                    let wrap_all = |ids: &[swiftforge_dom::NodeId]| -> Vec<Value> {
                        ids.iter()
                            .map(|k| wrap_node_keyed(&ctx.dom_handle.doc(doc_key), doc_key, *k))
                            .collect()
                    };
                    // Siblings of the first inserted node (post-mutation), or —
                    // when nothing was inserted — of the first removed one.
                    let (probe_list, probe_ids, _post) = if !new_kids.is_empty() {
                        (&new_kids, &new_kids, true)
                    } else {
                        (&old_kids, &old_kids, false)
                    };
                    let pos = probe_ids
                        .first()
                        .and_then(|id| probe_list.iter().position(|k| k == id));
                    let (prev, next) = match pos {
                        Some(p) => (
                            if p > 0 { Some(probe_list[p - 1]) } else { None },
                            if p + 1 < probe_list.len() {
                                Some(probe_list[p + 1])
                            } else {
                                None
                            },
                        ),
                        None => (None, None),
                    };
                    rec.as_object()
                        .borrow_mut()
                        .set("type", Value::string("childList"));
                    rec.as_object().borrow_mut().set("oldValue", Value::Null);
                    rec.as_object()
                        .borrow_mut()
                        .set("removedNodes", Value::array(wrap_all(&old_kids)));
                    rec.as_object()
                        .borrow_mut()
                        .set("addedNodes", Value::array(wrap_all(&new_kids)));
                    rec.as_object().borrow_mut().set(
                        "previousSibling",
                        prev.map(|k| wrap_node_keyed(&ctx.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                    rec.as_object().borrow_mut().set(
                        "nextSibling",
                        next.map(|k| wrap_node_keyed(&ctx.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                }

                rec.as_object().borrow_mut().set("target", object.clone());

                // Ancestors of the record target, for `subtree` matching.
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
                rec.as_object()
                    .borrow_mut()
                    .set("ancestors", Value::array(anc));
                swiftforge_js::notify_mutation(ctx.state.page_id as usize, rec);
            }
        }
        result
    }
