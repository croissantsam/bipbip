use super::*;

impl WebContext {
    /// The URL of the document at `doc_key`: the page itself, or an enclosing
    /// frame's document.
    fn document_url(&self, doc_key: usize) -> String {
        if doc_key == 0 {
            return self.state.page_url.borrow().clone();
        }
        self.state
            .frames
            .borrow()
            .values()
            .find(|frame| frame.doc_key == doc_key)
            .map(|frame| frame.url.clone())
            .unwrap_or_default()
    }

    /// Whether a document at `parent` may reach the frame document at `url`.
    ///
    /// Phase-5 subset of the same-origin policy: a frame of another origin is
    /// not readable — `contentDocument`/`contentWindow` answer `null`, as a
    /// browser refuses the access. A frame with no URL (`srcdoc`, `about:blank`)
    /// inherits its parent's origin, and mirror/path documents (fixtures) carry
    /// no origin to compare and stay readable.
    fn reaches(&self, parent: &str, url: &str) -> bool {
        if url.trim().is_empty() {
            return true;
        }
        match (
            swiftforge_origin::Origin::parse(parent).ok(),
            swiftforge_origin::Origin::parse(url).ok(),
        ) {
            (Some(here), Some(there)) => here.is_same_origin(&there),
            _ => true,
        }
    }

    /// The `src` an `<iframe>` element asks for, if it has one.
    fn frame_src(&self, doc_key: usize, node: NodeId) -> String {
        let dom = self.dom_handle.doc(doc_key);
        let src = dom
            .borrow()
            .node(node)
            .attributes()
            .get("src")
            .map(|s| s.to_string());
        src.unwrap_or_default()
    }

    /// The window a script executing now belongs to: the enclosing frame's
    /// window, or the page's own.
    pub(crate) fn active_window(&self) -> Value {
        self.default_view_for(self.state.active_doc.get())
    }

    pub(crate) fn default_view_for(&self, doc_key: usize) -> Value {
        // nested frame window
        for (_k, f) in self.state.frames.borrow().iter() {
            if f.doc_key == doc_key {
                return f.window.clone();
            }
        }
        self.window_value()
    }

    pub(crate) fn content_document(&self, doc_key: usize, node: NodeId) -> Option<Value> {
        // Cloned out first: `document_url` borrows the frame map again.
        let loaded = self.state.frames.borrow().get(&(doc_key, node)).cloned();
        if let Some(f) = loaded {
            if !self.reaches(&self.document_url(doc_key), &f.url) {
                return Some(Value::Null);
            }
            let root = f.document.borrow().root();
            let dv = wrap_node_keyed(&f.document, f.doc_key, root);
            return Some(dv);
        }
        // Not loaded yet: the element's `src` already decides whether a document
        // of another origin would be readable, and it never is.
        let src = self.frame_src(doc_key, node);
        if !self.reaches(
            &self.document_url(doc_key),
            &resolve_against(&self.document_url(doc_key), &src),
        ) {
            return Some(Value::Null);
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
        frame_window
            .as_object()
            .borrow_mut()
            .set("__isWindow", Value::Bool(true));
        frame_window
            .as_object()
            .borrow_mut()
            .set("__isFrame", Value::Bool(true));
        let doc_root = nested.borrow().root();
        let doc_val = wrap_node_keyed(&nested, new_key, doc_root);
        frame_window
            .as_object()
            .borrow_mut()
            .set("document", doc_val.clone());
        doc_val
            .as_object()
            .borrow_mut()
            .set("defaultView", frame_window.clone());
        frame_window
            .as_object()
            .borrow_mut()
            .set("defaultView", frame_window.clone());
        // Compute the URL before taking the frame map: `document_url` reads
        // that same map, and evaluating it inside the `insert` statement would
        // borrow it while the `borrow_mut` receiver is still alive.
        let url = resolve_against(&self.document_url(doc_key), &src);
        self.state.frames.borrow_mut().insert(
            (doc_key, node),
            Frame {
                document: nested.clone(),
                window: frame_window,
                doc_key: new_key,
                src: String::new(),
                url,
                node,
                parent_key: doc_key,
                globals: None,
            },
        );
        Some(doc_val)
    }

    pub(crate) fn content_window(&self, doc_key: usize, node: NodeId) -> Option<Value> {
        let loaded = self.state.frames.borrow().get(&(doc_key, node)).cloned();
        if let Some(f) = loaded {
            if !self.reaches(&self.document_url(doc_key), &f.url) {
                return Some(Value::Null);
            }
            return Some(f.window.clone());
        }
        // Same check as `content_document`: a cross-origin `src` answers null
        // rather than creating a document this origin may read.
        let src = self.frame_src(doc_key, node);
        if !self.reaches(
            &self.document_url(doc_key),
            &resolve_against(&self.document_url(doc_key), &src),
        ) {
            return Some(Value::Null);
        }
        // Trigger lazy creation via content_document, then return the window.
        let _ = self.content_document(doc_key, node);
        if let Some(f) = self.state.frames.borrow().get(&(doc_key, node)).cloned() {
            return Some(f.window.clone());
        }
        Some(Value::object())
    }
}

/// Run registered custom-element constructors on existing matching elements.

// `NodeSnapshot` / `snapshot_node` / `build_snapshot` live in `crate::dom`:
// they are shared with cross-document adoption in the DOM method layer.

pub(crate) fn upgrade_custom_elements(it: &mut dyn swiftforge_js::NativeHost, state: &WebState, doc_key: usize) {
    state.active_doc.set(doc_key);
    let registry = state.custom_elements.borrow().clone();
    if registry.is_empty() {
        return;
    }
    let dom = state.documents.borrow()[doc_key].clone();
    let mut done: std::collections::HashSet<(usize, NodeId)> = std::collections::HashSet::new();
    let mut upgraded: Vec<Value> = Vec::new();
    for _round in 0..2 {
        let ids = {
            // Elements `createElement` made for a registered tag are waiting
            // for their constructor: they are not in the tree yet.
            let mut queued: Vec<NodeId> = Vec::new();
            let mut keep: Vec<(usize, NodeId)> = Vec::new();
            for (key, id) in state.upgrade_queue.borrow_mut().drain(..) {
                if key == doc_key {
                    queued.push(id);
                } else {
                    keep.push((key, id));
                }
            }
            state.upgrade_queue.borrow_mut().extend(keep);
            let d = dom.borrow();
            for id in d.descendants(d.root()) {
                if !queued.contains(&id) {
                    queued.push(id);
                }
            }
            queued
        };
        let mut upgraded_any = false;
        for id in ids {
            let tag = {
                let d = dom.borrow();
                d.node(id).tag().map(|t| t.to_string())
            };
            let Some(tag) = tag else { continue };
            let Some(ctor) = registry.get(&tag) else {
                continue;
            };
            if done.contains(&(doc_key, id)) {
                continue;
            }
            // An element is upgraded once, as in a browser: a second run would
            // re-execute the constructor and wipe the instance's own fields.
            if state
                .custom_instances
                .borrow()
                .contains_key(&(doc_key, id))
            {
                continue;
            }
            done.insert((doc_key, id));
            upgraded_any = true;
            let el = wrap_node_keyed(&dom, doc_key, id);
            // An element the page's own constructor already bound a component
            // to (`element.component = () => this`) runs with constructor
            // arguments. Upgrading it again would build an argument-less
            // instance and replace the real component — the chart would lose
            // its sources and never draw. Keep the component and fire the
            // element wrapper's connected callback once it is in the tree.
            if matches!(it.host_get_member(&el, "component"), Ok(Value::Function(_))) {
                let connected = {
                    let d = dom.borrow();
                    let mut cur = id;
                    let mut found = false;
                    for _ in 0..10_000 {
                        if d.node(cur).kind() == swiftforge_dom::NodeKind::Document {
                            found = true;
                            break;
                        }
                        match d.node(cur).parent() {
                            Some(p) => cur = p,
                            None => break,
                        }
                    }
                    found
                };
                if connected
                    && !state
                        .custom_instances
                        .borrow()
                        .contains_key(&(doc_key, id))
                {
                    state
                        .custom_instances
                        .borrow_mut()
                        .insert((doc_key, id), el.clone());
                    let proto = it
                        .host_get_member(&ctor, "prototype")
                        .unwrap_or(Value::Undefined);
                    if let Ok(cb) = it.host_get_member(&proto, "connectedCallback") {
                        if matches!(cb, Value::Function(_)) {
                            let _ = it.invoke(el.clone(), cb, Vec::new());
                        }
                    }
                }
                done.insert((doc_key, id));
                continue;
            }
            state
                .custom_instances
                .borrow_mut()
                .insert((doc_key, id), el.clone());
            // The constructor runs on the element that already exists, so the
            // wrapper must inherit from the class prototype first. Without it
            // the class's own methods (`el.updateDisplay`) are unreachable and
            // `connectedCallback` stops at the first one it calls.
            let proto = it
                .host_get_member(&ctor, "prototype")
                .unwrap_or(Value::Undefined);
            if let (Value::Object(el_obj), Value::Object(_)) = (&el, &proto) {
                el_obj.borrow_mut().proto = Some(proto);
            }
            let _ = it.invoke(el.clone(), ctor.clone(), Vec::new());
            upgraded.push(el);
        }
        if !upgraded_any {
            break;
        }
    }
    // Lifecycle callbacks run only after every nested custom element exists.
    for el in upgraded {
        let connected = it
            .host_get_member(&el, "connectedCallback")
            .unwrap_or(Value::Undefined);
        if !matches!(connected, Value::Undefined | Value::Null) {
            let _ = it.invoke(el, connected, Vec::new());
        }
    }
}

/// Load a nested iframe document through `Fetcher`, build a per-frame context,
/// execute nested scripts in the frame context, then fire `onload`.
pub fn load_frame(
    it: &mut dyn swiftforge_js::NativeHost,
    state: &Rc<WebState>,
    iframe_obj: &Value,
    parent_key: usize,
    node: NodeId,
    src: &str,
) -> swiftforge_js::Result<()> {
    let root = state.mirror_root.borrow().clone();
    // The frame and its scripts load through the document's own fetcher — in an
    // out-of-process renderer that is the browser — and only fall back to the
    // local mirror when the page has none (a test page). Reading the mirror
    // unconditionally left every frame of a real site empty, and Speedometer's
    // runner then found no element in `contentDocument` and never started.
    let page_fetcher = state.fetcher.borrow().clone();
    let fetcher: Rc<dyn swiftforge_net::Fetcher> = match page_fetcher {
        Some(f) => f,
        None => Rc::new(swiftforge_net::FileFetcher::new(&root)),
    };
    let page_url = state.page_url.borrow().clone();
    // A mirrored page resolves against the mirror root; a live page against its
    // own URL.
    let absolute = |u: &str| -> String {
        if page_url.is_empty() {
            normalize_src(u)
        } else {
            resolve_against(&page_url, u)
        }
    };
    let url = normalize_src(src);
    let html = match swiftforge_net::Fetcher::fetch(
        &*fetcher,
        &absolute(src),
        swiftforge_net::RedirectPolicy::default(),
    ) {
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
    frame_window
        .as_object()
        .borrow_mut()
        .set("__isWindow", Value::Bool(true));
    frame_window
        .as_object()
        .borrow_mut()
        .set("__isFrame", Value::Bool(true));
    frame_window
        .as_object()
        .borrow_mut()
        .set("screenX", Value::Number(0.0));
    frame_window
        .as_object()
        .borrow_mut()
        .set("screenY", Value::Number(0.0));
    let doc_root = nested.borrow().root();
    let doc_val = wrap_node_keyed(&nested, doc_key, doc_root);
    frame_window
        .as_object()
        .borrow_mut()
        .set("document", doc_val.clone());
    doc_val
        .as_object()
        .borrow_mut()
        .set("defaultView", frame_window.clone());
    frame_window
        .as_object()
        .borrow_mut()
        .set("defaultView", frame_window.clone());
    // location for nested doc
    let loc = Value::object();
    // A document's URL is absolute, and its `pathname` is the path alone: a
    // frame whose `src` is relative and whose parent had no URL would otherwise
    // expose a relative `href` and a `null` origin, and a router's
    // `new URL(route, location.href)` then fails to parse.
    let abs_url = crate::context::absolute_document_url(&url);
    let (url_path, url_search, url_hash) = crate::context::split_url(&abs_url);
    loc.as_object()
        .borrow_mut()
        .set("hash", Value::string(url_hash));
    loc.as_object()
        .borrow_mut()
        .set("href", Value::string(abs_url.clone()));
    loc.as_object()
        .borrow_mut()
        .set("pathname", Value::string(url_path));
    loc.as_object()
        .borrow_mut()
        .set("search", Value::string(url_search));
    // The rest of the frame's URL record: routers resolve their first route
    // against `origin`/`href` and fail outright without them.
    {
        let (scheme, rest) = match abs_url.split_once("://") {
            Some((s, r)) => (s, r),
            None => ("", abs_url.as_str()),
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let (hostname, port) = match authority.rsplit_once(':') {
            Some((h, p)) if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) => (h, p),
            _ => (authority, ""),
        };
        let mut b = loc.as_object().borrow_mut();
        b.set(
            "protocol",
            Value::string(if scheme.is_empty() {
                String::new()
            } else {
                format!("{scheme}:")
            }),
        );
        b.set("host", Value::string(authority));
        b.set("hostname", Value::string(hostname));
        b.set("port", Value::string(port));
        b.set(
            "origin",
            Value::string(if scheme.is_empty() || authority.is_empty() {
                "null".to_string()
            } else {
                format!("{scheme}://{authority}")
            }),
        );
    }
    // `location.replace`/`assign`/`reload` exist on a frame's location too:
    // react-router's hash history calls `window.location.replace(...)` before
    // the app boots, and a missing method stops the whole bundle.
    for method in ["assign", "replace"] {
        let target = loc.clone();
        loc.as_object().borrow_mut().set(
            method,
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                if let Some(url) = args.first() {
                    target
                        .as_object()
                        .borrow_mut()
                        .set("href", Value::string(url.to_string()));
                }
                Ok(Value::Undefined)
            })))),
        );
    }
    loc.as_object().borrow_mut().set(
        "reload",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Undefined)
        })))),
    );
    mark_location(&loc, &frame_window);
    install_window_event_handlers(&frame_window);
    frame_window
        .as_object()
        .borrow_mut()
        .set("location", loc.clone());
    doc_val.as_object().borrow_mut().set("location", loc);
    // window.addEventListener
    let st = state.clone();
    frame_window.as_object().borrow_mut().set(
        "addEventListener",
        Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
            let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
            st.window_handlers.borrow_mut().push((ty, cb));
            Ok(Value::Undefined)
        })))),
    );
    frame_window.as_object().borrow_mut().set(
        "removeEventListener",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Undefined)
        })))),
    );
    // rAF on frame window
    let st = state.clone();
    frame_window.as_object().borrow_mut().set(
        "requestAnimationFrame",
        Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let cb = args.first().cloned().unwrap_or(Value::Undefined);
            let id = st.timers.borrow_mut().schedule_raf(cb);
            Ok(Value::Number(id as f64))
        })))),
    );
    let st = state.clone();
    frame_window.as_object().borrow_mut().set(
        "setTimeout",
        Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let cb = args.first().cloned().unwrap_or(Value::Undefined);
            let delay = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
            let id = st.timers.borrow_mut().schedule(delay, None, cb);
            Ok(Value::Number(id as f64))
        })))),
    );
    let st = state.clone();
    frame_window.as_object().borrow_mut().set(
        "clearTimeout",
        Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let id = args.first().map(|v| v.to_number()).unwrap_or(0.0) as u64;
            st.timers.borrow_mut().clear(id);
            Ok(Value::Undefined)
        })))),
    );
    // getComputedStyle on frame window: same computed style as the main window.
    let st = state.clone();
    frame_window.as_object().borrow_mut().set(
        "getComputedStyle",
        Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let element = args.first().cloned().unwrap_or(Value::Undefined);
            Ok(crate::dom::computed_style(&st, &element))
        })))),
    );

    // store frame
    let document_url = resolve_against(&state.page_url.borrow().clone(), src);
    state.frames.borrow_mut().insert(
        (parent_key, node),
        Frame {
            document: nested.clone(),
            window: frame_window.clone(),
            doc_key,
            src: url.clone(),
            url: document_url,
            node,
            parent_key,
            globals: None,
        },
    );

    // Build a child interpreter in the frame context sharing `state`.
    let ctx = WebContext::from_state(state.clone());
    let mut child = Interpreter::new(&ctx);
    // Keep the frame's global scope with the frame: its top-level `var`s and
    // function declarations belong to its window, and the parent realm reads
    // them through `contentWindow`.
    let frame_globals = child.global();
    if let Some(f) = state.frames.borrow_mut().get_mut(&(parent_key, node)) {
        f.globals = Some(frame_globals);
    }
    child.set_step_budget(state.child_step_budget.get());
    ctx.install_globals(&mut child);
    // frame document + window + globalThis
    child
        .global()
        .borrow_mut()
        .define("document".to_string(), doc_val.clone());
    child
        .global()
        .borrow_mut()
        .define("window".to_string(), frame_window.clone());
    child
        .global()
        .borrow_mut()
        .define("globalThis".to_string(), frame_window.clone());
    // `self` is this frame's window in a browser. `install_globals` binds it to
    // the top window, and a bundle that publishes its loader state on `self`
    // (webpack's `self.webpackChunk…`, most of them) then writes it somewhere
    // the frame's own scripts never read: the app loads and renders nothing.
    child
        .global()
        .borrow_mut()
        .define("self".to_string(), frame_window.clone());
    // nested document.defaultView
    // share console/navigator etc already installed

    // Run nested scripts in document order. `<script src>` loaded via Fetcher.
    let base_dir = url.rsplitn(2, '/').nth(1).unwrap_or("").to_string(); // directory part
    let scripts: Vec<(String, String, bool)> = {
        let d = nested.borrow();
        d.descendants(d.root())
            .into_iter()
            .filter(|&id| {
                if d.node(id).tag() != Some("script") {
                    return false;
                }
                // A `<template>`'s content is inert: its scripts never run.
                let mut cur = d.node(id).parent();
                while let Some(p) = cur {
                    if d.node(p).tag() == Some("template") {
                        return false;
                    }
                    cur = d.node(p).parent();
                }
                // Template/data scripts (e.g. `text/template`) are not JS.
                matches!(
                    d.node(id).attributes().get("type"),
                    None | Some("")
                        | Some("text/javascript")
                        | Some("module")
                        | Some("application/javascript")
                )
            })
            .map(|id| {
                let inline = d.text_content(id);
                let src = d.node(id).attributes().get("src").unwrap_or("").to_string();
                let is_module = d.node(id).attributes().get("type") == Some("module");
                (src, inline, is_module)
            })
            .collect()
    };
    for (s_src, inline, is_module) in scripts {
        if !s_src.is_empty() {
            let surl = absolute(&join_url(&base_dir, &s_src));
            if let Ok(resp) = swiftforge_net::Fetcher::fetch(
                &*fetcher,
                &surl,
                swiftforge_net::RedirectPolicy::default(),
            ) {
                let src_text = resp.into_resource().text();
                if std::env::var("SF_DEBUG_SCRIPTS").is_ok() {
                    eprintln!("frame script: {surl} ({} bytes)", src_text.len());
                }
                child.set_current_module(Some(surl.clone()));
                // A classic `<script src>` is not a module: its top level runs
                // with `this === window` and a `var` there is a global, which
                // is what UMD bundles rely on to publish themselves. Only
                // `type="module"` gets module semantics (and the module cache).
                let r = if is_module {
                    child.eval_module_at(&src_text, &surl).map(|_| ())
                } else {
                    run_child_script(&mut child, &src_text, &frame_window)
                };
                if let Err(e) = r {
                    record_child_error(it, format!("{surl}: {e}"));
                }
            }
        } else if !inline.trim().is_empty() {
            child.set_current_module(None);
            if let Err(e) = run_child_script(&mut child, &inline, &frame_window) {
                record_child_error(it, format!("inline script: {e}"));
            }
        }
    }

    // copy child globals onto frame window for contentWindow access.
    // (Scope has no enumeration; we re-define known props are already synced for `window`.)

    // drain child microtasks + timers
    let _ = child.drain_microtasks();
    upgrade_custom_elements(it, &state, doc_key);
    // A custom element's `connectedCallback` usually schedules its first
    // render in a microtask (Lit's `performUpdate`); drain both queues so the
    // element has its DOM before the frame is handed back as loaded.
    let _ = child.drain_microtasks();
    let _ = it.drain_microtasks();
    // That render creates nested custom elements (`<todo-form>`, `<todo-list>`)
    // which exist only now: construct and connect them, then let their own
    // renders settle, a few times for deeper trees.
    for _ in 0..4 {
        upgrade_custom_elements(it, &state, doc_key);
        let _ = child.drain_microtasks();
        let _ = it.drain_microtasks();
    }

    // Fire the frame document's `DOMContentLoaded` (at the document, bubbling)
    // then the window's `load` handlers: real apps bootstrap from both.
    let ready_handlers: Vec<(String, Value)> = state.window_handlers.borrow().clone();
    for e in crate::event::fire_document_ready(it, &doc_val, &ready_handlers, Some(&frame_window)) {
        record_child_error(it, e);
    }
    // The iframe's `load` event: `frame.onload = …` and
    // `addEventListener('load')` both hear it, and both live in the host's
    // registry (a wrapper is built again on demand). A browser fires it on every
    // load, so a runner that sets a fresh `onload` and the same `src` for the
    // next iteration hears it again; without that it waited for a load that
    // never came and the run stopped after the first iteration.
    let parent_dom = state.documents.borrow().get(parent_key).cloned();
    if let Some(parent_dom) = parent_dom {
        crate::event::dispatch_dom_event_with(it, &parent_dom, node, "load", &[]);
    }
    // Anything the frame's load handlers queued (an element's first render, a
    // router's bootstrap) runs before the frame is reported as loaded.
    let _ = child.drain_microtasks();
    let _ = it.drain_microtasks();
    Ok(())
}

/// Record a nested-frame script failure where the embedding script can see it.
pub(crate) fn record_child_error(it: &mut dyn swiftforge_js::NativeHost, message: String) {
    let existing = {
        let g = it.global();
        let b = g.borrow();
        match b.get("__childErrors") {
            Some(Value::Object(o)) => {
                let is_array = o.borrow().is_array;
                if is_array {
                    Some(Value::Object(o))
                } else {
                    None
                }
            }
            _ => None,
        }
    };
    let arr = match existing {
        Some(a) => a,
        None => {
            let a = Value::array(Vec::new());
            let g = it.global();
            g.borrow_mut()
                .define("__childErrors".to_string(), a.clone());
            a
        }
    };
    if let Value::Object(o) = arr {
        o.borrow_mut().elements.push(Value::string(message));
    }
}

pub(crate) fn run_child_script(
    child: &mut Interpreter,
    src: &str,
    window: &Value,
) -> swiftforge_js::Result<()> {
    let prog = swiftforge_js::parse(src).map_err(|e| swiftforge_js::Error::new(e.to_string()))?;
    child.run_with_this(&prog, window.clone()).map(|_| ())
}

pub(crate) fn normalize_src(src: &str) -> String {
    let path = src
        .split('#')
        .next()
        .unwrap_or(src)
        .split('?')
        .next()
        .unwrap_or(src);
    path.trim_start_matches('/').to_string()
}

/// Join a base directory with a relative URL.
pub(crate) fn join_url(base_dir: &str, rel: &str) -> String {
    if rel.starts_with('/') {
        return rel.trim_start_matches('/').to_string();
    }
    if rel.starts_with("http") {
        return rel.to_string();
    }
    if base_dir.is_empty() {
        return rel.to_string();
    }
    // normalize .. / .
    let mut parts: Vec<&str> = Vec::new();
    for seg in base_dir.split('/') {
        if !seg.is_empty() {
            parts.push(seg);
        }
    }
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}
