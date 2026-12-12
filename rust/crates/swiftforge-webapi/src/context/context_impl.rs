use super::*;
use pump::next_loop_callback;

mod animations;
mod methods;
mod props_get;
mod props_set;
mod pump;

impl Context for WebContext {
    fn page_identity(&self) -> usize {
        self.state.page_id as usize
    }

    fn get_global(&self, name: &str) -> Option<Value> {
        // A browser's global object *is* `window`, so a script that assigns
        // `window.Foo = …` (a UMD bundle publishing its global, a page setting
        // a global from an inline handler) can read `Foo` bare afterwards.
        // Lexical scopes are consulted first, so a local binding still shadows
        // this fallback.
        let window = self.active_window();
        if let Value::Object(o) = &window {
            if let Some(v) = o.borrow().get(name) {
                return Some(v.clone());
            }
        }
        None
    }

    fn global_scope_for(&self, window: &Value) -> Option<swiftforge_js::runtime::Env> {
        for f in self.state.frames.borrow().values() {
            if values_match(&f.window, window) {
                return f.globals.clone();
            }
        }
        None
    }

    fn has_prop(&self, object: &Value, key: &str) -> bool {
        // Every HTML node (the document included) has the `on*` event handler
        // IDL attributes even when no handler is set: `"oninput" in document`
        // is true in a browser, and React picks its real input-event path from
        // that test instead of the legacy polyfill.
        let is_handler = key.len() > 2
            && key.starts_with("on")
            && key[2..].chars().all(|c| c.is_ascii_lowercase());
        if !is_handler {
            return false;
        }
        unwrap_node(object).is_some() || values_match(&self.active_window(), object)
    }


    fn get_prop(&self, object: &Value, key: &str) -> Option<Value> {
        // A plain JS object answers here too, and must not pay a clock: only a
        // DOM node's member read is DOM work (ADR 0050, step 0).
        if !crate::timing::enabled() || unwrap_node(object).is_none() {
            return props_get::get_prop(self, object, key);
        }
        let _clock = crate::timing::DomClock::start();
        props_get::get_prop(self, object, key)
    }

    fn set_prop(&self, object: &Value, key: &str, value: Value) -> bool {
        if !crate::timing::enabled() || unwrap_node(object).is_none() {
            return props_set::set_prop(self, object, key, value);
        }
        let _clock = crate::timing::DomClock::start();
        props_set::set_prop(self, object, key, value)
    }

    fn call_method(
        &self,
        this: &Value,
        method: &str,
        args: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        if !crate::timing::enabled() || unwrap_node(this).is_none() {
            return methods::call_method(self, this, method, args);
        }
        let _clock = crate::timing::DomClock::start();
        methods::call_method(self, this, method, args)
    }

    fn event_path(&self, node: &Value) -> Vec<Value> {
        let Some(nid) = unwrap_node(node) else {
            return vec![node.clone()];
        };
        let doc_key = unwrap_doc_key(node);
        let dom = self.dom_handle.doc(doc_key);
        let mut path = vec![node.clone()];
        {
            let d = dom.borrow();
            let mut cur = d.node(nid).parent();
            while let Some(p) = cur {
                path.push(wrap_node_keyed(&dom, doc_key, p));
                cur = d.node(p).parent();
            }
        }
        path
    }

    fn node_listeners(&self, node: &Value, event_type: &str) -> Vec<swiftforge_js::ListenerSpec> {
        let Some(nid) = unwrap_node(node) else {
            return Vec::new();
        };
        let doc_key = unwrap_doc_key(node);
        let mut specs: Vec<swiftforge_js::ListenerSpec> = self
            .state
            .handlers
            .borrow()
            .iter()
            .filter(|h| {
                h.doc_key == doc_key && h.node == nid && h.event_type == event_type
            })
            .map(|h| swiftforge_js::ListenerSpec {
                id: h.id,
                callback: h.callback.clone(),
                capture: h.capture,
                once: h.once,
                passive: h.passive,
            })
            .collect();
        // A handler attribute is a bubble-phase listener without options, and a
        // browser runs it after the `addEventListener` ones: append it.
        for h in self
            .state
            .handler_props
            .borrow()
            .iter()
            .filter(|h| h.doc_key == doc_key && h.node == nid && h.event_type == event_type)
        {
            specs.push(swiftforge_js::ListenerSpec {
                id: h.id,
                callback: h.callback.clone(),
                capture: false,
                once: false,
                passive: false,
            });
        }
        specs
    }

    fn remove_listener(&self, id: u64) {
        self.state.handlers.borrow_mut().retain(|h| h.id != id);
    }

    fn make_event(&self, type_: &str, bubbles: bool, cancelable: bool) -> Option<Value> {
        let ev = crate::context::make_event(type_, &Value::Undefined, "Event");
        if let Value::Object(o) = &ev {
            let mut b = o.borrow_mut();
            b.set("bubbles", Value::Bool(bubbles));
            b.set("cancelable", Value::Bool(cancelable));
            // The host raises this one, so the page may trust it.
            b.set("isTrusted", Value::Bool(true));
        }
        Some(ev)
    }


    fn get_original_name(&self, module_url: &str, offset: usize) -> Option<String> {
        let sm = self.state.sourcemaps.borrow().get(module_url).cloned()?;
        let src = self.get_module_source(module_url)?;
        // byte offset -> (0-based line, 0-based column)
        let mut line = 0usize;
        let mut col = 0usize;
        for (i, c) in src.char_indices() {
            if i >= offset {
                break;
            }
            if c == '\n' {
                line += 1;
                col = 0;
            } else {
                col += c.len_utf8();
            }
        }
        sm.original_name(line, col).map(|s| s.to_string())
    }

    fn get_module_source(&self, spec: &str) -> Option<String> {
        if let Some(src) = self.state.modules.borrow().get(spec) {
            return Some(src.clone());
        }
        // On-demand fetch (dynamic import of an absolute http(s) URL).
        if let Some(f) = self.state.fetcher.borrow().clone() {
            if spec.starts_with("http") {
                if let Ok(r) = f.fetch(spec, swiftforge_net::RedirectPolicy::default()) {
                    let src = r.into_resource().text();
                    self.state
                        .modules
                        .borrow_mut()
                        .insert(spec.to_string(), src.clone());
                    return Some(src);
                }
            }
        }
        // Resolve relative imports of nested-frame scripts from the mirror.
        let root = self.state.mirror_root.borrow().clone();
        if root.is_empty() || root == "." {
            return None;
        }
        let path = spec
            .trim_start_matches("./")
            .trim_start_matches('/')
            .to_string();
        let fetcher = swiftforge_net::FileFetcher::new(&root);
        let src = swiftforge_net::Fetcher::fetch(
            &fetcher,
            &path,
            swiftforge_net::RedirectPolicy::default(),
        )
        .ok()?
        .into_resource()
        .text();
        self.state
            .modules
            .borrow_mut()
            .insert(spec.to_string(), src.clone());
        Some(src)
    }

    fn create_element(&self, tag: &str) -> Option<Value> {
        let key = self.state.active_doc.get();
        let dom = self.dom_handle.doc(key);
        let nid = dom.borrow_mut().create_element(tag);
        // A registered tag is upgraded: the constructor and `connectedCallback`
        // run here, once more than a plain element exists.
        if self.state.custom_elements.borrow().contains_key(tag) {
            self.state.upgrade_queue.borrow_mut().push((key, nid));
            self.state.upgrade_pending.set(true);
        }
        Some(wrap_node_keyed(&dom, key, nid))
    }

    fn settle_host(&self, it: &mut swiftforge_js::Interpreter) {
        if !self.state.upgrade_pending.get() {
            return;
        }
        self.state.upgrade_pending.set(false);
        let doc_key = self.state.active_doc.get();
        crate::context::frames::upgrade_custom_elements(it, &self.state, doc_key);
        // A microtask checkpoint only happens between tasks. Settling here can
        // run in the middle of a script — a property write creating a custom
        // element — and draining the queue there would run a scheduled
        // callback inside the effect that queued it (Vue's scheduler then
        // sees its own effect as active and skips the component update). The
        // checkpoint at the end of the script drains the same queue.
        if it.call_depth() == 0 {
            let _ = it.drain_microtasks();
        }
    }

    fn report_error(&self, message: &str) {
        self.state
            .console
            .borrow_mut()
            .push(format!("[uncaught] {message}"));
    }

    fn poll_async(&self, it: &mut swiftforge_js::Interpreter) {
        // A `fetch` answered on a worker: settle it here, on the page's
        // thread, which is where the blocking `await` waits (ADR 0056).
        let _ = crate::fetch_async::poll(it, &self.state);
    }

    fn has_async_work(&self) -> bool {
        !self.state.pending_fetches.borrow().is_empty()
    }

    fn wait_async(&self, timeout: std::time::Duration) {
        // The page's thread sleeps until a fetch worker signals: the `await`
        // loop does not poll (ADR 0056, step 2).
        self.state.fetch_signal.wait(timeout);
    }

    fn pump_event_loop(&self) -> Option<swiftforge_js::Value> {
        let cb = next_loop_callback(&self.state)?;
        // Only a real callback spends the allowance: an `await` with nothing to
        // pump must not drain the document's timer fires.
        let remaining = self.state.pump_budget.get();
        if remaining == 0 {
            return None;
        }
        self.state.pump_budget.set(remaining - 1);
        self.state.pump_fires.set(self.state.pump_fires.get() + 1);
        Some(cb)
    }
}
