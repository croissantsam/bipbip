//! The two call entry points: `call_static` for native closures and `call`
//! for a method reached through the wrapper.

use super::*;

impl DOMHandle {
    /// Static call helper for use in native function closures.
    pub fn call_static(
        docs: &DocRegistry,
        canvases: &SharedCanvases,
        dom: &SharedDom,
        doc_key: usize,
        node: NodeId,
        method: &str,
        args: Vec<Value>,
        interp: &mut dyn swiftforge_js::NativeHost,
    ) -> swiftforge_js::Result<Value> {
        // `document.execCommand` edits the focused `contenteditable` host and
        // fires its own `beforeinput`/`input`, which needs the interpreter, so
        // it is served here rather than through `call_impl`.
        if method == "execCommand" {
            let command = args.first().map(|v| v.to_string()).unwrap_or_default();
            let value = args.get(2).map(|v| v.to_string()).unwrap_or_default();
            let target = crate::dom::focus::focused_in(doc_key).unwrap_or(node);
            let events = dom.clone();
            let mut dispatch = |event: &str, fields: &[(&str, &str)]| {
                if let Some(focused) = crate::dom::focus::focused_in(doc_key) {
                    crate::event::dispatch_dom_event_with(
                        interp,
                        &events,
                        focused,
                        event,
                        fields,
                    );
                }
            };
            let done = swiftforge_editing::exec_command(
                dom, doc_key, target, &command, &value, &mut dispatch,
            );
            return Ok(Value::Bool(done));
        }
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
        // Only the method itself is DOM time: the insertion listeners below run
        // page script, which the page attributes to script, not to the DOM.
        let result = {
            let _clock = crate::timing::DomClock::start();
            Self::call_impl(d, docs, canvases, doc_key, node, method, args, dom.clone())
        };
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
        let _clock = crate::timing::DomClock::start();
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
}
