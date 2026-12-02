impl WebContext {
    fn default_view_for(&self, doc_key: usize) -> Value {
        // nested frame window
        for (_k, f) in self.state.frames.borrow().iter() { if f.doc_key == doc_key { return f.window.clone(); } }
        self.window_value()
    }

    fn content_document(&self, doc_key: usize, node: NodeId) -> Option<Value> {
        if let Some(f) = self.state.frames.borrow().get(&(doc_key, node)).cloned() {
            let root = f.document.borrow().root();
            let dv = wrap_node_keyed(&f.document, f.doc_key, root);
            return Some(dv);
        }
        // Lazily create an empty per-frame document/window so that
        // `contentDocument`/`contentWindow` are objects even before `src` load.
        let nested = Rc::new(RefCell::new(swiftforge_dom::Document::new()));
        let new_key = {
            let mut docs = self.state.documents.borrow_mut();
            docs.push(nested.clone());
            let k = docs.len() - 1;
            nested.borrow_mut().set_doc_key(k);
            k
        };
        let frame_window = Value::object();
        frame_window.as_object().borrow_mut().set("__isWindow", Value::Bool(true));
        frame_window.as_object().borrow_mut().set("__isFrame", Value::Bool(true));
        let doc_root = nested.borrow().root();
        let doc_val = wrap_node_keyed(&nested, new_key, doc_root);
        frame_window.as_object().borrow_mut().set("document", doc_val.clone());
        doc_val.as_object().borrow_mut().set("defaultView", frame_window.clone());
        frame_window.as_object().borrow_mut().set("defaultView", frame_window.clone());
        self.state.frames.borrow_mut().insert((doc_key, node), Frame {
            document: nested.clone(),
            window: frame_window,
            doc_key: new_key,
            src: String::new(),
            node,
            parent_key: doc_key,
        });
        Some(doc_val)
    }

    fn content_window(&self, doc_key: usize, node: NodeId) -> Option<Value> {
        if let Some(f) = self.state.frames.borrow().get(&(doc_key, node)).cloned() { return Some(f.window.clone()); }
        // Trigger lazy creation via content_document, then return the window.
        let _ = self.content_document(doc_key, node);
        if let Some(f) = self.state.frames.borrow().get(&(doc_key, node)).cloned() { return Some(f.window.clone()); }
        Some(Value::object())
    }
}

/// Run registered custom-element constructors on existing matching elements.

// `NodeSnapshot` / `snapshot_node` / `build_snapshot` live in `crate::dom`:
// they are shared with cross-document adoption in the DOM method layer.

fn upgrade_custom_elements(it: &mut Interpreter, state: &WebState, doc_key: usize) {
    state.active_doc.set(doc_key);
    let registry = state.custom_elements.borrow().clone();
    if registry.is_empty() { return; }
    let dom = state.documents.borrow()[doc_key].clone();
    let mut done: std::collections::HashSet<(usize, NodeId)> = std::collections::HashSet::new();
    let mut upgraded: Vec<Value> = Vec::new();
    for _round in 0..2 {
        let ids = { let d = dom.borrow(); d.descendants(d.root()) };
        let mut upgraded_any = false;
        for id in ids {
            let tag = { let d = dom.borrow(); d.node(id).tag().map(|t| t.to_string()) };
            let Some(tag) = tag else { continue };
            let Some(ctor) = registry.get(&tag) else { continue };
            if done.contains(&(doc_key, id)) { continue; }
            done.insert((doc_key, id));
            upgraded_any = true;
            let el = wrap_node_keyed(&dom, doc_key, id);
            state.custom_instances.borrow_mut().insert((doc_key, id), el.clone());
            let _ = it.invoke(el.clone(), ctor.clone(), Vec::new());
            upgraded.push(el);
        }
        if !upgraded_any { break; }
    }
    // Lifecycle callbacks run only after every nested custom element exists.
    for el in upgraded {
        let connected = it.host_get_member(&el, "connectedCallback").unwrap_or(Value::Undefined);
        if !matches!(connected, Value::Undefined | Value::Null) {
            let _ = it.invoke(el, connected, Vec::new());
        }
    }
}

/// Load a nested iframe document through `Fetcher`, build a per-frame context,
/// execute nested scripts in the frame context, then fire `onload`.
pub fn load_frame(
    it: &mut Interpreter,
    state: &Rc<WebState>,
    iframe_obj: &Value,
    parent_key: usize,
    node: NodeId,
    src: &str,
) -> swiftforge_js::Result<()> {
    let root = state.mirror_root.borrow().clone();
    let fetcher = swiftforge_net::FileFetcher::new(&root);
    // Resolve src relative to mirror root.
    let url = normalize_src(src);
    let html = match swiftforge_net::Fetcher::fetch(&fetcher, &url, swiftforge_net::RedirectPolicy::default()) {
        Ok(resp) => resp.into_resource().text(),
        Err(_) => String::new(),
    };

    let nested = Rc::new(RefCell::new(swiftforge_html::parse(&html)));
    // assign docKey
    let doc_key = {
        let mut docs = state.documents.borrow_mut();
        docs.push(nested.clone());
        let k = docs.len() - 1;
        nested.borrow_mut().set_doc_key(k);
        state.active_doc.set(k);
        k
    };

    // per-frame window
    let frame_window = Value::object();
    frame_window.as_object().borrow_mut().set("__isWindow", Value::Bool(true));
    frame_window.as_object().borrow_mut().set("__isFrame", Value::Bool(true));
    frame_window.as_object().borrow_mut().set("screenX", Value::Number(0.0));
    frame_window.as_object().borrow_mut().set("screenY", Value::Number(0.0));
    let doc_root = nested.borrow().root();
    let doc_val = wrap_node_keyed(&nested, doc_key, doc_root);
    frame_window.as_object().borrow_mut().set("document", doc_val.clone());
    doc_val.as_object().borrow_mut().set("defaultView", frame_window.clone());
    frame_window.as_object().borrow_mut().set("defaultView", frame_window.clone());
    // location for nested doc
    let loc = Value::object();
    let hash = src
        .split_once('#')
        .map(|(_, h)| format!("#{h}"))
        .unwrap_or_default();
    loc.as_object().borrow_mut().set("hash", Value::string(hash));
    loc.as_object().borrow_mut().set("href", Value::string(url.clone()));
    loc.as_object().borrow_mut().set("pathname", Value::string(url.clone()));
    loc.as_object().borrow_mut().set("search", Value::string(""));
    frame_window.as_object().borrow_mut().set("location", loc.clone());
    doc_val.as_object().borrow_mut().set("location", loc);
    // window.addEventListener
    let st = state.clone();
    frame_window.as_object().borrow_mut().set("addEventListener", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
        let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
        let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
        st.window_handlers.borrow_mut().push((ty, cb));
        Ok(Value::Undefined)
    })))));
    frame_window.as_object().borrow_mut().set("removeEventListener", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
    // rAF on frame window
    let st = state.clone();
    frame_window.as_object().borrow_mut().set("requestAnimationFrame", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
        let cb = args.first().cloned().unwrap_or(Value::Undefined);
        let id = st.timers.borrow_mut().schedule_raf(cb);
        Ok(Value::Number(id as f64))
    })))));
    let st = state.clone();
    frame_window.as_object().borrow_mut().set("setTimeout", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
        let cb = args.first().cloned().unwrap_or(Value::Undefined);
        let delay = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
        let id = st.timers.borrow_mut().schedule(delay, None, cb);
        Ok(Value::Number(id as f64))
    })))));
    let st = state.clone();
    frame_window.as_object().borrow_mut().set("clearTimeout", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
        let id = args.first().map(|v| v.to_number()).unwrap_or(0.0) as u64;
        st.timers.borrow_mut().clear(id);
        Ok(Value::Undefined)
    })))));
    // getComputedStyle on frame window
    frame_window.as_object().borrow_mut().set("getComputedStyle", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, args| {
        let _element = args.first().cloned().unwrap_or(Value::Undefined);
        let _pseudo = args.get(1).cloned().unwrap_or(Value::Undefined);
        let style = Value::object();
        if let Value::Object(o) = &style {
            o.borrow_mut().set("getPropertyValue", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::string("")))))));
            o.borrow_mut().set("setProperty", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
            o.borrow_mut().set("removeProperty", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::string("")))))));
        }
        Ok(style)
    })))));

    // store frame
    state.frames.borrow_mut().insert((parent_key, node), Frame {
        document: nested.clone(), window: frame_window.clone(), doc_key, src: url.clone(), node, parent_key,
    });

    // Build a child interpreter in the frame context sharing `state`.
    let ctx = WebContext::from_state(state.clone());
    let mut child = Interpreter::new(&ctx);
    child.set_step_budget(state.child_step_budget.get());
    ctx.install_globals(&mut child);
    // frame document + window + globalThis
    child.global().borrow_mut().define("document".to_string(), doc_val.clone());
    child.global().borrow_mut().define("window".to_string(), frame_window.clone());
    child.global().borrow_mut().define("globalThis".to_string(), frame_window.clone());
    // nested document.defaultView
    // share console/navigator etc already installed

    // Run nested scripts in document order. `<script src>` loaded via Fetcher.
    let base_dir = url.rsplitn(2, '/').nth(1).unwrap_or("").to_string(); // directory part
    let scripts: Vec<(String, String)> = {
        let d = nested.borrow();
        d.descendants(d.root())
            .into_iter()
            .filter(|&id| {
                if d.node(id).tag() != Some("script") { return false; }
                // Template/data scripts (e.g. `text/template`) are not JS.
                matches!(
                    d.node(id).attributes().get("type"),
                    None | Some("") | Some("text/javascript") | Some("module") | Some("application/javascript")
                )
            })
            .map(|id| {
                let inline = d.text_content(id);
                let src = d.node(id).attributes().get("src").unwrap_or("").to_string();
                (src, inline)
            })
            .collect()
    };
    for (s_src, inline) in scripts {
        if !s_src.is_empty() {
            let surl = join_url(&base_dir, &s_src);
            if let Ok(resp) = swiftforge_net::Fetcher::fetch(&fetcher, &surl, swiftforge_net::RedirectPolicy::default()) {
                let src_text = resp.into_resource().text();
                child.set_current_module(Some(surl.clone()));
                if let Err(e) = child.eval_module_at(&src_text, &surl) {
                    record_child_error(it, format!("{surl}: {e}"));
                }
            }
        } else if !inline.trim().is_empty() {
            child.set_current_module(None);
            if let Err(e) = run_child_script(&mut child, &inline) {
                record_child_error(it, format!("inline script: {e}"));
            }
        }
    }

    // copy child globals onto frame window for contentWindow access.
    // (Scope has no enumeration; we re-define known props are already synced for `window`.)

    // drain child microtasks + timers
    let _ = child.drain_microtasks();
    upgrade_custom_elements(it, &state, doc_key);

    // fire `load` on frame window handlers, then `onload`. Real apps use
    // `window.addEventListener("load", ...)` to bootstrap their controller.
    let load_handlers: Vec<Value> = state
        .window_handlers
        .borrow()
        .iter()
        .filter(|(ty, _)| ty == "load")
        .map(|(_, cb)| cb.clone())
        .collect();
    for cb in load_handlers {
        let _ = it.invoke(frame_window.clone(), cb, Vec::new());
    }
    // frame `onload` callback is bound on iframe object in parent.
    let onload = iframe_obj.as_object().borrow().get("onload").cloned();
    if let Some(cb) = onload {
        if !matches!(cb, Value::Undefined | Value::Null) {
            // invoke with `this` = frame; capture frame value
            it.invoke(iframe_obj.clone(), cb, Vec::new())?;
        }
    }
    Ok(())
}

/// Record a nested-frame script failure where the embedding script can see it.
fn record_child_error(it: &mut Interpreter, message: String) {
    let existing = {
        let g = it.global();
        let b = g.borrow();
        match b.get("__childErrors") {
            Some(Value::Object(o)) => {
                let is_array = o.borrow().is_array;
                if is_array { Some(Value::Object(o)) } else { None }
            }
            _ => None,
        }
    };
    let arr = match existing {
        Some(a) => a,
        None => {
            let a = Value::array(Vec::new());
            let g = it.global();
            g.borrow_mut().define("__childErrors".to_string(), a.clone());
            a
        }
    };
    if let Value::Object(o) = arr {
        o.borrow_mut().elements.push(Value::string(message));
    }
}

fn run_child_script(child: &mut Interpreter, src: &str) -> swiftforge_js::Result<()> {
    let prog = swiftforge_js::parse(src).map_err(|e| swiftforge_js::Error::new(e.to_string()))?;
    child.run(&prog).map(|_| ()).map_err(|e| e)
}

fn normalize_src(src: &str) -> String {
    let path = src.split('#').next().unwrap_or(src).split('?').next().unwrap_or(src);
    path.trim_start_matches('/').to_string()
}

/// Join a base directory with a relative URL.
fn join_url(base_dir: &str, rel: &str) -> String {
    if rel.starts_with('/') { return rel.trim_start_matches('/').to_string(); }
    if rel.starts_with("http") { return rel.to_string(); }
    if base_dir.is_empty() { return rel.to_string(); }
    // normalize .. / .
    let mut parts: Vec<&str> = Vec::new();
    for seg in base_dir.split('/') { if !seg.is_empty() { parts.push(seg); } }
    for seg in rel.split('/') {
        match seg { "" | "." => {}, ".." => { parts.pop(); }, s => parts.push(s) }
    }
    parts.join("/")
}

/// Create a minimal in-memory `Storage` instance (`localStorage` / `sessionStorage`).
fn make_storage() -> Value {
    let store: Rc<RefCell<std::collections::BTreeMap<String, String>>> =
        Rc::new(RefCell::new(std::collections::BTreeMap::new()));
    let obj = Value::object();
    if let Value::Object(o) = &obj {
        let mut m = o.borrow_mut();
        let s = store.clone();
        m.set("getItem", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let k = args.first().map(|v| v.to_string()).unwrap_or_default();
            Ok(match s.borrow().get(&k) {
                Some(v) => Value::string(v.clone()),
                None => Value::Null,
            })
        })))));
        let s = store.clone();
        m.set("setItem", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let k = args.first().map(|v| v.to_string()).unwrap_or_default();
            let v = args.get(1).map(|v| v.to_string()).unwrap_or_default();
            s.borrow_mut().insert(k, v);
            Ok(Value::Undefined)
        })))));
        let s = store.clone();
        m.set("removeItem", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let k = args.first().map(|v| v.to_string()).unwrap_or_default();
            s.borrow_mut().remove(&k);
            Ok(Value::Undefined)
        })))));
        let s = store.clone();
        m.set("clear", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
            s.borrow_mut().clear();
            Ok(Value::Undefined)
        })))));
        let s = store.clone();
        m.set("key", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let idx = args.first().map(|v| v.to_number() as usize).unwrap_or(usize::MAX);
            Ok(match s.borrow().keys().nth(idx) {
                Some(k) => Value::string(k.clone()),
                None => Value::Null,
            })
        })))));
    }
    obj
}

/// Convenience re-export.
#[allow(dead_code)]
pub fn unwrap_doc(v: &Value) -> Option<usize> { Some(unwrap_doc_key(v)) }
